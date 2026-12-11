//! Instance içeriği (mod, kaynak paketi, shader): listeleme, aç-kapat, silme, dosyadan ekleme (C# `ListContent`,
//! `SetContentEnabled`, `RemoveContent`). Kapalı dosya `<ad>.disabled` adını taşır. Kilitli içerik (vulu Packs
//! instance'ının hepsi; CurseForge modpack'inin getirdikleri) değiştirilemez.

use std::path::{Path, PathBuf};

use crate::fsutil::{make_writable, resolve_inside};
use crate::instances::{InstalledContent, InstanceMeta, InstanceStore};
use crate::{Error, Result};

pub const DISABLED: &str = ".disabled";
/// Yerel dosyadan eklenen içeriğin kaynağı.
pub const LOCAL: &str = "local";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Mod,
    ResourcePack,
    Shader,
}

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::Mod, Kind::ResourcePack, Kind::Shader];

    /// Instance klasöründeki alt klasör.
    pub fn folder(self) -> &'static str {
        match self {
            Kind::Mod => "mods",
            Kind::ResourcePack => "resourcepacks",
            Kind::Shader => "shaderpacks",
        }
    }

    /// `instance.json` içindeki `type` değeri.
    pub fn type_name(self) -> &'static str {
        match self {
            Kind::Mod => "mod",
            Kind::ResourcePack => "resourcepack",
            Kind::Shader => "shader",
        }
    }

    pub fn from_folder(folder: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.folder() == folder)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ContentItem {
    pub kind: Kind,
    /// Instance klasörüne göre yol, `.disabled` eki olmadan: `mods/sodium.jar`.
    pub file: String,
    pub title: String,
    pub enabled: bool,
    /// Paketten geldi: silinemez, kapatılamaz.
    pub locked: bool,
    /// `curseforge`, `local` ya da kayıtsız dosyada `None`.
    pub source: Option<String>,
    pub project_id: Option<String>,
    pub version_number: Option<String>,
    pub icon_url: Option<String>,
    pub size: u64,
}

/// İki içerik yolu aynı dosyayı mı gösteriyor (Windows'ta büyük/küçük harf farksız).
pub(crate) fn same(a: &str, b: &str) -> bool {
    if cfg!(windows) { a.eq_ignore_ascii_case(b) } else { a == b }
}

fn invalid(msg: impl Into<String>) -> Error {
    Error::Invalid(msg.into())
}

/// `\` → `/`, `.disabled` eki atılır.
pub(crate) fn base_of(file: &str) -> String {
    let f = file.replace('\\', "/");
    match f.len().checked_sub(DISABLED.len()) {
        Some(i) if f.is_char_boundary(i) && f[i..].eq_ignore_ascii_case(DISABLED) => f[..i].to_string(),
        _ => f,
    }
}

/// Yarım indirilmiş / geçici dosya mı (listede görünmez).
fn is_temp(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    l.ends_with(".part") || l.contains(".part-")
}

/// `<kind klasörü>/<ad>` biçimindeki, instance içinde kalan yolu doğrular; `.disabled` eksiz yolu döner.
pub(crate) fn checked_base(dir: &Path, kind: Kind, file: &str) -> Result<String> {
    let base = base_of(file);
    let parts: Vec<&str> = base.split('/').collect();
    let ok = parts.len() == 2
        && parts[0] == kind.folder()
        && !parts[1].is_empty()
        && !parts[1].starts_with('.')
        && resolve_inside(dir, &base).is_some_and(|p| p.parent() == Some(&dir.join(kind.folder())));
    if ok { Ok(base) } else { Err(invalid("Geçersiz dosya.")) }
}

/// vulu Packs instance'ında içerik değiştirilemez.
pub(crate) fn writable(store: &InstanceStore, folder: &str) -> Result<InstanceMeta> {
    let meta = store.get(folder)?;
    if meta.shared_pack_id.is_some() {
        return Err(invalid("Bu vulu Packs paketinin içeriği değiştirilemez; paketi güncelleyerek yenileyebilirsin."));
    }
    Ok(meta)
}

fn locked(meta: &InstanceMeta, base: &str) -> bool {
    meta.shared_pack_id.is_some()
        || meta.content.iter().any(|c| c.from_pack && same(&base_of(&c.file), base))
        || meta.pack_files.as_ref().is_some_and(|p| p.iter().any(|f| same(&base_of(f), base)))
}

