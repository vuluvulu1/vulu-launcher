//! vulu-play — instance'ı açma akışı (CLI ve pencere ortak): elle indirme denetimi, skin oturumu, Java/yükleyici/dosya
//! hazırlığı, komut satırı ve oyun süreci. Çıktı `Event` olarak bildirilir; bu crate ekrana bir şey yazmaz.

mod ansi;
pub mod logshare;
mod prepare;
mod run;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use vulu_auth::{GameSession, SkinState, authlib};
use vulu_core::instances::ManualDownload;
use vulu_core::settings::{Settings, fit_ram};
use vulu_core::{InstanceMeta, InstanceStore, Paths};
use vulu_launch::args::{GameWindow, LaunchContext};
use vulu_launch::session::Session;
use vulu_net::{Existing, Net};

pub use prepare::{Ready, prepare};
pub use run::{RunOpts, Running, crash_event};

/// Hazırlık aşaması (arayüzdeki metin).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// Paket güncellemesi ya da eksik dosyaların onarımı.
    Pack,
    Java,
    Loader,
    Files,
    Skins,
    Starting,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Stage(Stage),
    Progress { done: u64, total: u64 },
    /// Launcher'ın kendi bilgi satırı (günlük/konsol).
    Log(String),
    /// Oyunun çıktı satırı.
    GameLine(String),
    /// Oyun penceresi açıldı.
    Started,
    /// Oyun çöktü: çökme yardımcısının bulguları (`Exited`'tan önce gelir).
    Crash(CrashReport),
    Exited(ExitInfo),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrashReport {
    /// Çöken instance'ın klasör adı.
    pub folder: String,
    /// Çökme raporu dosyasının adı (`crash-reports/` içinde), yoksa `None`.
    pub report_name: Option<String>,
    pub findings: Vec<vulu_core::crash::Finding>,
    /// Çökmenin suçlusu görünen, kullanıcının kapatabildiği modlar.
    pub culprits: Vec<vulu_core::content::Culprit>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExitInfo {
    pub code: Option<i32>,
    /// Sıfır dışı çıkış ya da pencere açılmadan kapanma.
    pub crashed: bool,
}

impl ExitInfo {
    pub fn from_exit(code: Option<i32>, started: bool) -> Self {
        Self { code, crashed: code != Some(0) || !started }
    }
}

pub type Events = Arc<dyn Fn(Event) + Send + Sync>;

#[derive(Debug)]
pub enum PlayError {
    /// Önce elle indirilip yerine konmalı.
    PendingManual(Vec<ManualDownload>),
    /// Sunucu Minecraft sahipliği istiyor (`ownership-required`).
    Ownership,
    /// Sunucu başka bir nedenle oynamaya izin vermiyor.
    Forbidden(String),
    Other(anyhow::Error),
}

impl std::fmt::Display for PlayError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PlayError::PendingManual(m) => {
                let names: Vec<&str> = m.iter().map(|m| m.title.as_str()).collect();
                write!(f, "önce elle indirilecek dosyalar yerine konmalı: {}", names.join(", "))
            }
            PlayError::Ownership => f.write_str(OWNERSHIP_TEXT),
            PlayError::Forbidden(m) => f.write_str(m),
            PlayError::Other(e) => write!(f, "{e:#}"),
        }
    }
}

impl std::error::Error for PlayError {}

impl From<anyhow::Error> for PlayError {
    fn from(e: anyhow::Error) -> Self {
        PlayError::Other(e)
    }
}

/// Sunucunun "Ayarlar → Hesap" diyen metni yerine (Rust launcher'da Microsoft bağlama yok).
pub const OWNERSHIP_TEXT: &str = "Bu sunucuda oynamak için Minecraft hesabının vulu hesabına bağlı olması gerekiyor.";

/// Instance RAM'i: instance → ayarlar → 4 GB; seçenekte olmayan değer en yakın küçüğe iner.
pub fn ram_for(meta: &InstanceMeta, s: &Settings) -> u32 {
    let gb = if meta.ram_gb > 0 {
        meta.ram_gb
    } else if s.default_ram_gb > 0 {
        s.default_ram_gb
    } else {
        4
    };
    fit_ram(gb)
}

