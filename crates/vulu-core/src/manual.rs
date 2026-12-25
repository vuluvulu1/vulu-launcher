//! CurseForge'un elle indirilmesini istediği dosyalar (C# `ManualFiles`): kullanıcının İndirilenler klasöründe bulunur,
//! boyutu ve SHA-1'i doğrulanır, instance'taki yerine kopyalanır (önce `.vulu-part`, sonra tek hamlede yerine), İndirilenler'deki
//! kopya silinir ve içerik kaydına eklenir. Yanlış sürüm, yarım kalmış (boş) indirme ve "dosya (1).jar" kopyaları ayırt edilir.
//! Launcher dosyayı kendisi indirmez; CurseForge'un kuralı bu.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use regex::Regex;

use crate::fsutil::{make_writable, resolve_inside};
use crate::instances::{InstalledContent, InstanceStore, ManualDownload};

/// Bir dosyanın durumu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ManualStatus {
    /// Henüz bulunmadı.
    Waiting,
    Placed,
    /// Bulundu ama uymuyor; neden kullanıcıya gösterilir.
    Problem(String),
}

/// Aynı anda tek yerleştirme: iki tur aynı dosyayı kopyalamasın.
static GATE: Mutex<()> = Mutex::new(());

static COPY_SUFFIX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r" \(\d+\)$").unwrap());

/// Kullanıcının İndirilenler klasörü.
pub fn downloads_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        // İndirilenler başka sürücüye / OneDrive'a taşınmış olabilir: bilinen klasör
        known_downloads().or_else(|| std::env::var_os("USERPROFILE").map(|u| PathBuf::from(u).join("Downloads")))
    }
    #[cfg(not(windows))]
    {
        xdg_download_dir().or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Downloads")))
    }
}

/// Aranacak indirme klasörleri: kullanıcının İndirilenler'i ve (farklıysa, varsa) ev klasöründeki `Downloads`; bazı
/// tarayıcılar ayar ne olursa olsun oraya indirir.
pub fn download_dirs() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = downloads_dir().into_iter().filter(|p| p.is_dir()).collect();
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from);
    if let Some(d) = home.map(|h| h.join("Downloads"))
        && d.is_dir()
        && !out.iter().any(|o| same_dir(o, &d))
    {
        out.push(d);
    }
    out
}

fn same_dir(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}

/// `FOLDERID_Downloads`.
#[cfg(windows)]
fn known_downloads() -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::{FOLDERID_Downloads, SHGetKnownFolderPath};
    let mut ptr: *mut u16 = std::ptr::null_mut();
    // SAFETY: başarıda `ptr` CoTaskMem ile ayrılmış, NUL ile biten bir dizgiyi gösterir; okuyup serbest bırakıyoruz.
    unsafe {
        let hr = SHGetKnownFolderPath(&FOLDERID_Downloads, 0, std::ptr::null_mut(), &mut ptr);
        if hr != 0 || ptr.is_null() {
            if !ptr.is_null() {
                CoTaskMemFree(ptr.cast());
            }
            return None;
        }
        let mut len = 0;
        while *ptr.add(len) != 0 {
            len += 1;
        }
        let s = std::ffi::OsString::from_wide(std::slice::from_raw_parts(ptr, len));
        CoTaskMemFree(ptr.cast());
        Some(PathBuf::from(s))
    }
}

#[cfg(not(windows))]
fn xdg_download_dir() -> Option<PathBuf> {
    user_dir("DOWNLOAD")
}

/// XDG kullanıcı klasörü (`DESKTOP`, `DOWNLOAD`…): önce `~/.config/user-dirs.dirs` (araç gerekmez, Türkçe adlar da
/// gelir: "Masaüstü", "İndirilenler"), olmazsa `xdg-user-dir`. Klasör yoksa `None`.
#[cfg(not(windows))]
fn user_dir(key: &str) -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME")?);
    let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home.join(".config"));
    let from_file = std::fs::read_to_string(config.join("user-dirs.dirs")).ok().and_then(|t| parse_user_dirs(&t, key, &home));
    from_file.filter(|p| p.is_dir()).or_else(|| {
        let out = std::process::Command::new("xdg-user-dir").arg(key).stderr(std::process::Stdio::null()).output().ok()?;
        let p = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
        (out.status.success() && p.is_absolute() && p.is_dir()).then_some(p)
    })
}

