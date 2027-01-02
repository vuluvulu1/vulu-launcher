//! Forge ve NeoForge kurucusu (eski Forge biçimi: `forge_legacy`). Kurucu jar'ı (`install_profile.json` + `version.json` + `data/` + `maven/`)
//! indirilir; kütüphaneler indirilir, gömülü `maven/` açılır, istemci "processor"ları Java ile çalıştırılır ve en son sürüm
//! JSON'u yazılır. Kurulumu biten sürüm `.vulu-installed` işaretiyle hatırlanır; işaret varsa ağa çıkılmaz (C# ile aynı).

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use vulu_net::{DownloadItem, Existing, Net};

use crate::error::{Error, Result, io};
use crate::library::{self, maven_path};
use crate::rules::Env;
use crate::version::Library;

const FORGE_MAVEN: &str = "https://maven.minecraftforge.net/net/minecraftforge/forge";
const NEOFORGE_MAVEN: &str = "https://maven.neoforged.net/releases/net/neoforged/neoforge";
/// 1.20.1 NeoForge, Forge adlarıyla (`net.neoforged:forge`, sürüm kimliği `1.20.1-forge-<v>`) yayımlandı.
const LEGACY_NEOFORGE_MAVEN: &str = "https://maven.neoforged.net/releases/net/neoforged/forge";
pub const INSTALLED_MARKER: &str = ".vulu-installed";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flavor {
    Forge,
    NeoForge,
}

impl Flavor {
    fn name(self) -> &'static str {
        match self {
            Self::Forge => "forge",
            Self::NeoForge => "neoforge",
        }
    }
}

fn is_legacy_neoforge(mc: &str) -> bool {
    mc == "1.20.1"
}

/// Kurulacak sürüm kimliği (kurucunun `version.json`'undaki `id` ile aynı olmalı).
pub fn version_id(flavor: Flavor, mc: &str, v: &str) -> String {
    match flavor {
        Flavor::NeoForge if !is_legacy_neoforge(mc) => format!("neoforge-{v}"),
        _ => format!("{mc}-forge-{v}"),
    }
}

pub fn installer_url(flavor: Flavor, mc: &str, v: &str) -> String {
    match flavor {
        Flavor::Forge => format!("{FORGE_MAVEN}/{mc}-{v}/forge-{mc}-{v}-installer.jar"),
        Flavor::NeoForge if is_legacy_neoforge(mc) => format!("{LEGACY_NEOFORGE_MAVEN}/{mc}-{v}/forge-{mc}-{v}-installer.jar"),
        Flavor::NeoForge => format!("{NEOFORGE_MAVEN}/{v}/neoforge-{v}-installer.jar"),
    }
}

#[derive(Debug, Deserialize)]
pub struct InstallProfile {
    pub minecraft: String,
    pub json: String,
    #[serde(default)]
    pub data: BTreeMap<String, SideValue>,
    #[serde(default)]
    pub processors: Vec<Processor>,
    #[serde(default)]
    pub libraries: Vec<Library>,
}

#[derive(Debug, Deserialize)]
pub struct SideValue {
    pub client: String,
}

#[derive(Debug, Deserialize)]
pub struct Processor {
    pub jar: String,
    #[serde(default)]
    pub classpath: Vec<String>,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub outputs: BTreeMap<String, String>,
    #[serde(default)]
    pub sides: Option<Vec<String>>,
}

impl Processor {
    pub fn for_client(&self) -> bool {
        self.sides.as_ref().is_none_or(|s| s.iter().any(|x| x == "client"))
    }
}