fn path_with_disabled(on: &Path) -> PathBuf {
    let mut s = on.as_os_str().to_owned();
    s.push(DISABLED);
    PathBuf::from(s)
}

fn exists(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok()
}

/// Instance'ın içeriği: klasörlerdeki dosyalar + `content` kaydı birleşik (kayıtsız dosya da listelenir).
pub fn list(store: &InstanceStore, folder: &str) -> Result<Vec<ContentItem>> {
    let meta = store.get(folder)?;
    let dir = store.path_of(folder);
    let mut out = Vec::new();
    for kind in Kind::ALL {
        let Ok(rd) = std::fs::read_dir(dir.join(kind.folder())) else { continue };
        let mut items = Vec::new();
        for e in rd.flatten() {
            let Some(name) = e.file_name().to_str().map(str::to_string) else { continue };
            let Ok(md) = std::fs::metadata(e.path()) else { continue };
            if !md.is_file() || is_temp(&name) {
                continue;
            }
            let enabled = !name.to_ascii_lowercase().ends_with(DISABLED);
            let base = format!("{}/{}", kind.folder(), base_of(&name));
            let info = meta.content.iter().find(|c| same(&base_of(&c.file), &base));
            items.push(ContentItem {
                kind,
                title: info.map(|c| c.title.clone()).filter(|t| !t.is_empty()).unwrap_or_else(|| base_of(&name)),
                enabled,
                locked: locked(&meta, &base),
                source: info.map(|c| c.source.clone().unwrap_or_else(|| "modrinth".into())),
                project_id: info.map(|c| c.project_id.clone()).filter(|p| !p.is_empty()),
                version_number: info.map(|c| c.version_number.clone()).filter(|v| !v.is_empty()),
                icon_url: info.and_then(|c| c.icon_url.clone()),
                size: md.len(),
                file: base,
            });
        }
        items.sort_by(|a, b| a.file.to_lowercase().cmp(&b.file.to_lowercase()).then(b.enabled.cmp(&a.enabled)));
        out.extend(items);
    }
    Ok(out)
}

fn item_of(store: &InstanceStore, folder: &str, base: &str) -> Result<ContentItem> {
    let items = list(store, folder)?;
    items.into_iter().find(|i| same(&i.file, base)).ok_or_else(|| invalid("Dosya bulunamadı."))
}

/// Açar/kapatır (`.disabled` eki). Zaten istenen durumdaysa değişiklik yok; iki kopya varsa hata (üzerine yazılmaz).
pub fn set_enabled(store: &InstanceStore, folder: &str, kind: Kind, file: &str, on: bool) -> Result<ContentItem> {
    let meta = writable(store, folder)?;
    let dir = store.path_of(folder);
    let base = checked_base(&dir, kind, file)?;
    if locked(&meta, &base) {
        return Err(invalid("Bu içerik paketten geliyor; açılıp kapatılamaz."));
    }
    let path_on = resolve_inside(&dir, &base).ok_or_else(|| invalid("Geçersiz dosya."))?;
    let path_off = path_with_disabled(&path_on);
    match (exists(&path_on), exists(&path_off)) {
        (false, false) => return Err(invalid("Dosya bulunamadı.")),
        (true, true) => return Err(invalid("Hem açık hem kapalı bir kopya var; birini silip yeniden dene.")),
        (true, false) if !on => rename(&path_on, &path_off)?,
        (false, true) if on => rename(&path_off, &path_on)?,
        _ => {}
    }
    item_of(store, folder, &base)
}

fn rename(from: &Path, to: &Path) -> Result<()> {
    make_writable(from);
    std::fs::rename(from, to).map_err(|e| Error::io(from, e))
}