/// `user-dirs.dirs` satırı: `XDG_<KEY>_DIR="$HOME/…"` ya da mutlak yol. Ev klasörünün kendisi sayılmaz (kapalı demektir).
#[cfg(any(not(windows), test))]
fn parse_user_dirs(text: &str, key: &str, home: &std::path::Path) -> Option<PathBuf> {
    let name = format!("XDG_{key}_DIR=");
    let line = text.lines().map(str::trim).find(|l| l.starts_with(&name))?;
    let v = line[name.len()..].trim().trim_matches('"');
    let p = match v.strip_prefix("$HOME") {
        Some(rest) => home.join(rest.trim_start_matches('/')),
        None if v.starts_with('/') => PathBuf::from(v),
        None => return None,
    };
    (p != home).then_some(p)
}

fn sha1_of(path: &Path) -> Option<String> {
    use sha1::Digest;
    let mut f = std::fs::File::open(path).ok()?;
    let mut h = sha1::Sha1::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Some(hex::encode(h.finalize()))
}

fn len_of(path: &Path) -> Option<u64> {
    std::fs::metadata(path).ok().filter(|m| m.is_file()).map(|m| m.len())
}

/// Dosya beklenen mi: boş değil, boyut (biliniyorsa) ve SHA-1 (biliniyorsa) tutuyor.
fn matches(path: &Path, m: &ManualDownload) -> bool {
    let Some(len) = len_of(path) else { return false };
    if len == 0 || (m.length > 0 && len != m.length) {
        return false;
    }
    match m.sha1.as_deref().filter(|s| !s.is_empty()) {
        Some(expected) => sha1_of(path).is_some_and(|h| h.eq_ignore_ascii_case(expected)),
        None => m.length > 0 && same_name(&file_name(path), &m.file_name),
    }
}

fn split_ext(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    }
}

/// "x.jar" ile tarayıcının verdiği "x (1).jar" aynı ad sayılır.
fn same_name(name: &str, expected: &str) -> bool {
    if name.eq_ignore_ascii_case(expected) {
        return true;
    }
    let ((a, ae), (b, be)) = (split_ext(name), split_ext(expected));
    ae.eq_ignore_ascii_case(be) && COPY_SUFFIX.replace(a, "").eq_ignore_ascii_case(b)
}

