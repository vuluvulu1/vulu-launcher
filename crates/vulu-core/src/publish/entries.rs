//! Paylaşılabilir girdiler (C# `ShareInfoAsync`, `SharedFiles`, `NeverShared`, `SharedByDefault`).

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::instances::InstanceMeta;

/// Hiç paylaşılmayan, oyunun ürettiği ya da kişisel girdiler (listede de gösterilmez).
pub const NEVER_SHARED: [&str; 20] = [
    "instance.json",
    "saves",
    "logs",
    "crash-reports",
    "screenshots",
    "natives",
    "libraries",
    "versions",
    "assets",
    "downloads",
    "debug",
    ".fabric",
    ".mixin.out",
    ".cache",
    ".update",
    "local",
    "command_history.txt",
    "usercache.json",
    "usernamecache.json",
    "realms_persistence.json",
];

/// Paylaşılmayan launcher dosyaları (paket ve kurulum izleri).
/// Launcher'ın instance içindeki yedekleri de (mod güncelleme yedekleri, sürüm değişimi ayar yedekleri; options.txt kopyası
/// içerir) paylaşılmaz.
const NEVER_SHARED_FILES: [&str; 4] = [
    crate::pack_options::APPLIED_KEYS_FILE,
    crate::instances::INSTALLING_MARKER,
    crate::content::BACKUP_DIR,
    crate::cf_modpack::CONFIG_BACKUP_DIR,
];

/// Varsayılan işaretli girdiler: modpack'i oluşturan klasörler (görev kitabı config ve kubejs'te).
pub const SHARED_BY_DEFAULT: [&str; 12] = [
    "config",
    "kubejs",
    "defaultconfigs",
    "mods",
    "resourcepacks",
    "shaderpacks",
    "fancymenu_data",
    "global_packs",
    "global_data",
    "openloader",
    "datapacks",
    "optionsshaders.txt",
];

/// Bağlantı olarak paylaşılabilecek içerik klasörleri ve türleri.
pub const CONTENT_FOLDERS: [(&str, &str); 3] = [("mods", "mod"), ("resourcepacks", "resourcepack"), ("shaderpacks", "shader")];

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub path: String,
    pub is_dir: bool,
    pub files: usize,
    pub size: u64,
    pub default_on: bool,
    pub note: Option<&'static str>,
}

pub fn never_shared(name: &str) -> bool {
    NEVER_SHARED.iter().chain(NEVER_SHARED_FILES.iter()).any(|n| n.eq_ignore_ascii_case(name))
}

pub fn shared_by_default(name: &str) -> bool {
    SHARED_BY_DEFAULT.iter().any(|n| n.eq_ignore_ascii_case(name))
}

fn note(name: &str) -> Option<&'static str> {
    match name.to_ascii_lowercase().as_str() {
        "resourcepacks" => Some("İndirilenler kutu kapalı da olsa bağlantı olur · açık olanlar kuranlarda da açık gelir"),
        "shaderpacks" => Some("İndirilenler kutu kapalı da olsa bağlantı olur · seçili shader config/ ile gider"),
        "options.txt" => Some("Kişisel ayarlar; genelde paylaşılmaz · tuş atamaları zaten pakete ayrıca girer"),
        "mods" => Some("İndirilenler kutu kapalı da olsa bağlantı olur"),
        _ => None,
    }
}

/// Paylaşma listesi için anahtar: Windows'ta büyük/küçük harf duyarsız (C# OrdinalIgnoreCase).
pub(crate) fn key(relative: &str) -> String {
    let r = relative.replace('\\', "/");
    if cfg!(windows) { r.to_ascii_lowercase() } else { r }
}

/// Sürüm kimliği bilinen (bağlantı olarak paylaşılabilecek) içeriklerin dosyaları.
pub(crate) fn tracked(meta: &InstanceMeta) -> HashSet<String> {
    meta.content.iter().filter(|c| !c.version_id.is_empty()).map(|c| key(&c.file)).collect()
}

/// Üst düzey girdi adı geçerli mi: tek parça, instance içinde, hiç paylaşılmayanlardan değil.
pub fn valid_include(dir: &Path, name: &str) -> bool {
    !name.contains(['/', '\\']) && !never_shared(name) && crate::fsutil::resolve_inside(dir, name).is_some()
}