/// `{ANAHTAR}` yer tutucularını doldurur; bilinmeyen anahtar hatadır (kurucu da böyle yapar).
/// Bütünüyle `[grup:ad:sürüm]` olan değer kütüphane yoluna çevrilir; `'...'` tırnaklı değer olduğu gibi alınır.
pub fn substitute(arg: &str, vars: &BTreeMap<String, String>, lib_dir: &Path) -> Result<String> {
    if let Some(coord) = arg.strip_prefix('[').and_then(|a| a.strip_suffix(']')) {
        return lib_path(coord, lib_dir);
    }
    if let Some(lit) = arg.strip_prefix('\'').and_then(|a| a.strip_suffix('\'')) {
        return Ok(lit.to_string());
    }
    let mut out = String::with_capacity(arg.len());
    let mut rest = arg;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let end = after.find('}').ok_or_else(|| Error::Other(format!("kapanmayan yer tutucu: {arg}")))?;
        let key = &after[..end];
        let val = vars.get(key).ok_or_else(|| Error::Other(format!("kurucuda bilinmeyen değişken: {key}")))?;
        out.push_str(val);
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

fn lib_path(coord: &str, lib_dir: &Path) -> Result<String> {
    let rel = maven_path(coord).ok_or_else(|| Error::Other(format!("geçersiz kütüphane adı: {coord}")))?;
    Ok(lib_dir.join(rel).to_string_lossy().into_owned())
}

/// İşaret: ilk satır yükleyici adı, sonrakiler processor çıktıları (kütüphane klasörüne göre). Çıktılar sürüm JSON'unun
/// kütüphane listesinde olmadığı için `install::ensure` onları denetlemez; işaret denetler.
fn marker_text(flavor: Flavor, outputs: &[String]) -> String {
    let mut t = flavor.name().to_string();
    for o in outputs {
        t.push('\n');
        t.push_str(o);
    }
    t
}

/// İşaret bu yükleyiciye ait mi ve kaydedilen bütün çıktılar yerinde mi (jar/zip ise sağlam mı).
fn marker_ok(text: &str, flavor: Flavor, lib_dir: &Path) -> bool {
    let mut lines = text.lines();
    if lines.next().map(str::trim) != Some(flavor.name()) {
        return false;
    }
    lines.filter(|l| !l.trim().is_empty()).all(|rel| {
        let p = lib_dir.join(rel.trim());
        let is_zip = p.extension().is_some_and(|e| e == "jar" || e == "zip");
        if is_zip { crate::install::is_complete_zip(&p) } else { p.is_file() }
    })
}

/// Yükleyici kurulu ve çıktıları yerinde mi (ağa çıkmaz).
pub fn installed(core: &Path, flavor: Flavor, mc: &str, v: &str) -> bool {
    let id = version_id(flavor, mc, v);
    let dir = core.join("versions").join(&id);
    // İşaret yükleyici adını tutar: 1.20.1'de Forge ve NeoForge aynı kimliği kullanabilir
    dir.join(format!("{id}.json")).exists()
        && std::fs::read_to_string(dir.join(INSTALLED_MARKER)).is_ok_and(|m| marker_ok(&m, flavor, &core.join("libraries")))
}

/// Kurucuyu kurar ve sürüm kimliğini döner. `java`: processor'ları çalıştıracak Java.
/// `Existing::Size` (açılış): işaret tutuyorsa hiçbir şey yapılmaz. `Existing::Hash` ("Dosyaları doğrula"): kurucu baştan çalışır.
/// `progress`: kurucunun kütüphaneleri inerken; kurucu adımları çalışırken oran bilinmez, `(0, 0)` gelir.
#[allow(clippy::too_many_arguments)]
pub async fn install(
    net: &Net,
    core: &Path,
    flavor: Flavor,
    mc: &str,
    v: &str,
    java: &Path,
    env: &Env,
    existing: Existing,
    progress: &(dyn Fn(u64, u64) + Send + Sync),
) -> Result<String> {
    let id = version_id(flavor, mc, v);
    let ver_dir = core.join("versions").join(&id);
    let json_path = ver_dir.join(format!("{id}.json"));
    let marker = ver_dir.join(INSTALLED_MARKER);
    let lib_dir = core.join("libraries");
    if existing == Existing::Size && installed(core, flavor, mc, v) {
        return Ok(id);
    }

    // Vanilla ebeveyn (MINECRAFT_JAR processor'lara girdi). Çıktı sha1'i bozuk girdiyi yakalayamadığı için (zlib-ng, aşağıda)
    // istemci jar'ının sha1'i burada denetlenir; tutmazsa silinip yeniden indirilir.
    let base = crate::install::ensure(net, core, mc, env, existing, |_, _| {}).await?;
    let mc_jar = core.join("versions").join(mc).join(format!("{mc}.jar"));
    if let Some(want) = base.version.downloads.get("client").and_then(|c| c.sha1.clone())
        && !sha1_of(&mc_jar).is_some_and(|a| a.eq_ignore_ascii_case(&want))
    {
        let _ = std::fs::remove_file(&mc_jar);
        crate::install::ensure(net, core, mc, env, Existing::Hash, |_, _| {}).await?;
    }

    // Geçici dosyalar oyun klasörünün yanında (sistem geçici klasörü dolu ya da tmpfs olabilir)
    std::fs::create_dir_all(core).map_err(|e| io(core, e))?;
    let tmp = tempfile::Builder::new().prefix(".vulu-forge-").tempdir_in(core).map_err(|e| io(core, e))?;
    let installer = tmp.path().join("installer.jar");
    let url = if flavor == Flavor::Forge && crate::forge_legacy::is_legacy(mc) {
        // eski sürümlerin adresinde Minecraft sürümü yinelenebilir: tam ad depodan okunur
        let all = crate::catalog::maven_versions(net, crate::forge_legacy::FORGE_METADATA).await?;
        let full = crate::forge_legacy::full_name(&all, mc, v).ok_or_else(|| Error::Other(format!("Forge {v}, Minecraft {mc} için yayımlanmamış")))?;
        format!("{FORGE_MAVEN}/{full}/forge-{full}-installer.jar")
    } else {
        installer_url(flavor, mc, v)
    };
    let bytes = net.get_bytes(&url).await?;
    std::fs::write(&installer, &bytes).map_err(|e| io(&installer, e))?;
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes.as_ref())).map_err(|source| zip_err(&installer, source))?;

    let raw: serde_json::Value = read_json_entry(&mut zip, "install_profile.json", &installer)?;
    if let Some(jar) = crate::forge_legacy::install(&mut zip, &raw, &id, mc, &lib_dir, &json_path)? {
        std::fs::write(&marker, marker_text(flavor, &[jar])).map_err(|e| io(&marker, e))?;
        return Ok(id);
    }
    let profile: InstallProfile =
        serde_json::from_value(raw).map_err(|source| Error::Json { what: format!("{} içinde install_profile.json", installer.display()), source })?;
    if profile.minecraft != mc {
        return Err(Error::Other(format!("kurucu {} için, istenen {mc}", profile.minecraft)));
    }
    let mut version_bytes = read_entry(&mut zip, profile.json.trim_start_matches('/'), &installer)?;
    let version = crate::Version::from_json(std::str::from_utf8(&version_bytes).unwrap_or_default())?;
    if let Some(fixed) = same_id(&version.id, &id).then(|| with_id(&version_bytes, &id)).flatten() {
        version_bytes = fixed;
    } else if version.id != id {
        return Err(Error::Other(format!("beklenmeyen sürüm kimliği: {} (beklenen {id})", version.id)));
    }

    extract_maven(&mut zip, &lib_dir, &installer)?;

    net.download_all(downloads(&profile.libraries, &version.libraries, env, &lib_dir), 16, progress).await?;
    progress(0, 0);

    // Değişkenler: kurucu verisi (istemci tarafı) + yerleşikler
    let mut vars = BTreeMap::new();
    vars.insert("SIDE".to_string(), "client".to_string());
    vars.insert("MINECRAFT_VERSION".to_string(), mc.to_string());
    vars.insert("ROOT".to_string(), core.to_string_lossy().into_owned());
    vars.insert("INSTALLER".to_string(), installer.to_string_lossy().into_owned());
    vars.insert("LIBRARY_DIR".to_string(), lib_dir.to_string_lossy().into_owned());
    vars.insert("MINECRAFT_JAR".to_string(), mc_jar.to_string_lossy().into_owned());
    let mut artifacts = Vec::new();
    for (key, val) in &profile.data {
        let c = &val.client;
        if let Some(coord) = c.strip_prefix('[').and_then(|a| a.strip_suffix(']'))
            && let Some(rel) = maven_path(coord)
        {
            artifacts.push(rel);
        }
        let resolved = if let Some(entry) = c.strip_prefix('/') {
            // Kurucunun içindeki dosya (ör. /data/client.lzma) geçici klasöre açılır
            let out = tmp.path().join(entry);
            if let Some(p) = out.parent() {
                std::fs::create_dir_all(p).map_err(|e| io(p, e))?;
            }
            let data = read_entry(&mut zip, entry, &installer)?;
            std::fs::write(&out, data).map_err(|e| io(&out, e))?;
            out.to_string_lossy().into_owned()
        } else {
            substitute(c, &BTreeMap::new(), &lib_dir)?
        };
        vars.insert(key.clone(), resolved);
    }

    for p in profile.processors.iter().filter(|p| p.for_client()) {
        run_processor(p, &vars, &lib_dir, java).await?;
    }

    std::fs::create_dir_all(&ver_dir).map_err(|e| io(&ver_dir, e))?;
    std::fs::write(&json_path, &version_bytes).map_err(|e| io(&json_path, e))?;
    // İstemcide üretilen çıktılar (sunucu tarafı olanlar hiç oluşmaz, kaydedilmez)
    let outputs: Vec<String> = artifacts.into_iter().filter(|rel| lib_dir.join(rel).is_file()).collect();
    std::fs::write(&marker, marker_text(flavor, &outputs)).map_err(|e| io(&marker, e))?;
    Ok(id)
}