/// Adın sürüm numarasından önceki parçası.
fn stem(file_name: &str) -> String {
    let name = split_ext(file_name).0;
    let cut = name.find(|c: char| c.is_ascii_digit()).filter(|&i| i > 0).unwrap_or(name.len());
    name[..cut].trim_end_matches(['-', '_', '.', ' ', 'v', 'V']).to_lowercase()
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Bekleyen dosyaları `sources` klasörlerinde arar; doğru olanları yerine koyar, içerik listesine ekler ve bekleyenlerden
/// çıkarır. Kullanıcı dosyayı instance klasörüne kendisi koyduysa o da doğrulanıp sayılır. Satır başına durum döner
/// (bekleyen listesinin sırasıyla).
pub fn place(store: &InstanceStore, folder: &str, sources: &[PathBuf]) -> crate::Result<Vec<(ManualDownload, ManualStatus)>> {
    let _g = GATE.lock().unwrap_or_else(|e| e.into_inner());
    let mut meta = store.get(folder)?;
    let dir = store.path_of(folder);
    let candidates: Vec<PathBuf> = sources
        .iter()
        .filter_map(|d| std::fs::read_dir(d).ok())
        .flat_map(|rd| rd.flatten().map(|e| e.path()))
        .filter(|p| {
            p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("jar") || e.eq_ignore_ascii_case("zip")) && p.is_file()
        })
        .collect();
    let mut results = Vec::new();
    let mut changed = false;
    for m in meta.pending_manual.clone() {
        let relative = format!("{}/{}", m.folder, m.file_name);
        let Some(target) = resolve_inside(&dir, &relative) else {
            results.push((m, ManualStatus::Problem("Geçersiz dosya adı.".into())));
            continue;
        };
        let mut problem = None;
        let mut placed = matches(&target, &m);
        if !placed {
            // aynı boyuttakiler hash'le doğrulanır
            let source = candidates.iter().find(|c| (m.length == 0 || len_of(c) == Some(m.length)) && matches(c, &m));
            if let Some(source) = source {
                let mut part = target.as_os_str().to_owned();
                part.push(".vulu-part");
                let part = PathBuf::from(part);
                let r = (|| -> std::io::Result<()> {
                    if let Some(p) = target.parent() {
                        std::fs::create_dir_all(p)?;
                    }
                    std::fs::copy(source, &part)?;
                    make_writable(&target);
                    vulu_net::place::rename(&part, &target)
                })();
                match r {
                    Ok(()) => {
                        placed = true;
                        // kes-yapıştır gibi: İndirilenler'de birikmesin
                        make_writable(source);
                        let _ = std::fs::remove_file(source);
                    }
                    Err(e) => {
                        let _ = std::fs::remove_file(&part);
                        problem = Some(if target.exists() || e.kind() != std::io::ErrorKind::PermissionDenied {
                            "Dosya şu an kullanımda (oyun ya da başka bir program açık olabilir); kapanınca kendiliğinden yerine konur.".to_string()
                        } else {
                            "Dosya yerine konamadı: klasöre yazma izni yok.".to_string()
                        });
                    }
                }
            } else if let Some(named) = candidates.iter().find(|c| same_name(&file_name(c), &m.file_name)) {
                problem = Some(if len_of(named) == Some(0) {
                    format!("İndirilenler'deki {} boş: indirme yarım kalmış, yeniden indir.", file_name(named))
                } else {
                    format!("İndirilenler'deki {} beklenen dosya değil; bozuk ya da başka bir sürüm.", file_name(named))
                });
            } else if target.exists() {
                problem = Some(if len_of(&target) == Some(0) {
                    "Instance'taki dosya boş: indirme yarım kalmış, yeniden indir.".to_string()
                } else {
                    "Instance'taki dosya beklenen sürüm değil; sayfadaki dosyayı indir.".to_string()
                });
            } else {
                let st = stem(&m.file_name);
                if st.chars().count() >= 4
                    && let Some(other) = candidates.iter().find(|c| stem(&file_name(c)) == st)
                {
                    problem = Some(format!("İndirilenler'de {} var ama beklenen {}; başka bir sürüm indirilmiş.", file_name(other), m.file_name));
                }
            }
        }
        if placed {
            changed = true;
            meta.pending_manual.retain(|p| p != &m);
            let pid = m.project_id.clone().unwrap_or_default();
            meta.content.retain(|c| !(c.source.as_deref() == Some("curseforge") && c.project_id == pid));
            meta.content.push(InstalledContent {
                source: Some("curseforge".into()),
                project_id: pid,
                version_id: m.file_id.clone().unwrap_or_default(),
                title: m.title.clone(),
                version_number: split_ext(&m.file_name).0.to_string(),
                r#type: m.r#type.clone(),
                file: relative,
                icon_url: m.icon_url.clone(),
                ..Default::default()
            });
            results.push((m, ManualStatus::Placed));
        } else {
            results.push((m, problem.map_or(ManualStatus::Waiting, ManualStatus::Problem)));
        }
    }
    if changed {
        store.save(&meta)?;
    }
    Ok(results)
}

#[cfg(test)]
mod tests {

    #[test]
    fn reads_user_dirs_file() {
        let home = std::path::Path::new("/home/ali");
        let t = "# yorum\nXDG_DESKTOP_DIR=\"$HOME/Masaüstü\"\nXDG_DOWNLOAD_DIR=\"/mnt/veri/İndirilenler\"\nXDG_PROJECTS_DIR=\"$HOME/\"\n";
        assert_eq!(super::parse_user_dirs(t, "DESKTOP", home), Some(home.join("Masaüstü")));
        assert_eq!(super::parse_user_dirs(t, "DOWNLOAD", home), Some(PathBuf::from("/mnt/veri/İndirilenler")));
        assert_eq!(super::parse_user_dirs(t, "PROJECTS", home), None, "ev klasörü kapalı demek");
        assert_eq!(super::parse_user_dirs(t, "MUSIC", home), None);
    }

    use super::*;
    use sha1::Digest;

    fn manual(name: &str, body: &[u8]) -> ManualDownload {
        ManualDownload {
            title: name.into(),
            folder: "mods".into(),
            file_name: name.into(),
            sha1: Some(hex::encode(sha1::Sha1::digest(body))),
            length: body.len() as u64,
            project_id: Some("123".into()),
            file_id: Some("456".into()),
            r#type: "mod".into(),
            ..Default::default()
        }
    }

