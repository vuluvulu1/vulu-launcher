//! Mod jar'larının tanımını okur (fabric.mod.json, quilt.mod.json, META-INF/neoforge.mods.toml, META-INF/mods.toml, gömülü
//! jar'lar) ve kurulu olmayan zorunlu bağımlılıkları bulur (C# `ModScanner`). Yalnız okur; dosya ve iç içe derinlik sınırlıdır.

use std::cell::OnceCell;
use std::io::{Cursor, Read, Seek};
use std::path::Path;
use std::sync::OnceLock;

use regex::Regex;
use zip::ZipArchive;

use crate::Result;
use crate::curseforge::{self, CfMod};

/// Yükleyicinin ya da oyunun kendisi; bağımlılık olarak kurulmaları gerekmez.
const BUILT_IN: &[&str] = &[
    "minecraft", "java", "fabricloader", "fabric-loader", "quilt_loader", "quilt_base", "forge", "neoforge", "javafml", "lowcodefml", "fml",
    "mixinextras", "mixin",
];
const META_MAX: u64 = 256 * 1024;
const NESTED_MAX: u64 = 32 * 1024 * 1024;
const MAX_DEPTH: u32 = 2;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModInfo {
    /// `mods/` içindeki dosya adı.
    pub file: String,
    pub name: String,
    /// Jar'ın verdiği kimlikler (gömülü jar'lar dahil).
    pub ids: Vec<String>,
    pub requires: Vec<String>,
    pub client_only: bool,
    /// Jar'ın asıl kimlikleri (gömülü kütüphaneler hariç).
    pub primary_ids: Vec<String>,
}

/// Eksik bir bağımlılık ve onu isteyen modların adları.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Missing {
    pub id: String,
    pub required_by: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct Scan {
    pub mods: Vec<ModInfo>,
    pub missing: Vec<Missing>,
}

fn has(v: &[String], s: &str) -> bool {
    v.iter().any(|x| x.eq_ignore_ascii_case(s))
}

fn add_unique(v: &mut Vec<String>, s: String) {
    if !has(v, &s) {
        v.push(s);
    }
}

/// `mods/*.jar` taranır; kurulu olmayan zorunlu bağımlılıklar `missing`'e girer.
pub fn scan(instance_dir: &Path, loader: &str) -> Scan {
    let mut mods = vec![];
    if let Ok(rd) = std::fs::read_dir(instance_dir.join("mods")) {
        let mut paths: Vec<_> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("jar"))).collect();
        paths.sort();
        for p in paths {
            let label = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            if let Ok(f) = std::fs::File::open(&p)
                && let Ok(mut zip) = ZipArchive::new(f)
                && let Some(info) = read_zip(&mut zip, &label, loader, 0)
            {
                mods.push(info);
            }
        }
    }
    let mut provided: Vec<String> = mods.iter().flat_map(|m| m.ids.iter().cloned()).collect();
    if has(&provided, "fabric-api") {
        provided.push("fabric".into()); // Fabric API'nin eski kimliği
    }
    let mut missing: Vec<Missing> = vec![];
    for m in &mods {
        for dep in &m.requires {
            if has(&BUILT_IN.iter().map(|s| s.to_string()).collect::<Vec<_>>(), dep) || has(&provided, dep) {
                continue;
            }
            match missing.iter_mut().find(|x| x.id.eq_ignore_ascii_case(dep)) {
                Some(x) => add_unique(&mut x.required_by, m.name.clone()),
                None => missing.push(Missing { id: dep.clone(), required_by: vec![m.name.clone()] }),
            }
        }
    }
    missing.sort_by_key(|m| m.id.to_ascii_lowercase());
    Scan { mods, missing }
}

/// Jar'ın kendi tanımındaki adı ve sürümü. 1.12 ve öncesinin `mcmod.info` dosyası da okunur.
pub fn describe(jar: &Path) -> (Option<String>, Option<String>) {
    let Some(mut zip) = std::fs::File::open(jar).ok().and_then(|f| ZipArchive::new(f).ok()) else { return (None, None) };
    // derlemede doldurulmamış yer tutucu ("${version}", "@VERSION@") sürüm değildir
    let clean = |v: Option<String>| v.map(|v| v.trim().to_string()).filter(|v| !v.is_empty() && !v.contains("${") && !v.starts_with('@'));
    let json = |t: &str| serde_json::from_str::<serde_json::Value>(t).ok();
    let s = |v: &serde_json::Value| v.as_str().map(str::to_string);
    if let Some(v) = text(&mut zip, "fabric.mod.json").and_then(|t| json(&t)) {
        return (clean(s(&v["name"])), clean(s(&v["version"])));
    }
    if let Some(v) = text(&mut zip, "quilt.mod.json").and_then(|t| json(&t)) {
        let q = &v["quilt_loader"];
        return (clean(s(&q["metadata"]["name"])), clean(s(&q["version"])));
    }
    if let Some(t) = text(&mut zip, "META-INF/neoforge.mods.toml").or_else(|| text(&mut zip, "META-INF/mods.toml")) {
        let (name, mut version) = toml_mod(&t);
        if version.as_deref().is_some_and(|v| v.contains("jarVersion")) {
            version = text(&mut zip, "META-INF/MANIFEST.MF")
                .and_then(|m| m.lines().find_map(|l| l.strip_prefix("Implementation-Version:").map(str::to_string)));
        }
        return (clean(name), clean(version));
    }
    if let Some(v) = text(&mut zip, "mcmod.info").and_then(|t| json(&t)) {
        let m = if v.is_array() { &v[0] } else { &v["modList"][0] };
        return (clean(s(&m["name"])), clean(s(&m["version"])));
    }
    (None, None)
}