/// Kurucu kütüphaneleri (processor araçları) + sürümün kütüphaneleri. Araçlar aynı kütüphanenin farklı sürümlerini
/// birlikte isteyebilir (gson 2.8.9 ve 2.10.1), bu yüzden ada göre değil yola göre ayıklanır. Adresi olmayanlar
/// processor çıktısıdır, indirilmez.
fn downloads(profile_libs: &[Library], version_libs: &[Library], env: &Env, lib_dir: &Path) -> Vec<DownloadItem> {
    let mut seen = std::collections::HashSet::new();
    library::all_files(profile_libs, env)
        .into_iter()
        .chain(library::all_files(version_libs, env))
        .filter(|l| seen.insert(l.path.clone()))
        .filter_map(|l| Some(DownloadItem { sha512: None, url: l.url?, path: lib_dir.join(&l.path), sha1: l.sha1, size: l.size }))
        .collect()
}

async fn run_processor(p: &Processor, vars: &BTreeMap<String, String>, lib_dir: &Path, java: &Path) -> Result<()> {
    // Çıktıları zaten doğru olan processor atlanır
    let mut outputs = Vec::new();
    for (k, v) in &p.outputs {
        outputs.push((PathBuf::from(substitute(k, vars, lib_dir)?), substitute(v, vars, lib_dir)?));
    }
    if !outputs.is_empty() && outputs.iter().all(|(path, sha)| sha1_of(path).is_some_and(|a| a.eq_ignore_ascii_case(sha))) {
        return Ok(());
    }

    let jar = PathBuf::from(lib_path(&p.jar, lib_dir)?);
    let main_class = main_class(&jar)?;
    let sep = if cfg!(windows) { ";" } else { ":" };
    let mut cp = vec![jar.to_string_lossy().into_owned()];
    for c in &p.classpath {
        cp.push(lib_path(c, lib_dir)?);
    }
    let args: Vec<String> = p.args.iter().map(|a| substitute(a, vars, lib_dir)).collect::<Result<_>>()?;

    let mut cmd = tokio::process::Command::new(java);
    // "Durdur"a basılınca kurucu arkada çalışmayı sürdürmesin
    cmd.kill_on_drop(true);
    cmd.arg("-cp").arg(cp.join(sep)).arg(&main_class).args(&args).stdin(std::process::Stdio::null());
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let out = cmd.output().await.map_err(|e| crate::error::spawn_error(java, e))?;
    if !out.status.success() {
        let log = String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
        let tail: Vec<&str> = log.lines().rev().take(15).collect();
        return Err(Error::Other(format!(
            "kurucu adımı başarısız ({}): {}\n{}",
            p.jar,
            out.status,
            tail.into_iter().rev().collect::<Vec<_>>().join("\n")
        )));
    }
    check_outputs(&outputs)
}

