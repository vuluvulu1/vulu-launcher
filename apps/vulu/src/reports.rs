//! Hata raporları: kullanıcı izin verdiyse ekranda görünen hatalar, günlüğe düşen hatalar, oyun çökmeleri ve launcher'ın
//! kendi çökmesi kişisel bilgileri ayıklanıp sıraya (`error-reports.json`) yazılır ve vulu sunucusuna gönderilir.
//! İzin yokken hiçbir şey toplanmaz. Aynı hata bir açılışta bir kez raporlanır.
//!
//! Bu modülde günlüğe yazılmaz: `LogLayer` kilidi alırken yine buraya düşerdi.

use std::collections::{HashSet, VecDeque};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use regex::Regex;
use serde::{Deserialize, Serialize};
use vulu_net::Net;

use crate::messages::{Lang, Msg, crash_text_in, t};
use crate::state::{Home, JobUpdate, Update};

const MAX_QUEUE: usize = 50;
/// Sunucunun bir istekte kabul ettiği en çok rapor.
const MAX_SEND: usize = 20;
const CONTEXT: usize = 20;
const MAX_MESSAGE: usize = 1000;
const MAX_LINE: usize = 500;
const EVERY: Duration = Duration::from_secs(20);
/// Ekrandaki hata çoğunlukla günlüktekinin hemen ardından gelir: bu süre içinde ikisi tek rapor olur.
const SAME: u64 = 3;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Report {
    /// "ui" ekranda görünen, "log" günlükteki, "crash" oyunun çökmesi, "panic" launcher'ın çökmesi.
    pub kind: String,
    pub message: String,
    /// Hatadan önceki uyarı ve hata satırları.
    pub context: Vec<String>,
    pub version: String,
    pub platform: String,
    /// "1.20.1 Forge 47.4.0"; hata bir paketle ilgili değilse boş.
    pub game: String,
    /// Unix saniyesi.
    pub at: u64,
}

#[derive(Default)]
struct Reporter {
    file: PathBuf,
    on: bool,
    /// Gizlenecek adlar: işletim sistemi kullanıcısı, bilgisayar adı, vulu hesabı.
    names: Vec<String>,
    queue: Vec<Report>,
    recent: VecDeque<String>,
    seen: HashSet<String>,
}

static REPORTER: Mutex<Option<Reporter>> = Mutex::new(None);

fn lock() -> MutexGuard<'static, Option<Reporter>> {
    REPORTER.lock().unwrap_or_else(PoisonError::into_inner)
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn cut(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

/// Metinden kişisel bilgileri çıkarır: oturum anahtarları, adreslerdeki sorgu ve kimlik, e-posta, IP, adlar ve
/// dosya yolları (yalnız son parça kalır).
pub fn scrub(text: &str, names: &[String]) -> String {
    macro_rules! re {
        ($($name:ident = $pat:expr;)*) => { $(static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($pat).expect("regex"));)* };
    }
    re! {
        JWT = r"eyJ[A-Za-z0-9_-]{8,}(?:\.[A-Za-z0-9_-]*)*";
        SECRET = r#"(?i)(\bbearer\s+|[a-z_-]*(?:token|password|passwd|secret|api[_-]?key|authorization|şifre)["']?\s*[:=]\s*["']?|--accessToken\s+)[^\s"',;]{6,}"#;
        QUERY = r#"(https?://[^\s"'<>?#]+)[?#][^\s"'<>)]*"#;
        USERINFO = r"(https?://)[^\s/@]+@";
        EMAIL = r"[\w.+-]+@[\w-]+(?:\.[\w-]+)+";
        IPV4 = r"\b(?:(?:25[0-5]|2[0-4]\d|1?\d?\d)\.){3}(?:25[0-5]|2[0-4]\d|1?\d?\d)\b";
        IPV6 = r"(?i)\b(?:[0-9a-f]{1,4}:){4,7}[0-9a-f]{1,4}\b|\b(?:[0-9a-f]{1,4}:){2,6}:[0-9a-f:]*";
        // klasör adlarında boşluk olabilir, son parçada boşlukta durulur
        WIN = r#"(?:\\\\\?\\)?\b[A-Za-z]:[\\/]+(?:[^\\/:*?"<>|\r\n]+[\\/]+)*([^\\/:*?"<>|\s]*)"#;
        UNC = r#"\\\\[^\\/:*?"<>|\s]+\\+(?:[^\\/:*?"<>|\r\n]+\\+)*([^\\/:*?"<>|\s]*)"#;
        UNIX = r#"(^|[\s"'(=\[])/(?:home|Users|root|mnt|media|run|tmp|var|opt|srv)(?:/[^/\s"':]+)*/([^/\s"':)]*)"#;
    }
    let s = JWT.replace_all(text, "<gizlendi>");
    let s = SECRET.replace_all(&s, "${1}<gizlendi>");
    let s = QUERY.replace_all(&s, "${1}");
    let s = USERINFO.replace_all(&s, "${1}");
    let mut s = EMAIL.replace_all(&s, "<e-posta>").into_owned();
    // adlar yollardan önce: yolun son parçası ad olabilir, boşluklu adın yarısı da yolun dışında kalabilir
    for n in names.iter().filter(|n| n.chars().count() >= 3) {
        if let Ok(re) = Regex::new(&format!(r"(?i)(^|[^\w]){}($|[^\w])", regex::escape(n))) {
            // yan yana iki ad ortadaki ayracı paylaşır: ikinci tur onu da alır
            for _ in 0..2 {
                s = re.replace_all(&s, "${1}‹ad›${2}").into_owned();
            }
        }
    }
    let s = WIN.replace_all(&s, "<yol>/${1}");
    let s = UNC.replace_all(&s, "<yol>/${1}");
    let s = UNIX.replace_all(&s, "${1}<yol>/${2}");
    let s = IPV4.replace_all(&s, "<ip>");
    IPV6.replace_all(&s, "<ip>").into_owned()
}