/// `[[mods]]` bölümündeki ilk modun adı ve sürümü.
fn toml_mod(toml: &str) -> (Option<String>, Option<String>) {
    let (mut name, mut version, mut inside) = (None, None, false);
    for line in toml.lines().map(|l| strip_comment(l).trim()) {
        if line.starts_with('[') {
            if inside {
                break;
            }
            inside = line.replace(' ', "") == "[[mods]]";
        } else if inside && let Some((k, v)) = line.split_once('=') {
            match k.trim() {
                "displayName" => name = Some(unquote(v)),
                "version" => version = Some(unquote(v)),
                _ => {}
            }
        }
    }
    (name, version)
}

/// `mods/` altındaki bu dosyaların (açık ya da kapalı) verdiği kimlikler.
pub fn ids_of(instance_dir: &Path, loader: &str, files: &[String]) -> Vec<String> {
    let mut ids: Vec<String> = vec![];
    for f in files {
        let Some(on) = crate::fsutil::resolve_inside(instance_dir, f) else { continue };
        let mut off = on.clone().into_os_string();
        off.push(".disabled");
        let Ok(file) = std::fs::File::open(&on).or_else(|_| std::fs::File::open(off)) else { continue };
        if let Some(i) = ZipArchive::new(file).ok().and_then(|mut z| read_zip(&mut z, f, loader, 0)) {
            ids.extend(i.ids);
        }
    }
    if has(&ids, "fabric-api") {
        ids.push("fabric".into());
    }
    ids
}

/// Açık modlardan, bu kimliklerden birini isteyip bulamayanların adları.
pub fn needing(instance_dir: &Path, loader: &str, ids: &[String]) -> Vec<String> {
    let mut names = vec![];
    for m in missing_dependencies(instance_dir, loader).into_iter().filter(|m| has(ids, &m.id)) {
        m.required_by.into_iter().for_each(|n| add_unique(&mut names, n));
    }
    names
}

/// Instance'ta kurulu olmayan zorunlu bağımlılıklar.
pub fn missing_dependencies(instance_dir: &Path, loader: &str) -> Vec<Missing> {
    if loader == "vanilla" {
        return vec![];
    }
    let Scan { mods, mut missing } = scan(instance_dir, loader);
    if loader == "forge" {
        let old = crate::modscan_old::scan(instance_dir);
        // yeni biçim modun eksiği eski biçim bir jar'da olabilir
        missing.retain(|m| !has(&old.ids, &m.id));
        for (by, id) in old.requires {
            let built_in = BUILT_IN.iter().any(|b| b.eq_ignore_ascii_case(&id)) || id.eq_ignore_ascii_case("fml") || id.eq_ignore_ascii_case("mcp");
            if built_in || has(&old.ids, &id) || mods.iter().any(|m| has(&m.ids, &id)) {
                continue;
            }
            match missing.iter_mut().find(|x| x.id.eq_ignore_ascii_case(&id)) {
                Some(x) => add_unique(&mut x.required_by, by),
                None => missing.push(Missing { id, required_by: vec![by] }),
            }
        }
        missing.sort_by_key(|m| m.id.to_ascii_lowercase());
    }
    missing
}

/// Açık modlar kurulu yükleyiciden yenisini istiyorsa hepsine yeten en düşük sürüm ve onu isteyen jar. Yükleyici eskiyse
/// oyun "daha yeni Fabric/Forge gerekli" deyip açılmaz.
pub fn newer_loader(instance_dir: &Path, loader: &str, current: &str) -> Option<(String, String)> {
    let have = numbers(current);
    let mut best: Option<(String, String)> = None;
    for e in std::fs::read_dir(instance_dir.join("mods")).ok()?.flatten() {
        let path = e.path();
        if !path.extension().is_some_and(|x| x.eq_ignore_ascii_case("jar")) {
            continue;
        }
        let Some(mut zip) = std::fs::File::open(&path).ok().and_then(|f| ZipArchive::new(f).ok()) else { continue };
        let Some(min) = loader_min(&mut zip, loader) else { continue };
        let n = numbers(&min);
        // "[47,)" gibi kısaltma indirilebilir bir sürüm değildir
        if n.len() >= 3 && n > have && best.as_ref().is_none_or(|(b, _)| n > numbers(b)) {
            best = Some((min, e.file_name().to_string_lossy().into_owned()));
        }
    }
    best
}

/// "0.16.14+build.1" → [0, 16, 14]
pub fn numbers(v: &str) -> Vec<u64> {
    v.split(['-', '+']).next().unwrap_or("").split('.').map_while(|p| p.parse().ok()).collect()
}