/// Forge 1.20.3-49.0.2 kendini `1.20.3-forge49.0.2` diye yazar (tire eksik): aynı sürümdür.
fn same_id(found: &str, want: &str) -> bool {
    found != want && found.replace('-', "") == want.replace('-', "")
}

/// Sürüm JSON'u, kimliği `id` yapılmış hâliyle.
fn with_id(json: &[u8], id: &str) -> Option<Vec<u8>> {
    let mut v: serde_json::Value = serde_json::from_slice(json).ok()?;
    v["id"] = id.into();
    serde_json::to_vec(&v).ok()
}

/// Processor çıktıları: sha1 tutmasa da yerinde ve sağlam zip ise kabul edilir. Araçlar jar'ı Java'nın zlib'iyle yeniden
/// sıkıştırır; Mojang Java'sı Linux'ta sistem zlib'ini kullanır ve Fedora'daki zlib-ng aynı içeriği farklı baytlarla
/// sıkıştırır (Forge'un beklediği sha1 resmi zlib'in çıktısı). Zip olmayan çıktıda (1.21.11'in `mappings.tsrg`'si) sha1
/// tutmalıdır.
fn check_outputs(outputs: &[(PathBuf, String)]) -> Result<()> {
    for (path, sha) in outputs {
        if !crate::install::is_complete_zip(path) && !sha1_of(path).is_some_and(|a| a.eq_ignore_ascii_case(sha)) {
            return Err(Error::Other(format!("kurucu çıktısı eksik ya da bozuk: {}", path.display())));
        }
    }
    Ok(())
}