impl Reporter {
    fn new(file: PathBuf, on: bool, names: Vec<String>) -> Self {
        let mut r = Self { file, names, ..Self::default() };
        r.set_on(on);
        r
    }

    /// İzin kalkınca bekleyen raporlar da silinir.
    fn set_on(&mut self, on: bool) {
        if on && !self.on {
            self.queue = std::fs::read(&self.file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        } else if !on {
            self.queue.clear();
            self.recent.clear();
            self.seen.clear();
            let _ = std::fs::remove_file(&self.file);
        }
        self.on = on;
    }

    fn save(&self) {
        if self.queue.is_empty() {
            let _ = std::fs::remove_file(&self.file);
        } else if let Ok(b) = serde_json::to_vec(&self.queue) {
            let _ = std::fs::write(&self.file, b);
        }
    }

    fn line(&mut self, text: &str) {
        if !self.on {
            return;
        }
        if self.recent.len() == CONTEXT {
            self.recent.pop_front();
        }
        self.recent.push_back(cut(&scrub(text, &self.names), MAX_LINE));
    }

    fn push(&mut self, kind: &str, message: &str, game: String) {
        if !self.on || message.trim().is_empty() {
            return;
        }
        let message = cut(&scrub(message, &self.names), MAX_MESSAGE);
        if !self.seen.insert(format!("{kind} {message}")) {
            return;
        }
        let at = now();
        if kind != "log" {
            self.queue.retain(|r| r.kind != "log" || r.at + SAME < at);
        }
        if self.queue.len() >= MAX_QUEUE {
            self.queue.remove(0);
        }
        self.queue.push(Report {
            kind: kind.into(),
            message,
            context: self.recent.iter().cloned().collect(),
            version: vulu_core::VERSION.into(),
            platform: format!("{} {}", std::env::consts::OS, std::env::consts::ARCH),
            game,
            at,
        });
        self.save();
    }

    /// Gönderilmeye hazır olanlar (yeni gelen kısa süre bekler: bkz. `SAME`).
    fn ready(&self) -> Vec<Report> {
        let before = now().saturating_sub(SAME);
        self.queue.iter().filter(|r| r.at < before || r.at > now()).take(MAX_SEND).cloned().collect()
    }
}

/// Toplamayı başlatır; `on`: kullanıcının kayıtlı izni.
pub fn init(data: &Path, on: bool) {
    let mut names = vulu_play::logshare::os_users();
    names.extend(["COMPUTERNAME", "HOSTNAME"].iter().filter_map(|k| std::env::var(k).ok()));
    *lock() = Some(Reporter::new(data.join("error-reports.json"), on, names));
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        default(info);
        // kilit bu iş parçacığında tutuluyor olabilir: beklenmez
        if let Ok(mut r) = REPORTER.try_lock()
            && let Some(r) = r.as_mut()
        {
            r.push("panic", &info.to_string(), String::new());
        }
    }));
}