/// Dosyayı (açık ve kapalı kopyasıyla) ve kaydını siler. Kilitli içerik silinmez.
pub fn remove(store: &InstanceStore, folder: &str, kind: Kind, file: &str) -> Result<()> {
    let mut meta = writable(store, folder)?;
    let dir = store.path_of(folder);
    let base = checked_base(&dir, kind, file)?;
    if locked(&meta, &base) {
        return Err(invalid("Bu içerik paketten geliyor; silinemez."));
    }
    let path_on = resolve_inside(&dir, &base).ok_or_else(|| invalid("Geçersiz dosya."))?;
    let path_off = path_with_disabled(&path_on);
    if !exists(&path_on) && !exists(&path_off) {
        return Err(invalid("Dosya bulunamadı."));
    }
    for p in [&path_on, &path_off] {
        if exists(p) {
            make_writable(p);
            std::fs::remove_file(p).map_err(|e| Error::io(p, e))?;
        }
    }
    meta.content.retain(|c| !same(&base_of(&c.file), &base));
    store.save(&meta)
}

fn file_sha1(path: &Path) -> Result<String> {
    use sha1::Digest;
    use std::io::Read;
    let mut f = std::fs::File::open(path).map_err(|e| Error::io(path, e))?;
    let mut h = sha1::Sha1::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf).map_err(|e| Error::io(path, e))?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex::encode(h.finalize()))
}

