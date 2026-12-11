//! Kurulum yeri denetimi: engelleyenler ve uyaranlar.
use std::path::{Path, PathBuf};

/// Gereken en az boş alan (1 GiB).
pub const MIN_FREE: u64 = 1_073_741_824;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Issue {
    /// Yol boş ya da göreli (mutlak bir klasör gerekir).
    NotAbsolute,
    /// Klasöre yazılamıyor.
    NotWritable,
    /// Yönetici izni gerektiren sistem klasörü (Windows).
    NeedsAdmin,
    /// Boş alan yetersiz.
    LowSpace { free: u64 },
    /// İçinde başka dosyalar olan, vulu kurulumu olmayan klasör.
    NotEmpty,
    /// Eşitlenen klasör (OneDrive, Dropbox, ...); ad bileşenin kendisi.
    Synced(String),
    /// Ağ sürücüsü.
    Network,
    /// Yolda ASCII dışı karakter var.
    NonAscii,
    /// Yolda boşluk var.
    Spaces,
    /// Yol çok uzun (Windows).
    LongPath,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct PlaceReport {
    pub blockers: Vec<Issue>,
    pub warnings: Vec<Issue>,
}

/// Dış dünya sorguları; testlerde değiştirilebilir.
pub trait Probe {
    /// `dir` (var olan klasör) için kullanılabilir bayt.
    fn free_space(&self, dir: &Path) -> Option<u64>;
    fn env(&self, name: &str) -> Option<String>;
    /// Windows: yol ağ sürücüsünde mi.
    fn is_remote(&self, dir: &Path) -> bool;
}

pub struct RealProbe;

impl Probe for RealProbe {
    fn free_space(&self, dir: &Path) -> Option<u64> {
        free_space(dir)
    }
    fn env(&self, name: &str) -> Option<String> {
        std::env::var(name).ok()
    }
    fn is_remote(&self, dir: &Path) -> bool {
        is_remote(dir)
    }
}

#[cfg(unix)]
fn free_space(dir: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(dir.as_os_str().as_bytes()).ok()?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `c` geçerli NUL sonlu dizge, `st` yazılabilir.
    if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
        return None;
    }
    Some((st.f_bavail as u64).saturating_mul(st.f_frsize as u64))
}

#[cfg(windows)]
fn wide(p: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    p.as_os_str().encode_wide().chain(Some(0)).collect()
}

#[cfg(windows)]
fn free_space(dir: &Path) -> Option<u64> {
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let w = wide(dir);
    let mut avail = 0u64;
    // SAFETY: `w` NUL sonlu, çıktı işaretçisi geçerli, diğerleri isteğe bağlı (null).
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            w.as_ptr(),
            &mut avail,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    (ok != 0).then_some(avail)
}

#[cfg(windows)]
fn is_remote(dir: &Path) -> bool {
    use std::path::Component;
    use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
    const DRIVE_REMOTE: u32 = 4; // Win32 sabiti (bu özellikte dışa verilmiyor)
    let Some(Component::Prefix(p)) = dir.components().next() else {
        return false;
    };
    let mut root = p.as_os_str().to_os_string();
    root.push("\\");
    let w = wide(Path::new(&root));
    // SAFETY: `w` NUL sonlu.
    unsafe { GetDriveTypeW(w.as_ptr()) == DRIVE_REMOTE }
}

#[cfg(not(windows))]
fn is_remote(_dir: &Path) -> bool {
    false // Linux'ta ağ sürücüsü algılanmaz
}

/// `dir` varsa kendisi, yoksa var olan en yakın üst klasörü.
fn existing_ancestor(dir: &Path) -> Option<PathBuf> {
    dir.ancestors().find(|a| a.is_dir()).map(Path::to_path_buf)
}