/// Modun yükleyiciden istediği en düşük sürüm.
fn loader_min<R: Read + Seek>(zip: &mut ZipArchive<R>, loader: &str) -> Option<String> {
    match loader {
        "fabric" => {
            let v: serde_json::Value = serde_json::from_str(&text(zip, "fabric.mod.json")?).ok()?;
            let d = [&v["depends"]["fabricloader"], &v["depends"]["fabric-loader"]].into_iter().find(|d| !d.is_null())?;
            let min = |s: &str| {
                let p = s.split_whitespace().find_map(|p| p.strip_prefix(">=").or(p.strip_prefix('^')).or(p.strip_prefix('~')))?;
                Some(p.to_string())
            };
            match d {
                serde_json::Value::String(s) => min(s),
                // dizi "ya da"dır: biri alt sınırsızsa istek yoktur
                serde_json::Value::Array(a) => {
                    a.iter().map(|s| s.as_str().and_then(min)).collect::<Option<Vec<_>>>()?.into_iter().min_by_key(|m| numbers(m))
                }
                _ => None,
            }
        }
        "forge" | "neoforge" => {
            let own = if loader == "neoforge" { text(zip, "META-INF/neoforge.mods.toml") } else { None };
            let toml = own.or_else(|| text(zip, "META-INF/mods.toml"))?;
            let toml = toml.lines().map(strip_comment).collect::<Vec<_>>().join("\n");
            toml.split("[[").filter(|b| b.trim_start().starts_with("dependencies")).find_map(|b| {
                let get = |k: &str| {
                    b.lines().skip(1).find_map(|l| l.split_once('=').filter(|(n, _)| n.trim() == k).map(|(_, v)| unquote(v)))
                };
                let required = get("type").map_or_else(|| get("mandatory").is_some_and(|m| m == "true"), |t| t.eq_ignore_ascii_case("required"));
                let range = get("versionRange").filter(|_| required && get("modId").as_deref() == Some(loader))?;
                let min = range.strip_prefix('[')?.split([',', ']', ')']).next()?.trim().to_string();
                Some(min)
            })
        }
        _ => None,
    }
}

type OwnerFn = dyn Fn(&str) -> Option<String>;

/// Sınıf yolu (`com/ornek/Sinif.class`) → onu taşıyan modun asıl kimliği; jar'ların ve gömülü jar'ların giriş adları bir kez
/// okunur. Aynı sınıf birden çok jar'da varsa ilk jar kazanır.
pub fn class_index(instance_dir: &Path) -> std::collections::HashMap<String, String> {
    let mut idx = std::collections::HashMap::new();
    for m in scan(instance_dir, "").mods {
        let Some(owner) = m.primary_ids.first().or(m.ids.first()).cloned() else { continue };
        let Ok(f) = std::fs::File::open(instance_dir.join("mods").join(&m.file)) else { continue };
        let Ok(mut zip) = ZipArchive::new(f) else { continue };
        add_classes(&mut idx, &zip, &owner);
        let nested: Vec<String> = zip.file_names().flatten().map(|n| n.to_string()).filter(|n| n.to_ascii_lowercase().ends_with(".jar")).collect();
        for n in nested {
            let Some(bytes) = read_entry(&mut zip, &n, NESTED_MAX) else { continue };
            if let Ok(inner) = ZipArchive::new(Cursor::new(bytes)) {
                add_classes(&mut idx, &inner, &owner);
            }
        }
    }
    idx
}

fn add_classes<R: Read + Seek>(idx: &mut std::collections::HashMap<String, String>, zip: &ZipArchive<R>, owner: &str) {
    for n in zip.file_names().flatten() {
        if n.ends_with(".class") && !idx.contains_key(&*n) {
            idx.insert(n.to_string(), owner.to_string());
        }
    }
}

/// Sınıfı (com.ornek.mod.Sinif) içeren modun asıl kimliği; dizin ilk soruda bir kez kurulur.
pub fn class_owner(instance_dir: &Path) -> Box<OwnerFn> {
    let dir = instance_dir.to_path_buf();
    let index: OnceCell<std::collections::HashMap<String, String>> = OnceCell::new();
    Box::new(move |class| {
        let idx = index.get_or_init(|| class_index(&dir));
        let base = class.split('$').next().unwrap_or(class);
        idx.get(&format!("{}.class", base.replace('.', "/"))).cloned()
    })
}

fn read_entry<R: Read + Seek>(zip: &mut ZipArchive<R>, name: &str, max: u64) -> Option<Vec<u8>> {
    let e = zip.by_name(name).ok()?;
    if e.size() > max {
        return None;
    }
    let mut buf = vec![];
    e.take(max).read_to_end(&mut buf).ok()?;
    Some(buf)
}

fn text<R: Read + Seek>(zip: &mut ZipArchive<R>, name: &str) -> Option<String> {
    read_entry(zip, name, META_MAX).map(|b| String::from_utf8_lossy(&b).trim_start_matches('\u{feff}').to_string())
}

const FABRIC_FIRST: [&str; 4] = ["fabric.mod.json", "quilt.mod.json", "META-INF/neoforge.mods.toml", "META-INF/mods.toml"];
const QUILT_FIRST: [&str; 4] = ["quilt.mod.json", "fabric.mod.json", "META-INF/neoforge.mods.toml", "META-INF/mods.toml"];
const NEOFORGE_FIRST: [&str; 4] = ["META-INF/neoforge.mods.toml", "META-INF/mods.toml", "fabric.mod.json", "quilt.mod.json"];
const FORGE_FIRST: [&str; 4] = ["META-INF/mods.toml", "META-INF/neoforge.mods.toml", "fabric.mod.json", "quilt.mod.json"];

