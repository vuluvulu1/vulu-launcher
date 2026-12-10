//! Tek kopya: veri kökündeki `vulu.lock` kilidini tutan ilk kopya yerel bir bağlantı noktası dinler; ikinci kopya
//! oraya "show" gönderip çıkar. Süreç ölünce işletim sistemi kilidi bırakır (bayat kilit kendiliğinden geçer).

use std::fs::File;
use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::Path;
use std::time::Duration;

/// İlk kopyanın kilidi; düşünce kilit bırakılır.
pub struct Guard {
    _lock: File,
}

pub enum Instance {
    First(Guard),
    Second,
}

/// Kilit alınamazsa (ikinci kopya) çalışana "show" gönderilir. Kilit dosyası açılamazsa (disk hatası) tek kopya
/// denetimi olmadan sürülür: launcher'ın açılmaması daha kötü.
pub fn acquire(data: &Path, on_show: impl Fn() + Send + 'static) -> Instance {
    let _ = std::fs::create_dir_all(data);
    let port_file = data.join("vulu.port");
    let lock = match std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(data.join("vulu.lock")) {
        Ok(f) => f,
        Err(e) => {
            tracing::warn!("tek kopya kilidi açılamadı: {e}");
            return Instance::First(Guard { _lock: tempfile_fallback() });
        }
    };
    if lock.try_lock().is_err() {
        signal(&port_file);
        return Instance::Second;
    }
    match TcpListener::bind((Ipv4Addr::LOCALHOST, 0)) {
        Ok(listener) => {
            if let Ok(addr) = listener.local_addr() {
                let _ = std::fs::write(&port_file, addr.port().to_string());
            }
            std::thread::Builder::new()
                .name("vulu-single".into())
                .spawn(move || {
                    for conn in listener.incoming().flatten() {
                        let _ = conn.set_read_timeout(Some(Duration::from_secs(2)));
                        let mut line = String::new();
                        if BufReader::new(conn).read_line(&mut line).is_ok() && line.trim() == "show" {
                            on_show();
                        }
                    }
                })
                .ok();
        }
        Err(e) => tracing::warn!("tek kopya dinleyicisi açılamadı: {e}"),
    }
    Instance::First(Guard { _lock: lock })
}

/// Başka bir kopya kilidi tutuyor mu (kilit alınmadan yoklanır; hemen bırakılır).
/// Güncelleme geri dönüşü bunu görürse çalışan sürümü "sağlıksız" sanıp geri almaz.
pub fn another_running(data: &Path) -> bool {
    let Ok(f) = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(data.join("vulu.lock")) else {
        return false;
    };
    f.try_lock().is_err()
}

fn signal(port_file: &Path) {
    let Some(port) = std::fs::read_to_string(port_file).ok().and_then(|s| s.trim().parse::<u16>().ok()) else { return };
    if let Ok(mut s) = TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, port).into(), Duration::from_secs(2)) {
        let _ = s.write_all(b"show\n");
    }
}

fn tempfile_fallback() -> File {
    // Kilit yok; Guard'ın tutacağı zararsız bir dosya tanıtıcısı
    File::open(if cfg!(windows) { "NUL" } else { "/dev/null" }).expect("boş aygıt")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

    #[test]
    fn second_instance_signals_first() {
        let dir = tempfile::tempdir().unwrap();
        let shown = Arc::new(AtomicUsize::new(0));
        let s = shown.clone();
        let first = acquire(dir.path(), move || {
            s.fetch_add(1, Ordering::SeqCst);
        });
        assert!(matches!(first, Instance::First(_)));
        let second = acquire(dir.path(), || panic!("ikinci kopya dinlememeli"));
        assert!(matches!(second, Instance::Second));
        for _ in 0..50 {
            if shown.load(Ordering::SeqCst) == 1 {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(shown.load(Ordering::SeqCst), 1);
        drop(first);
        // birincisi kapandı: yeni kopya yine birinci olur
        assert!(matches!(acquire(dir.path(), || {}), Instance::First(_)));
    }

    #[test]
    fn stale_lock_is_reclaimed() {
        let dir = tempfile::tempdir().unwrap();
        // ölmüş bir kopyadan kalan dosyalar (kilit tutan yok)
        std::fs::write(dir.path().join("vulu.lock"), "").unwrap();
        std::fs::write(dir.path().join("vulu.port"), "1").unwrap();
        assert!(matches!(acquire(dir.path(), || {}), Instance::First(_)));
    }

    #[test]
    fn another_running_sees_held_lock() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!another_running(dir.path()), "kilit yok");
        let first = acquire(dir.path(), || {});
        assert!(another_running(dir.path()), "kilit tutuluyor");
        drop(first);
        assert!(!another_running(dir.path()), "bırakılınca yok");
    }
}