/// Bilgisayardaki `.jar` (mod) ya da `.zip` (kaynak paketi; `tab` shader ise shader) dosyasını instance'a kopyalar.
/// Aynı adlı dosya (açık ya da kapalı) varsa: içerik aynıysa o öğe döner, farklıysa hata; üzerine yazılmaz.
pub fn add_local(store: &InstanceStore, folder: &str, path: &Path, tab: Kind) -> Result<ContentItem> {
    let mut meta = writable(store, folder)?;
    let dir = store.path_of(folder);
    let name = path.file_name().and_then(|n| n.to_str()).ok_or_else(|| invalid("Geçersiz dosya adı."))?.to_string();
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    let kind = match ext.as_str() {
        "jar" => Kind::Mod,
        "zip" if tab == Kind::Shader => Kind::Shader,
        "zip" => Kind::ResourcePack,
        _ => return Err(invalid("Yalnız .jar (mod) ya da .zip (kaynak paketi, shader) eklenebilir.")),
    };
    if kind == Kind::Mod && meta.loader == "vanilla" {
        return Err(invalid("Vanilla instance'a mod kurulamaz; mod yükleyicili bir instance seçin."));
    }
    let md = std::fs::metadata(path).map_err(|e| Error::io(path, e))?;
    if !md.is_file() {
        return Err(invalid("Seçilen bir dosya değil."));
    }
    {
        let f = std::fs::File::open(path).map_err(|e| Error::io(path, e))?;
        let mut z = zip::ZipArchive::new(std::io::BufReader::new(f)).map_err(|_| invalid(format!("{name} geçerli bir zip/jar dosyası değil.")))?;
        crate::fsutil::zip_guard(&mut z, crate::fsutil::ZIP_MAX_BYTES)?;
    }
    let base = checked_base(&dir, kind, &format!("{}/{name}", kind.folder()))?;
    let target = resolve_inside(&dir, &base).ok_or_else(|| invalid("Geçersiz dosya adı."))?;
    let existing: Vec<PathBuf> = [target.clone(), path_with_disabled(&target)].into_iter().filter(|p| exists(p)).collect();
    if !existing.is_empty() {
        let mine = file_sha1(path)?;
        for p in &existing {
            if file_sha1(p).is_ok_and(|h| h == mine) {
                return item_of(store, folder, &base);
            }
        }
        return Err(invalid(format!("{name} zaten var ve içeriği farklı; önce eskisini sil.")));
    }
    let folder_dir = dir.join(kind.folder());
    std::fs::create_dir_all(&folder_dir).map_err(|e| Error::io(&folder_dir, e))?;
    let part = {
        let mut s = target.as_os_str().to_owned();
        s.push(".part");
        PathBuf::from(s)
    };
    let placed = std::fs::copy(path, &part).map_err(|e| Error::io(&part, e)).and_then(|_| std::fs::rename(&part, &target).map_err(|e| Error::io(&target, e)));
    if let Err(e) = placed {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    meta.content.retain(|c| !same(&base_of(&c.file), &base));
    meta.content.push(InstalledContent {
        source: Some(LOCAL.into()),
        title: name.rsplit_once('.').map_or(name.clone(), |(s, _)| s.to_string()),
        r#type: kind.type_name().into(),
        file: base.clone(),
        ..Default::default()
    });
    store.save(&meta)?;
    item_of(store, folder, &base)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn zip_bytes(tag: &str) -> Vec<u8> {
        let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        w.start_file("pack.mcmeta", zip::write::SimpleFileOptions::default()).unwrap();
        w.write_all(tag.as_bytes()).unwrap();
        w.finish().unwrap().into_inner()
    }

    struct Env {
        _tmp: tempfile::TempDir,
        store: InstanceStore,
        src: PathBuf,
    }

    impl Env {
        fn new() -> Self {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path().join("instances");
            std::fs::create_dir_all(&root).unwrap();
            let src = tmp.path().join("kaynak");
            std::fs::create_dir_all(&src).unwrap();
            Env { store: InstanceStore::new(&root), _tmp: tmp, src }
        }

        fn inst(&self, loader: &str) -> InstanceMeta {
            let lv = (loader != "vanilla").then_some("1.0");
            self.store.create("Deneme", "1.21.1", loader, lv).unwrap()
        }

        fn put(&self, folder: &str, rel: &str, body: &[u8]) {
            let p = self.store.path_of(folder).join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, body).unwrap();
        }

        fn has(&self, folder: &str, rel: &str) -> bool {
            self.store.path_of(folder).join(rel).exists()
        }

        fn source_file(&self, name: &str, body: &[u8]) -> PathBuf {
            let p = self.src.join(name);
            std::fs::write(&p, body).unwrap();
            p
        }

        fn record(&self, folder: &str, file: &str, title: &str, from_pack: bool) {
            let mut m = self.store.get(folder).unwrap();
            m.content.push(InstalledContent {
                source: Some("curseforge".into()),
                project_id: "10".into(),
                version_id: "100".into(),
                title: title.into(),
                version_number: "1.0".into(),
                file: file.into(),
                from_pack,
                ..Default::default()
            });
            self.store.save(&m).unwrap();
        }
    }

    #[test]
    fn list_merges_records_with_untracked_and_disabled_files() {
        let e = Env::new();
        let m = e.inst("fabric");
        e.put(&m.folder, "mods/b-mod.jar.disabled", b"bb");
        e.put(&m.folder, "mods/a-mod.jar", b"aaaa");
        e.put(&m.folder, "mods/yarim.jar.part", b"x");
        e.put(&m.folder, "mods/altklasor/c.jar", b"x");
        e.put(&m.folder, "resourcepacks/r.zip", b"r");
        e.put(&m.folder, "shaderpacks/s.zip", b"s");
        e.put(&m.folder, "config/x.toml", b"x");
        e.record(&m.folder, "mods/b-mod.jar", "B Mod", false);
        let items = list(&e.store, &m.folder).unwrap();
        let view: Vec<(Kind, &str, &str, bool, Option<&str>, u64)> =
            items.iter().map(|i| (i.kind, i.file.as_str(), i.title.as_str(), i.enabled, i.source.as_deref(), i.size)).collect();
        assert_eq!(
            view,
            [
                (Kind::Mod, "mods/a-mod.jar", "a-mod.jar", true, None, 4),
                (Kind::Mod, "mods/b-mod.jar", "B Mod", false, Some("curseforge"), 2),
                (Kind::ResourcePack, "resourcepacks/r.zip", "r.zip", true, None, 1),
                (Kind::Shader, "shaderpacks/s.zip", "s.zip", true, None, 1),
            ]
        );
        assert!(items.iter().all(|i| !i.locked));
        assert_eq!(items[1].project_id.as_deref(), Some("10"));
        assert!(list(&e.store, "yok").is_err());
    }

    #[test]
    fn enable_disable_round_trip_keeps_one_copy() {
        let e = Env::new();
        let m = e.inst("fabric");
        e.put(&m.folder, "mods/a.jar", b"a");
        e.record(&m.folder, "mods/a.jar", "A", false);
        let off = set_enabled(&e.store, &m.folder, Kind::Mod, "mods/a.jar", false).unwrap();
        assert!(!off.enabled && off.file == "mods/a.jar" && off.title == "A");
        assert!(!e.has(&m.folder, "mods/a.jar") && e.has(&m.folder, "mods/a.jar.disabled"));
        // Zaten kapalı: değişiklik yok
        set_enabled(&e.store, &m.folder, Kind::Mod, "mods/a.jar", false).unwrap();
        // `.disabled` ekli ad da kabul edilir
        let on = set_enabled(&e.store, &m.folder, Kind::Mod, "mods/a.jar.disabled", true).unwrap();
        assert!(on.enabled);
        assert!(e.has(&m.folder, "mods/a.jar") && !e.has(&m.folder, "mods/a.jar.disabled"));
        // Dosya yok
        assert!(set_enabled(&e.store, &m.folder, Kind::Mod, "mods/yok.jar", false).is_err());
        // İki kopya varsa üzerine yazılmaz
        e.put(&m.folder, "mods/a.jar.disabled", b"eski");
        assert!(set_enabled(&e.store, &m.folder, Kind::Mod, "mods/a.jar", false).is_err());
        assert!(set_enabled(&e.store, &m.folder, Kind::Mod, "mods/a.jar", true).is_err());
        assert_eq!(std::fs::read(e.store.path_of(&m.folder).join("mods/a.jar")).unwrap(), b"a");
        assert_eq!(std::fs::read(e.store.path_of(&m.folder).join("mods/a.jar.disabled")).unwrap(), b"eski");
    }

    #[test]
    fn unsafe_file_names_are_rejected_everywhere() {
        let e = Env::new();
        let m = e.inst("fabric");
        e.put(&m.folder, "mods/a.jar", b"a");
        e.put(&m.folder, "config/a.jar", b"c");
        for bad in ["mods/../instance.json", "../mods/a.jar", "mods/alt/a.jar", "config/a.jar", "mods", "", "/etc/passwd", "mods\\..\\config\\a.jar", "resourcepacks/a.jar"] {
            assert!(set_enabled(&e.store, &m.folder, Kind::Mod, bad, false).is_err(), "{bad:?}");
            assert!(remove(&e.store, &m.folder, Kind::Mod, bad).is_err(), "{bad:?}");
        }
        assert!(e.has(&m.folder, "mods/a.jar") && e.has(&m.folder, "config/a.jar") && e.has(&m.folder, "instance.json"));
    }

    #[test]
    fn remove_deletes_file_disabled_copy_and_record() {
        let e = Env::new();
        let m = e.inst("fabric");
        e.put(&m.folder, "mods/a.jar.disabled", b"a");
        e.put(&m.folder, "mods/b.jar", b"b");
        e.record(&m.folder, "mods/a.jar", "A", false);
        e.record(&m.folder, "mods/b.jar", "B", false);
        remove(&e.store, &m.folder, Kind::Mod, "mods/a.jar").unwrap();
        assert!(!e.has(&m.folder, "mods/a.jar.disabled"));
        let left = e.store.get(&m.folder).unwrap();
        assert_eq!(left.content.iter().map(|c| c.file.as_str()).collect::<Vec<_>>(), ["mods/b.jar"], "yalnız kendi kaydı gider");
        // `.disabled` ekiyle verilen ad da çalışır; kayıtsız dosya da silinir
        e.put(&m.folder, "shaderpacks/s.zip.disabled", b"s");
        remove(&e.store, &m.folder, Kind::Shader, "shaderpacks/s.zip.disabled").unwrap();
        assert!(!e.has(&m.folder, "shaderpacks/s.zip.disabled"));
        // Olmayan dosya hata
        assert!(remove(&e.store, &m.folder, Kind::Mod, "mods/yok.jar").is_err());
    }

    #[test]
    fn pack_content_is_locked_in_core_too() {
        let e = Env::new();
        let mut m = e.inst("forge");
        e.put(&m.folder, "mods/paket.jar", b"p");
        e.put(&m.folder, "mods/ekstra.jar", b"e");
        e.put(&m.folder, "mods/benim.jar", b"b");
        e.record(&m.folder, "mods/paket.jar", "Paket Modu", true);
        e.record(&m.folder, "mods/benim.jar", "Benim", false);
        m = e.store.get(&m.folder).unwrap();
        m.pack_files = Some(vec!["mods/ekstra.jar".into(), "config/x.toml".into()]);
        e.store.save(&m).unwrap();
        let items = list(&e.store, &m.folder).unwrap();
        let locked: Vec<(&str, bool)> = items.iter().map(|i| (i.file.as_str(), i.locked)).collect();
        assert_eq!(locked, [("mods/benim.jar", false), ("mods/ekstra.jar", true), ("mods/paket.jar", true)]);
        for f in ["mods/paket.jar", "mods/ekstra.jar"] {
            assert!(set_enabled(&e.store, &m.folder, Kind::Mod, f, false).is_err(), "{f}");
            assert!(remove(&e.store, &m.folder, Kind::Mod, f).is_err(), "{f}");
            assert!(e.has(&m.folder, f));
        }
        // Kapalı hâli de kilitli
        assert!(remove(&e.store, &m.folder, Kind::Mod, "mods/paket.jar.disabled").is_err());
        // Kullanıcının eklediği serbest
        set_enabled(&e.store, &m.folder, Kind::Mod, "mods/benim.jar", false).unwrap();
        remove(&e.store, &m.folder, Kind::Mod, "mods/benim.jar").unwrap();
        assert!(!e.has(&m.folder, "mods/benim.jar.disabled"));
        // Kilitli dosya kapalıysa listede kapalı ve kilitli görünür
        e.put(&m.folder, "mods/paket2.jar.disabled", b"x");
        let mut m2 = e.store.get(&m.folder).unwrap();
        m2.pack_files.as_mut().unwrap().push("mods/paket2.jar".into());
        e.store.save(&m2).unwrap();
        let it = list(&e.store, &m.folder).unwrap().into_iter().find(|i| i.file == "mods/paket2.jar").unwrap();
        assert!(it.locked && !it.enabled);
    }

    #[test]
    fn vulu_packs_instance_is_read_only() {
        let e = Env::new();
        let mut m = e.inst("fabric");
        m.shared_pack_id = Some("p1".into());
        e.store.save(&m).unwrap();
        e.put(&m.folder, "mods/a.jar", b"a");
        let items = list(&e.store, &m.folder).unwrap();
        assert!(items.len() == 1 && items[0].locked);
        assert!(set_enabled(&e.store, &m.folder, Kind::Mod, "mods/a.jar", false).is_err());
        assert!(remove(&e.store, &m.folder, Kind::Mod, "mods/a.jar").is_err());
        let src = e.source_file("yeni.jar", &zip_bytes("y"));
        assert!(add_local(&e.store, &m.folder, &src, Kind::Mod).is_err());
        assert!(e.has(&m.folder, "mods/a.jar") && !e.has(&m.folder, "mods/yeni.jar"));
    }

    #[test]
    fn add_local_routes_by_extension_and_tab_and_records_source() {
        let e = Env::new();
        let m = e.inst("fabric");
        let jar = e.source_file("kendi-mod.jar", &zip_bytes("jar"));
        let zip = e.source_file("doku.zip", &zip_bytes("zip"));
        let shader = e.source_file("golge.zip", &zip_bytes("shader"));
        let a = add_local(&e.store, &m.folder, &jar, Kind::Mod).unwrap();
        let b = add_local(&e.store, &m.folder, &zip, Kind::ResourcePack).unwrap();
        let c = add_local(&e.store, &m.folder, &shader, Kind::Shader).unwrap();
        assert_eq!((a.kind, a.file.as_str()), (Kind::Mod, "mods/kendi-mod.jar"));
        assert_eq!((b.kind, b.file.as_str()), (Kind::ResourcePack, "resourcepacks/doku.zip"));
        assert_eq!((c.kind, c.file.as_str()), (Kind::Shader, "shaderpacks/golge.zip"));
        assert!(a.enabled && !a.locked && a.source.as_deref() == Some(LOCAL));
        // jar hangi sekmede seçilirse seçilsin mod, zip mod sekmesinde kaynak paketi
        let jar2 = e.source_file("baska.jar", &zip_bytes("j2"));
        assert_eq!(add_local(&e.store, &m.folder, &jar2, Kind::Shader).unwrap().kind, Kind::Mod);
        let zip2 = e.source_file("baska.zip", &zip_bytes("z2"));
        assert_eq!(add_local(&e.store, &m.folder, &zip2, Kind::Mod).unwrap().kind, Kind::ResourcePack);
        let meta = e.store.get(&m.folder).unwrap();
        assert_eq!(meta.content.len(), 5);
        let rec = meta.content.iter().find(|c| c.file == "mods/kendi-mod.jar").unwrap();
        assert_eq!((rec.source.as_deref(), rec.r#type.as_str(), rec.from_pack, rec.title.as_str()), (Some("local"), "mod", false, "kendi-mod"));
        assert_eq!(std::fs::read(e.store.path_of(&m.folder).join("mods/kendi-mod.jar")).unwrap(), zip_bytes("jar"));
        assert_eq!(list(&e.store, &m.folder).unwrap().len(), 5);
        assert!(!std::fs::read_dir(e.store.path_of(&m.folder).join("mods")).unwrap().flatten().any(|f| f.file_name().to_string_lossy().contains(".part")));
    }

    #[test]
    fn add_local_refuses_bad_input() {
        let e = Env::new();
        let m = e.inst("fabric");
        let txt = e.source_file("not.txt", b"x");
        let fake = e.source_file("sahte.jar", b"zip degil");
        let con = e.source_file("con.jar", &zip_bytes("c"));
        assert!(add_local(&e.store, &m.folder, &txt, Kind::Mod).is_err());
        assert!(add_local(&e.store, &m.folder, &fake, Kind::Mod).is_err(), "zip olmayan jar");
        assert!(add_local(&e.store, &m.folder, &con, Kind::Mod).is_err(), "Windows aygıt adı");
        assert!(add_local(&e.store, &m.folder, &e.src.join("yok.jar"), Kind::Mod).is_err());
        assert!(add_local(&e.store, &m.folder, &e.src, Kind::Mod).is_err(), "klasör");
        assert!(list(&e.store, &m.folder).unwrap().is_empty());
        // vanilla'ya mod kurulmaz, kaynak paketi kurulur
        let v = e.store.create("Duz", "1.21.1", "vanilla", None).unwrap();
        let jar = e.source_file("a.jar", &zip_bytes("a"));
        let err = add_local(&e.store, &v.folder, &jar, Kind::Mod).unwrap_err();
        assert!(err.to_string().contains("Vanilla"), "{err}");
        let zip = e.source_file("a.zip", &zip_bytes("a"));
        add_local(&e.store, &v.folder, &zip, Kind::ResourcePack).unwrap();
    }

    #[test]
    fn add_local_never_overwrites_an_existing_file() {
        let e = Env::new();
        let m = e.inst("fabric");
        let first = e.source_file("a.jar", &zip_bytes("bir"));
        add_local(&e.store, &m.folder, &first, Kind::Mod).unwrap();
        // Aynı içerik: aynı öğe sayılır, ikinci kayıt yok
        let again = add_local(&e.store, &m.folder, &first, Kind::Mod).unwrap();
        assert_eq!(again.file, "mods/a.jar");
        assert_eq!(e.store.get(&m.folder).unwrap().content.len(), 1);
        // Farklı içerik aynı ad: açık hata, dosya değişmez
        let other_dir = e.src.join("baska");
        std::fs::create_dir_all(&other_dir).unwrap();
        let other = other_dir.join("a.jar");
        std::fs::write(&other, zip_bytes("iki")).unwrap();
        let err = add_local(&e.store, &m.folder, &other, Kind::Mod).unwrap_err();
        assert!(err.to_string().contains("a.jar"), "{err}");
        assert_eq!(std::fs::read(e.store.path_of(&m.folder).join("mods/a.jar")).unwrap(), zip_bytes("bir"));
        // Kapalı kopya varken: ikinci (açık) kopya oluşmaz
        set_enabled(&e.store, &m.folder, Kind::Mod, "mods/a.jar", false).unwrap();
        let same = add_local(&e.store, &m.folder, &first, Kind::Mod).unwrap();
        assert!(!same.enabled, "kapalı kopya aynı içerik sayılır");
        assert!(!e.has(&m.folder, "mods/a.jar") && e.has(&m.folder, "mods/a.jar.disabled"));
        assert!(add_local(&e.store, &m.folder, &other, Kind::Mod).is_err());
        assert!(!e.has(&m.folder, "mods/a.jar"));
        // Kayıtsız (elle atılmış) dosya da korunur
        e.put(&m.folder, "mods/elle.jar", b"elle");
        let elle = e.source_file("elle.jar", &zip_bytes("e"));
        assert!(add_local(&e.store, &m.folder, &elle, Kind::Mod).is_err());
        assert_eq!(std::fs::read(e.store.path_of(&m.folder).join("mods/elle.jar")).unwrap(), b"elle");
    }
}