fn sha1_of(path: &Path) -> Option<String> {
    use sha1::{Digest, Sha1};
    Some(hex::encode(Sha1::digest(std::fs::read(path).ok()?)))
}

fn zip_err(path: &Path, source: zip::result::ZipError) -> Error {
    Error::Zip { path: path.display().to_string(), source }
}

pub(crate) fn read_entry<R: Read + std::io::Seek>(zip: &mut zip::ZipArchive<R>, name: &str, src: &Path) -> Result<Vec<u8>> {
    let mut f = zip.by_name(name).map_err(|e| zip_err(src, e))?;
    let mut buf = Vec::with_capacity(f.size() as usize);
    f.read_to_end(&mut buf).map_err(|e| io(src, e))?;
    Ok(buf)
}

fn read_json_entry<T: serde::de::DeserializeOwned, R: Read + std::io::Seek>(zip: &mut zip::ZipArchive<R>, name: &str, src: &Path) -> Result<T> {
    let bytes = read_entry(zip, name, src)?;
    serde_json::from_slice(&bytes).map_err(|source| Error::Json { what: format!("{} içinde {name}", src.display()), source })
}

/// Kurucudaki `maven/` dosyalarını kütüphane klasörüne açar (yol kaçışı olan girdiler atlanır).
fn extract_maven<R: Read + std::io::Seek>(zip: &mut zip::ZipArchive<R>, lib_dir: &Path, src: &Path) -> Result<()> {
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).map_err(|e| zip_err(src, e))?;
        let Some(rel) = f.enclosed_name() else { continue };
        let Ok(rel) = rel.strip_prefix("maven") else { continue };
        if f.is_dir() || rel.as_os_str().is_empty() {
            continue;
        }
        let out = lib_dir.join(rel);
        if let Some(p) = out.parent() {
            std::fs::create_dir_all(p).map_err(|e| io(p, e))?;
        }
        let mut buf = Vec::with_capacity(f.size() as usize);
        f.read_to_end(&mut buf).map_err(|e| io(src, e))?;
        std::fs::write(&out, buf).map_err(|e| io(&out, e))?;
    }
    Ok(())
}