/// Skin oturumunun sonucu.
#[derive(Debug)]
pub enum SkinOutcome {
    /// Oturum + authlib-injector jar'ı (indirilemediyse `None`).
    Skins(GameSession, Option<PathBuf>),
    Skinless(String),
    TimedOut,
    Forbidden { message: String, code: Option<String> },
    /// Çevrimdışı oynanıyor: istek yapılmadı.
    Offline,
}

/// Oturum ve ajan argümanları; sunucu izin vermiyorsa hata.
pub fn session_for(o: SkinOutcome, user: &str) -> Result<(Session, Vec<String>), PlayError> {
    match o {
        SkinOutcome::Skins(gs, Some(jar)) => {
            let agent = vulu_auth::agent_args(&jar, &gs);
            let s = Session {
                name: gs.name.clone(),
                uuid: gs.profile_id.clone(),
                access_token: gs.access_token.clone(),
                user_type: "mojang".into(),
                xuid: None,
                client_id: None,
            };
            Ok((s, agent))
        }
        SkinOutcome::Forbidden { code, .. } if code.as_deref() == Some("ownership-required") => Err(PlayError::Ownership),
        SkinOutcome::Forbidden { message, .. } => Err(PlayError::Forbidden(message)),
        _ => Ok((Session::offline(user), vec![])),
    }
}

/// Oyun oturumunu ve authlib-injector'ı alır (C# `PrepareSkinsAsync`). Çevrimdışında istek yapılmaz.
pub async fn fetch_skins(net: &Net, authlib_dir: &Path, user: &str, offline: bool, log: &(dyn Fn(&str) + Sync)) -> SkinOutcome {
    if offline {
        return SkinOutcome::Offline;
    }
    match vulu_auth::game_session(net, user).await {
        Ok(SkinState::Skins(gs)) => {
            let jar = authlib::ensure(net, authlib_dir, authlib::LATEST_URL, log).await;
            SkinOutcome::Skins(gs, jar)
        }
        Ok(SkinState::Skinless(why)) => SkinOutcome::Skinless(why),
        Err(vulu_auth::Error::Forbidden { message, code }) => SkinOutcome::Forbidden { message, code },
        Err(e) => SkinOutcome::Skinless(e.to_string()),
    }
}

/// Bir instance'ı açmak için gerekenler.
pub struct Play<'a> {
    pub net: &'a Net,
    pub paths: &'a Paths,
    pub settings: &'a Settings,
    pub account: &'a str,
    pub offline: bool,
    /// Var olan dosyalar nasıl denetlensin (açılışta boyut; CLI `--verify` ile sha1).
    pub existing: Existing,
    pub quick_play_world: Option<String>,
    /// Açılınca bağlanılacak sunucu adresi.
    pub quick_play_server: Option<String>,
    pub events: Events,
}

/// Ayarlardaki oyun penceresi.
pub fn window_for(s: &Settings) -> Option<GameWindow> {
    (s.fullscreen || (s.game_width > 0 && s.game_height > 0))
        .then_some(GameWindow { width: s.game_width, height: s.game_height, fullscreen: s.fullscreen })
}

/// Ayarlarda kendi Java seçildiyse onun yolu.
pub fn java_override(s: &Settings) -> Option<PathBuf> {
    (s.java_mode() == "custom")
        .then(|| s.custom_java_path.as_deref().map(str::trim).filter(|p| !p.is_empty()).map(PathBuf::from))
        .flatten()
}

/// Yükleyici yükseltilirken denenecek sürümler: `min`'e yeten ilk önerilen, sonra `min`'in kendisi.
fn newer_choices(listed: Vec<String>, min: String) -> Vec<String> {
    use vulu_core::modscan::numbers;
    let best = listed.into_iter().find(|v| numbers(v) >= numbers(&min));
    best.into_iter().filter(|b| *b != min).chain([min.clone()]).collect()
}

