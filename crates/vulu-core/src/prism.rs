//! Başka launcher'ların paketini içe aktarma: Prism Launcher ve MultiMC (dışa aktarılmış zip ya da kurulu paketin klasörü)
//! ve Technic zip'i (`bin/modpack.jar`). Modlar, dünyalar ve ayarlar paketin içinden gelir, ağa çıkılmaz. Bellek, Java
//! argümanları ve pencere boyu da taşınır; komutlar ve Java yolu taşınmaz (başka bilgisayarındır).

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::content::{DISABLED, Kind};
use crate::fsutil::{ZIP_MAX_BYTES, make_writable, resolve_inside, zip_guard};
use crate::instances::{InstalledContent, InstanceMeta, InstanceStore, PackGame, check_versions, collect, not_copied};
use crate::pack_apply::Job;
use crate::{Error, Result};

/// Küçük dosyaların (ayar, simge, mod kaydı) en büyük boyu.
const SMALL_MAX: u64 = 32 * 1024 * 1024;

pub struct Imported {
    pub meta: InstanceMeta,
    /// Paketin simgesi (resim dosyasının içeriği).
    pub icon: Option<Vec<u8>>,
    /// Paketin kullandığı ama launcher'ın kuramadığı parçalar (jar mod, özel kütüphane); oyun bunlarsız açılmayabilir.
    pub unsupported: Vec<String>,
}

