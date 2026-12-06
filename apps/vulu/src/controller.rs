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

use crate::state::{InstanceView, JobUpdate, Update};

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
}

pub type Sink = Arc<dyn Fn(Update) + Send + Sync>;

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

/// Ağ yok mu (bağlantı kurulamadı / zaman aşımı): kayıtlı hesapla çevrimdışı açılır.
pub fn is_offline_error(e: &vulu_auth::Error) -> bool {
    match e {
        vulu_auth::Error::Net(vulu_net::Error::Http(h)) => h.is_connect() || h.is_timeout() || h.is_request(),
        _ => false,
    }
}

struct Worker {
    paths: Paths,
    net: Net,
    sink: Sink,
    user: Mutex<Option<String>>,
    online: Mutex<bool>,
    job: Mutex<Option<CancellationToken>>,
}

/// İşçiyi başlatır; açılışta kayıtlı oturumla şifresiz giriş dener.
pub fn spawn(rt: &tokio::runtime::Runtime, paths: Paths, sink: Sink) -> anyhow::Result<mpsc::UnboundedSender<Cmd>> {
    let net = Net::with_server(ServerConfig::vulu(Some(paths.server_address())))?;
    let w = Arc::new(Worker { paths, net, sink, user: Mutex::new(None), online: Mutex::new(true), job: Mutex::new(None) });
    let (tx, mut rx) = mpsc::unbounded_channel::<Cmd>();
    rt.spawn(async move {
        w.clone().startup().await;
        while let Some(cmd) = rx.recv().await {
            let w = w.clone();
            tokio::spawn(async move { w.handle(cmd).await });
        }
    });
    Ok(tx)
}

impl Worker {
    fn auth(&self) -> Auth<KeyringStore> {
        Auth::new(self.net.clone(), KeyringStore::default()).with_lock(&self.paths.data.join("auth.lock"))
    }

    fn send(&self, u: Update) {
        (self.sink)(u)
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
                    other => Some(other.to_string()),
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
        let mut st = self.ui_state();
        match vulu_auth::me(&self.net).await {
            Ok(me) => {
                st.set_owner(&user, me.owns_minecraft);
                if let Err(e) = st.save(&self.paths.ui_state()) {
                    tracing::warn!("ui-state yazılamadı: {e}");
                }
            }
            Err(e) => tracing::warn!("profil alınamadı: {e}"),
        }
        self.send(Update::LoggedIn { user: user.clone(), online: true, can_offline: crate::state::offline_allowed(&st, &user) });
        self.refresh_instances().await;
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
                Err(e) => self.send(Update::NeedLogin(Some(e.to_string()))),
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
                let mut st = self.ui_state();
                st.selected = Some(folder);
                let _ = st.save(&self.paths.ui_state());
            }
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
                self.send(Update::PlayFailed(format!("güncellenemedi: {e}")));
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
            }
            Err(_) if cancel.is_cancelled() => self.send(Update::Job(JobUpdate::Cancelled)),
            Err(e) => self.send(Update::Job(JobUpdate::Failed(e.to_string()))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert!(!is_offline_error(&vulu_auth::Error::Net(vulu_net::Error::Api { status: 500, message: "x".into(), code: None })));
    }
}
