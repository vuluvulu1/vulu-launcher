//! Tek kopya: veri kökündeki `vulu.lock` kilidini tutan ilk kopya yerel bir bağlantı noktası dinler; ikinci kopya
//! oraya isteğini (göster / `--play` / `--join`) gönderip çıkar. Süreç ölünce işletim sistemi kilidi bırakır
//! (bayat kilit kendiliğinden geçer).

use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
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

/// Kısayolun ya da komut satırının istediği iş.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Show,
    /// `--play <instance klasörü>`
    Play(String),
    /// `--join <adres> [--pack <id>] [--mc <sürüm>]`
    Join { address: String, pack: Option<String>, mc: Option<String> },
}

impl Action {
    pub fn from_args(args: &[String]) -> Action {
        let val = |flag: &str| {
            args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).filter(|v| !v.starts_with('-') && !v.trim().is_empty()).cloned()
        };
        if let Some(f) = val("--play") {
            return Action::Play(f);
        }
        if let Some(address) = val("--join") {
            return Action::Join { address, pack: val("--pack"), mc: val("--mc") };
        }
        Action::Show
    }

    /// Tek satır: alanlar sekmeyle ayrılır (sekme ve satır sonu atılır).
    fn encode(&self) -> String {
        let clean = |s: &str| s.replace(['\t', '\n', '\r'], "");
        match self {
            Action::Show => "show".into(),
            Action::Play(f) => format!("play\t{}", clean(f)),
            Action::Join { address, pack, mc } => format!(
                "join\t{}\t{}\t{}",
                clean(address),
                clean(pack.as_deref().unwrap_or("")),
                clean(mc.as_deref().unwrap_or(""))
            ),
        }
    }

    fn decode(line: &str) -> Option<Action> {
        let mut p = line.trim_end_matches(['\r', '\n']).split('\t');
        let opt = |s: Option<&str>| s.filter(|v| !v.is_empty()).map(str::to_string);
        match p.next()? {
            "show" => Some(Action::Show),
            "play" => opt(p.next()).map(Action::Play),
            "join" => {
                let address = opt(p.next())?;
                Some(Action::Join { address, pack: opt(p.next()), mc: opt(p.next()) })
            }
            _ => None,
        }
    }
}

/// Kilit alınamazsa (ikinci kopya) çalışana `ask` gönderilir. Kilit dosyası açılamazsa (disk hatası) tek kopya
/// denetimi olmadan sürülür: launcher'ın açılmaması daha kötü.
pub fn acquire(data: &Path, ask: &Action, on_msg: impl Fn(Action) + Send + 'static) -> Instance {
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
        signal(&port_file, ask);
        return Instance::Second;
    }
    // Yerel bağlantı noktasına başka süreçler de (başka kullanıcılar dahil) bağlanabilir: istek, yalnız bu kullanıcının
    // veri klasöründeki gizli anahtarla gelirse kabul edilir.
    let token = new_token();
    match TcpListener::bind((Ipv4Addr::LOCALHOST, 0)) {
        Ok(listener) => {
            if let Ok(addr) = listener.local_addr() {
                write_private(&port_file, &format!("{} {token}", addr.port()));
            }
            std::thread::Builder::new()
                .name("vulu-single".into())
                .spawn(move || {
                    for conn in listener.incoming().flatten() {
                        let _ = conn.set_read_timeout(Some(Duration::from_secs(2)));
                        let mut line = String::new();
                        // en çok 4 KB okunur
                        if BufReader::new(conn).take(4096).read_line(&mut line).is_ok()
                            && let Some((t, rest)) = line.split_once('\t')
                            && t == token
                            && let Some(a) = Action::decode(rest)
                        {
                            on_msg(a);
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

fn signal(port_file: &Path, ask: &Action) {
    let Ok(text) = std::fs::read_to_string(port_file) else { return };
    let mut parts = text.split_whitespace();
    let (Some(port), Some(token)) = (parts.next().and_then(|p| p.parse::<u16>().ok()), parts.next()) else { return };
    if let Ok(mut s) = TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, port).into(), Duration::from_secs(2)) {
        let _ = s.write_all(format!("{token}\t{}\n", ask.encode()).as_bytes());
    }
}

/// 128 bitlik rastgele anahtar (işletim sisteminin rastgeleliğiyle tohumlanan `RandomState`ten).
fn new_token() -> String {
    use std::hash::{BuildHasher, Hasher};
    let part = || {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos()));
        h.finish()
    };
    format!("{:016x}{:016x}", part(), part())
}

/// Yalnız sahibinin okuyabileceği dosya (Unix'te 0600; Windows'ta kullanıcı profili zaten kişisel).
fn write_private(path: &Path, text: &str) {
    let _ = std::fs::remove_file(path);
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    if let Ok(mut f) = o.open(path) {
        let _ = f.write_all(text.as_bytes());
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
        let first = acquire(dir.path(), &Action::Show, move |a| {
            assert_eq!(a, Action::Join { address: "oyun.vulu:25565".into(), pack: Some("p1".into()), mc: None });
            s.fetch_add(1, Ordering::SeqCst);
        });
        assert!(matches!(first, Instance::First(_)));
        let ask = Action::Join { address: "oyun.vulu:25565".into(), pack: Some("p1".into()), mc: None };
        // anahtarsız istek yok sayılır
        if let Some(port) = std::fs::read_to_string(dir.path().join("vulu.port")).unwrap().split_whitespace().next() {
            let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, port.parse::<u16>().unwrap())).unwrap();
            s.write_all(b"play\tsahte\n").unwrap();
            s.write_all(b"yanlis\tplay\tsahte\n").unwrap();
        }
        let second = acquire(dir.path(), &ask, |_| panic!("ikinci kopya dinlememeli"));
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
        assert!(matches!(acquire(dir.path(), &Action::Show, |_| {}), Instance::First(_)));
    }

    #[test]
    fn actions_parse_and_roundtrip() {
        let a = |v: &[&str]| Action::from_args(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(a(&[]), Action::Show);
        assert_eq!(a(&["--play", "Benim paket"]), Action::Play("Benim paket".into()));
        assert_eq!(a(&["--play", "--join"]), Action::Show, "değer bayrak olamaz");
        let j = a(&["--join", "oyun.vulu", "--mc", "1.21.1"]);
        assert_eq!(j, Action::Join { address: "oyun.vulu".into(), pack: None, mc: Some("1.21.1".into()) });
        for x in [Action::Show, Action::Play("a b".into()), j] {
            assert_eq!(Action::decode(&x.encode()), Some(x));
        }
        assert_eq!(Action::decode("play\tx\ty"), Some(Action::Play("x".into())));
        assert_eq!(Action::decode("rm -rf"), None);
    }

    #[test]
    fn stale_lock_is_reclaimed() {
        let dir = tempfile::tempdir().unwrap();
        // ölmüş bir kopyadan kalan dosyalar (kilit tutan yok)
        std::fs::write(dir.path().join("vulu.lock"), "").unwrap();
        std::fs::write(dir.path().join("vulu.port"), "1").unwrap();
        assert!(matches!(acquire(dir.path(), &Action::Show, |_| {}), Instance::First(_)));
    }

    #[test]
    fn another_running_sees_held_lock() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!another_running(dir.path()), "kilit yok");
        let first = acquire(dir.path(), &Action::Show, |_| {});
        assert!(another_running(dir.path()), "kilit tutuluyor");
        drop(first);
        assert!(!another_running(dir.path()), "bırakılınca yok");
    }
}