fn invalid(msg: impl Into<String>) -> Error {
    Error::Invalid(msg.into())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Format {
    Prism,
    Technic,
}

/// Paketin dosyaları: açık klasör ya da zip'in içindeki kök.
enum Source {
    Dir(PathBuf),
    Zip { zip: zip::ZipArchive<std::io::BufReader<std::fs::File>>, files: Vec<(String, usize, u64)> },
}

impl Source {
    /// `None`: dosya başka biçimde (CurseForge zip'i).
    fn open(path: &Path) -> Result<Option<(Source, Format)>> {
        let name = path.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        if name == "instance.cfg" {
            return Ok(path.parent().map(|d| (Source::Dir(d.to_path_buf()), Format::Prism)));
        }
        let file = std::fs::File::open(path).map_err(|e| Error::io(path, e))?;
        let mut zip = zip::ZipArchive::new(std::io::BufReader::new(file))?;
        let mut files = Vec::new();
        for i in 0..zip.len() {
            let e = zip.by_index_raw(i)?;
            if let Ok(n) = e.name()
                && !n.ends_with(['/', '\\'])
            {
                files.push((n.replace('\\', "/"), i, e.size()));
            }
        }
        let has = |n: &str| files.iter().any(|f| f.0 == n);
        if has("manifest.json") {
            return Ok(None);
        }
        // Paket zip'in kökünde ya da tek bir klasörün içinde olabilir: en üstteki instance.cfg
        let root = files
            .iter()
            .filter_map(|f| f.0.strip_suffix("instance.cfg").filter(|r| r.is_empty() || r.ends_with('/')))
            .min_by_key(|r| r.matches('/').count())
            .map(str::to_string);
        let (root, format) = match root {
            Some(r) => (r, Format::Prism),
            None if has("bin/modpack.jar") || has("bin/version.json") => (String::new(), Format::Technic),
            None => return Ok(None),
        };
        zip_guard(&mut zip, ZIP_MAX_BYTES)?;
        let files = files.into_iter().filter_map(|(n, i, s)| Some((n.strip_prefix(&root)?.to_string(), i, s))).collect();
        Ok(Some((Source::Zip { zip, files }, format)))
    }

    fn read(&mut self, rel: &str) -> Option<Vec<u8>> {
        let mut out = Vec::new();
        match self {
            Source::Dir(d) => std::fs::File::open(d.join(rel)).ok()?.take(SMALL_MAX).read_to_end(&mut out).ok()?,
            Source::Zip { zip, files } => {
                let i = files.iter().find(|f| f.0 == rel)?.1;
                zip.by_index(i).ok()?.take(SMALL_MAX).read_to_end(&mut out).ok()?
            }
        };
        Some(out)
    }

    /// `folder`'ın doğrudan içindeki dosyalar (`klasör/ad`).
    fn list(&self, folder: &str) -> Result<Vec<String>> {
        Ok(match self {
            Source::Dir(d) => {
                let p = d.join(folder);
                let Ok(rd) = std::fs::read_dir(&p) else { return Ok(vec![]) };
                rd.flatten().filter(|e| e.path().is_file()).filter_map(|e| Some(format!("{folder}/{}", e.file_name().to_str()?))).collect()
            }
            Source::Zip { files, .. } => {
                let inside = |n: &str| n.strip_prefix(folder).and_then(|r| r.strip_prefix('/')).is_some_and(|r| !r.contains('/'));
                files.iter().filter(|f| inside(&f.0)).map(|f| f.0.clone()).collect()
            }
        })
    }

    fn has_dir(&self, rel: &str) -> bool {
        match self {
            Source::Dir(d) => d.join(rel).is_dir(),
            Source::Zip { files, .. } => files.iter().any(|f| f.0.strip_prefix(rel).is_some_and(|r| r.starts_with('/'))),
        }
    }

    /// `game` klasöründeki (boşsa kökteki) dosyaları `dir` altına kopyalar.
    fn copy_game(&mut self, game: &str, format: Format, dir: &Path, job: &Job<'_>) -> Result<()> {
        // Technic'in bin klasörü oyunun kendisidir; launcher onu kendi kurar
        let skip = |first: &str| not_copied(first) || (format == Format::Technic && first.eq_ignore_ascii_case("bin"));
        let check = || if job.cancel.is_cancelled() { Err(Error::from(vulu_net::Error::Cancelled)) } else { Ok(()) };
        match self {
            Source::Dir(root) => {
                let from = root.join(game);
                let (mut dirs, mut files) = (Vec::new(), Vec::new());
                for e in std::fs::read_dir(&from).map_err(|e| Error::io(&from, e))? {
                    let name = e.map_err(|e| Error::io(&from, e))?.file_name();
                    if !name.to_str().is_some_and(skip) {
                        collect(&from, Path::new(&name), 0, &mut dirs, &mut files)?;
                    }
                }
                for d in &dirs {
                    let d = dir.join(d);
                    std::fs::create_dir_all(&d).map_err(|e| Error::io(&d, e))?;
                }
                let mut bar = Bar::new(job, files.iter().map(|f| f.1).sum());
                for (f, size) in &files {
                    check()?;
                    let to = dir.join(f);
                    std::fs::copy(from.join(f), &to).map_err(|e| Error::io(&from.join(f), e))?;
                    make_writable(&to);
                    bar.add(*size);
                }
            }
            Source::Zip { zip, files } => {
                let prefix = if game.is_empty() { String::new() } else { format!("{game}/") };
                let picked: Vec<_> = files
                    .iter()
                    .filter_map(|(n, i, s)| Some((n.strip_prefix(&prefix)?, *i, *s)))
                    .filter(|(n, ..)| !skip(n.split('/').next().unwrap_or(n)))
                    .collect();
                let mut bar = Bar::new(job, picked.iter().map(|f| f.2).sum());
                for (name, i, size) in picked {
                    check()?;
                    let Some(to) = resolve_inside(dir, name) else {
                        job.say(&format!("Geçersiz dosya adı atlandı: {name}"));
                        continue;
                    };
                    if let Some(p) = to.parent() {
                        std::fs::create_dir_all(p).map_err(|e| Error::io(p, e))?;
                    }
                    let mut out = std::fs::File::create(&to).map_err(|e| Error::io(&to, e))?;
                    std::io::copy(&mut zip.by_index(i)?, &mut out).map_err(|e| Error::io(&to, e))?;
                    bar.add(size);
                }
            }
        }
        Ok(())
    }
}

/// Kopyalama ilerlemesi; yalnız yüzde değişince bildirir.
struct Bar<'a> {
    job: &'a Job<'a>,
    done: u64,
    total: u64,
    last: Option<u8>,
}

impl<'a> Bar<'a> {
    fn new(job: &'a Job<'a>, total: u64) -> Self {
        Bar { job, done: 0, total: total.max(1), last: None }
    }

    fn add(&mut self, n: u64) {
        self.done += n;
        let pct = Some((self.done * 100 / self.total).min(100) as u8);
        if pct != self.last {
            self.last = pct;
            (self.job.log)("Paketin dosyaları kopyalanıyor...", pct);
        }
    }
}

// --- instance.cfg ---