fn read_zip<R: Read + Seek>(zip: &mut ZipArchive<R>, label: &str, loader: &str, depth: u32) -> Option<ModInfo> {
    let (mut ids, mut requires): (Vec<String>, Vec<String>) = (vec![], vec![]);
    let (mut name, mut client_only) = (None::<String>, false);
    let order = match loader {
        "neoforge" => NEOFORGE_FIRST,
        "forge" => FORGE_FIRST,
        "quilt" => QUILT_FIRST,
        _ => FABRIC_FIRST,
    };
    let mut parsed = false;
    for meta in order {
        let Some(t) = text(zip, meta) else { continue };
        match meta {
            "fabric.mod.json" => parse_fabric(&t, &mut ids, &mut requires, &mut name, &mut client_only),
            "quilt.mod.json" => parse_quilt(&t, &mut ids, &mut requires, &mut name, &mut client_only),
            _ => parse_toml(&t, &mut ids, &mut requires, &mut name),
        }
        // Forge ailesi instance'ında (ör. Sinytra Connector) fabric/quilt tanımı yalnız kimlik verir; bağımlılığı istenmez
        if matches!(loader, "forge" | "neoforge") && (meta == "fabric.mod.json" || meta == "quilt.mod.json") {
            requires.clear();
        }
        parsed = true;
        break;
    }
    // Dil sağlayıcıları (Kotlin for Forge): mod tanımı yok, adı jar'ın modül adı
    if let Some(p) = language_provider_id(zip) {
        ids.push(p);
        parsed = true;
    }
    let own = ids.clone();

    // Gömülü jar'lar: verdikleri kimlikler bu jar'ın kimlikleri sayılır (bağımlılıkları sayılmaz)
    if depth < MAX_DEPTH {
        let nested: Vec<String> = zip
            .file_names()
            .flatten()
            .map(|n| n.to_string())
            .filter(|n| n.to_ascii_lowercase().ends_with(".jar") && (n.starts_with("META-INF/jars/") || n.starts_with("META-INF/jarjar/")))
            .take(200)
            .collect();
        for n in nested {
            let Some(bytes) = read_entry(zip, &n, NESTED_MAX) else { continue };
            if let Ok(mut inner) = ZipArchive::new(Cursor::new(bytes))
                && let Some(i) = read_zip(&mut inner, label, loader, depth + 1)
            {
                ids.extend(i.ids);
            }
        }
    }

    if ids.is_empty() {
        return (depth > 0).then(|| ModInfo { file: label.into(), name: label.into(), ids, requires, client_only, primary_ids: vec![] });
    }
    let dedup = |v: &[String]| {
        let mut o = vec![];
        for s in v {
            add_unique(&mut o, s.clone());
        }
        o
    };
    // Kendi tanımı olmayan kap jar'ın asıl kimlikleri içindekilerdir
    let primary = dedup(if parsed { &own } else { &ids });
    Some(ModInfo { file: label.into(), name: name.unwrap_or_else(|| ids[0].clone()), ids: dedup(&ids), requires: dedup(&requires), client_only, primary_ids: primary })
}

const LANGUAGE_SERVICES: [&str; 2] =
    ["META-INF/services/net.neoforged.neoforgespi.language.IModLanguageLoader", "META-INF/services/net.minecraftforge.forgespi.language.IModLanguageProvider"];

fn language_provider_id<R: Read + Seek>(zip: &mut ZipArchive<R>) -> Option<String> {
    if !LANGUAGE_SERVICES.iter().any(|s| zip.by_name(s).is_ok()) {
        return None;
    }
    // Manifest'in yalnız ana bölümü (ilk boş satıra kadar)
    let manifest = text(zip, "META-INF/MANIFEST.MF")?;
    static AMN: OnceLock<Regex> = OnceLock::new();
    let re = AMN.get_or_init(|| Regex::new(r"^Automatic-Module-Name:\s*([A-Za-z0-9_.\-]+)\s*$").expect("regex"));
    manifest.replace('\r', "").lines().take(200).take_while(|l| !l.is_empty()).find_map(|l| re.captures(l).map(|c| c[1].to_string()))
}

fn parse_fabric(json: &str, ids: &mut Vec<String>, requires: &mut Vec<String>, name: &mut Option<String>, client_only: &mut bool) {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else { return };
    if let Some(id) = v["id"].as_str() {
        ids.push(id.into());
    }
    if let Some(n) = v["name"].as_str() {
        *name = Some(n.into());
    }
    if let Some(p) = v["provides"].as_array() {
        ids.extend(p.iter().filter_map(|x| x.as_str().map(String::from)));
    }
    if let Some(d) = v["depends"].as_object() {
        requires.extend(d.keys().cloned());
    }
    *client_only = v["environment"].as_str() == Some("client");
}

fn parse_quilt(json: &str, ids: &mut Vec<String>, requires: &mut Vec<String>, name: &mut Option<String>, client_only: &mut bool) {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else { return };
    let ql = &v["quilt_loader"];
    if !ql.is_object() {
        return;
    }
    if let Some(id) = ql["id"].as_str() {
        ids.push(id.into());
    }
    if let Some(n) = ql["metadata"]["name"].as_str() {
        *name = Some(n.into());
    }
    for p in ql["provides"].as_array().into_iter().flatten() {
        if let Some(s) = p.as_str().or_else(|| p["id"].as_str()) {
            ids.push(s.into());
        }
    }
    for d in ql["depends"].as_array().into_iter().flatten() {
        if let Some(s) = d.as_str() {
            requires.push(s.into());
        } else if let Some(s) = d["id"].as_str()
            && d["optional"].as_bool() != Some(true)
        {
            requires.push(s.into());
        }
    }
    *client_only = v["minecraft"]["environment"].as_str() == Some("client");
}

fn unquote(v: &str) -> String {
    let v = v.trim();
    let b = v.as_bytes();
    if b.len() >= 2 && (b[0] == b'"' || b[0] == b'\'') && b[b.len() - 1] == b[0] { v[1..v.len() - 1].to_string() } else { v.to_string() }
}

