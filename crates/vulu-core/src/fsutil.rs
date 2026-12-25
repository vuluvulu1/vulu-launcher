//! Güvenli yol ve zip yardımcıları (C# `Downloader.ResolveInside`, `ZipGuard`).

use std::path::{Component, Path, PathBuf};

use crate::{Error, Result};

pub const ZIP_MAX_BYTES: u64 = 4 * 1024 * 1024 * 1024;
pub const ZIP_MAX_ENTRIES: usize = 100_000;

/// Dışarıdan gelen göreli yolu `root` altına çözer. Kök dışına çıkan, mutlak, `:` içeren, boş yol → `None`.
/// Dosya sistemine dokunmaz (sembolik bağlar ayrıca izlenmez; C# `GetFullPath` gibi metin üzerinden).
pub fn resolve_inside(root: &Path, relative: &str) -> Option<PathBuf> {
    if relative.trim().is_empty() {
        return None;
    }
    let normalized = relative.replace('\\', "/");
    if normalized.starts_with('/') || normalized.contains(':') {
        return None;
    }
    let mut parts: Vec<&str> = Vec::new();
    for c in Path::new(&normalized).components() {
        match c {
            Component::Normal(s) => {
                let s = s.to_str()?;
                if !windows_safe(s) {
                    return None;
                }
                parts.push(s)
            }
            Component::CurDir => {}
            Component::ParentDir => {
                parts.pop()?;
            }
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    if parts.is_empty() {
        return None;
    }
    let mut out = root.to_path_buf();
    out.extend(parts);
    Some(out)
}

/// Windows'ta aygıta açılan (CON, NUL, COM1…, uzantılı hâlleri dahil) ya da başka dosyaya denk gelen (sonu nokta/boşluk)
/// adlar. Paketler her iki sistemde de aynı kalsın diye her yerde reddedilir.
fn windows_safe(segment: &str) -> bool {
    if segment.ends_with('.') || segment.ends_with(' ') {
        return false;
    }
    let stem = segment.split('.').next().unwrap_or(segment).trim_end().to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.len() == 4
            && stem.as_bytes()[3].is_ascii_digit()
            && stem.as_bytes()[3] != b'0');
    !reserved
}

/// Zip bombası denetimi: girdi sayısı ve açılmış toplam boyut.
pub fn zip_guard<R: std::io::Read + std::io::Seek>(zip: &mut zip::ZipArchive<R>, max_bytes: u64) -> Result<()> {
    if zip.len() > ZIP_MAX_ENTRIES {
        return Err(Error::Invalid("Paketin içinde çok fazla dosya var; bozuk ya da zararlı olabilir, açılmadı.".into()));
    }
    let mut total = 0u64;
    for i in 0..zip.len() {
        total = total.saturating_add(zip.by_index_raw(i)?.size());
        if total > max_bytes {
            return Err(Error::Invalid(
                "Paket açılınca çok büyük (4 GB'tan fazla); bozuk ya da zararlı olabilir, açılmadı.".into(),
            ));
        }
    }
    Ok(())
}

/// Yazıma özel geçici dosyaya yazıp yerine taşır (aynı dosyaya eşzamanlı iki yazım birbirinin yarım dosyasını taşımaz).
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| Error::io(dir, e))?;
    }
    let mut part = path.as_os_str().to_owned();
    part.push(format!(".part-{}-{}", std::process::id(), SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    let part = PathBuf::from(part);
    std::fs::write(&part, bytes).map_err(|e| Error::io(&part, e))?;
    vulu_net::place::rename(&part, path).map_err(|e| {
        let _ = std::fs::remove_file(&part);
        Error::io(path, e)
    })
}

/// Salt okunur dosyanın üzerine yazılabilsin (Windows; C# `MakeWritable`).
pub fn make_writable(path: &Path) {
    if let Ok(meta) = std::fs::metadata(path) {
        let mut perm = meta.permissions();
        if perm.readonly() {
            #[allow(clippy::permissions_set_readonly_false)]
            perm.set_readonly(false);
            let _ = std::fs::set_permissions(path, perm);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn concurrent_atomic_writes_never_fail_or_tear() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let bodies: Vec<Vec<u8>> = (0..8u8).map(|i| vec![b'a' + i; 64 * 1024]).collect();
        std::thread::scope(|s| {
            for b in &bodies {
                let path = &path;
                s.spawn(move || {
                    for _ in 0..30 {
                        write_atomic(path, b).expect("eşzamanlı yazım hata vermemeli");
                    }
                });
            }
        });
        let got = std::fs::read(&path).unwrap();
        assert!(bodies.contains(&got), "dosya iki yazımın karışımı olmamalı");
        let leftovers = std::fs::read_dir(dir.path()).unwrap().count();
        assert_eq!(leftovers, 1, "geçici dosya kalmamalı");
    }

    #[test]
    fn resolve_inside_rejects_escapes() {
        let root = Path::new("/kok/inst");
        assert_eq!(resolve_inside(root, "mods/a.jar"), Some(PathBuf::from("/kok/inst/mods/a.jar")));
        assert_eq!(resolve_inside(root, "config\\x.toml"), Some(PathBuf::from("/kok/inst/config/x.toml")));
        assert_eq!(resolve_inside(root, "mods/../config/./y"), Some(PathBuf::from("/kok/inst/config/y")));
        for bad in ["", "  ", "mods/../../x", "../x", "/etc/passwd", "C:/Windows/x", "C:x", "mods/..", ".", "\\\\srv\\x"] {
            assert_eq!(resolve_inside(root, bad), None, "{bad:?}");
        }
    }

    #[test]
    fn resolve_inside_rejects_windows_device_names_and_trailing_dots() {
        let root = Path::new("/kok");
        for bad in ["config/CON.txt", "mods/nul", "aux", "COM1.log", "lpt9", "mods/x.jar.", "mods/x.jar ", "a./b"] {
            assert_eq!(resolve_inside(root, bad), None, "{bad:?}");
        }
        for ok in ["console.txt", "con-x/a", "com10", "mods/.hidden", "nullable.jar"] {
            assert!(resolve_inside(root, ok).is_some(), "{ok:?}");
        }
    }

    fn zip_with(entries: &[(&str, usize)]) -> zip::ZipArchive<std::io::Cursor<Vec<u8>>> {
        let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, size) in entries {
            w.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            w.write_all(&vec![0u8; *size]).unwrap();
        }
        zip::ZipArchive::new(std::io::Cursor::new(w.finish().unwrap().into_inner())).unwrap()
    }

    #[test]
    fn zip_guard_limits_total_size() {
        let mut z = zip_with(&[("a", 600), ("b", 600)]);
        assert!(zip_guard(&mut z, 2000).is_ok());
        assert!(matches!(zip_guard(&mut z, 1000), Err(Error::Invalid(_))));
    }
}