/// Qt'nin INI dosyası; eski MultiMC'nin bölümsüz biçimi de okunur. Yalnız `[General]` bölümü alınır.
fn parse_cfg(bytes: &[u8]) -> HashMap<String, String> {
    let text = String::from_utf8_lossy(bytes);
    let mut out = HashMap::new();
    let mut general = true;
    for line in text.trim_start_matches('\u{feff}').lines().map(str::trim) {
        if line.starts_with('[') {
            general = line.eq_ignore_ascii_case("[general]");
        } else if general
            && !line.starts_with(['#', ';'])
            && let Some((k, v)) = line.split_once('=')
        {
            out.insert(k.trim().to_string(), unescape(v.trim()));
        }
    }
    out
}

/// Tırnaklar ve `\n`, `\"`, `\\`, `\x15f` kaçışları.
fn unescape(v: &str) -> String {
    let v = v.strip_prefix('"').and_then(|v| v.strip_suffix('"')).unwrap_or(v);
    let mut out = String::new();
    let mut it = v.chars().peekable();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match it.next() {
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some('x') => {
                let mut n = 0u32;
                while let Some(d) = it.peek().and_then(|c| c.to_digit(16)) {
                    n = n.wrapping_mul(16).wrapping_add(d);
                    it.next();
                }
                out.push(char::from_u32(n).unwrap_or('\u{fffd}'));
            }
            Some(c) => out.push(c),
            None => {}
        }
    }
    out
}

/// Pakete özel bellek (GB, 0 = varsayılan) ve oyun ayarları; Prism'de yalnız "geçersiz kıl" açıksa geçerlidir.
fn game_settings(cfg: &HashMap<String, String>) -> (u32, PackGame) {
    let on = |k: &str| cfg.get(k).is_some_and(|v| v.eq_ignore_ascii_case("true"));
    let num = |k: &str| cfg.get(k).and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
    let mut game = PackGame::default();
    // MB; yukarı yuvarlanır, paket istediğinden az bellekle açılmasın
    let ram = if on("OverrideMemory") { num("MaxMemAlloc").div_ceil(1024) } else { 0 };
    if on("OverrideJavaArgs") {
        game.jvm_args = cfg.get("JvmArgs").map(|a| a.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|a| !a.is_empty());
    }
    if on("OverrideWindow") && !on("LaunchMaximized") {
        (game.width, game.height) = (num("MinecraftWinWidth"), num("MinecraftWinHeight"));
    }
    (ram, game)
}

// --- sürümler ---

#[derive(Default, Debug, PartialEq)]
struct Versions {
    mc: String,
    loader: String,
    loader_version: Option<String>,
    unsupported: Vec<String>,
}

#[derive(Deserialize)]
struct MmcPack {
    #[serde(default)]
    components: Vec<Component>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Component {
    #[serde(default)]
    uid: String,
    #[serde(default)]
    version: Option<String>,
    #[serde(default)]
    cached_version: Option<String>,
    #[serde(default)]
    cached_name: Option<String>,
    #[serde(default)]
    disabled: bool,
}

/// `mmc-pack.json`: her parça bir bileşen. `patched(uid)`: paket bu bileşeni kendi dosyasıyla değiştirmiş mi.
fn read_components(json: &[u8], patched: &dyn Fn(&str) -> bool) -> Result<Versions> {
    let pack: MmcPack = serde_json::from_slice(json).map_err(|_| invalid("Paket bozuk: mmc-pack.json okunamadı."))?;
    let mut out = Versions { loader: "vanilla".into(), ..Default::default() };
    for c in pack.components.into_iter().filter(|c| !c.disabled) {
        let version = c.version.or(c.cached_version).filter(|v| !v.is_empty());
        let loader = match c.uid.as_str() {
            "net.minecraftforge" => Some("forge"),
            "net.neoforged" => Some("neoforge"),
            "net.fabricmc.fabric-loader" => Some("fabric"),
            "org.quiltmc.quilt-loader" => Some("quilt"),
            _ => None,
        };
        let known = match (c.uid.as_str(), loader) {
            ("net.minecraft", _) => {
                out.mc = version.unwrap_or_default();
                true
            }
            (_, Some(l)) => {
                let first = out.loader == "vanilla";
                if first {
                    (out.loader, out.loader_version) = (l.into(), version);
                }
                first
            }
            // Oyun sürümü ve yükleyiciyle kendiliğinden gelenler
            ("org.lwjgl" | "org.lwjgl3" | "net.fabricmc.intermediary" | "org.quiltmc.hashed" | "net.minecraft.java" | "net.adoptium.java" | "com.azul.java", _) => true,
            _ => false,
        };
        // paketin kendi dosyasıyla gelen parçalar açılışta birleştirilir (vulu_launch::mmc)
        if !known && !patched(&c.uid) {
            out.unsupported.push(c.cached_name.filter(|n| !n.trim().is_empty()).unwrap_or(c.uid));
        }
    }
    Ok(out)
}

/// Paketin kendi parçalarından (`patches/*.json`) launcher'ın uygulayamadıkları: jar mod ve Java ajanı isteyenler.
fn own_parts(src: &mut Source) -> Result<Vec<String>> {
    let mut out = Vec::new();
    for f in src.list("patches")? {
        let Some(v) = src.read(&f).and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()) else { continue };
        let asks = |k: &str| v[k].as_array().is_some_and(|a| !a.is_empty());
        if ["jarMods", "+jarMods", "+agents"].into_iter().any(asks) {
            let uid = f.trim_start_matches("patches/").trim_end_matches(".json");
            out.push(v["name"].as_str().filter(|n| !n.trim().is_empty()).unwrap_or(uid).to_string());
        }
    }
    Ok(out)
}