/// Instance'ı açar (C# `LaunchAsync`). Dönen `Running` beklenerek oyunun çıktısı ve çıkışı alınır.
pub async fn launch(p: &Play<'_>, folder: &str) -> Result<Running, PlayError> {
    let store = InstanceStore::new(&p.paths.instances());
    let mut meta = store.get(folder).map_err(|e| PlayError::Other(e.into()))?;
    let settings = &meta.game.over(p.settings);
    // Elle indirilip yerine konmuş (sha1'i tutan) dosyalar listeden düşer
    let before = meta.pending_manual.len();
    let dir = store.path_of(&meta.folder);
    meta.pending_manual.retain(|m| !vulu_core::pack_apply::manual_in_place(&dir, m));
    if meta.pending_manual.len() != before {
        store.save(&meta).map_err(|e| PlayError::Other(e.into()))?;
    }
    if !meta.pending_manual.is_empty() {
        return Err(PlayError::PendingManual(meta.pending_manual.clone()));
    }

    // Java'nın okuyamayacağı harfler varsa klasörlere düz harfli bağlar (klasör önce var olmalı)
    let core = p.paths.core();
    let _ = std::fs::create_dir_all(&core);
    let _ = std::fs::create_dir_all(p.paths.authlib());
    let authlib = ansi::safe(&p.paths.authlib(), &core);
    let (dir, core) = (ansi::safe(&dir, &core), ansi::safe(&core, &core));

    // Skin oturumu dosya hazırlığıyla eşzamanlı; sunucu yavaşsa en fazla 6 sn beklenir (C# gibi)
    let skins = {
        let net = p.net.clone();
        let dir = authlib;
        let user = p.account.to_string();
        let offline = p.offline;
        let ev = p.events.clone();
        tokio::spawn(async move { fetch_skins(&net, &dir, &user, offline, &move |s: &str| ev(Event::Log(s.to_string()))).await })
    };

    let loader = (meta.loader != "vanilla").then(|| format!("{}:{}", meta.loader, meta.loader_version.clone().unwrap_or_default()));
    let open_parts = || vulu_launch::mmc::Parts::open(&dir, &meta.mc_version, meta.loader_version.as_deref()).map_err(|e| PlayError::Other(e.into()));
    let parts = open_parts()?;
    // eklenen mod kurulu yükleyiciden yenisini istiyorsa oyun açılmaz: istenen sürümle açılır
    let newer = match meta.loader_version.clone().filter(|_| !parts.as_ref().is_some_and(vulu_launch::mmc::Parts::own_loader)) {
        Some(current) => {
            let (d, l) = (dir.clone(), meta.loader.clone());
            tokio::task::spawn_blocking(move || vulu_core::modscan::newer_loader(&d, &l, &current)).await.ok().flatten()
        }
        None => None,
    };
    // Prism parçaları paketin yazdığı sürüme bağlıdır: onlarda yükseltme kaydedilmez
    let keep = parts.is_none();
    let mut raised = None;
    if let Some((min, file)) = newer {
        // modun yazdığı en düşük sürüm çoğu zaman yetmez (Create "47.1.3" der, 47.2 ister): önce önerilen sürüm
        let listed = match vulu_launch::loader::Loader::parse(&meta.loader) {
            Some(l) => vulu_launch::catalog::loader_versions(p.net, l, &meta.mc_version).await.unwrap_or_default(),
            None => vec![],
        };
        for v in newer_choices(listed, min) {
            let wanted = format!("{}:{v}", meta.loader);
            (p.events)(Event::Log(format!("{file} daha yeni bir yükleyici istiyor: {wanted} ile açılıyor.")));
            match prepare(p.net, &core, &meta.mc_version, Some(&wanted), java_override(settings), open_parts()?, p.existing, &p.events).await {
                Ok(r) => {
                    raised = Some((r, v));
                    break;
                }
                Err(e) => (p.events)(Event::Log(format!("{wanted} kurulamadı: {e:#}"))),
            }
        }
    }
    let ready = match raised {
        Some((r, v)) => {
            // sonraki açılışta aynı iş yapılmasın, çevrimdışı da açılsın
            if keep {
                let mut saved = store.get(folder).map_err(|e| PlayError::Other(e.into()))?;
                saved.loader_version = Some(v);
                store.save(&saved).map_err(|e| PlayError::Other(e.into()))?;
            }
            r
        }
        None => prepare(p.net, &core, &meta.mc_version, loader.as_deref(), java_override(settings), parts, p.existing, &p.events).await?,
    };

    (p.events)(Event::Stage(Stage::Skins));
    let outcome = match tokio::time::timeout(Duration::from_secs(6), skins).await {
        Ok(Ok(o)) => o,
        Ok(Err(e)) => return Err(PlayError::Other(anyhow::anyhow!("skin görevi çöktü: {e}"))),
        Err(_) => SkinOutcome::TimedOut,
    };
    let note = match &outcome {
        SkinOutcome::Skins(_, Some(_)) => "Skinler etkin.".to_string(),
        SkinOutcome::Skins(_, None) => "authlib-injector yok; oyun varsayılan skinlerle açılıyor.".to_string(),
        SkinOutcome::Skinless(why) => format!("skinsiz açılıyor: {why}"),
        SkinOutcome::TimedOut => "Skin sunucusu yanıt vermedi; oyun varsayılan skinlerle açılıyor.".to_string(),
        SkinOutcome::Offline => "Çevrimdışı: oyun varsayılan skinlerle açılıyor.".to_string(),
        SkinOutcome::Forbidden { .. } => String::new(),
    };
    let (session, mut agent_jvm) = session_for(outcome, p.account)?;
    (p.events)(Event::Log(note));

    ready.prepared.place_resources(&dir).map_err(|e| PlayError::Other(e.into()))?;
    match vulu_launch::javafix::ensure(p.net, &core, &dir, &meta.mc_version, &ready.prepared.libs).await {
        Ok(true) => (p.events)(Event::Log("Bu Forge sürümü Java 8'de çökmesin diye LegacyJavaFixer eklendi.".into())),
        Ok(false) => {}
        // ağ yoksa oyun yine denenir
        Err(e) => (p.events)(Event::Log(format!("LegacyJavaFixer eklenemedi, oyun açılmayabilir: {e}"))),
    }
    let max_ram_mb = ram_for(&meta, settings) * 1024;
    let typed = vulu_launch::jvm::split(settings.jvm_args.as_deref().unwrap_or(""));
    let (user_jvm, dropped) = vulu_launch::jvm::fit(typed, vulu_launch::jvm::major_of(&ready.java), max_ram_mb);
    if !dropped.is_empty() {
        (p.events)(Event::Log(format!("Bu Java ile çalışmayan argümanlar verilmedi: {}", dropped.join(" "))));
    }
    agent_jvm.extend(ready.jvm_args);
    let ctx = LaunchContext {
        core,
        game_dir: dir,
        java: ready.java,
        max_ram_mb,
        agent_jvm,
        user_jvm,
        session: session.clone(),
        launcher_name: "vulu".into(),
        launcher_version: vulu_core::VERSION.into(),
        quick_play_world: p.quick_play_world.clone(),
        quick_play_server: p.quick_play_server.clone(),
        window: window_for(settings),
    };
    let cmd = vulu_launch::args::build(&ready.prepared.version, &ready.prepared.libs, &ctx, &vulu_launch::Env::current())
        .map_err(|e| PlayError::Other(e.into()))?;
    (p.events)(Event::Stage(Stage::Starting));
    Running::spawn(&cmd, session.name.clone(), p.events.clone()).map_err(PlayError::Other)
}

