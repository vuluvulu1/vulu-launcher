//! Denetleyici: arayüzden gelen komutları arka planda (tokio) çalıştırır, sonuçları `Update` olarak arayüze iletir.

use std::sync::{Arc, Mutex};

use tokio::sync::mpsc;
use vulu_auth::{Auth, KeyringStore};
use vulu_core::pack_apply::{self, Job};
use vulu_core::settings::Settings;
use vulu_core::ui_state::UiState;
use vulu_core::{InstanceStore, Paths, packs};
use vulu_net::{CancellationToken, Net, ServerConfig};
use vulu_play::{Event, PlayError};

use crate::messages::{Msg, t};
use crate::state::{Announce, InstanceView, JobUpdate, PackRow, Profile, SettingsForm, Update};

/// Arayüzden denetleyiciye.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cmd {
    Login { user: String, pass: String },
    Logout,
    Play { folder: String, update: bool },
    InstallPack(String),
    CancelJob,
    /// Seçim değişti (ui-state.json'a yazılır).
    Select(String),
    LoadPacks,
    DeleteInstance(String),
    SetRam { folder: String, gb: u32 },
    OpenFolder(String),
    OpenUrl(String),
    RecheckManual(String),
    SaveSettings(SettingsForm),
    SeenAnnouncement(String),
    LoadProfile,
    ChangePassword { current: String, new: String },
    /// Dosya seçiciyle skin yükle (model: ince mi).
    PickSkin { slim: bool },
    ResetSkin,
    SetSkinModel(bool),
    /// Dosya seçiciyle Java seç.
    PickJava,
    OpenLogs,
    /// Çevrimdışıyken yeniden bağlanmayı dene (kayıtlı oturumla).
    Reconnect,
}

pub type Sink = Arc<dyn Fn(Update) + Send + Sync>;

/// Sistem dosya seçicisi (Linux: XDG portalı). Kapatılırsa `None`.
async fn pick_file(title: &str, filter: &str, ext: &[&str]) -> Option<std::path::PathBuf> {
    let mut d = rfd::AsyncFileDialog::new().set_title(title);
    if !ext.is_empty() {
        d = d.add_filter(filter, ext);
    }
    d.pick_file().await.map(|f| f.path().to_path_buf())
}

/// Adresi varsayılan tarayıcıda / klasörü dosya yöneticisinde açar.
pub fn open_url(target: &str) {
    let r = if cfg!(windows) {
        std::process::Command::new("explorer").arg(target).spawn()
    } else {
        std::process::Command::new("xdg-open").arg(target).spawn()
    };
    if let Err(e) = r {
        tracing::warn!("açılamadı ({target}): {e}");
    }
}

/// Sunucuya şu an ulaşılamıyor mu (bağlantı, zaman aşımı, 5xx, 429): kayıtlı hesapla çevrimdışı açılır.
pub fn is_offline_error(e: &vulu_auth::Error) -> bool {
    match e {
        vulu_auth::Error::Net(n) => n.is_transient(),
        _ => false,
    }
}

/// Oturum sunucuda geçersiz (süresi doldu, hesap kapandı): giriş kartına dönülür.
fn session_lost(e: &vulu_auth::Error) -> bool {
    matches!(e, vulu_auth::Error::SessionExpired | vulu_auth::Error::Net(vulu_net::Error::Api { status: 401, .. }))
}

/// Giriş/oturum hatasının kullanıcıya gösterilen metni (bilinenler geçerli dilde, gerisi sunucunun metni).
pub fn auth_error_text(e: &vulu_auth::Error) -> String {
    match e {
        vulu_auth::Error::SessionExpired => t(Msg::SessionExpired).into(),
        e if is_offline_error(e) => t(Msg::NoNetwork).into(),
        e => e.to_string(),
    }
}

struct Worker {
    paths: Paths,
    net: Net,
    sink: Sink,
    user: Mutex<Option<String>>,
    online: Mutex<bool>,
    job: Mutex<Option<CancellationToken>>,
    /// settings.json / ui-state.json oku-değiştir-yaz sırası (eşzamanlı yazımlar birbirini ezmesin).
    files: Mutex<()>,
}