/// Technic: `bin/modpack.jar` içindeki (ya da yanındaki) sürüm JSON'u.
fn read_technic(src: &mut Source) -> Result<Versions> {
    let old = || invalid("Bu Technic paketi çok eski bir biçimde (sürüm bilgisi yok); içe aktarılamıyor.");
    let json = match src.read("bin/modpack.jar") {
        Some(jar) => {
            let mut zip = zip::ZipArchive::new(std::io::Cursor::new(jar))?;
            let mut out = Vec::new();
            zip.by_name("version.json").map_err(|_| old())?.take(SMALL_MAX).read_to_end(&mut out).map_err(|_| old())?;
            out
        }
        None => src.read("bin/version.json").ok_or_else(old)?,
    };
    technic_versions(&json).ok_or_else(old)
}

fn technic_versions(json: &[u8]) -> Option<Versions> {
    let v: serde_json::Value = serde_json::from_slice(json).ok()?;
    let mc = v["inheritsFrom"].as_str()?.to_string();
    let libs: Vec<&str> = v["libraries"].as_array()?.iter().filter_map(|l| l["name"].as_str()).collect();
    let after = |prefix: &str| libs.iter().find_map(|l| l.strip_prefix(prefix));
    // "1.7.10-10.13.4.1614-1.7.10" → "10.13.4.1614"
    let forge = |v: &str| {
        let v = v.strip_prefix(&format!("{mc}-")).unwrap_or(v);
        v.strip_suffix(&format!("-{mc}")).unwrap_or(v).to_string()
    };
    let neo = || {
        let args = v["arguments"]["game"].as_array()?;
        let i = args.iter().position(|a| a.as_str() == Some("--fml.neoForgeVersion"))?;
        args.get(i + 1)?.as_str().map(str::to_string)
    };
    let found = neo()
        .map(|v| ("neoforge", v))
        .or_else(|| after("net.minecraftforge:forge:").or_else(|| after("net.minecraftforge:fmlloader:")).map(|v| ("forge", forge(v))))
        .or_else(|| after("net.fabricmc:fabric-loader:").map(|v| ("fabric", v.to_string())))
        .or_else(|| after("org.quiltmc:quilt-loader:").map(|v| ("quilt", v.to_string())));
    let (loader, loader_version) = found.map_or(("vanilla", None), |(l, v)| (l, Some(v)));
    Some(Versions { loader: loader.into(), loader_version, mc, unsupported: vec![] })
}

// --- mod kayıtları ---

/// Prism'in indirdiği içeriğin kaydı (`mods/.index/*.pw.toml`): CurseForge'dan gelenler adıyla görünür ve güncellenebilir.
fn indexed_content(dir: &Path) -> Vec<InstalledContent> {
    let mut out = Vec::new();
    for kind in Kind::ALL {
        let folder = dir.join(kind.folder());
        let Ok(rd) = std::fs::read_dir(folder.join(".index")) else { continue };
        for e in rd.flatten().filter(|e| e.file_name().to_string_lossy().ends_with(".pw.toml")) {
            let Some(c) = std::fs::read_to_string(e.path()).ok().and_then(|t| indexed(&t, kind)) else { continue };
            // kayıt kalıp dosya silinmiş olabilir
            if resolve_inside(dir, &c.file).is_some_and(|_| dir.join(&c.file).is_file() || dir.join(format!("{}{DISABLED}", c.file)).is_file()) {
                out.push(c);
            }
        }
    }
    out.sort_by(|a, b| a.file.cmp(&b.file));
    out
}