/// İzin değişti. Kapatılınca gönderilmemiş raporlar silinir.
pub fn set_enabled(on: bool) {
    if let Some(r) = lock().as_mut() {
        r.set_on(on);
    }
}

/// Ekrandaki hata: (tür, metin, paketin klasörü). Kullanıcının kendi yapacağı şeyi söyleyen uyarılar rapor edilmez.
fn from_update(u: &Update) -> Option<(&'static str, String, &str)> {
    let (text, folder): (&str, &str) = match u {
        Update::Play(folder, vulu_play::Event::Crash(c)) => {
            // dilden bağımsız: aynı çökme iki dilde iki kayıt olmasın
            let found: Vec<String> = c
                .findings
                .iter()
                .map(|f| {
                    let (title, detail, _) = crash_text_in(f, Lang::Tr);
                    format!("{title}: {detail}")
                })
                .collect();
            return Some(("crash", if found.is_empty() { "nedeni bulunamadı".into() } else { found.join("\n") }, folder));
        }
        Update::PlayFailed(folder, e)
        | Update::Content { folder, result: Err(e) }
        | Update::CfVersions { folder, result: Err(e) }
        | Update::ModUpdates { folder, result: Err(e) } => (e, folder),
        Update::Job(JobUpdate::Failed(e))
        | Update::Install(JobUpdate::Failed(e))
        | Update::UpdateFailed(e)
        | Update::PacksFailed(e)
        | Update::CreateFailed(e)
        | Update::CheckResult { error: true, text: e }
        | Update::CreateOptions { result: Err(e) }
        | Update::LoaderVersions { result: Err(e), .. }
        | Update::CfResults { result: Err(e), .. }
        | Update::CfContentResults { result: Err(e), .. }
        | Update::CfDetails { result: Err(e), .. }
        | Update::Edited(Err(e))
        | Update::VerifyDone(Err(e))
        | Update::StorageCleaned(Err(e))
        | Update::CareModOff { result: Err(e), .. }
        | Update::CareDone { ok: false, text: e, .. }
        | Update::ContentMsg { ok: false, text: e }
        | Update::BackupMsg { ok: false, text: e }
        | Update::PackMsg { ok: false, text: e } => (e, ""),
        _ => return None,
    };
    let expected = [
        Msg::NoNetwork,
        Msg::CfOffline,
        Msg::OfflineBlocked,
        Msg::SessionExpired,
        Msg::Ownership,
        Msg::BackupBusyPlay,
        Msg::GameAlreadyOpen,
        Msg::ContentGameRunning,
    ];
    let skip = expected.iter().any(|m| text.contains(t(*m))) || text.contains("internet bağlantını denetle") || text.contains("zaten var");
    (!skip).then(|| ("ui", text.to_string(), folder))
}

/// Arayüze giden her haber buradan geçer: hata taşıyorsa raporlanır.
pub fn on_update(u: &Update, h: &Home) {
    if let Update::LoggedIn { user, .. } = u
        && let Some(r) = lock().as_mut()
        && !r.names.contains(user)
    {
        r.names.push(user.clone());
    }
    let Some((kind, text, folder)) = from_update(u) else { return };
    let game = h
        .instances
        .iter()
        .find(|i| !folder.is_empty() && i.folder == folder)
        .map(|i| format!("{} {} {}", i.mc, i.loader, i.loader_version).trim().to_string())
        .unwrap_or_default();
    if let Some(r) = lock().as_mut() {
        r.push(kind, &text, game);
    }
}

/// Günlüğün uyarı ve hataları: hepsi bağlam olur, hatalar ayrıca raporlanır.
pub struct LogLayer;

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for LogLayer {
    fn on_event(&self, event: &tracing::Event<'_>, _: tracing_subscriber::layer::Context<'_, S>) {
        let meta = event.metadata();
        if *meta.level() > tracing::Level::WARN || !meta.target().starts_with("vulu") {
            return;
        }
        struct Text(String);
        impl tracing::field::Visit for Text {
            fn record_debug(&mut self, f: &tracing::field::Field, v: &dyn std::fmt::Debug) {
                let _ = if f.name() == "message" { write!(self.0, "{v:?}") } else { write!(self.0, " {}={v:?}", f.name()) };
            }
        }
        let mut text = Text(String::new());
        event.record(&mut text);
        if let Some(r) = lock().as_mut() {
            r.line(&format!("{} {}: {}", meta.level(), meta.target(), text.0));
            if *meta.level() == tracing::Level::ERROR {
                r.push("log", &text.0, String::new());
            }
        }
    }
}