/// İşçiyi başlatır; açılışta kayıtlı oturumla şifresiz giriş dener.
pub fn spawn(rt: &tokio::runtime::Runtime, paths: Paths, sink: Sink) -> anyhow::Result<(mpsc::UnboundedSender<Cmd>, Shutdown)> {
    let net = Net::with_server(ServerConfig::vulu(Some(paths.server_address())))?;
    let w = Worker::new(paths, net, sink);
    let (tx, rx) = mpsc::unbounded_channel::<Cmd>();
    let w2 = w.clone();
    rt.spawn(async move {
        // Çökmüş kurulumların yarım instance'ları: yalnız burada, hiçbir komut işlenmeden ve liste ilk gönderilmeden
        // önce süpürülür (Reconnect'in startup'ı sürerken kurulum olabilir, orada süpürülmez).
        for folder in w2.store().sweep_unfinished() {
            tracing::info!("yarım kurulum klasörü silindi: {folder}");
        }
        w2.clone().startup().await;
        run_loop(w2, rx).await;
    });
    Ok((tx, Shutdown(w)))
}

/// Komut döngüsü: dosya yazan kısa komutlar sırayla (gönderildiği sırada) işlenir, uzun işler ayrı görevde.
async fn run_loop(w: Arc<Worker>, mut rx: mpsc::UnboundedReceiver<Cmd>) {
    while let Some(cmd) = rx.recv().await {
        let w = w.clone();
        if matches!(cmd, Cmd::SaveSettings(_) | Cmd::SeenAnnouncement(_) | Cmd::Select(_) | Cmd::CancelJob) {
            w.handle(cmd).await;
        } else {
            tokio::spawn(async move { w.handle(cmd).await });
        }
    }
}

/// Çıkışta süren kurulumu iptal edip temizliğini bekler.
pub struct Shutdown(Arc<Worker>);

impl Shutdown {
    pub fn run(&self, rt: &tokio::runtime::Runtime) {
        rt.block_on(self.0.shutdown(std::time::Duration::from_secs(5)));
    }
}

impl Worker {
    fn new(paths: Paths, net: Net, sink: Sink) -> Arc<Self> {
        Arc::new(Worker {
            paths,
            net,
            sink,
            user: Mutex::new(None),
            online: Mutex::new(true),
            job: Mutex::new(None),
            files: Mutex::new(()),
        })
    }

    fn auth(&self) -> Auth<KeyringStore> {
        Auth::new(self.net.clone(), KeyringStore::default()).with_lock(&self.paths.data.join("auth.lock"))
    }

    fn send(&self, u: Update) {
        (self.sink)(u)
    }