fn indexed(text: &str, kind: Kind) -> Option<InstalledContent> {
    let mut section = "";
    let mut get = HashMap::new();
    for line in text.lines().map(str::trim) {
        if let Some(s) = line.strip_prefix('[') {
            section = s.trim_end_matches(']');
        } else if let Some((k, v)) = line.split_once('=') {
            let v = v.trim();
            // tek tırnaklı TOML metninde kaçış yoktur
            let v = v.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')).map_or_else(|| unescape(v), str::to_string);
            get.insert((section, k.trim().trim_matches(['"', '\''])), v);
        }
    }
    let number = |k| get.get(&("update.curseforge", k)).filter(|v| v.parse::<u32>().is_ok()).cloned();
    let name = get.get(&("", "filename")).map(|n| n.strip_suffix(DISABLED).unwrap_or(n)).filter(|n| !n.is_empty() && !n.contains(['/', '\\']))?;
    Some(InstalledContent {
        source: Some("curseforge".into()),
        project_id: number("project-id")?,
        version_id: number("file-id")?,
        title: get.get(&("", "name")).cloned().unwrap_or_default(),
        version_number: get.get(&("", "x-prismlauncher-version-number")).cloned().unwrap_or_default(),
        r#type: kind.type_name().into(),
        file: format!("{}/{name}", kind.folder()),
        ..Default::default()
    })
}

/// Pakette kendi simgesi varsa o; hazır Prism simgeleri dosya olarak gelmez.
fn read_icon(src: &mut Source, key: &str) -> Option<Vec<u8>> {
    if key.is_empty() || key.contains(['/', '\\', ':']) || key == ".." {
        return None;
    }
    ["", ".png", ".jpg", ".jpeg", ".webp"].iter().find_map(|ext| {
        let name = format!("{key}{ext}");
        // kurulu paketin simgesi Prism'in ortak klasöründedir: instances/<paket> → icons/
        let shared = match src {
            Source::Dir(d) => d.parent().and_then(Path::parent).map(|p| p.join("icons").join(&name)),
            Source::Zip { .. } => None,
        };
        src.read(&name).or_else(|| shared.filter(|p| p.metadata().is_ok_and(|m| m.is_file() && m.len() <= SMALL_MAX)).and_then(|p| std::fs::read(p).ok()))
    })
}

// --- içe aktarma ---