fn writable(dir: &Path) -> bool {
    let name = format!(".vulu-yazma-denemesi-{}-{:x}", std::process::id(), nanos());
    let probe = dir.join(name);
    match std::fs::File::create(&probe) {
        Ok(_) => {
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

fn nanos() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

fn norm(s: &str) -> String {
    s.replace('/', "\\").trim_end_matches('\\').to_lowercase()
}

fn under(path: &str, base: &str) -> bool {
    let (p, b) = (norm(path), norm(base));
    !b.is_empty() && (p == b || p.starts_with(&format!("{b}\\")))
}

pub fn check(dir: &Path) -> PlaceReport {
    check_with(dir, &RealProbe)
}

/// Başındaki `~` ev klasörüne açılır (`~` ve `~/yol`); başka yola dokunulmaz. Ev bilinmiyorsa olduğu gibi kalır.
pub fn expand_tilde(path: &str, home: Option<&Path>) -> PathBuf {
    let p = path.trim();
    if let Some(h) = home {
        if p == "~" {
            return h.to_path_buf();
        }
        if let Some(rest) = p.strip_prefix("~/").or_else(|| p.strip_prefix("~\\")) {
            return h.join(rest);
        }
    }
    PathBuf::from(p)
}

/// Klasörde vulu'nun kendi dosyalarından başka bir şey var mı (yarım kalmış kurulum "dolu" sayılmaz).
fn has_foreign_files(dir: &Path) -> bool {
    let own: Vec<std::ffi::OsString> = crate::install::own_files(dir)
        .iter()
        .filter_map(|p| p.file_name().map(|n| n.to_os_string()))
        .collect();
    std::fs::read_dir(dir).is_ok_and(|d| d.flatten().any(|e| !own.contains(&e.file_name())))
}

pub fn check_with(dir: &Path, probe: &dyn Probe) -> PlaceReport {
    let mut r = PlaceReport::default();
    if dir.as_os_str().is_empty() || !dir.is_absolute() {
        // boş/göreli yolda yazılabilirlik ve boş alan anlamsız (çalışma klasörüne bakardı)
        r.blockers.push(Issue::NotAbsolute);
        return r;
    }
    let text = dir.to_string_lossy().to_string();

    // Engelleyenler
    if let Some(real) = existing_ancestor(dir) {
        if !writable(&real) {
            r.blockers.push(Issue::NotWritable);
        }
        if let Some(free) = probe.free_space(&real)
            && free < MIN_FREE
        {
            r.blockers.push(Issue::LowSpace { free });
        }
    }
    if cfg!(windows) {
        let admin = [
            "ProgramFiles",
            "ProgramFiles(x86)",
            "ProgramW6432",
            "SystemRoot",
        ]
        .iter()
        .filter_map(|n| probe.env(n))
        .any(|b| under(&text, &b));
        if admin {
            r.blockers.push(Issue::NeedsAdmin);
        }
    }
    if dir.is_dir() && !dir.join("install.json").exists() && has_foreign_files(dir) {
        r.blockers.push(Issue::NotEmpty);
    }

    // Uyaranlar
    const SYNCED: [&str; 5] = ["onedrive", "dropbox", "google drive", "iclouddrive", "icloud drive"];
    let synced = dir.components().find_map(|c| {
        let n = c.as_os_str().to_string_lossy();
        SYNCED
            .iter()
            .any(|s| n.to_lowercase() == *s)
            .then(|| n.to_string())
    });
    if let Some(n) = synced {
        r.warnings.push(Issue::Synced(n));
    } else if cfg!(windows)
        && let Some(od) = probe.env("OneDrive")
        && under(&text, &od)
    {
        r.warnings.push(Issue::Synced("OneDrive".into()));
    }
    let remote = cfg!(windows)
        && (text.starts_with("\\\\")
            || existing_ancestor(dir).is_some_and(|a| probe.is_remote(&a)));
    if remote {
        r.warnings.push(Issue::Network);
    }
    if !text.is_ascii() {
        r.warnings.push(Issue::NonAscii);
    }
    if text.contains(' ') {
        r.warnings.push(Issue::Spaces);
    }
    if cfg!(windows) && text.chars().count() > 200 {
        r.warnings.push(Issue::LongPath);
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    struct Fake {
        free: u64,
        env: HashMap<&'static str, String>,
    }
    impl Probe for Fake {
        fn free_space(&self, _: &Path) -> Option<u64> {
            Some(self.free)
        }
        fn env(&self, n: &str) -> Option<String> {
            self.env.get(n).cloned()
        }
        fn is_remote(&self, _: &Path) -> bool {
            false
        }
    }
    fn plenty() -> Fake {
        Fake {
            free: 10 * MIN_FREE,
            env: HashMap::new(),
        }
    }

    #[test]
    fn blocks_non_empty_foreign_dir() {
        let t = tempfile::tempdir().unwrap();
        std::fs::write(t.path().join("baska.txt"), "x").unwrap();
        let r = check_with(t.path(), &plenty());
        assert!(r.blockers.contains(&Issue::NotEmpty));
    }

    #[test]
    fn allows_existing_vulu_install() {
        let t = tempfile::tempdir().unwrap();
        std::fs::write(t.path().join("install.json"), "{}").unwrap();
        std::fs::write(t.path().join("vulu"), "x").unwrap();
        let r = check_with(t.path(), &plenty());
        assert!(r.blockers.is_empty(), "{:?}", r.blockers);
    }

    #[test]
    fn own_files_only_dir_is_not_non_empty() {
        let t = tempfile::tempdir().unwrap();
        // yarım kalmış kurulum: exe + yarım kopya + güncelleme artıkları, install.json yok
        for p in crate::install::own_files(t.path()) {
            if p.file_name().is_some_and(|n| n != "install.json") {
                std::fs::write(&p, "x").unwrap();
            }
        }
        let r = check_with(t.path(), &plenty());
        assert!(!r.blockers.contains(&Issue::NotEmpty), "{:?}", r.blockers);
        // yanında yabancı dosya varsa yine engeller
        std::fs::write(t.path().join("belgem.txt"), "x").unwrap();
        assert!(check_with(t.path(), &plenty()).blockers.contains(&Issue::NotEmpty));
    }

    #[test]
    fn empty_or_relative_path_blocks() {
        for bad in ["", "goreli/yol", "~/vulu", "."] {
            let r = check_with(Path::new(bad), &plenty());
            assert_eq!(r.blockers, vec![Issue::NotAbsolute], "{bad:?}");
        }
    }

    #[test]
    fn tilde_expands_to_home() {
        let h = Path::new("/home/ali");
        assert_eq!(expand_tilde("~", Some(h)), h);
        assert_eq!(expand_tilde(" ~/oyun/vulu ", Some(h)), h.join("oyun/vulu"));
        assert_eq!(expand_tilde("~ali/x", Some(h)), Path::new("~ali/x"));
        assert_eq!(expand_tilde("/mutlak", Some(h)), Path::new("/mutlak"));
        assert_eq!(expand_tilde("~/x", None), Path::new("~/x"));
    }

    #[test]
    fn warns_icloud_drive_folder() {
        let t = tempfile::tempdir().unwrap();
        let r = check_with(&t.path().join("iCloudDrive").join("vulu"), &plenty());
        assert_eq!(r.warnings, vec![Issue::Synced("iCloudDrive".into())]);
    }

    #[test]
    fn allows_empty_and_missing_dir() {
        let t = tempfile::tempdir().unwrap();
        assert!(check_with(t.path(), &plenty()).blockers.is_empty());
        let r = check_with(&t.path().join("yok/alt"), &plenty());
        assert!(r.blockers.is_empty(), "{:?}", r.blockers);
    }

    #[test]
    fn blocks_low_space() {
        let t = tempfile::tempdir().unwrap();
        let f = Fake {
            free: 5,
            env: HashMap::new(),
        };
        let r = check_with(t.path(), &f);
        assert_eq!(r.blockers, vec![Issue::LowSpace { free: 5 }]);
    }

    #[test]
    fn warns_turkish_and_spaces() {
        let t = tempfile::tempdir().unwrap();
        let r = check_with(&t.path().join("Oyunlar Ğ"), &plenty());
        assert!(r.warnings.contains(&Issue::NonAscii));
        assert!(r.warnings.contains(&Issue::Spaces));
        assert!(r.blockers.is_empty(), "{:?}", r.blockers);
    }

    #[test]
    fn warns_synced_onedrive() {
        let t = tempfile::tempdir().unwrap();
        let r = check_with(&t.path().join("onedrive").join("vulu"), &plenty());
        assert_eq!(r.warnings, vec![Issue::Synced("onedrive".into())]);
        let r = check_with(&t.path().join("Google Drive"), &plenty());
        assert!(r.warnings.contains(&Issue::Synced("Google Drive".into())));
    }

    #[test]
    fn plain_path_has_no_warnings() {
        let t = tempfile::tempdir().unwrap();
        let r = check_with(&t.path().join("vulu"), &plenty());
        // geçici klasör adı ASCII ve boşluksuz olmalı
        assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    }

    #[cfg(unix)]
    #[test]
    fn blocks_unwritable() {
        use std::os::unix::fs::PermissionsExt;
        if unsafe { libc::geteuid() } == 0 {
            return; // root her yere yazar
        }
        let t = tempfile::tempdir().unwrap();
        let d = t.path().join("kilitli");
        std::fs::create_dir(&d).unwrap();
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o500)).unwrap();
        let r = check_with(&d, &plenty());
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(r.blockers.contains(&Issue::NotWritable));
    }

    #[test]
    fn real_free_space_is_reported() {
        let t = tempfile::tempdir().unwrap();
        assert!(free_space(t.path()).is_some());
    }

    #[cfg(windows)]
    #[test]
    fn needs_admin_under_program_files() {
        let mut env = HashMap::new();
        env.insert("ProgramFiles", r"C:\Program Files".to_string());
        let f = Fake {
            free: 10 * MIN_FREE,
            env,
        };
        let r = check_with(Path::new(r"c:\program files\vulu"), &f);
        assert!(r.blockers.contains(&Issue::NeedsAdmin));
    }
}