/// Tırnak dışındaki # yorumunu atar.
fn strip_comment(line: &str) -> &str {
    let mut quote = None;
    for (i, c) in line.char_indices() {
        match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                }
            }
            None if c == '"' || c == '\'' => quote = Some(c),
            None if c == '#' => return &line[..i],
            None => {}
        }
    }
    line
}

fn depth(text: &str) -> i32 {
    let (mut d, mut quote) = (1, None);
    for c in text.chars() {
        match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                }
            }
            None if c == '"' || c == '\'' => quote = Some(c),
            None if c == '[' => d += 1,
            None if c == ']' => d -= 1,
            None => {}
        }
    }
    d
}

type Block = std::collections::HashMap<String, String>;

fn take(ids: &mut Vec<String>, requires: &mut Vec<String>, display_name: &mut Option<String>, section: &str, b: &Block) {
    if section == "mods" {
        if let Some(mid) = b.get("modId") {
            ids.push(mid.clone());
            if display_name.is_none() {
                *display_name = b.get("displayName").cloned();
            }
        }
    } else if section.starts_with("dependencies.")
        && let Some(dep) = b.get("modId")
    {
        let required = match b.get("type") {
            Some(t) => t.eq_ignore_ascii_case("required"),
            None => b.get("mandatory").is_some_and(|m| m.eq_ignore_ascii_case("true")),
        };
        let server_only = b.get("side").is_some_and(|s| s.eq_ignore_ascii_case("SERVER"));
        if required && !server_only {
            requires.push(dep.clone());
        }
    }
}