/// Dosya Prism, MultiMC ya da Technic paketiyse yeni instance olarak kurar; değilse `None`.
pub fn import(store: &InstanceStore, path: &Path, job: &Job<'_>) -> Result<Option<Imported>> {
    job.say("Paket okunuyor...");
    let Some((mut src, format)) = Source::open(path)? else { return Ok(None) };
    let cfg = src.read("instance.cfg").filter(|_| format == Format::Prism).map(|b| parse_cfg(&b)).unwrap_or_default();
    let versions = match format {
        Format::Technic => read_technic(&mut src)?,
        Format::Prism => {
            let json = src.read("mmc-pack.json").ok_or_else(|| {
                invalid("Pakette mmc-pack.json yok; çok eski bir MultiMC paketi olabilir. Prism'de açıp yeniden dışa aktarınca alınabilir.")
            })?;
            let patched = |uid: &str| match &src {
                Source::Dir(d) => d.join("patches").join(format!("{uid}.json")).is_file(),
                Source::Zip { files, .. } => files.iter().any(|f| f.0 == format!("patches/{uid}.json")),
            };
            let mut v = read_components(&json, &patched)?;
            v.unsupported.extend(own_parts(&mut src)?);
            v
        }
    };
    check_versions(&versions.mc, &versions.loader, versions.loader_version.as_deref())?;

    let place = if matches!(src, Source::Dir(_)) { path.parent().and_then(Path::file_name) } else { path.file_stem() };
    let stem = place.map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let clean = |n: &str| n.chars().filter(|c| !c.is_control()).take(40).collect::<String>().trim().to_string();
    let name = [cfg.get("name").map_or("", String::as_str), &stem].into_iter().map(clean).find(|n| !n.is_empty()).unwrap_or_else(|| "Paket".into());
    let icon = cfg.get("iconKey").and_then(|k| read_icon(&mut src, k));
    // Prism'in kuralı: `minecraft` varsa o, yoksa `.minecraft`
    let game = match format {
        Format::Technic => Some(""),
        Format::Prism => ["minecraft", ".minecraft"].into_iter().find(|g| src.has_dir(g)),
    };

    let mut meta = store.create(&name, &versions.mc, &versions.loader, versions.loader_version.as_deref())?;
    let done = (|| {
        // İşaret önce: launcher kapanırsa yarım klasör açılışta süpürülür
        store.mark_installing(&meta.folder)?;
        let dir = store.path_of(&meta.folder);
        if let Some(game) = game {
            src.copy_game(game, format, &dir, job)?;
        }
        if format == Format::Prism {
            keep_parts(&mut src, &dir)?;
        }
        (meta.ram_gb, meta.game) = game_settings(&cfg);
        meta.content = indexed_content(&dir);
        store.save(&meta)?;
        store.finish_install(&meta.folder)
    })();
    if let Err(e) = done {
        let _ = store.discard(&meta.folder);
        return Err(e);
    }
    let mut unsupported = versions.unsupported;
    // packwiz gibi araçlar modları oyundan önce bu komutla indirir; güvenlik için çalıştırılmaz, paket modsuz kalabilir
    let set = |k: &str| cfg.get(k).is_some_and(|v| !v.trim().is_empty());
    if cfg.get("OverrideCommands").is_some_and(|v| v.eq_ignore_ascii_case("true")) && set("PreLaunchCommand") {
        unsupported.push("PreLaunchCommand".into());
    }
    Ok(Some(Imported { meta, icon, unsupported }))
}

/// Instance'ta Prism parçalarının klasörü (`vulu_launch::mmc::DIR` ile aynı).
const PARTS_DIR: &str = ".vulu-prism";