#[cfg(test)]
mod tests {
    use super::*;
    use vulu_core::InstanceMeta;
    use vulu_core::settings::Settings;

    #[test]
    fn ram_for_falls_back_meta_settings_default() {
        let mut meta = InstanceMeta::default();
        let mut s = Settings::default();
        assert_eq!(ram_for(&meta, &s), 4);
        s.default_ram_gb = 12;
        assert_eq!(ram_for(&meta, &s), 12);
        meta.ram_gb = 10; // seçenekte yok → en yakın küçük
        assert_eq!(ram_for(&meta, &s), 8);
    }

    #[test]
    fn newer_loader_prefers_the_recommended_version_that_is_enough() {
        let l = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(newer_choices(l(&["47.4.10", "47.4.32", "47.1.3"]), "47.1.3".into()), ["47.4.10", "47.1.3"]);
        assert_eq!(newer_choices(l(&["47.1.0", "47.4.32"]), "47.2.0".into()), ["47.4.32", "47.2.0"]);
        assert_eq!(newer_choices(vec![], "0.19.4".into()), ["0.19.4"]);
    }

    fn gs() -> vulu_auth::GameSession {
        vulu_auth::GameSession {
            access_token: "tok".into(),
            profile_id: "0123456789abcdef0123456789abcdef".into(),
            name: "Ali".into(),
            api_root: "https://x/api/yggdrasil".into(),
            metadata: "{}".into(),
        }
    }