    fn setup(items: Vec<ManualDownload>) -> (tempfile::TempDir, InstanceStore, String, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let store = InstanceStore::new(&dir.path().join("instances"));
        let mut meta = store.create("Paket", "1.20.1", "vanilla", None).unwrap();
        meta.pending_manual = items;
        store.save(&meta).unwrap();
        let dl = dir.path().join("İndirilenler");
        std::fs::create_dir_all(&dl).unwrap();
        (dir, store, meta.folder, dl)
    }

    #[test]
    fn places_copy_named_file_and_records_content() {
        let (_d, store, folder, dl) = setup(vec![manual("ozel-mod-1.2.jar", b"jar icerigi")]);
        std::fs::write(dl.join("ozel-mod-1.2 (1).jar"), b"jar icerigi").unwrap();
        let r = place(&store, &folder, std::slice::from_ref(&dl)).unwrap();
        assert_eq!(r[0].1, ManualStatus::Placed);
        assert_eq!(std::fs::read(store.path_of(&folder).join("mods/ozel-mod-1.2.jar")).unwrap(), b"jar icerigi");
        assert!(!dl.join("ozel-mod-1.2 (1).jar").exists(), "İndirilenler'den silinir");
        assert!(std::fs::read_dir(store.path_of(&folder).join("mods")).unwrap().all(|e| !e.unwrap().file_name().to_string_lossy().ends_with(".vulu-part")));
        let meta = store.get(&folder).unwrap();
        assert!(meta.pending_manual.is_empty());
        assert_eq!((meta.content[0].file.as_str(), meta.content[0].version_id.as_str()), ("mods/ozel-mod-1.2.jar", "456"));
    }

    #[test]
    fn explains_empty_wrong_and_other_version() {
        let (_d, store, folder, dl) = setup(vec![manual("ozel-mod-1.2.jar", b"jar icerigi"), manual("baska-1.0.jar", b"x"), manual("ucuncu-2.0.jar", b"y")]);
        std::fs::write(dl.join("ozel-mod-1.2.jar"), b"").unwrap();
        std::fs::write(dl.join("baska-1.0.jar"), b"z").unwrap();
        std::fs::write(dl.join("ucuncu-1.9.jar"), b"eski").unwrap();
        let r = place(&store, &folder, &[dl]).unwrap();
        let text = |i: usize| match &r[i].1 {
            ManualStatus::Problem(p) => p.clone(),
            s => panic!("{s:?}"),
        };
        assert!(text(0).contains("boş"), "{}", text(0));
        assert!(text(1).contains("beklenen dosya değil"), "{}", text(1));
        assert!(text(2).contains("ucuncu-1.9.jar var ama beklenen ucuncu-2.0.jar"), "{}", text(2));
        assert_eq!(store.get(&folder).unwrap().pending_manual.len(), 3);
    }

    #[test]
    fn file_already_in_instance_counts_and_missing_waits() {
        let (_d, store, folder, dl) = setup(vec![manual("a-1.jar", b"aaa"), manual("b-1.jar", b"bbb")]);
        let mods = store.path_of(&folder).join("mods");
        std::fs::create_dir_all(&mods).unwrap();
        std::fs::write(mods.join("a-1.jar"), b"aaa").unwrap();
        let r = place(&store, &folder, &[dl]).unwrap();
        assert_eq!((r[0].1.clone(), r[1].1.clone()), (ManualStatus::Placed, ManualStatus::Waiting));
    }

    #[test]
    fn without_hash_only_same_named_file_of_same_size_counts() {
        let mut m = manual("isimli-1.0.jar", b"1234");
        m.sha1 = None;
        let (_d, store, folder, dl) = setup(vec![m]);
        std::fs::write(dl.join("baska.jar"), b"abcd").unwrap();
        let r = place(&store, &folder, std::slice::from_ref(&dl)).unwrap();
        assert_eq!(r[0].1, ManualStatus::Waiting, "aynı boyutta başka dosya alınmaz");
        assert!(dl.join("baska.jar").exists());
        std::fs::write(dl.join("isimli-1.0.jar"), b"wxyz").unwrap();
        assert_eq!(place(&store, &folder, &[dl]).unwrap()[0].1, ManualStatus::Placed);
    }

    #[test]
    fn names_and_stems() {
        assert!(same_name("X (2).JAR", "x.jar") && !same_name("x (2).zip", "x.jar"));
        assert_eq!(stem("sodium-fabric-0.5.8.jar"), "sodium-fabric");
    }
}