/// Yeterli bir TOML okuyucu: `[[mods]]` / `[[dependencies.x]]` tabloları ve satır içi diziler. Bağımlılıkta yalnız zorunlu
/// ve sunucuya özel olmayanlar sayılır; `modLoader` dil sağlayıcısı da bağımlılıktır.
fn parse_toml(toml: &str, ids: &mut Vec<String>, requires: &mut Vec<String>, name: &mut Option<String>) {
    static SECTION: OnceLock<Regex> = OnceLock::new();
    static INLINE: OnceLock<Regex> = OnceLock::new();
    static KV: OnceLock<Regex> = OnceLock::new();
    static PAIR: OnceLock<Regex> = OnceLock::new();
    static OBJ: OnceLock<Regex> = OnceLock::new();
    let section_re = SECTION.get_or_init(|| Regex::new(r"^\[\[\s*(mods|dependencies\.[^\]\s]+)\s*\]\]$").expect("regex"));
    let inline_re = INLINE.get_or_init(|| Regex::new(r#"^(mods|dependencies\.[A-Za-z0-9_.\-"']+)\s*=\s*\["#).expect("regex"));
    let kv_re = KV.get_or_init(|| Regex::new(r"^([A-Za-z]+)\s*=\s*(.+)$").expect("regex"));
    let pair_re = PAIR.get_or_init(|| Regex::new(r#"([A-Za-z]+)\s*=\s*("[^"]*"|'[^']*'|[^,}\s]+)"#).expect("regex"));
    let obj_re = OBJ.get_or_init(|| Regex::new(r"\{([^{}]*)\}").expect("regex"));

    let mut display_name: Option<String> = None;
    let mut section: Option<String> = None;
    let mut block: Option<Block> = None;
    let owned = toml.replace('\r', "");
    let lines: Vec<&str> = owned.split('\n').collect();
    let mut i = 0;
    while i < lines.len() {
        let line = strip_comment(lines[i]).trim().to_string();
        i += 1;
        if line.is_empty() {
            continue;
        }
        if let Some(m) = inline_re.captures(&line) {
            if let (Some(s), Some(b)) = (&section, &block) {
                take(ids, requires, &mut display_name, s, b);
            }
            block = None;
            let key = m[1].replace(['"', '\''], "");
            let mut t = line[m.get(0).map_or(0, |x| x.end())..].to_string();
            while depth(&t) > 0 && i < lines.len() {
                t.push(' ');
                t.push_str(strip_comment(lines[i]));
                i += 1;
            }
            for o in obj_re.captures_iter(&t) {
                let b: Block = pair_re.captures_iter(&o[1]).map(|p| (p[1].to_string(), unquote(&p[2]))).collect();
                take(ids, requires, &mut display_name, &key, &b);
            }
            section = None;
            continue;
        }
        if let Some(s) = section_re.captures(&line) {
            if let (Some(sec), Some(b)) = (&section, &block) {
                take(ids, requires, &mut display_name, sec, b);
            }
            section = Some(s[1].to_string());
            block = Some(Block::new());
            continue;
        }
        if line.starts_with('[') {
            if let (Some(sec), Some(b)) = (&section, &block) {
                take(ids, requires, &mut display_name, sec, b);
            }
            section = None;
            block = None;
            continue;
        }
        let Some(kv) = kv_re.captures(&line) else { continue };
        let value = unquote(kv[2].trim());
        if let Some(b) = &mut block {
            b.insert(kv[1].to_string(), value);
        } else if section.is_none() && &kv[1] == "modLoader" {
            requires.push(value);
        }
    }
    if let (Some(sec), Some(b)) = (&section, &block) {
        take(ids, requires, &mut display_name, sec, b);
    }
    if name.is_none() {
        *name = display_name;
    }
}

fn normalize(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// Arama sonuçlarından kimliğe denk projeyi seçer (slug ya da ad, noktalama/boşluk farksız).
pub fn pick_match<'a>(id: &str, hits: &'a [CfMod]) -> Option<&'a CfMod> {
    let want = normalize(id);
    hits.iter().find(|m| normalize(&m.slug) == want || normalize(&m.name) == want)
}

/// Eksik kimliklerin CurseForge karşılıkları (instance'ın sürümü ve yükleyicisiyle uyumlu dosyası olan modlar);
/// bulunamayanlar sonuçta yer almaz.
pub async fn resolve_cf(net: &vulu_net::Net, mc_version: &str, loader: &str, ids: &[String]) -> Result<Vec<(String, CfMod)>> {
    let mut out = vec![];
    for id in ids {
        for query in [id.clone(), id.replace(['_', '-', '.'], " ")] {
            let (hits, _) = curseforge::search(net, curseforge::MOD_CLASS, &query, Some(mc_version), Some(loader), curseforge::Sort::Relevance, 0).await?;
            let Some(hit) = pick_match(id, &hits) else { continue };
            if !curseforge::compatible_files(net, hit.id, mc_version, loader, true).await?.is_empty() {
                out.push((id.clone(), hit.clone()));
                break;
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn jar(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (n, b) in files {
            w.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
            w.write_all(b).unwrap();
        }
        w.finish().unwrap().into_inner()
    }

    fn put(dir: &Path, name: &str, bytes: &[u8]) {
        std::fs::create_dir_all(dir.join("mods")).unwrap();
        std::fs::write(dir.join("mods").join(name), bytes).unwrap();
    }

    fn missing_ids(dir: &Path, loader: &str) -> Vec<String> {
        missing_dependencies(dir, loader).into_iter().map(|m| m.id).collect()
    }

    #[test]
    fn newer_loader_is_the_highest_minimum_of_enabled_mods() {
        let d = tempfile::tempdir().unwrap();
        let fabric = |dep: &str| jar(&[("fabric.mod.json", format!(r#"{{"id":"a","depends":{{"fabricloader":{dep}}}}}"#).as_bytes())]);
        put(d.path(), "a.jar", &fabric(r#""\u003e\u003d0.16.10""#));
        put(d.path(), "jei.jar", &fabric(r#"">=0.19.4""#));
        put(d.path(), "c.jar", &fabric(r#"[">=0.20.0","*"]"#));
        put(d.path(), "kapali.jar.disabled", &fabric(r#"">=0.25.1""#));
        put(d.path(), "bozuk.jar", b"x");
        assert_eq!(newer_loader(d.path(), "fabric", "0.16.14"), Some(("0.19.4".into(), "jei.jar".into())));
        assert_eq!(newer_loader(d.path(), "fabric", "0.19.4"), None);
        assert_eq!(newer_loader(d.path(), "fabric", "0.20.1"), None);
        assert_eq!(newer_loader(d.path(), "forge", "47.1.0"), None);

        let toml = |range: &str| format!("modLoader=\"javafml\"\n[[mods]]\nmodId=\"m\"\n[[dependencies.m]] #x\n modId=\"forge\" #zorunlu\n mandatory=true #[[a]]\n versionRange=\"{range}\" #son\n[[dependencies.m]]\nmodId=\"minecraft\"\nmandatory=true\nversionRange=\"[1.20.1,)\"\n");
        put(d.path(), "create.jar", &jar(&[("META-INF/mods.toml", toml("[47.1.3,)").as_bytes())]));
        put(d.path(), "kisa.jar", &jar(&[("META-INF/mods.toml", toml("[48,)").as_bytes())]));
        assert_eq!(newer_loader(d.path(), "forge", "47.1.0"), Some(("47.1.3".into(), "create.jar".into())));
        assert_eq!(newer_loader(d.path(), "forge", "47.4.32"), None);
        let neo = "[[dependencies.\"m\"]]\nmodId = \"neoforge\"\ntype = \"required\"\nversionRange = \"[21.1.262,)\"\n";
        put(d.path(), "sodium.jar", &jar(&[("META-INF/neoforge.mods.toml", neo.as_bytes())]));
        assert_eq!(newer_loader(d.path(), "neoforge", "21.1.9"), Some(("21.1.262".into(), "sodium.jar".into())));
    }

    #[test]
    fn old_forge_mod_without_its_library_is_reported() {
        use crate::modscan_old::tests::mod_class;
        let d = tempfile::tempdir().unwrap();
        put(d.path(), "core.jar", &jar(&[("a/Core.class", &mod_class("cofhcore", "required-after:forge;required-after:RedstoneFlux@[2,)"))]));
        assert_eq!(missing_ids(d.path(), "forge"), ["RedstoneFlux"]);
        let lib = jar(&[("b/Rf.class", &mod_class("redstoneflux", ""))]);
        put(d.path(), "paket.jar", &jar(&[("META-INF/libraries/rf.jar", &lib)]));
        assert!(missing_ids(d.path(), "forge").is_empty(), "gömülü kütüphane de sayılır");
    }

    #[test]
    fn needing_names_the_mods_left_without_their_dependency() {
        let d = tempfile::tempdir().unwrap();
        let m = |t: &str| jar(&[("fabric.mod.json", t.as_bytes())]);
        put(d.path(), "api.jar.disabled", &m(r#"{"id":"fabric-api","name":"Fabric API"}"#));
        put(d.path(), "a.jar", &m(r#"{"id":"a","name":"Alfa","depends":{"fabric":"*"}}"#));
        put(d.path(), "b.jar", &m(r#"{"id":"b","name":"Beta","depends":{"fabric-api":"*","baska":"*"}}"#));
        put(d.path(), "c.jar", &m(r#"{"id":"c","name":"Cesur"}"#));
        let ids = ids_of(d.path(), "fabric", &["mods/api.jar".into(), "mods/yok.jar".into()]);
        let mut names = needing(d.path(), "fabric", &ids);
        names.sort();
        assert_eq!(names, ["Alfa", "Beta"]);
        assert!(needing(d.path(), "fabric", &ids_of(d.path(), "fabric", &["mods/c.jar".into()])).is_empty(), "başka eksikler bu uyarıya girmez");
        std::fs::rename(d.path().join("mods/api.jar.disabled"), d.path().join("mods/api.jar")).unwrap();
        assert!(needing(d.path(), "fabric", &ids).is_empty());
    }

    #[test]
    fn describe_reads_name_and_version_of_every_format() {
        use std::io::Write as _;
        type Case<'a> = (&'a [(&'a str, &'a str)], Option<&'a str>, Option<&'a str>);
        let d = tempfile::tempdir().unwrap();
        let toml = "license=\"x\"\n[[mods]]\nmodId=\"jei\"\nversion=\"${file.jarVersion}\" # açıklama\ndisplayName=\"JEI\"\n[[dependencies.jei]]\nversion=\"9\"\n";
        let cases: &[Case] = &[
            (&[("fabric.mod.json", r#"{"id":"a","name":"Sodium","version":"0.6.13"}"#)], Some("Sodium"), Some("0.6.13")),
            (&[("quilt.mod.json", r#"{"quilt_loader":{"version":"1.2","metadata":{"name":"Q"}}}"#)], Some("Q"), Some("1.2")),
            (&[("META-INF/mods.toml", toml), ("META-INF/MANIFEST.MF", "Manifest-Version: 1.0\r\nImplementation-Version: 15.2.0\r\n")], Some("JEI"), Some("15.2.0")),
            (&[("mcmod.info", r#"[{"modid":"nei","name":"NotEnoughItems","version":"1.0.5.120"}]"#)], Some("NotEnoughItems"), Some("1.0.5.120")),
            (&[("mcmod.info", r#"{"modListVersion":2,"modList":[{"name":"W","version":"${version}"}]}"#)], Some("W"), None),
            (&[("a.class", "")], None, None),
        ];
        for (i, (files, name, version)) in cases.iter().enumerate() {
            let p = d.path().join(format!("{i}.jar"));
            let mut w = zip::ZipWriter::new(std::fs::File::create(&p).unwrap());
            for (n, t) in *files {
                w.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
                w.write_all(t.as_bytes()).unwrap();
            }
            w.finish().unwrap();
            assert_eq!(describe(&p), (name.map(String::from), version.map(String::from)), "{i}");
        }
        assert_eq!(describe(&d.path().join("yok.jar")), (None, None));
    }

    #[test]
    fn fabric_depends_missing_but_builtins_and_provided_do_not_count() {
        let d = tempfile::tempdir().unwrap();
        put(d.path(), "a.jar", &jar(&[("fabric.mod.json", br#"{"id":"a","name":"A","depends":{"fabricloader":">=0.15","minecraft":"1.21","java":">=21","fabric-api":"*","yacl":"*"},"suggests":{"x":"*"},"recommends":{"y":"*"}}"#)]));
        put(d.path(), "fapi.jar", &jar(&[("fabric.mod.json", br#"{"id":"fabric-api","provides":["fabric-resource-loader"]}"#)]));
        let m = missing_dependencies(d.path(), "fabric");
        assert_eq!(m, [Missing { id: "yacl".into(), required_by: vec!["A".into()] }]);
        assert!(missing_dependencies(d.path(), "vanilla").is_empty());
        // yacl kurulunca eksik kalmaz; "fabric" eski kimliği fabric-api ile sağlanır
        put(d.path(), "yacl.jar", &jar(&[("fabric.mod.json", br#"{"id":"yacl"}"#)]));
        put(d.path(), "old.jar", &jar(&[("fabric.mod.json", br#"{"id":"old","depends":{"fabric":"*"}}"#)]));
        assert!(missing_ids(d.path(), "fabric").is_empty());
    }

    #[test]
    fn fabric_jar_on_forge_family_instance_gives_ids_but_never_requirements() {
        let d = tempfile::tempdir().unwrap();
        put(d.path(), "c.jar", &jar(&[("fabric.mod.json", br#"{"id":"c","depends":{"fabric-api":"*","fabricloader":"*"}}"#)]));
        assert!(missing_ids(d.path(), "neoforge").is_empty());
        assert!(missing_ids(d.path(), "forge").is_empty());
        assert_eq!(missing_ids(d.path(), "fabric"), ["fabric-api"], "fabric instance'ında yine istenir");
    }

    #[test]
    fn quilt_depends_skip_optional() {
        let d = tempfile::tempdir().unwrap();
        let q = br#"{"quilt_loader":{"id":"q","metadata":{"name":"Q"},"depends":["lib1",{"id":"lib2"},{"id":"lib3","optional":true},{"id":"minecraft"}]}}"#;
        put(d.path(), "q.jar", &jar(&[("quilt.mod.json", q)]));
        assert_eq!(missing_ids(d.path(), "quilt"), ["lib1", "lib2"]);
    }

    #[test]
    fn forge_and_neoforge_toml_tables_and_inline_arrays() {
        let d = tempfile::tempdir().unwrap();
        let forge = "modLoader=\"javafml\"\n[[mods]]\nmodId=\"zoomify\"\ndisplayName=\"Zoomify\" # yorum\n\n[[dependencies.zoomify]]\nmodId=\"forge\"\nmandatory=true\n\n[[dependencies.zoomify]]\nmodId=\"cloth_config\"\nmandatory=true\n\n[[dependencies.zoomify]]\nmodId=\"opt\"\nmandatory=false\n";
        put(d.path(), "z.jar", &jar(&[("META-INF/mods.toml", forge.as_bytes())]));
        let neo = "modLoader = \"javafml\"\nmods = [{modId = \"n\", displayName = \"N\"}]\ndependencies.n = [\n  {modId = \"neoforge\", type = \"required\"},\n  {modId = \"yacl\", type = \"required\", side = \"BOTH\"},\n  {modId = \"srv\", type = \"required\", side = \"SERVER\"},\n  {modId = \"o\", type = \"optional\"},\n  {modId = \"d\", type = \"discouraged\"}\n]\n";
        put(d.path(), "n.jar", &jar(&[("META-INF/neoforge.mods.toml", neo.as_bytes())]));
        let all = scan(d.path(), "neoforge");
        let got: Vec<(&str, &[String])> = all.missing.iter().map(|m| (m.id.as_str(), m.required_by.as_slice())).collect();
        assert_eq!(got, [("cloth_config", ["Zoomify".to_string()].as_slice()), ("yacl", ["N".to_string()].as_slice())]);
    }

    #[test]
    fn embedded_jar_provides_ids_and_dependencies_of_embedded_do_not_count() {
        let d = tempfile::tempdir().unwrap();
        let inner = jar(&[("fabric.mod.json", br#"{"id":"lib","depends":{"ghost":"*"}}"#)]);
        put(d.path(), "a.jar", &jar(&[("fabric.mod.json", br#"{"id":"a","depends":{"lib":"*"}}"#), ("META-INF/jars/lib.jar", &inner)]));
        assert!(missing_ids(d.path(), "fabric").is_empty());
        let info = &scan(d.path(), "fabric").mods[0];
        assert_eq!((info.ids.as_slice(), info.primary_ids.as_slice()), (["a".to_string(), "lib".to_string()].as_slice(), ["a".to_string()].as_slice()));
    }

    #[test]
    fn language_provider_counts_as_dependency_and_id() {
        let d = tempfile::tempdir().unwrap();
        let klf = jar(&[
            ("META-INF/services/net.minecraftforge.forgespi.language.IModLanguageProvider", b"x"),
            ("META-INF/MANIFEST.MF", b"Manifest-Version: 1.0\nAutomatic-Module-Name: kotori_scala\n\nName: x\n"),
        ]);
        put(d.path(), "klf.jar", &klf);
        put(d.path(), "m.jar", &jar(&[("META-INF/mods.toml", b"modLoader=\"kotori_scala\"\n[[mods]]\nmodId=\"m\"\n")]));
        assert!(missing_ids(d.path(), "forge").is_empty());
        put(d.path(), "m2.jar", &jar(&[("META-INF/mods.toml", b"modLoader=\"baska_dil\"\n[[mods]]\nmodId=\"m2\"\n")]));
        assert_eq!(missing_ids(d.path(), "forge"), ["baska_dil"]);
    }

    #[test]
    fn broken_and_non_mod_jars_are_skipped_and_class_owner_finds_jar() {
        let d = tempfile::tempdir().unwrap();
        put(d.path(), "bozuk.jar", b"zip degil");
        put(d.path(), "lib.jar", &jar(&[("readme.txt", b"x")]));
        put(d.path(), "q.jar", &jar(&[("fabric.mod.json", br#"{"id":"quests"}"#), ("com/erik/quests/Screen.class", b"\xca\xfe")]));
        assert_eq!(scan(d.path(), "fabric").mods.len(), 1);
        let owner = class_owner(d.path());
        assert_eq!(owner("com.erik.quests.Screen$1").as_deref(), Some("quests"));
        assert_eq!(owner("com.baska.X"), None);
    }

    #[test]
    fn class_index_covers_jar_and_nested_jar_entries_once() {
        let d = tempfile::tempdir().unwrap();
        let inner = jar(&[("fabric.mod.json", br#"{"id":"lib"}"#), ("com/lib/Util.class", b"x")]);
        put(d.path(), "a.jar", &jar(&[("fabric.mod.json", br#"{"id":"a"}"#), ("com/a/Main.class", b"x"), ("META-INF/jars/lib.jar", &inner)]));
        put(d.path(), "b.jar", &jar(&[("fabric.mod.json", br#"{"id":"b"}"#), ("com/b/Main.class", b"x"), ("com/a/Main.class", b"y")]));
        let idx = class_index(d.path());
        assert_eq!(idx.get("com/a/Main.class").map(String::as_str), Some("a"), "ilk jar kazanır");
        assert_eq!(idx.get("com/lib/Util.class").map(String::as_str), Some("a"), "gömülü kütüphane taşıyan modun kimliği");
        assert_eq!(idx.get("com/b/Main.class").map(String::as_str), Some("b"));
        let owner = class_owner(d.path());
        assert_eq!(owner("com.lib.Util$Inner").as_deref(), Some("a"));
    }

    #[test]
    fn pick_match_ignores_punctuation_and_requires_exact_name() {
        let m = |id, slug: &str, name: &str| CfMod { id, slug: slug.into(), name: name.into(), ..Default::default() };
        let hits = [m(1, "yacl-extra", "YACL Extra"), m(2, "yet-another-config-lib", "Yet Another Config Lib")];
        assert_eq!(pick_match("yet_another_config_lib", &hits).map(|x| x.id), Some(2));
        assert_eq!(pick_match("yacl", &hits).map(|x| x.id), None);
    }
}