/// Bir üst düzey girdinin pakete girecek dosyaları. Bağlantı olarak gidenler (`linked`), yarım indirmeler (`.part`)
/// ve kapatılmış modlar (`.disabled`) girmez. Sembolik bağlar izlenmez (instance dışına çıkıp dosya taşımasın).
pub(crate) fn shared_files(dir: &Path, entry: &str, linked: &HashSet<String>) -> Vec<PathBuf> {
    let Some(path) = crate::fsutil::resolve_inside(dir, entry) else { return vec![] };
    let Ok(md) = std::fs::symlink_metadata(&path) else { return vec![] };
    if md.is_file() {
        return vec![path];
    }
    let mut out = vec![];
    if md.is_dir() {
        walk(dir, &path, linked, &mut out);
    }
    out.sort();
    out
}

fn walk(root: &Path, dir: &Path, linked: &HashSet<String>, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let Ok(ft) = e.file_type() else { continue };
        let p = e.path();
        if ft.is_dir() {
            walk(root, &p, linked, out);
        } else if ft.is_file() {
            let name = e.file_name().to_string_lossy().to_ascii_lowercase();
            if name.ends_with(".part") || name.ends_with(".disabled") {
                continue;
            }
            if linked.contains(&key(&relative(root, &p))) {
                continue;
            }
            out.push(p);
        }
    }
}

/// `root`'a göre `/` ayraçlı yol.
pub(crate) fn relative(root: &Path, p: &Path) -> String {
    p.strip_prefix(root)
        .unwrap_or(p)
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

/// Paylaş ekranının girdileri: klasörler önce, sonra dosyalar; boş olanlar gösterilmez.
pub fn entries(dir: &Path, meta: &InstanceMeta) -> Vec<Entry> {
    let linked = tracked(meta);
    let Ok(rd) = std::fs::read_dir(dir) else { return vec![] };
    let mut out: Vec<Entry> = rd
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_str()?.to_string();
            let ft = e.file_type().ok()?;
            if never_shared(&name) || ft.is_symlink() || !valid_include(dir, &name) {
                return None;
            }
            let files = shared_files(dir, &name, &linked);
            if files.is_empty() {
                return None;
            }
            let size = files.iter().filter_map(|f| std::fs::metadata(f).ok()).map(|m| m.len()).sum();
            Some(Entry { is_dir: ft.is_dir(), files: files.len(), size, default_on: shared_by_default(&name), note: note(&name), path: name })
        })
        .collect();
    out.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.path.cmp(&b.path)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::instances::InstalledContent;

    fn put(p: &Path, body: &[u8]) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, body).unwrap();
    }

    #[test]
    fn lists_shareable_entries_without_linked_disabled_or_personal_files() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        put(&r.join("mods/a.jar"), b"aaaa");
        put(&r.join("mods/b.jar"), b"bb");
        put(&r.join("mods/c.jar.disabled"), b"c");
        put(&r.join("mods/d.jar.part"), b"d");
        put(&r.join("config/x/y.toml"), b"yy");
        put(&r.join("saves/w/level.dat"), b"l");
        put(&r.join("options.txt"), b"o");
        put(&r.join("instance.json"), b"{}");
        put(&r.join("vulu-pack-keys.json"), b"{}");
        put(&r.join("logs/latest.log"), b"l");
        std::fs::create_dir_all(r.join("emptydir")).unwrap();
        let meta = InstanceMeta {
            content: vec![InstalledContent { version_id: "5".into(), file: "mods/a.jar".into(), ..Default::default() }],
            ..Default::default()
        };
        let e = entries(r, &meta);
        let names: Vec<_> = e.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(names, ["config", "mods", "options.txt"]);
        let mods = &e[1];
        assert_eq!((mods.files, mods.size, mods.default_on), (1, 2, true));
        assert!(!e[2].default_on && e[2].note.is_some());
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_are_not_followed() {
        let d = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        put(&outside.path().join("secret.txt"), b"s");
        put(&d.path().join("config/a.toml"), b"a");
        std::os::unix::fs::symlink(outside.path(), d.path().join("config/link")).unwrap();
        std::os::unix::fs::symlink(outside.path().join("secret.txt"), d.path().join("top.txt")).unwrap();
        let files = shared_files(d.path(), "config", &HashSet::new());
        assert_eq!(files, [d.path().join("config/a.toml")]);
        assert!(shared_files(d.path(), "top.txt", &HashSet::new()).is_empty());
        assert!(entries(d.path(), &InstanceMeta::default()).iter().all(|e| e.path != "top.txt"));
    }

    #[test]
    fn include_names_are_single_safe_parts() {
        let d = Path::new("/i");
        assert!(valid_include(d, "config") && valid_include(d, "options.txt"));
        for bad in ["saves", "SAVES", "../x", "a/b", "a\\b", "", "instance.json", "vulu-pack-keys.json"] {
            assert!(!valid_include(d, bad), "{bad}");
        }
    }
}
