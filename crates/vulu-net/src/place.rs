//! Dosyayı yerine taşıma. Windows'ta antivirüs ya da dizin oluşturucu yeni inen dosyayı kısa süre açık tutabilir;
//! o an yapılan taşıma "erişim engellendi" ya da "başka işlem kullanıyor" ile düşer. Kısa aralıklarla yeniden denenir.

use std::path::Path;
use std::time::Duration;

/// Bekleme süreleri: toplam yaklaşık 3 sn.
const WAITS_MS: [u64; 7] = [20, 50, 100, 250, 500, 900, 1200];

/// Kilit yüzünden mi düştü (ERROR_ACCESS_DENIED 5, SHARING_VIOLATION 32, LOCK_VIOLATION 33, USER_MAPPED_FILE 1224).
fn locked(e: &std::io::Error) -> bool {
    cfg!(windows) && matches!(e.raw_os_error(), Some(5 | 32 | 33 | 1224))
}

/// `std::fs::rename`, geçici kilitlerde yeniden deneyerek.
pub fn rename(from: &Path, to: &Path) -> std::io::Result<()> {
    for ms in WAITS_MS {
        match std::fs::rename(from, to) {
            // hedef klasörse ya da kaynak yoksa beklemek işe yaramaz
            Err(e) if locked(&e) && !to.is_dir() && from.exists() => std::thread::sleep(Duration::from_millis(ms)),
            r => return r,
        }
    }
    std::fs::rename(from, to)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_source_fails_at_once() {
        let d = tempfile::tempdir().unwrap();
        let t = std::time::Instant::now();
        assert!(rename(&d.path().join("yok"), &d.path().join("b")).is_err());
        assert!(t.elapsed() < Duration::from_millis(500));
    }

    /// Antivirüs taklidi: hedef dosya paylaşımsız açık; bırakılınca taşıma başarılı olur.
    #[cfg(windows)]
    #[test]
    fn waits_for_a_locked_target() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = tempfile::tempdir().unwrap();
        let (a, b) = (d.path().join("a"), d.path().join("b"));
        std::fs::write(&a, "yeni").unwrap();
        std::fs::write(&b, "eski").unwrap();
        let lock = std::fs::OpenOptions::new().read(true).share_mode(0).open(&b).unwrap();
        assert!(std::fs::rename(&a, &b).is_err(), "kilitliyken düz taşıma düşer");
        let h = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            drop(lock);
        });
        rename(&a, &b).unwrap();
        h.join().unwrap();
        assert_eq!(std::fs::read_to_string(&b).unwrap(), "yeni");
    }
}