/// Bekleyenleri gönderir. Sunucunun aldığı (ya da hiç almayacağı) raporlar sıradan çıkar, diğerleri sonraya kalır.
async fn flush(net: &Net) {
    let batch = lock().as_ref().filter(|r| r.on).map(Reporter::ready).unwrap_or_default();
    if batch.is_empty() {
        return;
    }
    let sent = net.api_post::<serde_json::Value>("/errors", &serde_json::json!({ "reports": batch })).await;
    let drop = match sent {
        Ok(_) => true,
        Err(vulu_net::Error::Api { status, .. }) => matches!(status, 400 | 413),
        Err(_) => false,
    };
    if drop && let Some(r) = lock().as_mut() {
        r.queue.retain(|q| !batch.contains(q));
        r.save();
    }
}

/// Arka planda gönderir; oturum yoksa bekler.
pub async fn send_loop(net: Net) {
    loop {
        tokio::time::sleep(EVERY).await;
        if net.token().is_some() {
            flush(&net).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names() -> Vec<String> {
        vec!["Ali Veli".into(), "ALI-PC".into(), "oyuncu81".into()]
    }

    #[test]
    fn scrub_removes_personal_data_and_keeps_the_error() {
        for (from, to) in [
            (r"disk hatası (C:\Users\Ali Veli\AppData\Local\vulu-data\instances\Paket 1\mods\a.jar): dolu", "disk hatası (<yol>/a.jar): dolu"),
            (r#"açılamadı "C:\\Users\\Ali Veli\\x y\\b.zip""#, r#"açılamadı "<yol>/b.zip""#),
            (r"C:\Users\Ali Veli", "<yol>/‹ad›"),
            (r"\\sunucu\paylasim\gizli\c.txt yok", "<yol>/c.txt yok"),
            ("yazılamadı: /home/ali/.local/share/vulu/d.json (izin)", "yazılamadı: <yol>/d.json (izin)"),
            ("oyuncu81 oyuncu81 ALI-PC", "‹ad› ‹ad› ‹ad›"),
            ("token=abcdef123456 Bearer abcdefghij", "token=<gizlendi> Bearer <gizlendi>"),
            ("x eyJhbGciOiJIUzI1NiJ9.eyJ1c2VyIjoi.abc-_1 y", "x <gizlendi> y"),
            ("ali@ornek.com 192.168.1.20:25565 fe80:0:0:0:1:2:3:4", "<e-posta> <ip>:25565 <ip>"),
            ("https://a.com/f.jar?sig=gizli&u=1 indi", "https://a.com/f.jar indi"),
        ] {
            assert_eq!(scrub(from, &names()), to, "{from}");
        }
        // hatanın kendisi bozulmaz
        for same in [
            "https://maven.minecraftforge.net/net/minecraftforge/forge/1.20.1-47.4.0/forge-1.20.1-47.4.0-installer.jar (404)",
            "Forge 14.23.5.2860, saat 12:41:05, crate::modul::islev",
        ] {
            assert_eq!(scrub(same, &names()), same);
        }
    }

    fn reporter(dir: &Path, on: bool) -> Reporter {
        Reporter::new(dir.join("r.json"), on, names())
    }

    #[test]
    fn nothing_is_kept_without_permission() {
        let dir = tempfile::tempdir().unwrap();
        let mut r = reporter(dir.path(), false);
        r.line("WARN x");
        r.push("ui", "hata", String::new());
        assert!(r.queue.is_empty() && r.recent.is_empty() && !dir.path().join("r.json").exists());
        r.set_on(true);
        r.push("ui", "hata", String::new());
        assert!(dir.path().join("r.json").exists());
        r.set_on(false);
        assert!(r.queue.is_empty() && !dir.path().join("r.json").exists(), "izin kalkınca bekleyenler silinir");
    }

    #[test]
    fn repeats_once_merges_log_and_survives_restart() {
        let dir = tempfile::tempdir().unwrap();
        let mut r = reporter(dir.path(), true);
        r.line("ERROR vulu: oyun açılamadı");
        r.push("log", "oyun açılamadı", String::new());
        r.push("ui", "404", "1.20.1 forge 47.4.0".into());
        r.push("ui", "404", String::new());
        assert_eq!(r.queue.len(), 1, "{:?}", r.queue);
        assert_eq!((r.queue[0].kind.as_str(), r.queue[0].context.len()), ("ui", 1));
        assert!(r.ready().is_empty(), "yeni gelen kısa süre bekler");
        assert_eq!(reporter(dir.path(), true).queue, r.queue);
        for i in 0..MAX_QUEUE + 5 {
            r.push("ui", &format!("h{i}"), String::new());
        }
        assert_eq!(r.queue.len(), MAX_QUEUE);
    }

    #[test]
    fn only_real_errors_are_reported() {
        let job = |e: &str| from_update(&Update::Install(JobUpdate::Failed(e.into()))).map(|r| r.1);
        assert_eq!(job("ağ hatası: maven isteği reddetti (404)").as_deref(), Some("ağ hatası: maven isteği reddetti (404)"));
        assert_eq!(job(t(Msg::NoNetwork)), None);
        assert!(from_update(&Update::PlayFailed("a".into(), t(Msg::GameAlreadyOpen).into())).is_none());
        assert!(from_update(&Update::Notice("x".into())).is_none());
        assert!(from_update(&Update::NeedLogin(Some("şifre yanlış".into()))).is_none());
    }

    /// Genel kayıtçı, günlük katmanı ve gönderme tek testte (kayıtçı süreçte tektir).
    /// `VULU_TEST_API` + `VULU_TEST_TOKEN` verilirse gerçek (yerel) vulu-api'ye gönderir.
    #[tokio::test]
    async fn log_error_reaches_the_server_and_leaves_the_queue() {
        use tracing_subscriber::layer::SubscriberExt;
        let dir = tempfile::tempdir().unwrap();
        let status = std::sync::Arc::new(std::sync::atomic::AtomicU16::new(404));
        let st = status.clone();
        let srv = vulu_net::testsrv::serve_body(move |_, path, body| {
            assert!(path.ends_with("/errors") && body.contains("kaydedilemedi") && !body.contains("Ali Veli"), "{path} {body}");
            vulu_net::testsrv::Reply { status: st.load(std::sync::atomic::Ordering::SeqCst), ..vulu_net::testsrv::Reply::json(r#"{"saved":1}"#) }
        })
        .await;
        let live = std::env::var("VULU_TEST_API").ok();
        let base = live.clone().unwrap_or(format!("http://127.0.0.1:{}", srv.port));
        let net = Net::with_server(vulu_net::ServerConfig { base, static_addrs: vec![], doh: vec![], relays: vec![], cache_path: None }).unwrap();
        net.set_token(std::env::var("VULU_TEST_TOKEN").ok());

        *lock() = Some(reporter(dir.path(), true));
        tracing::subscriber::with_default(tracing_subscriber::registry().with(LogLayer), || {
            tracing::info!("sayılmaz");
            tracing::warn!(n = 3, "önceki uyarı");
            tracing::error!("ayarlar kaydedilemedi: {}", r"C:\Users\Ali Veli\settings.json");
        });
        // başka testler de aynı kayıtçıya yazabilir: yalnız bu rapor kalsın
        let take = || {
            let mut g = lock();
            let r = g.as_mut().unwrap();
            r.queue.retain(|q| q.message.starts_with("ayarlar kaydedilemedi: <yol>"));
            r.queue.iter_mut().for_each(|q| q.at -= 10);
            r.queue.clone()
        };
        let q = take();
        assert_eq!(q.len(), 1);
        assert_eq!(q[0].message, "ayarlar kaydedilemedi: <yol>/settings.json");
        assert!(q[0].context.iter().any(|l| l.ends_with("önceki uyarı n=3")) && !q[0].context.iter().any(|l| l.contains("sayılmaz")), "{:?}", q[0].context);
        if live.is_none() {
            flush(&net).await;
            assert_eq!(take().len(), 1, "sunucu henüz tanımıyorsa sırada kalır");
            status.store(201, std::sync::atomic::Ordering::SeqCst);
        }
        flush(&net).await;
        assert!(take().is_empty());
        *lock() = None;
    }
}