    /// Kurulum sürüyorsa iptal eder, yarım instance temizlenene kadar (en çok `limit`) bekler.
    async fn shutdown(&self, limit: std::time::Duration) {
        if let Some(t) = self.job.lock().unwrap().as_ref() {
            t.cancel();
        }
        let until = std::time::Instant::now() + limit;
        while self.job.lock().unwrap().is_some() && std::time::Instant::now() < until {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    }

    fn ui_state(&self) -> UiState {
        UiState::load(&self.paths.ui_state())
    }

    async fn startup(self: Arc<Self>) {
        let forced_offline = std::env::var_os("VULU_FORCE_OFFLINE").is_some();
        let result = if forced_offline { None } else { Some(self.auth().resume().await) };
        match result {
            Some(Ok(acc)) => self.logged_in(acc.username).await,
            Some(Err(e)) if !is_offline_error(&e) => {
                let msg = match e {
                    vulu_auth::Error::NotLoggedIn => None,
                    other => Some(auth_error_text(&other)),
                };
                self.send(Update::NeedLogin(msg));
            }
            // Ağ yok: keyring'de hesap varsa çevrimdışı ana ekran
            _ => match self.auth().current() {
                Ok(Some(user)) => {
                    tracing::info!("çevrimdışı açılış: {user}");
                    *self.online.lock().unwrap() = false;
                    *self.user.lock().unwrap() = Some(user.clone());
                    let can_offline = crate::state::offline_allowed(&self.ui_state(), &user);
                    self.send(Update::LoggedIn { user, online: false, can_offline });
                    self.refresh_instances().await;
                }
                _ => self.send(Update::NeedLogin(None)),
            },
        }
    }

    /// Giriş sonrası: sahiplik kaydını güncelle, ana ekranı aç, listeyi yükle.
    async fn logged_in(&self, user: String) {
        *self.online.lock().unwrap() = true;
        *self.user.lock().unwrap() = Some(user.clone());
        let me = vulu_auth::me(&self.net).await;
        let st = {
            let _f = self.files.lock().unwrap();
            let mut st = self.ui_state();
            match me {
                Ok(me) => {
                    st.set_owner(&user, me.owns_minecraft);
                    if let Err(e) = st.save(&self.paths.ui_state()) {
                        tracing::warn!("ui-state yazılamadı: {e}");
                    }
                }
                Err(e) => tracing::warn!("profil alınamadı: {e}"),
            }
            st
        };
        self.send(Update::LoggedIn { user: user.clone(), online: true, can_offline: crate::state::offline_allowed(&st, &user) });
        self.refresh_instances().await;
        match vulu_auth::announcement(&self.net).await {
            Ok(a) => self.send(Update::Announcement(a.map(|a| Announce {
                id: a.id,
                text: a.text,
                author: a.author,
                date: a.created_at.chars().take(10).collect(),
            }))),
            Err(e) => tracing::warn!("duyuru alınamadı: {e}"),
        }
    }

    async fn refresh_instances(&self) {
        let store = InstanceStore::new(&self.paths.instances());
        let list = store.list();
        let online = *self.online.lock().unwrap();
        let remote = if online { packs::list(&self.net).await.unwrap_or_default() } else { vec![] };
        let views: Vec<InstanceView> = list
            .iter()
            .map(|m| InstanceView::new(m, m.shared_pack_id.as_deref().and_then(|id| remote.iter().find(|p| p.id == id))))
            .collect();
        self.send(Update::Instances(views));
    }

    async fn handle(self: Arc<Self>, cmd: Cmd) {
        match cmd {
            Cmd::Login { user, pass } => match self.auth().login(&user, &pass).await {
                Ok(acc) => self.logged_in(acc.username).await,
                Err(e) => self.send(Update::NeedLogin(Some(auth_error_text(&e)))),
            },
            Cmd::Logout => {
                if let Err(e) = self.auth().logout().await {
                    tracing::warn!("çıkış: {e}");
                }
                *self.user.lock().unwrap() = None;
                self.send(Update::NeedLogin(None));
            }
            Cmd::Play { folder, update } => self.play(folder, update).await,
            Cmd::InstallPack(id) => self.install(id).await,
            Cmd::CancelJob => {
                if let Some(t) = self.job.lock().unwrap().as_ref() {
                    t.cancel();
                }
            }
            Cmd::Select(folder) => {
                let _f = self.files.lock().unwrap();
                let mut st = self.ui_state();
                st.selected = Some(folder);
                let _ = st.save(&self.paths.ui_state());
            }
            Cmd::LoadPacks => self.load_packs().await,
            Cmd::DeleteInstance(folder) => {
                if let Err(e) = self.store().delete(&folder) {
                    tracing::error!("silinemedi ({folder}): {e}");
                }
                self.refresh_instances().await;
            }
            Cmd::SetRam { folder, gb } => {
                let store = self.store();
                if let Ok(mut meta) = store.get(&folder) {
                    meta.ram_gb = gb;
                    if let Err(e) = store.save(&meta) {
                        tracing::error!("RAM kaydedilemedi: {e}");
                    }
                }
                self.refresh_instances().await;
            }
            Cmd::OpenFolder(folder) => open_url(&self.store().path_of(&folder).display().to_string()),
            Cmd::OpenUrl(url) => open_url(&url),
            Cmd::RecheckManual(folder) => {
                let store = self.store();
                if let Ok(mut meta) = store.get(&folder) {
                    let dir = store.path_of(&folder);
                    let before = meta.pending_manual.len();
                    meta.pending_manual.retain(|m| !pack_apply::manual_in_place(&dir, m));
                    if meta.pending_manual.len() != before {
                        let _ = store.save(&meta);
                    }
                }
                self.refresh_instances().await;
            }
            Cmd::SaveSettings(form) => {
                let _f = self.files.lock().unwrap();
                let path = self.paths.settings();
                let mut s = Settings::load_or_default(&path);
                form.apply_to(&mut s);
                if let Err(e) = s.save(&path) {
                    tracing::error!("ayarlar kaydedilemedi: {e}");
                }
            }
            Cmd::SeenAnnouncement(id) => {
                let _f = self.files.lock().unwrap();
                let mut st = self.ui_state();
                st.seen_announcement = Some(id);
                if let Err(e) = st.save(&self.paths.ui_state()) {
                    tracing::warn!("ui-state yazılamadı: {e}");
                }
            }
            Cmd::LoadProfile => self.load_profile().await,
            Cmd::ChangePassword { current, new } => {
                let r = self.auth().change_password(&current, &new).await.map(|_| t(Msg::PasswordChanged).to_string());
                self.account_done(r, false).await;
            }
            Cmd::PickSkin { slim } => {
                let r = match pick_file(t(Msg::PickSkin), "PNG", &["png"]).await {
                    None => Ok(String::new()),
                    Some(path) => self.upload_skin(&path, slim).await,
                };
                self.account_done(r, true).await;
            }
            Cmd::ResetSkin => {
                let r = vulu_auth::reset_skin(&self.net).await.map(|_| t(Msg::SkinReset).to_string());
                self.account_done(r, true).await;
            }
            Cmd::SetSkinModel(slim) => {
                let r = vulu_auth::set_skin_model(&self.net, slim).await.map(|_| String::new());
                self.account_done(r, true).await;
            }
            Cmd::PickJava => {
                if let Some(path) = pick_file(t(Msg::PickJava), "Java", if cfg!(windows) { &["exe"] } else { &[] }).await {
                    let _f = self.files.lock().unwrap();
                    let p = self.paths.settings();
                    let mut s = Settings::load_or_default(&p);
                    s.java_mode = Some("custom".into());
                    s.custom_java_path = Some(path.display().to_string());
                    if let Err(e) = s.save(&p) {
                        tracing::error!("ayarlar kaydedilemedi: {e}");
                    }
                    self.send(Update::Settings(SettingsForm::from_settings(&s)));
                }
            }
            Cmd::OpenLogs => open_url(&self.paths.logs().display().to_string()),
            Cmd::Reconnect => self.clone().startup().await,
        }
    }

    async fn load_profile(&self) {
        let profile = match vulu_auth::me(&self.net).await {
            Ok(me) => {
                let skin = if me.skin_hash.is_empty() {
                    None
                } else {
                    vulu_auth::skin_png(&self.net, &me.skin_hash).await.map(|b| b.to_vec()).ok()
                };
                Profile { skin, slim: me.slim }
            }
            Err(e) if session_lost(&e) => {
                self.send(Update::NeedLogin(Some(t(Msg::SessionExpired).into())));
                return;
            }
            Err(e) => {
                tracing::warn!("profil alınamadı: {e}");
                Profile::default()
            }
        };
        self.send(Update::Profile(profile));
    }

    async fn upload_skin(&self, path: &std::path::Path, slim: bool) -> vulu_auth::Result<String> {
        let png = std::fs::read(path).map_err(|e| vulu_auth::Error::Invalid(format!("{}: {e}", t(Msg::FileUnreadable))))?;
        vulu_auth::check_skin(&png)?;
        vulu_auth::upload_skin(&self.net, png.into(), slim).await?;
        Ok(t(Msg::SkinUploaded).into())
    }

    /// Hesap işi bitti: sonucu bildir (oturum geçersizse giriş kartına dön), gerekirse profili yenile.
    async fn account_done(&self, r: vulu_auth::Result<String>, reload: bool) {
        match r {
            Ok(text) => {
                self.send(Update::AccountMsg { ok: true, text });
                if reload {
                    self.load_profile().await;
                }
            }
            Err(e) if session_lost(&e) => {
                self.send(Update::AccountMsg { ok: false, text: String::new() });
                self.send(Update::NeedLogin(Some(t(Msg::SessionExpired).into())));
            }
            Err(e) => self.send(Update::AccountMsg { ok: false, text: auth_error_text(&e) }),
        }
    }

    fn store(&self) -> InstanceStore {
        InstanceStore::new(&self.paths.instances())
    }

    async fn load_packs(&self) {
        let installed = self.store().list();
        match packs::list(&self.net).await {
            Ok(list) => {
                let rows = list
                    .iter()
                    .map(|p| {
                        let mut meta = vec![p.mc_version.clone()];
                        if !p.loader.is_empty() && p.loader != "vanilla" {
                            meta.push(p.loader.clone());
                        }
                        meta.push(format!("{} {}", p.mods.len(), t(Msg::ContentCount)));
                        PackRow {
                            id: p.id.clone(),
                            name: p.name.clone(),
                            meta: meta.join(" · "),
                            installed: installed.iter().any(|m| m.shared_pack_id.as_deref() == Some(p.id.as_str())),
                        }
                    })
                    .collect();
                self.send(Update::Packs(rows));
            }
            Err(e) => self.send(Update::Job(JobUpdate::Failed(format!("{}: {e}", t(Msg::PacksFailed))))),
        }
    }

    async fn play(&self, folder: String, update: bool) {
        let Some(user) = self.user.lock().unwrap().clone() else { return };
        let sink = self.sink.clone();
        let events: vulu_play::Events = Arc::new(move |e| sink(Update::Play(e)));
        if update {
            let cancel = CancellationToken::new();
            let ev = events.clone();
            let log: Box<dyn Fn(&str) + Send + Sync> = Box::new(move |s| ev(Event::Log(s.to_string())));
            let store = InstanceStore::new(&self.paths.instances());
            let key = store.try_load(&folder).and_then(|m| m.shared_pack_id).unwrap_or_default();
            if let Err(e) = pack_apply::update(&self.net, &store, &key, &Job { cancel: &cancel, log: &*log }).await {
                self.send(Update::PlayFailed(format!("{}: {e}", t(Msg::UpdateFailed))));
                return;
            }
        }
        let settings = Settings::load_or_default(&self.paths.settings());
        let play = vulu_play::Play {
            net: &self.net,
            paths: &self.paths,
            settings: &settings,
            account: &user,
            offline: !*self.online.lock().unwrap(),
            existing: vulu_net::Existing::Size,
            quick_play_world: None,
            events,
        };
        match vulu_play::launch(&play, &folder).await {
            Ok(running) => {
                if let Err(e) = running.wait().await {
                    self.send(Update::PlayFailed(format!("{e:#}")));
                }
            }
            Err(PlayError::Other(e)) => {
                tracing::error!("oyun açılamadı: {e:#}");
                self.send(Update::PlayFailed(format!("{e:#}")));
            }
            Err(PlayError::Ownership) => self.send(Update::PlayFailed(t(Msg::Ownership).into())),
            Err(e) => self.send(Update::PlayFailed(e.to_string())),
        }
        if update {
            self.refresh_instances().await;
        }
    }

    async fn install(&self, id: String) {
        let cancel = CancellationToken::new();
        *self.job.lock().unwrap() = Some(cancel.clone());
        let sink = self.sink.clone();
        let log: Box<dyn Fn(&str) + Send + Sync> = Box::new(move |s| sink(Update::Job(JobUpdate::Progress { text: s.to_string() })));
        let store = InstanceStore::new(&self.paths.instances());
        let r = pack_apply::install(&self.net, &store, &id, &Job { cancel: &cancel, log: &*log }).await;
        *self.job.lock().unwrap() = None;
        match r {
            Ok(meta) => {
                self.refresh_instances().await;
                self.send(Update::Job(JobUpdate::Done { folder: meta.folder }));
                self.load_packs().await;
            }
            Err(_) if cancel.is_cancelled() => self.send(Update::Job(JobUpdate::Cancelled)),
            Err(e) => self.send(Update::Job(JobUpdate::Failed(e.to_string()))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::state::{JobUpdate, Update};
    use std::sync::Mutex as StdMutex;
    use vulu_net::testsrv::{Reply, serve};

    /// Paket listesi + tek mod; mod indirmesi `delay` kadar sürer.
    async fn pack_server(delay: std::time::Duration) -> u16 {
        let body = b"mod".to_vec();
        let sha = {
            use sha1::Digest;
            hex::encode(sha1::Sha1::digest(&body))
        };
        let pack = serde_json::json!({
            "id": "p1", "name": "Deneme", "mcVersion": "26.3", "loader": "fabric", "loaderVersion": "0.20.1", "revision": 1,
            "mods": [{"projectId": "M", "versionId": "1", "title": "M", "file": "mods/m.jar",
                      "url": "https://cdn.modrinth.com/data/M/1.jar", "sha1": sha, "size": 3, "mirrored": true}]
        });
        let srv = serve(move |_, path| match path {
            "/api/packs" => Reply::json(&serde_json::to_string(&vec![&pack]).unwrap()),
            "/api/packs/p1" => Reply::json(&pack.to_string()),
            // boş zip (yalnız merkezi dizin sonu)
            "/api/packs/p1/overrides" => {
                let mut z = b"PK\x05\x06".to_vec();
                z.extend_from_slice(&[0; 18]);
                Reply { status: 200, content_type: "application/zip", body: z }
            }
            p if p.starts_with("/api/packs/blob/") => {
                std::thread::sleep(delay);
                Reply { status: 200, content_type: "application/octet-stream", body: body.clone() }
            }
            _ => Reply::status(404, r#"{"error":"yok"}"#),
        })
        .await;
        let port = srv.port;
        std::mem::forget(srv);
        port
    }

    fn worker(port: u16, dir: &std::path::Path) -> (Arc<Worker>, Arc<StdMutex<Vec<Update>>>) {
        let got = Arc::new(StdMutex::new(Vec::new()));
        let g = got.clone();
        let net = vulu_net::Net::with_server(vulu_net::ServerConfig {
            base: format!("http://127.0.0.1:{port}"),
            static_addrs: vec![],
            doh: vec![],
            relays: vec![],
            cache_path: None,
        })
        .unwrap();
        let w = Worker::new(Paths::under(dir), net, Arc::new(move |u| g.lock().unwrap().push(u)));
        (w, got)
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn install_cancel_cleans_up_and_reports() {
        let port = pack_server(std::time::Duration::from_secs(3)).await;
        let dir = tempfile::tempdir().unwrap();
        let (w, got) = worker(port, dir.path());
        let w2 = w.clone();
        let job = tokio::spawn(async move { w2.handle(Cmd::InstallPack("p1".into())).await });
        tokio::time::sleep(std::time::Duration::from_millis(400)).await;
        w.clone().handle(Cmd::CancelJob).await;
        job.await.unwrap();
        let ups = got.lock().unwrap();
        assert!(ups.iter().any(|u| matches!(u, Update::Job(JobUpdate::Cancelled))), "{ups:?}");
        assert!(InstanceStore::new(&dir.path().join("instances")).list().is_empty(), "yarım instance silinmeli");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn install_done_reports_folder_and_marks_installed() {
        let port = pack_server(std::time::Duration::ZERO).await;
        let dir = tempfile::tempdir().unwrap();
        let (w, got) = worker(port, dir.path());
        w.clone().handle(Cmd::InstallPack("p1".into())).await;
        let ups = got.lock().unwrap();
        assert!(ups.iter().any(|u| matches!(u, Update::Job(JobUpdate::Done { folder }) if !folder.is_empty())), "{ups:?}");
        assert!(ups.iter().any(|u| matches!(u, Update::Packs(p) if p.len() == 1 && p[0].installed)), "{ups:?}");
    }

    #[tokio::test]
    async fn unreachable_server_counts_as_offline() {
        // kapalı bir bağlantı noktası
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let net = vulu_net::Net::with_server(vulu_net::ServerConfig {
            base: format!("http://127.0.0.1:{port}"),
            static_addrs: vec![],
            doh: vec![],
            relays: vec![],
            cache_path: None,
        })
        .unwrap();
        let store = vulu_auth::MemoryStore::default();
        vulu_auth::SecretStore::set(&store, "_current", "ali").unwrap();
        vulu_auth::SecretStore::set(&store, "user:ali", "r1").unwrap();
        let err = vulu_auth::Auth::new(net, store).resume().await.unwrap_err();
        assert!(is_offline_error(&err), "{err:?}");
        assert!(!is_offline_error(&vulu_auth::Error::SessionExpired));
        assert!(!is_offline_error(&vulu_auth::Error::Net(vulu_net::Error::Api { status: 400, message: "x".into(), code: None })));
        // sunucu yeniden başlarken (502/503) ya da hız sınırında kayıtlı hesap giriş kartına düşmemeli
        assert!(is_offline_error(&vulu_auth::Error::Net(vulu_net::Error::Api { status: 503, message: "x".into(), code: None })));
        assert!(is_offline_error(&vulu_auth::Error::Net(vulu_net::Error::Api { status: 429, message: "x".into(), code: None })));
    }

    #[tokio::test]
    async fn settings_modal_saves_and_keeps_unknown_fields() {
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let dir = tempfile::tempdir().unwrap();
        let (w, _) = worker(port, dir.path());
        std::fs::create_dir_all(&w.paths.data).unwrap();
        std::fs::write(w.paths.settings(), r#"{"defaultRamGb":4,"theme":"neon","uiScale":1.25}"#).unwrap();
        let form = SettingsForm {
            ram_gb: 8,
            java_custom: true,
            java_path: "/usr/bin/java".into(),
            width: 1280,
            height: 720,
            fullscreen: false,
            language: "en".into(),
            tray: true,
        };
        w.clone().handle(Cmd::SaveSettings(form.clone())).await;
        let v: serde_json::Value = serde_json::from_slice(&std::fs::read(w.paths.settings()).unwrap()).unwrap();
        assert_eq!(v["theme"], "neon");
        assert_eq!(v["uiScale"], 1.25);
        assert_eq!(v["defaultRamGb"], 8);
        assert_eq!(v["javaMode"], "custom");
        assert_eq!(v["customJavaPath"], "/usr/bin/java");
        assert_eq!((v["gameWidth"].as_u64(), v["gameHeight"].as_u64()), (Some(1280), Some(720)));
        assert_eq!(v["language"], "en");
        assert_eq!(v["closeToTray"], true);
        assert_eq!(SettingsForm::from_settings(&Settings::load(&w.paths.settings()).unwrap()), form);
    }

    #[tokio::test]
    async fn seen_announcement_is_written_to_ui_state() {
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let dir = tempfile::tempdir().unwrap();
        let (w, _) = worker(port, dir.path());
        w.clone().handle(Cmd::SeenAnnouncement("d2".into())).await;
        assert_eq!(UiState::load(&w.paths.ui_state()).seen_announcement.as_deref(), Some("d2"));
    }

    fn closed_port() -> u16 {
        std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn file_commands_apply_in_order() {
        let dir = tempfile::tempdir().unwrap();
        let (w, _) = worker(closed_port(), dir.path());
        let (tx, rx) = mpsc::unbounded_channel();
        let lp = tokio::spawn(run_loop(w.clone(), rx));
        for i in 1..=60u32 {
            let form = SettingsForm { width: i, ..SettingsForm::default() };
            tx.send(Cmd::SaveSettings(form)).unwrap();
        }
        drop(tx);
        lp.await.unwrap();
        let s = Settings::load(&w.paths.settings()).unwrap();
        assert_eq!(s.game_width, 60, "son yazılan değer kalmalı");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn expired_session_on_account_call_returns_to_login() {
        let srv = serve(|_, _| Reply::status(401, r#"{"error":"oturum geçersiz"}"#)).await;
        let dir = tempfile::tempdir().unwrap();
        let (w, got) = worker(srv.port, dir.path());
        w.clone().handle(Cmd::LoadProfile).await;
        w.clone().handle(Cmd::ResetSkin).await;
        let ups = got.lock().unwrap();
        let n = ups.iter().filter(|u| matches!(u, Update::NeedLogin(Some(_)))).count();
        assert_eq!(n, 2, "{ups:?}");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn shutdown_cancels_install_and_cleans_up() {
        let port = pack_server(std::time::Duration::from_secs(3)).await;
        let dir = tempfile::tempdir().unwrap();
        let (w, got) = worker(port, dir.path());
        let w2 = w.clone();
        let job = tokio::spawn(async move { w2.handle(Cmd::InstallPack("p1".into())).await });
        tokio::time::sleep(std::time::Duration::from_millis(400)).await;
        w.shutdown(std::time::Duration::from_secs(5)).await;
        assert!(InstanceStore::new(&dir.path().join("instances")).list().is_empty(), "yarım instance silinmeli");
        assert!(got.lock().unwrap().iter().any(|u| matches!(u, Update::Job(JobUpdate::Cancelled))));
        job.await.unwrap();
    }
}
