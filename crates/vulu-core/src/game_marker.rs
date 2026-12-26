//! Oyun açık işareti: oyun başlayınca instance klasörüne süreç kimliği yazılır, kapanınca silinir. Launcher kapatılıp
//! yeniden açılsa da (oyun sürerken) paket silinmez, güncellenmez, ikinci kez başlatılmaz.
//! İşaret kalmış ama süreç yoksa (çökme, yeniden başlatma) oyun kapalı sayılır.

use std::path::{Path, PathBuf};

const FILE: &str = ".vulu-oyun";

fn file(dir: &Path) -> PathBuf {
    dir.join(FILE)
}

pub(crate) fn is_marker(name: &str) -> bool {
    name == FILE
}

/// Oyun başladı (en iyi çaba: yazılamazsa yalnız bu korunma eksik kalır).
pub fn mark(dir: &Path, pid: u32) {
    let _ = std::fs::write(file(dir), pid.to_string());
}

/// Oyun kapandı.
pub fn clear(dir: &Path) {
    let _ = std::fs::remove_file(file(dir));
}

/// Bu klasörün oyunu hâlâ açık mı.
pub fn running(dir: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(file(dir)) else { return false };
    let Ok(pid) = text.trim().parse::<u32>() else { return false };
    alive(dir, pid)
}

/// Linux: süreç var ve komut satırında bu klasör geçiyor (aynı numarayı başka bir sürecin alması sayılmaz).
#[cfg(target_os = "linux")]
fn alive(dir: &Path, pid: u32) -> bool {
    let Ok(cmd) = std::fs::read(format!("/proc/{pid}/cmdline")) else { return false };
    let needle = dir.to_string_lossy();
    String::from_utf8_lossy(&cmd).contains(needle.as_ref())
}

/// Windows: süreç sürüyor ve işaretten önce başlamış (numarası sonradan başka sürece verilmişse o süreç işaretten sonra başlar).
#[cfg(windows)]
fn alive(dir: &Path, pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    let Ok(marked) = std::fs::metadata(file(dir)).and_then(|m| m.modified()) else { return false };
    // SAFETY: tutamak yalnız burada kullanılır ve kapatılır; çıktı yapıları yerel değişkenler.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return false;
        }
        let mut code = 0u32;
        let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
        let ok = GetExitCodeProcess(h, &mut code) != 0 && code == STILL_ACTIVE as u32 && GetProcessTimes(h, &mut created, &mut exited, &mut kernel, &mut user) != 0;
        CloseHandle(h);
        if !ok {
            return false;
        }
        // FILETIME: 1601'den beri 100 ns
        let ticks = ((created.dwHighDateTime as u64) << 32) | created.dwLowDateTime as u64;
        let unix_100ns = ticks.saturating_sub(116_444_736_000_000_000);
        let created = std::time::UNIX_EPOCH + std::time::Duration::from_nanos(unix_100ns * 100);
        created <= marked + std::time::Duration::from_secs(5)
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
fn alive(_dir: &Path, _pid: u32) -> bool {
    false
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn running_only_while_that_process_lives() {
        let d = tempfile::tempdir().unwrap();
        assert!(!running(d.path()));
        // komut satırında klasör geçen bir süreç ("; true": kabuk son komutu exec ile yerine koymasın)
        let mut child = std::process::Command::new("sh").arg("-c").arg("sleep 30; true").arg(d.path()).spawn().unwrap();
        mark(d.path(), child.id());
        // exec bitene kadar komut satırı henüz eski olabilir
        let t0 = std::time::Instant::now();
        while !running(d.path()) && t0.elapsed() < std::time::Duration::from_secs(5) {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(running(d.path()));
        // başka klasörün işareti bu süreci saymaz
        let other = tempfile::tempdir().unwrap();
        mark(other.path(), child.id());
        assert!(!running(other.path()));
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(!running(d.path()), "süreç bitti");
        clear(d.path());
        assert!(!d.path().join(FILE).exists());
    }
}