/// Jar'ın `META-INF/MANIFEST.MF` içindeki `Main-Class`'ı.
fn main_class(jar: &Path) -> Result<String> {
    let file = std::fs::File::open(jar).map_err(|e| io(jar, e))?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| zip_err(jar, e))?;
    let manifest = read_entry(&mut zip, "META-INF/MANIFEST.MF", jar)?;
    String::from_utf8_lossy(&manifest)
        .lines()
        .find_map(|l| l.strip_prefix("Main-Class:").map(|c| c.trim().to_string()))
        .ok_or_else(|| Error::Other(format!("{}: Main-Class yok", jar.display())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_and_urls() {
        assert_eq!(version_id(Flavor::Forge, "1.20.1", "47.4.28"), "1.20.1-forge-47.4.28");
        assert_eq!(version_id(Flavor::NeoForge, "1.21.1", "21.1.268"), "neoforge-21.1.268");
        assert_eq!(version_id(Flavor::NeoForge, "1.20.1", "47.1.106"), "1.20.1-forge-47.1.106");
        assert_eq!(
            installer_url(Flavor::NeoForge, "1.20.1", "47.1.106"),
            "https://maven.neoforged.net/releases/net/neoforged/forge/1.20.1-47.1.106/forge-1.20.1-47.1.106-installer.jar"
        );
        assert_eq!(
            installer_url(Flavor::Forge, "1.20.1", "47.4.28"),
            "https://maven.minecraftforge.net/net/minecraftforge/forge/1.20.1-47.4.28/forge-1.20.1-47.4.28-installer.jar"
        );
    }

    #[test]
    fn substitute_tokens_artifacts_and_literals() {
        let lib = Path::new("/L");
        let mut vars = BTreeMap::new();
        vars.insert("MC_SLIM".to_string(), "/L/slim.jar".to_string());
        vars.insert("SIDE".to_string(), "client".to_string());
        assert_eq!(substitute("{MC_SLIM}", &vars, lib).unwrap(), "/L/slim.jar");
        assert_eq!(substitute("--side={SIDE}x", &vars, lib).unwrap(), "--side=clientx");
        assert_eq!(
            substitute("[net.neoforged:neoform:1.21.1-20240808.144430@zip]", &vars, lib).unwrap().replace('\\', "/"),
            "/L/net/neoforged/neoform/1.21.1-20240808.144430/neoform-1.21.1-20240808.144430.zip"
        );
        assert_eq!(substitute("'de86b035'", &vars, lib).unwrap(), "de86b035");
        assert!(substitute("{NOPE}", &vars, lib).is_err());
    }

    #[test]
    fn downloads_keep_every_version_of_a_tool_library() {
        let libs: Vec<Library> = serde_json::from_str(
            r#"[
              {"name":"com.google.code.gson:gson:2.10.1","downloads":{"artifact":{"path":"com/google/code/gson/gson/2.10.1/gson-2.10.1.jar","sha1":"a","size":1,"url":"https://m/g1.jar"}}},
              {"name":"com.google.code.gson:gson:2.8.9","downloads":{"artifact":{"path":"com/google/code/gson/gson/2.8.9/gson-2.8.9.jar","sha1":"b","size":1,"url":"https://m/g2.jar"}}},
              {"name":"net.neoforged:neoforge:21.1.268:client","downloads":{"artifact":{"path":"net/neoforged/neoforge/21.1.268/neoforge-21.1.268-client.jar","sha1":"c","size":1,"url":""}}}
            ]"#,
        )
        .unwrap();
        let again = libs[..1].to_vec();
        let items = downloads(&libs, &again, &Env::current(), Path::new("/L"));
        let paths: Vec<_> = items.iter().map(|i| i.path.to_string_lossy().replace('\\', "/")).collect();
        assert_eq!(
            paths,
            vec!["/L/com/google/code/gson/gson/2.10.1/gson-2.10.1.jar", "/L/com/google/code/gson/gson/2.8.9/gson-2.8.9.jar"]
        );
    }

    #[test]
    fn outputs_accept_recompressed_zip_but_not_missing_or_broken() {
        let dir = tempfile::tempdir().unwrap();
        let jar = dir.path().join("extra.jar");
        let mut w = zip::ZipWriter::new(std::fs::File::create(&jar).unwrap());
        w.start_file("a.txt", zip::write::SimpleFileOptions::default()).unwrap();
        std::io::Write::write_all(&mut w, b"x").unwrap();
        w.finish().unwrap();
        // sha1 farklı (zlib-ng), dosya sağlam → kabul
        assert!(check_outputs(&[(jar.clone(), "8c5a95cbce940cfdb304376ae9fea47968d02587".into())]).is_ok());
        // eksik → hata
        assert!(check_outputs(&[(dir.path().join("yok.jar"), "x".into())]).is_err());
        // zip olmayan çıktı sha1 ile doğrulanır
        let text = dir.path().join("mappings.tsrg");
        std::fs::write(&text, b"merhaba").unwrap();
        let sha = sha1_of(&text).unwrap();
        assert!(check_outputs(&[(text.clone(), sha.to_uppercase())]).is_ok());
        assert!(check_outputs(&[(text, "x".into())]).is_err());
        // yarım → hata
        let half = dir.path().join("half.jar");
        std::fs::write(&half, &std::fs::read(&jar).unwrap()[..10]).unwrap();
        assert!(check_outputs(&[(half, "x".into())]).is_err());
    }

    #[test]
    fn id_written_without_a_dash_is_the_same_version() {
        assert!(same_id("1.20.3-forge49.0.2", "1.20.3-forge-49.0.2"));
        assert!(!same_id("1.20.3-forge-49.0.1", "1.20.3-forge-49.0.2") && !same_id("a", "a"));
        let v = crate::Version::from_json(std::str::from_utf8(&with_id(br#"{"id":"x","mainClass":"M"}"#, "y").unwrap()).unwrap()).unwrap();
        assert_eq!((v.id.as_str(), v.main_class.as_deref()), ("y", Some("M")));
    }

    #[test]
    fn marker_requires_flavor_and_every_recorded_output() {
        let dir = tempfile::tempdir().unwrap();
        let lib = dir.path();
        std::fs::create_dir_all(lib.join("net/x")).unwrap();
        std::fs::write(lib.join("net/x/mappings.txt"), b"m").unwrap();
        let text = marker_text(Flavor::Forge, &["net/x/mappings.txt".to_string()]);
        assert!(marker_ok(&text, Flavor::Forge, lib));
        // 1.20.1'de aynı kimlik: NeoForge işareti Forge'u karşılamaz
        assert!(!marker_ok(&text, Flavor::NeoForge, lib));
        // çıktı silinmişse (antivirüs, temizlik) yeniden kurulmalı
        std::fs::remove_file(lib.join("net/x/mappings.txt")).unwrap();
        assert!(!marker_ok(&text, Flavor::Forge, lib));
        // yarım jar da kabul edilmez
        let t2 = marker_text(Flavor::Forge, &["net/x/client.jar".to_string()]);
        std::fs::write(lib.join("net/x/client.jar"), b"PK").unwrap();
        assert!(!marker_ok(&t2, Flavor::Forge, lib));
    }

    #[test]
    fn processor_sides() {
        let p: Processor = serde_json::from_str(r#"{"jar":"a:b:1","sides":["server"]}"#).unwrap();
        assert!(!p.for_client());
        let p: Processor = serde_json::from_str(r#"{"jar":"a:b:1"}"#).unwrap();
        assert!(p.for_client());
    }
}