    #[test]
    fn session_for_maps_each_outcome() {
        let (s, agent) = session_for(SkinOutcome::Skins(gs(), Some("/a/authlib.jar".into())), "ali").unwrap();
        assert_eq!((s.name.as_str(), s.uuid.as_str(), s.user_type.as_str()), ("Ali", "0123456789abcdef0123456789abcdef", "mojang"));
        assert!(agent[0].starts_with("-javaagent:/a/authlib.jar="));
        for o in [
            SkinOutcome::Skins(gs(), None),
            SkinOutcome::Skinless("x".into()),
            SkinOutcome::TimedOut,
            SkinOutcome::Offline,
        ] {
            let (s, agent) = session_for(o, "ali").unwrap();
            assert_eq!(s, vulu_launch::session::Session::offline("ali"));
            assert!(agent.is_empty());
        }
        let e = session_for(SkinOutcome::Forbidden { message: "yasak".into(), code: None }, "ali").unwrap_err();
        assert!(matches!(e, PlayError::Forbidden(ref m) if m == "yasak"), "{e:?}");
    }

    #[test]
    fn ownership_code_maps_to_ownership_error() {
        let o = SkinOutcome::Forbidden { message: "Ayarlar → Hesap".into(), code: Some("ownership-required".into()) };
        assert!(matches!(session_for(o, "ali").unwrap_err(), PlayError::Ownership));
    }

    #[tokio::test]
    async fn offline_skips_skin_request() {
        let srv = vulu_net::testsrv::serve(|_, _| vulu_net::testsrv::Reply::json("{}")).await;
        let net = vulu_net::Net::with_server(vulu_net::ServerConfig {
            base: format!("http://127.0.0.1:{}", srv.port),
            static_addrs: vec![],
            doh: vec![],
            relays: vec![],
            cache_path: None,
        })
        .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let o = fetch_skins(&net, dir.path(), "ali", true, &|_| {}).await;
        assert!(matches!(o, SkinOutcome::Offline));
        assert_eq!(srv.hits(), 0);
    }

    #[test]
    fn window_and_java_from_settings() {
        let mut s = Settings::default();
        assert_eq!(window_for(&s), None);
        assert_eq!(java_override(&s), None);
        s.game_width = 1280;
        s.game_height = 720;
        assert_eq!(window_for(&s), Some(GameWindow { width: 1280, height: 720, fullscreen: false }));
        s.java_mode = Some("custom".into());
        assert_eq!(java_override(&s), None, "yol boşsa otomatik");
        s.custom_java_path = Some(" /opt/j/bin/java ".into());
        assert_eq!(java_override(&s), Some(PathBuf::from("/opt/j/bin/java")));
    }

    #[test]
    fn exit_info_crash_rules() {
        assert!(!ExitInfo::from_exit(Some(0), true).crashed);
        assert!(ExitInfo::from_exit(Some(1), true).crashed);
        assert!(ExitInfo::from_exit(Some(0), false).crashed, "pencere açılmadan kapandı");
    }
}