/// Paket kendi oyun/yükleyici/kütüphane dosyalarını getiriyorsa onları saklar; açılışta kullanılırlar.
fn keep_parts(src: &mut Source, dir: &Path) -> Result<()> {
    let patches = src.list("patches")?;
    if patches.is_empty() {
        return Ok(());
    }
    for f in ["mmc-pack.json".to_string()].into_iter().chain(patches).chain(src.list("libraries")?) {
        let (Some(to), Some(bytes)) = (resolve_inside(&dir.join(PARTS_DIR), &f), src.read(&f)) else { continue };
        if let Some(p) = to.parent() {
            std::fs::create_dir_all(p).map_err(|e| Error::io(p, e))?;
        }
        std::fs::write(&to, bytes).map_err(|e| Error::io(&to, e))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use vulu_net::CancellationToken;

    const PACK: &str = r#"{"formatVersion":1,"components":[
        {"uid":"org.lwjgl3","version":"3.3.1","dependencyOnly":true},
        {"uid":"net.minecraft","version":"1.20.1","important":true},
        {"uid":"net.fabricmc.intermediary","version":"1.20.1"},
        {"uid":"net.fabricmc.fabric-loader","version":"0.15.7"}]}"#;
    const CFG: &str = "[General]\nConfigVersion=1.3\nname=\"\\x15e\\x61to, 1\"\niconKey=benim\nOverrideMemory=true\nMaxMemAlloc=6000\n\
        OverrideJavaArgs=true\nJvmArgs=\"-Da=\\\"x\\\" -XX:+UseG1GC\"\nOverrideWindow=true\nMinecraftWinWidth=1280\nMinecraftWinHeight=720\n\
        PreLaunchCommand=calc.exe\nJavaPath=C:/kotu/java.exe\n\n[UI]\nname=yanlis\n";
    const INDEX: &str = "name = 'Mod A'\nfilename = 'a.jar'\nside = 'both'\nx-prismlauncher-version-number = '1.2'\n\n[download]\nmode = 'metadata:curseforge'\n\n[update.curseforge]\nfile-id = 100\nproject-id = 10\n";

    fn zip(path: &Path, entries: &[(&str, &[u8])]) {
        let mut w = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
        for (n, b) in entries {
            w.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
            w.write_all(b).unwrap();
        }
        w.finish().unwrap();
    }

    fn run(tmp: &Path, path: &Path) -> Result<Option<Imported>> {
        let cancel = CancellationToken::new();
        import(&InstanceStore::new(&tmp.join("instances")), path, &Job { cancel: &cancel, log: &|_, _| {} })
    }

    fn check(tmp: &Path, i: &Imported) {
        let m = &i.meta;
        assert_eq!(m.name, "Şato, 1");
        assert_eq!((m.mc_version.as_str(), m.loader.as_str(), m.loader_version.as_deref()), ("1.20.1", "fabric", Some("0.15.7")));
        assert_eq!((m.ram_gb, m.game.width, m.game.height), (6, 1280, 720));
        assert_eq!(m.game.jvm_args.as_deref(), Some("-Da=\"x\" -XX:+UseG1GC"));
        assert_eq!(m.game.java_path, None, "başka bilgisayarın Java'sı alınmaz");
        assert_eq!(i.icon.as_deref(), Some(b"resim".as_slice()));
        assert!(i.unsupported.is_empty(), "{:?}", i.unsupported);
        let dir = tmp.join("instances").join(&m.folder);
        assert_eq!(std::fs::read(dir.join("mods/a.jar.disabled")).unwrap(), b"mod a");
        assert_eq!(std::fs::read(dir.join("saves/Dünya/level.dat")).unwrap(), b"dunya");
        assert!(!dir.join("logs").exists() && !dir.join("mmc-pack.json").exists());
        assert!(!tmp.join("instances/kacis.txt").exists());
        assert_eq!(m.content.len(), 1, "dosyası olmayan kayıt alınmaz");
        let c = &m.content[0];
        assert_eq!((c.title.as_str(), c.project_id.as_str(), c.version_id.as_str(), c.file.as_str()), ("Mod A", "10", "100", "mods/a.jar"));
        assert_eq!(InstanceStore::new(&tmp.join("instances")).list().len(), 1, "kurulum işareti kalkmış");
    }

    fn files() -> Vec<(&'static str, &'static [u8])> {
        vec![
            ("instance.cfg", CFG.as_bytes()),
            ("mmc-pack.json", PACK.as_bytes()),
            (".minecraft/mods/a.jar.disabled", b"mod a"),
            (".minecraft/mods/.index/a.pw.toml", INDEX.as_bytes()),
            (".minecraft/mods/.index/b.pw.toml", b"filename = 'yok.jar'\n[update.curseforge]\nfile-id = 1\nproject-id = 2\n"),
            (".minecraft/saves/Dünya/level.dat", b"dunya"),
            (".minecraft/logs/latest.log", b"x"),
            (".minecraft/instance.json", b"{}"),
        ]
    }

    #[test]
    fn exported_zip_becomes_instance() {
        for root in ["", "Paketim/"] {
            let tmp = tempfile::tempdir().unwrap();
            let mut e: Vec<(String, &[u8])> = files().into_iter().map(|(n, b)| (format!("{root}{n}"), b)).collect();
            e.push((format!("{root}benim.png"), b"resim"));
            e.push((format!("{root}.minecraft/../../kacis.txt"), b"kotu"));
            let e: Vec<(&str, &[u8])> = e.iter().map(|(n, b)| (n.as_str(), *b)).collect();
            let p = tmp.path().join("p.zip");
            zip(&p, &e);
            check(tmp.path(), &run(tmp.path(), &p).unwrap().unwrap());
        }
    }

    #[test]
    fn installed_prism_folder_is_copied_with_shared_icon() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("Prism/instances/Paketim");
        for (n, b) in files() {
            let p = root.join(n);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b).unwrap();
        }
        std::fs::create_dir_all(tmp.path().join("Prism/icons")).unwrap();
        std::fs::write(tmp.path().join("Prism/icons/benim.png"), b"resim").unwrap();
        check(tmp.path(), &run(tmp.path(), &root.join("instance.cfg")).unwrap().unwrap());
        assert!(root.join(".minecraft/mods/a.jar.disabled").exists(), "asıl paket yerinde kalır");
    }

    #[test]
    fn custom_parts_are_reported() {
        let json = br#"{"components":[{"uid":"net.minecraft","version":"1.7.10"},{"uid":"net.minecraftforge","version":"10.13.4.1614"},
            {"uid":"custom.jarmod.1","cachedName":"OptiFine (jar mod)"},{"uid":"kapali","disabled":true}]}"#;
        let v = read_components(json, &|_| false).unwrap();
        assert_eq!((v.mc.as_str(), v.loader.as_str(), v.loader_version.as_deref()), ("1.7.10", "forge", Some("10.13.4.1614")));
        assert_eq!(v.unsupported, ["OptiFine (jar mod)"]);
        assert!(read_components(json, &|u| u == "custom.jarmod.1").unwrap().unsupported.is_empty(), "parçanın dosyası var");
    }

    #[test]
    fn packs_own_parts_are_kept_for_launch() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("p.zip");
        zip(&p, &[
            ("K/instance.cfg", b"name=x"),
            ("K/mmc-pack.json", br#"{"components":[{"uid":"net.minecraft","version":"1.7.10"},{"uid":"ek"},{"uid":"jar"}]}"#),
            ("K/patches/net.minecraft.json", b"{}"),
            ("K/patches/ek.json", br#"{"name":"Ek"}"#),
            ("K/patches/jar.json", br#"{"name":"Jar mod","jarMods":[{"name":"a:b:1"}]}"#),
            ("K/libraries/k.jar", b"jar"),
        ]);
        let i = run(tmp.path(), &p).unwrap().unwrap();
        assert_eq!(i.unsupported, ["Jar mod"]);
        let d = tmp.path().join("instances").join(&i.meta.folder).join(PARTS_DIR);
        assert_eq!(std::fs::read(d.join("libraries/k.jar")).unwrap(), b"jar");
        assert!(d.join("mmc-pack.json").is_file() && d.join("patches/ek.json").is_file());
    }

    #[test]
    fn old_multimc_settings_are_read() {
        let c = parse_cfg(b"InstanceType=OneSix\nname=Eski = paket\nnotes=a\\nb\nOverrideMemory=false\nMaxMemAlloc=9000\n");
        assert_eq!((c["name"].as_str(), c["notes"].as_str()), ("Eski = paket", "a\nb"));
        assert_eq!(game_settings(&c), (0, PackGame::default()), "kapalı ayar alınmaz");
    }

    #[test]
    fn technic_zip_takes_version_from_modpack_jar() {
        let tmp = tempfile::tempdir().unwrap();
        let jar = tmp.path().join("m.jar");
        zip(&jar, &[("version.json", br#"{"inheritsFrom":"1.7.10","libraries":[{"name":"net.minecraftforge:forge:1.7.10-10.13.4.1614-1.7.10"}]}"#)]);
        let p = tmp.path().join("NTNH.zip");
        zip(&p, &[("bin/modpack.jar", &std::fs::read(&jar).unwrap()), ("mods/a.jar", b"a")]);
        let m = run(tmp.path(), &p).unwrap().unwrap().meta;
        assert_eq!((m.name.as_str(), m.mc_version.as_str(), m.loader.as_str(), m.loader_version.as_deref()), ("NTNH", "1.7.10", "forge", Some("10.13.4.1614")));
        let dir = tmp.path().join("instances").join(&m.folder);
        assert!(dir.join("mods/a.jar").exists() && !dir.join("bin").exists());
    }

    #[test]
    fn other_zips_are_left_and_broken_packs_leave_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("p.zip");
        zip(&p, &[("manifest.json", b"{}"), ("overrides/instance.cfg", b"")]);
        assert!(run(tmp.path(), &p).unwrap().is_none(), "CurseForge paketi");
        zip(&p, &[("instance.cfg", b"name=x")]);
        assert!(run(tmp.path(), &p).is_err(), "mmc-pack.json yok");
        zip(&p, &[("instance.cfg", b"name=x"), ("mmc-pack.json", br#"{"components":[{"uid":"net.minecraft","version":"../x"}]}"#)]);
        assert!(run(tmp.path(), &p).is_err(), "geçersiz sürüm");
        let cancel = CancellationToken::new();
        cancel.cancel();
        zip(&p, &files());
        let store = InstanceStore::new(&tmp.path().join("instances"));
        assert!(import(&store, &p, &Job { cancel: &cancel, log: &|_, _| {} }).is_err());
        assert_eq!(std::fs::read_dir(tmp.path().join("instances")).map_or(0, |d| d.count()), 0, "iptalde klasör kalmaz");
    }
}
