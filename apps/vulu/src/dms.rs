//! Direkt mesajlar: Topluluk'ta bir kişiye tıklayınca açılan sohbet, okunmamış sayıları, launcher içi kısa not
//! ve launcher önde değilken Windows bildirimi. Yalnız metin. Şifreleme `vulu_auth::dm`'de (eski launcher'la aynı şema).
//!
//! Arayüz tarafı (`DmState`, `Home` yöntemleri, görünüm) ve işçi tarafı (`DmClient`: anahtar, yoklama, gönderme).
//! Açık sohbet ve yükleme isteği tek yerden (`dm_sync`) işçiye bildirilir: katman hangi yoldan değişirse değişsin,
//! gelen mesaj yalnız sohbet gerçekten açıkken okundu sayılır.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use slint::{ModelRc, VecModel};
use vulu_auth::dm::{self, Identity, KeyState, WireMessage};
use vulu_auth::{Auth, SecretStore};
use vulu_net::Net;

use crate::controller::{Cmd, Sink, auth_error_text};
use crate::messages::{Msg, t};
use crate::notify::{Note, Opens};
use crate::state::{Home, Modal, Screen, Update};
use crate::{DmRow, DmView, MainWindow};

/// Yeni mesaj yoklaması.
const POLL: std::time::Duration = std::time::Duration::from_secs(4);
/// Kişinin açık anahtarı bu kadar süre önbellekte kalır.
const PEER_TTL: std::time::Duration = std::time::Duration::from_secs(60);
/// Bellekte tutulan en çok mesaj (açık sohbet).
const KEEP: usize = 300;
/// Kısa notun görünme süresi.
const TOAST_FOR: std::time::Duration = std::time::Duration::from_secs(6);
/// Kişi başına hatırlanan eski anahtar sayısı (anahtar değişmeden önceki mesajlar okunabilsin).
const PREVIOUS_KEYS: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum KeyStatus {
    /// Girişten sonra henüz bilinmiyor.
    #[default]
    Unknown,
    Ready,
    /// Bu cihazda anahtar yok: şifre istenir.
    NeedPassword,
    Unlocking,
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DmLine {
    pub id: String,
    pub mine: bool,
    pub text: String,
    /// Sunucunun ISO zamanı (UTC).
    pub at: String,
    pub read: bool,
}

#[derive(Debug, Clone, Default)]
pub struct DmState {
    pub key: KeyStatus,
    pub unlock_msg: Option<String>,
    /// Açık sohbetin karşı tarafı.
    pub peer: Option<String>,
    pub lines: Vec<DmLine>,
    pub loading: bool,
    /// Sohbeti yüklenen kişi (`dm_sync` bir kez ister).
    loaded_for: Option<String>,
    /// İşçiye son bildirilen açık sohbet.
    focus_sent: Option<String>,
    /// Anahtar kurulamadıysa Topluluk açılınca bir kez yeniden denenir.
    retry_asked: bool,
    pub sending: bool,
    pub msg: Option<String>,
    /// Kişi → okunmamış sayısı.
    pub unread: HashMap<String, u32>,
    /// Yazışılan kişiler (arkadaş olmasa da listede görünsün, cevap yazılabilsin).
    pub peers: Vec<String>,
    /// Anahtarı değişen kişiler (sohbet başlığında not).
    pub key_changed: HashSet<String>,
    /// Kısa not: kimden, ne.
    pub toast: Option<(String, String)>,
    /// Notun göründüğü an (birkaç saniye sonra kaybolur).
    pub toast_at: Option<std::time::Instant>,
    pub toast_rev: u64,
    pub draft_rev: u64,
    pub rev: u64,
}

#[derive(Debug, Clone)]
pub enum DmUpdate {
    Key(KeyStatus),
    /// Şifre denemesi: `Ok(false)` yanlış şifre.
    Unlocked(Result<bool, String>),
    Conversations(Vec<(String, u32)>),
    Thread { peer: String, result: Result<Vec<DmLine>, String> },
    /// Bana gelen yeni mesajlar (kimden, satır), okundu bilgisi (kişi, şu zamana kadarki mesajlarım okundu) ve
    /// sunucudaki toplam okunmamış (0 ise hepsi başka cihazda okunmuştur).
    Incoming { lines: Vec<(String, DmLine)>, reads: Vec<(String, String)>, unread: u32 },
    Sent { peer: String, result: Result<DmLine, String> },
    /// Kişinin anahtarı bu cihazda daha önce bilinenden farklı.
    KeyChanged(String),
}

impl DmState {
    pub fn total_unread(&self) -> u32 {
        self.unread.values().sum()
    }

    fn reset(&mut self) {
        *self = DmState { rev: self.rev + 1, toast_rev: self.toast_rev + 1, draft_rev: self.draft_rev, ..Default::default() };
    }
}

impl Home {
    fn dm_viewing(&self) -> bool {
        self.screen == Screen::Home && self.modal == Modal::Community
    }

    /// Açık sohbeti ve gereken yüklemeyi işçiye bildirir. Her arayüz işleminden ve güncellemeden sonra çağrılır.
    pub fn dm_sync(&mut self) -> Option<Cmd> {
        let viewing = self.dm_viewing();
        let online = self.online;
        let d = &mut self.dm;
        let mut cmds = vec![];
        let want = if viewing { d.peer.clone() } else { None };
        if want != d.focus_sent {
            d.focus_sent = want;
            cmds.push(Cmd::DmFocus(d.focus_sent.clone()));
        }
        if !viewing {
            d.retry_asked = false;
        } else if online {
            match &d.key {
                KeyStatus::Ready => {
                    if let Some(p) = &d.peer
                        && d.loaded_for.as_ref() != Some(p)
                    {
                        d.loaded_for = Some(p.clone());
                        d.loading = true;
                        d.rev += 1;
                        cmds.push(Cmd::DmOpen(p.clone()));
                    }
                }
                KeyStatus::Failed(_) if !d.retry_asked => {
                    d.retry_asked = true;
                    cmds.push(Cmd::DmRetry);
                }
                _ => {}
            }
        }
        match cmds.len() {
            0 => None,
            1 => cmds.pop(),
            _ => Some(Cmd::Many(cmds)),
        }
    }

    /// Topluluk'ta bir kişiye tıklandı (yükleme `dm_sync`'te).
    pub fn on_dm_open(&mut self, peer: &str) -> Option<Cmd> {
        if !dm::valid_name(peer) || self.account.as_deref().is_some_and(|me| me.eq_ignore_ascii_case(peer)) {
            return None;
        }
        let d = &mut self.dm;
        d.rev += 1;
        d.peer = Some(peer.to_string());
        d.loaded_for = None;
        d.lines.clear();
        d.loading = false;
        d.msg = None;
        d.unlock_msg = None;
        d.unread.remove(peer);
        if d.toast.as_ref().is_some_and(|(from, _)| from == peer) {
            d.toast = None;
            d.toast_rev += 1;
        }
        None
    }

    /// Sohbetten listeye dönüldü.
    pub fn on_dm_back(&mut self) -> Option<Cmd> {
        let d = &mut self.dm;
        d.rev += 1;
        d.peer = None;
        d.loaded_for = None;
        d.lines.clear();
        d.loading = false;
        None
    }

    /// Kısa nota tıklandı: Topluluk açılır, o kişiyle sohbet.
    pub fn on_dm_toast(&mut self) -> Option<Cmd> {
        let (from, _) = self.dm.toast.take()?;
        self.dm.toast_rev += 1;
        let load = if self.modal != Modal::Community { self.on_modal(Modal::Community) } else { None };
        self.on_dm_open(&from);
        load
    }

    /// Windows bildirimine tıklandı: mesajsa o kişiyle sohbet, istekse arkadaşlar sekmesi.
    pub fn on_note(&mut self, n: &Note) -> Option<Cmd> {
        if self.screen != Screen::Home {
            return None;
        }
        if let Opens::Pack(folder) = &n.opens {
            if let Some(i) = self.instances.iter().position(|v| v.folder == *folder) {
                self.select(i);
                return Some(Cmd::Select(folder.clone()));
            }
            return None;
        }
        self.dm.toast = None;
        let load = if self.modal != Modal::Community { self.on_modal(Modal::Community) } else { None };
        match &n.opens {
            Opens::Dm(from) => {
                self.on_dm_open(from);
            }
            _ => {
                self.on_dm_back();
                self.on_community_tab(1);
            }
        }
        load
    }

    pub fn on_dm_unlock(&mut self, password: &str) -> Option<Cmd> {
        if password.is_empty() || self.dm.key == KeyStatus::Unlocking || !self.online {
            return None;
        }
        self.dm.rev += 1;
        self.dm.key = KeyStatus::Unlocking;
        self.dm.unlock_msg = None;
        Some(Cmd::DmUnlock { password: password.to_string() })
    }

    pub fn on_dm_send(&mut self, text: &str) -> Option<Cmd> {
        let d = &mut self.dm;
        let peer = d.peer.clone()?;
        let text = text.trim();
        if text.is_empty() || d.sending || d.key != KeyStatus::Ready {
            return None;
        }
        d.rev += 1;
        if text.chars().count() > dm::MAX_TEXT {
            d.msg = Some(t(Msg::DmTooLong).into());
            return None;
        }
        d.sending = true;
        d.msg = None;
        Some(Cmd::DmSend { peer, text: text.to_string() })
    }

    pub(crate) fn apply_dm(&mut self, u: DmUpdate) {
        let viewing = self.dm_viewing();
        let d = &mut self.dm;
        d.rev += 1;
        match u {
            DmUpdate::Key(k) => d.key = k,
            DmUpdate::Unlocked(Ok(true)) => d.key = KeyStatus::Ready,
            DmUpdate::Unlocked(Ok(false)) => {
                d.key = KeyStatus::NeedPassword;
                d.unlock_msg = Some(t(Msg::DmWrongPassword).into());
            }
            DmUpdate::Unlocked(Err(e)) => {
                d.key = KeyStatus::NeedPassword;
                d.unlock_msg = Some(e);
            }
            DmUpdate::Conversations(list) => {
                d.peers = list.iter().map(|(p, _)| p.clone()).collect();
                d.unread = list.into_iter().filter(|(p, n)| *n > 0 && d.peer.as_deref() != Some(p.as_str())).collect();
            }
            DmUpdate::Thread { peer, result } => {
                if d.peer.as_deref() != Some(peer.as_str()) {
                    return;
                }
                d.loading = false;
                match result {
                    Ok(mut lines) => {
                        // yüklenirken yoklamadan gelenler kaybolmasın
                        for l in d.lines.drain(..) {
                            if !lines.iter().any(|x| x.id == l.id) {
                                lines.push(l);
                            }
                        }
                        lines.sort_by(|a, b| a.at.cmp(&b.at));
                        d.lines = lines;
                    }
                    Err(e) => d.msg = Some(e),
                }
                if !d.peers.contains(&peer) {
                    d.peers.push(peer);
                }
            }
            DmUpdate::Incoming { lines, reads, unread } => {
                // hepsi başka cihazda okundu
                if unread == 0 {
                    d.unread.clear();
                }
                for (from, line) in lines {
                    if !d.peers.contains(&from) {
                        d.peers.push(from.clone());
                    }
                    if viewing && d.peer.as_deref() == Some(from.as_str()) {
                        if !d.lines.iter().any(|l| l.id == line.id) {
                            d.lines.push(line);
                        }
                        continue;
                    }
                    *d.unread.entry(from.clone()).or_default() += 1;
                    self.notes.push(Note { title: from.clone(), body: line.text.clone(), opens: Opens::Dm(from.clone()) });
                    d.toast = Some((from, line.text));
                    d.toast_at = Some(std::time::Instant::now());
                    d.toast_rev += 1;
                }
                for (peer, up_to) in reads {
                    if d.peer.as_deref() == Some(peer.as_str()) {
                        // aynı biçimdeki ISO zamanları (sunucu hep ...Z yazar) metin olarak sıralanır
                        for l in d.lines.iter_mut().filter(|l| l.mine && l.at <= up_to) {
                            l.read = true;
                        }
                    }
                }
            }
            DmUpdate::Sent { peer, result } => {
                d.sending = false;
                match result {
                    Ok(line) => {
                        d.draft_rev += 1;
                        if d.peer.as_deref() == Some(peer.as_str()) && !d.lines.iter().any(|l| l.id == line.id) {
                            d.lines.push(line);
                        }
                        if !d.peers.contains(&peer) {
                            d.peers.push(peer);
                        }
                    }
                    Err(e) => d.msg = Some(e),
                }
            }
            DmUpdate::KeyChanged(peer) => {
                d.key_changed.insert(peer);
            }
        }
        if d.lines.len() > KEEP {
            let cut = d.lines.len() - KEEP;
            d.lines.drain(..cut);
        }
    }

    /// Çıkışta (ya da hesap değişince) mesaj durumu sıfırlanır.
    pub(crate) fn reset_dm(&mut self) {
        self.dm.reset();
    }

    /// Saat (3 sn'de bir): kısa not 6 sn sonra kaybolur.
    pub fn on_dm_clock(&mut self) -> bool {
        let old = self.dm.toast_at.is_some_and(|at| at.elapsed() >= TOAST_FOR);
        if old {
            self.dm.toast = None;
            self.dm.toast_at = None;
            self.dm.toast_rev += 1;
        }
        old
    }
}

/// Geliştirme (yalnız debug derleme, `VULU_DEV_DM`): ağsız örnek görünüm.
pub fn dev_demo(h: &mut Home, kind: u8) {
    let at = |m: u32| format!("{}T{:02}:{:02}:00Z", chrono::Utc::now().format("%Y-%m-%d"), 17 + m / 60, m % 60);
    let l = |id: &str, mine: bool, text: &str, m: u32, read: bool| DmLine { id: id.into(), mine, text: text.into(), at: at(m), read };
    h.dm.key = if kind == 3 { KeyStatus::NeedPassword } else { KeyStatus::Ready };
    h.dm.peers = vec!["ChillMan".into(), "davarcan_".into()];
    match kind {
        2 => {
            h.dm.unread.insert("davarcan_".into(), 2);
            h.dm.toast = Some(("davarcan_".into(), "akşam vulu resmi'ye giriyor musun?".into()));
            h.dm.toast_at = Some(std::time::Instant::now() + std::time::Duration::from_secs(3600));
        }
        4 => {
            h.modal = Modal::Community;
            h.community.tab = 1;
            h.community.loaded = true;
            h.community.error = None;
            h.community.friends =
                vulu_auth::community::Friends { friends: h.dm.peers.clone(), incoming: vec!["Kaan_06".into()], outgoing: vec!["elifcraft".into()] };
            h.community.rev += 1;
        }
        _ => {
            h.modal = Modal::Community;
            h.dm.peer = Some("ChillMan".into());
            h.dm.loaded_for = h.dm.peer.clone();
            if kind == 1 {
                h.dm.lines = vec![
                    l("1", false, "selam, yeni paketi kurdun mu?", 20, true),
                    l("2", true, "kurdum, AmbientSounds çok iyi olmuş", 22, true),
                    l("3", false, "akşam 9 gibi sunucuya gir, köyü bitirelim", 23, true),
                    l("4", true, "tamam, ben de yeni evi göstereceğim", 25, false),
                ];
            }
        }
    }
    h.dm.rev += 1;
}

/// Sunucunun ISO zamanını yerel saate çevirir: bugünse "20:41", değilse "12.12 20:41".
pub fn local_time(iso: &str) -> String {
    use chrono::{DateTime, Local};
    let Ok(at) = DateTime::parse_from_rfc3339(iso) else { return String::new() };
    let at = at.with_timezone(&Local);
    if at.date_naive() == Local::now().date_naive() { at.format("%H:%M").to_string() } else { at.format("%d.%m %H:%M").to_string() }
}

fn model<T: Clone + 'static>(v: Vec<T>) -> ModelRc<T> {
    ModelRc::from(Rc::new(VecModel::from(v)))
}

pub fn dm_view(h: &Home) -> DmView {
    let d = &h.dm;
    let peer = d.peer.clone().unwrap_or_default();
    let detail = if d.key_changed.contains(&peer) {
        t(Msg::DmKeyChangedNote).to_string()
    } else {
        h.community
            .people
            .iter()
            .find(|p| p.username.eq_ignore_ascii_case(&peer))
            .map(crate::community::presence_detail)
            .unwrap_or_else(|| t(Msg::PresenceOffline).into())
    };
    let rows: Vec<DmRow> = d
        .lines
        .iter()
        .map(|l| DmRow { mine: l.mine, text: l.text.clone().into(), time: local_time(&l.at).into(), read: l.read })
        .collect();
    let need_pass = matches!(d.key, KeyStatus::NeedPassword | KeyStatus::Unlocking) && h.online;
    let note = match &d.key {
        _ if !h.online => t(Msg::CommunityOffline).to_string(),
        KeyStatus::Failed(e) => t(Msg::DmKeyFailed).replace("{}", e),
        _ => String::new(),
    };
    DmView {
        open: d.peer.is_some(),
        peer: peer.into(),
        detail: detail.into(),
        rows: model(rows),
        loading: h.online && (d.loading || d.key == KeyStatus::Unknown),
        need_pass,
        unlocking: d.key == KeyStatus::Unlocking,
        unlock_msg: d.unlock_msg.clone().unwrap_or_default().into(),
        msg: d.msg.clone().unwrap_or(note).into(),
        sending: d.sending,
        can_send: d.key == KeyStatus::Ready && h.online,
    }
}

thread_local! {
    static DRAWN: std::cell::RefCell<Option<(u64, u64, bool, Modal)>> = const { std::cell::RefCell::new(None) };
    static DRAFT_REV: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Ana ekrandaki rozet ve kısa not her zaman; sohbet görünümü yalnız Topluluk açıkken ve değişince kurulur.
pub fn render(ui: &MainWindow, h: &Home) {
    ui.set_dm_unread(h.dm.total_unread() as i32);
    let (from, text) = h.dm.toast.clone().unwrap_or_default();
    ui.set_dm_toast_from(from.into());
    ui.set_dm_toast_text(text.into());
    // başlıktaki durum (kim oynuyor) ve gönderme düğmesi (çevrimiçi) de görünüme girer
    let key = (h.dm.rev, h.community.rev, h.online, h.modal);
    if h.modal == Modal::Community && DRAWN.with(|d| *d.borrow() != Some(key)) {
        ui.set_dm(dm_view(h));
        DRAWN.with(|d| *d.borrow_mut() = Some(key));
    }
    DRAFT_REV.with(|r| {
        if r.get() != h.dm.draft_rev {
            r.set(h.dm.draft_rev);
            ui.set_dm_draft("".into());
        }
    });
}

// ── işçi tarafı ────────────────────────────────────────────────────────

/// Bir kişinin bu cihazda bilinen anahtarı: değişince haber verilir, eskiler eski mesajları açmak için tutulur.
/// Biçim eski launcher'ın `dm-keys.json`'uyla aynı (devralınan dosya okunur, onun alanları korunur).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Known {
    #[serde(rename = "PublicKey")]
    public: String,
    #[serde(default)]
    key_id: String,
    #[serde(default)]
    previous: Vec<String>,
    /// Eski launcher'ın diğer alanları (Verified, Changed…).
    #[serde(flatten)]
    extra: serde_json::Map<String, serde_json::Value>,
}

/// `dm-keys.json`: hesap → kişi → bilinen anahtar.
#[derive(Default, Serialize, Deserialize)]
struct KnownFile(HashMap<String, HashMap<String, Known>>);

struct Session {
    user: String,
    id: Identity,
    generation: u64,
    /// Kişi → (açık anahtar, alındığı an).
    peers: Mutex<HashMap<String, (String, std::time::Instant)>>,
    /// Son yoklamada sunucunun `now`'ı.
    since: Mutex<String>,
}

/// Anahtar, yoklama ve gönderme. Girişte kurulur, çıkışta bırakılır. Ağ beklenirken kilit tutulmaz.
pub struct DmClient {
    net: Net,
    sink: Sink,
    /// Bilinen anahtarlar dosyası.
    known_path: PathBuf,
    known_lock: Mutex<()>,
    session: Mutex<Option<Arc<Session>>>,
    /// Her oturumda ve çıkışta artar: yarım kalan kurulum ve eski yoklama döngüsü kendiliğinden durur.
    generation: AtomicU64,
    /// Açık sohbetin karşı tarafı (gelen mesaj hemen okundu sayılır).
    focus: Mutex<Option<String>>,
}

impl DmClient {
    pub fn new(net: Net, sink: Sink, known_path: PathBuf) -> Arc<Self> {
        Arc::new(Self {
            net,
            sink,
            known_path,
            known_lock: Mutex::new(()),
            session: Mutex::new(None),
            generation: AtomicU64::new(0),
            focus: Mutex::new(None),
        })
    }

    fn current(&self) -> Option<Arc<Session>> {
        self.session.lock().unwrap().clone()
    }

    fn send_if(&self, generation: u64, u: DmUpdate) {
        if self.generation.load(Ordering::SeqCst) == generation {
            (self.sink)(Update::Dm(u))
        }
    }

    /// Çıkış: anahtar bellekten düşer, yoklama ve yarım kalan kurulum durur. Ağı beklemez.
    pub fn stop(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        *self.session.lock().unwrap() = None;
        *self.focus.lock().unwrap() = None;
    }

    /// Açılışta (şifre yok): keyring'deki anahtar.
    pub async fn resume<S: SecretStore>(self: &Arc<Self>, auth: &Auth<S>, user: &str) {
        let generation = self.generation.load(Ordering::SeqCst);
        match auth.dm_load(user).await {
            Ok(KeyState::Ready(id)) => {
                self.begin(user, id, generation).await;
            }
            Ok(KeyState::NeedPassword) => self.send_if(generation, DmUpdate::Key(KeyStatus::NeedPassword)),
            Err(e) => {
                tracing::warn!("mesaj anahtarı yüklenemedi: {e}");
                self.send_if(generation, DmUpdate::Key(KeyStatus::Failed(auth_error_text(&e))));
            }
        }
    }

    /// Girişte (şifre sunucuca doğrulandı): yedek açılır; açılmazsa yeni anahtar.
    pub async fn login<S: SecretStore>(self: &Arc<Self>, auth: &Auth<S>, user: &str, password: &str) {
        let generation = self.generation.load(Ordering::SeqCst);
        let keep = || self.generation.load(Ordering::SeqCst) == generation;
        match auth.dm_setup(user, password, true, &keep).await {
            Ok(Some(id)) => {
                self.begin(user, id, generation).await;
            }
            Ok(None) => self.send_if(generation, DmUpdate::Key(KeyStatus::NeedPassword)),
            Err(e) => {
                tracing::warn!("mesaj anahtarı kurulamadı: {e}");
                self.send_if(generation, DmUpdate::Key(KeyStatus::Failed(auth_error_text(&e))));
            }
        }
    }

    /// Bu cihazda anahtar yokken kullanıcının girdiği şifreyle açar. Yanlış şifre anahtarı değiştirmez.
    pub async fn unlock<S: SecretStore>(self: &Arc<Self>, auth: &Auth<S>, user: &str, password: &str) {
        let generation = self.generation.load(Ordering::SeqCst);
        let keep = || self.generation.load(Ordering::SeqCst) == generation;
        match auth.dm_setup(user, password, false, &keep).await {
            Ok(Some(id)) => {
                if self.begin(user, id, generation).await {
                    self.send_if(generation + 1, DmUpdate::Unlocked(Ok(true)));
                }
            }
            Ok(None) => self.send_if(generation, DmUpdate::Unlocked(Ok(false))),
            Err(e) => self.send_if(generation, DmUpdate::Unlocked(Err(auth_error_text(&e)))),
        }
    }

    /// Oturumu kurar (kurulum başladığından beri çıkış ya da başka giriş olmadıysa) ve yoklamayı başlatır.
    async fn begin(self: &Arc<Self>, user: &str, id: Identity, started: u64) -> bool {
        let generation = started + 1;
        let s = Arc::new(Session { user: user.to_string(), id, generation, peers: Default::default(), since: Default::default() });
        {
            let mut slot = self.session.lock().unwrap();
            if self.generation.compare_exchange(started, generation, Ordering::SeqCst, Ordering::SeqCst).is_err() {
                return false;
            }
            *slot = Some(s.clone());
        }
        self.send_if(generation, DmUpdate::Key(KeyStatus::Ready));
        // önce şimdiki an alınır: girişten önceki dakikada gelenler hem sayıda hem notta iki kez çıkmasın
        if let Ok(u) = dm::updates(&self.net, "").await {
            *s.since.lock().unwrap() = u.now;
        }
        match dm::conversations(&self.net).await {
            Ok(list) => self.send_if(generation, DmUpdate::Conversations(list.into_iter().map(|c| (c.username, c.unread)).collect())),
            Err(e) => tracing::warn!("yazışmalar alınamadı: {e}"),
        }
        let me = self.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(POLL).await;
                if me.generation.load(Ordering::SeqCst) != generation {
                    return;
                }
                me.poll().await;
            }
        });
        true
    }

    fn read_known(&self) -> KnownFile {
        std::fs::read(&self.known_path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    /// Hesabın bu kişi için bildiği anahtar(lar).
    fn known(&self, user: &str, peer: &str) -> Option<Known> {
        let _g = self.known_lock.lock().unwrap();
        self.read_known().0.remove(user).and_then(|mut m| m.remove(peer))
    }

    /// Kişinin anahtarını kaydeder; daha önce başka anahtar bilindiyse `true` (değişti).
    fn remember(&self, user: &str, peer: &str, public: &str) -> bool {
        let _g = self.known_lock.lock().unwrap();
        let mut f = self.read_known();
        let mine = f.0.entry(user.to_string()).or_default();
        let changed = match mine.get_mut(peer) {
            Some(k) if k.public == public => return false,
            Some(k) => {
                let old = std::mem::replace(&mut k.public, public.to_string());
                k.key_id = dm::key_id(public).unwrap_or_default();
                k.extra.insert("Changed".into(), true.into());
                k.extra.insert("Verified".into(), false.into());
                k.previous.retain(|p| p != public && p != &old);
                k.previous.insert(0, old);
                k.previous.truncate(PREVIOUS_KEYS);
                true
            }
            None => {
                let key_id = dm::key_id(public).unwrap_or_default();
                mine.insert(peer.to_string(), Known { public: public.to_string(), key_id, ..Default::default() });
                false
            }
        };
        if let Ok(b) = serde_json::to_vec(&f)
            && let Err(e) = vulu_core::fsutil::write_atomic(&self.known_path, &b)
        {
            tracing::warn!("bilinen anahtarlar yazılamadı: {e}");
        }
        changed
    }

    /// Kişinin açık anahtarı (önbellekli; `fresh` ise sunucudan). Bilinenden farklıysa arayüze not gider.
    async fn peer_key(&self, s: &Session, peer: &str, fresh: bool) -> Result<Option<String>, vulu_auth::Error> {
        if !fresh
            && let Some((k, at)) = s.peers.lock().unwrap().get(peer)
            && at.elapsed() < PEER_TTL
        {
            return Ok(Some(k.clone()));
        }
        let k = dm::peer_key(&self.net, peer).await?;
        match &k {
            Some(k) => {
                s.peers.lock().unwrap().insert(peer.to_string(), (k.clone(), std::time::Instant::now()));
                if self.remember(&s.user, peer, k) {
                    self.send_if(s.generation, DmUpdate::KeyChanged(peer.to_string()));
                }
            }
            None => {
                s.peers.lock().unwrap().remove(peer);
            }
        }
        Ok(k)
    }

    async fn line(&self, s: &Session, m: &WireMessage) -> DmLine {
        let mine = m.from == s.user;
        let peer = if mine { &m.to } else { &m.from };
        // önce güncel anahtar, olmazsa bu kişinin eski anahtarları (anahtar değişmeden önceki mesajlar)
        let mut plain = match self.peer_key(s, peer, false).await {
            Ok(Some(k)) => dm::decrypt(&s.id, &k, m),
            _ => None,
        };
        if plain.is_none()
            && let Some(k) = self.known(&s.user, peer)
        {
            plain = std::iter::once(&k.public).chain(&k.previous).find_map(|p| dm::decrypt(&s.id, p, m));
        }
        let text = match plain.map(|p| dm::parse_body(&p)) {
            None => t(Msg::DmUnreadable).to_string(),
            Some(b) => {
                let mut parts = vec![];
                if !b.text.is_empty() {
                    parts.push(b.text);
                }
                if b.image {
                    parts.push(t(Msg::DmImage).into());
                }
                if let Some(c) = b.card {
                    parts.push(t(Msg::DmCard).replace("{}", &c));
                }
                parts.join("\n")
            }
        };
        DmLine { id: m.id.clone(), mine, text, at: m.created_at.clone(), read: m.read_at.is_some() }
    }

    async fn poll(&self) {
        let Some(s) = self.current() else { return };
        let since = s.since.lock().unwrap().clone();
        let up = match dm::updates(&self.net, &since).await {
            Ok(u) => u,
            Err(e) => {
                tracing::debug!("mesaj yoklaması: {e}");
                return;
            }
        };
        if !up.now.is_empty() {
            *s.since.lock().unwrap() = up.now.clone();
        }
        let mut lines = Vec::new();
        for m in &up.messages {
            if m.to != s.user || !dm::valid_name(&m.from) {
                continue;
            }
            lines.push((m.from.clone(), self.line(&s, m).await));
        }
        let reads = up.reads.into_iter().map(|r| (r.peer, r.up_to)).collect::<Vec<_>>();
        let focus = self.focus.lock().unwrap().clone();
        let read_now = focus.as_ref().is_some_and(|f| lines.iter().any(|(from, _)| from == f));
        self.send_if(s.generation, DmUpdate::Incoming { lines, reads, unread: up.unread });
        if read_now && let Some(p) = focus {
            let _ = dm::mark_read(&self.net, &p).await;
        }
    }

    /// Sohbeti açar: son mesajlar; sohbet hâlâ açıksa okundu işareti.
    pub async fn open(&self, peer: &str) {
        let Some(s) = self.current() else {
            (self.sink)(Update::Dm(DmUpdate::Thread { peer: peer.to_string(), result: Err(t(Msg::DmNotReady).into()) }));
            return;
        };
        let result = match dm::with(&self.net, peer).await {
            Err(e) => Err(auth_error_text(&e)),
            Ok(list) => {
                let mut lines = Vec::with_capacity(list.len());
                for m in list.iter().rev() {
                    lines.push(self.line(&s, m).await);
                }
                Ok(lines)
            }
        };
        let ok = result.is_ok();
        self.send_if(s.generation, DmUpdate::Thread { peer: peer.to_string(), result });
        let still_open = self.focus.lock().unwrap().as_deref() == Some(peer);
        if ok
            && still_open
            && let Err(e) = dm::mark_read(&self.net, peer).await
        {
            tracing::debug!("okundu işaretlenemedi: {e}");
        }
    }

    pub fn focus(&self, peer: Option<String>) {
        *self.focus.lock().unwrap() = peer;
    }

    /// Gönderir. Anahtarlardan biri değiştiyse karşı anahtar tazelenip bir kez daha denenir.
    pub async fn send_text(&self, peer: &str, text: &str) {
        let result = self.try_send(peer, text).await;
        (self.sink)(Update::Dm(DmUpdate::Sent { peer: peer.to_string(), result }));
    }

    async fn try_send(&self, peer: &str, text: &str) -> Result<DmLine, String> {
        let s = self.current().ok_or_else(|| t(Msg::DmNotReady).to_string())?;
        let plain = dm::wrap_text(text);
        let mut attempt = 0;
        loop {
            let key = self.peer_key(&s, peer, attempt > 0).await.map_err(|e| auth_error_text(&e))?;
            let Some(key) = key else { return Err(t(Msg::DmNoKey).replace("{}", peer)) };
            let rid = dm::key_id(&key).map_err(|e| e.to_string())?;
            let sealed = dm::encrypt(&s.id, &key, &s.user, peer, &rid, &plain).map_err(|e| e.to_string())?;
            match dm::send(&self.net, peer, &s.id.key_id, &rid, &sealed).await {
                Ok(m) => return Ok(DmLine { id: m.id, mine: true, text: text.to_string(), at: m.created_at, read: false }),
                Err(e) if dm::key_changed(&e) && attempt == 0 => attempt += 1,
                Err(e) => return Err(auth_error_text(&e)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::Update;

    fn home() -> Home {
        let mut h = Home::default();
        h.apply(Update::LoggedIn { user: "ben".into(), online: true, can_offline: false });
        h
    }

    fn line(id: &str, mine: bool, at: &str) -> DmLine {
        DmLine { id: id.into(), mine, text: format!("m{id}"), at: at.into(), read: false }
    }

    #[test]
    fn sync_loads_the_open_chat_once_and_tracks_focus() {
        let mut h = home();
        h.apply_dm(DmUpdate::Conversations(vec![("ali".into(), 2), ("veli".into(), 0)]));
        assert_eq!(h.dm.total_unread(), 2);
        h.modal = Modal::Community;
        h.on_dm_open("ali");
        assert_eq!(h.dm.total_unread(), 0);
        assert_eq!(h.dm_sync(), Some(Cmd::DmFocus(Some("ali".into()))), "anahtar hazır değil: yalnız odak");
        h.on_dm_open("ben");
        h.on_dm_open("../x");
        assert_eq!(h.dm.peer.as_deref(), Some("ali"), "kendine ve geçersiz ada yazılmaz");
        h.apply_dm(DmUpdate::Key(KeyStatus::Ready));
        assert_eq!(h.dm_sync(), Some(Cmd::DmOpen("ali".into())));
        assert_eq!(h.dm_sync(), None, "bir kez");
        // başka bir katman (ör. çökme kartı) açılınca odak düşer: gelen mesaj okundu sayılmaz
        h.modal = Modal::Care;
        assert_eq!(h.dm_sync(), Some(Cmd::DmFocus(None)));
        h.modal = Modal::Community;
        assert_eq!(h.dm_sync(), Some(Cmd::DmFocus(Some("ali".into()))));
        h.on_dm_back();
        assert_eq!(h.dm_sync(), Some(Cmd::DmFocus(None)));
    }

    #[test]
    fn failed_key_is_retried_once_per_visit() {
        let mut h = home();
        h.apply_dm(DmUpdate::Key(KeyStatus::Failed("x".into())));
        h.modal = Modal::Community;
        assert_eq!(h.dm_sync(), Some(Cmd::DmRetry));
        assert_eq!(h.dm_sync(), None);
        h.modal = Modal::None;
        h.dm_sync();
        h.modal = Modal::Community;
        assert_eq!(h.dm_sync(), Some(Cmd::DmRetry));
    }

    #[test]
    fn incoming_goes_to_the_open_thread_or_becomes_a_note() {
        let mut h = home();
        h.apply_dm(DmUpdate::Key(KeyStatus::Ready));
        h.modal = Modal::Community;
        h.on_dm_open("ali");
        h.dm_sync();
        h.apply_dm(DmUpdate::Thread { peer: "ali".into(), result: Ok(vec![line("1", true, "2026-12-13T10:00:00.000Z")]) });
        h.apply_dm(DmUpdate::Incoming {
            lines: vec![("ali".into(), line("2", false, "2026-12-13T10:01:00.000Z")), ("veli".into(), line("3", false, "2026-12-13T10:02:00.000Z"))],
            reads: vec![("ali".into(), "2026-12-13T10:00:00.000Z".into())],
            unread: 1,
        });
        assert_eq!(h.dm.lines.iter().map(|l| l.id.as_str()).collect::<Vec<_>>(), ["1", "2"]);
        assert!(h.dm.lines[0].read, "okundu bilgisi");
        assert_eq!(h.dm.unread.get("veli"), Some(&1));
        assert_eq!(h.dm.toast, Some(("veli".into(), "m3".into())));
        // nota tıklanınca o sohbet açılır
        let rev = h.dm.toast_rev;
        assert_eq!(h.on_dm_toast(), None, "Topluluk zaten açık");
        assert_eq!(h.dm_sync(), Some(Cmd::Many(vec![Cmd::DmFocus(Some("veli".into())), Cmd::DmOpen("veli".into())])));
        assert!(h.dm.toast.is_none() && h.dm.toast_rev > rev && h.dm.total_unread() == 0);
        // hepsi başka cihazda okundu: sayılar düşer
        h.dm.unread.insert("x_y".into(), 3);
        h.apply_dm(DmUpdate::Incoming { lines: vec![], reads: vec![], unread: 0 });
        assert_eq!(h.dm.total_unread(), 0);
    }

    #[test]
    fn note_from_home_opens_community_with_that_chat() {
        let mut h = home();
        h.apply_dm(DmUpdate::Key(KeyStatus::Ready));
        h.apply_dm(DmUpdate::Incoming { lines: vec![("veli".into(), line("3", false, "2026-12-13T10:02:00.000Z"))], reads: vec![], unread: 1 });
        assert!(h.on_dm_toast().is_some(), "Topluluk yüklenir");
        assert_eq!(h.modal, Modal::Community);
        assert_eq!(h.dm.peer.as_deref(), Some("veli"));
    }

    #[test]
    fn sending_validates_and_clears_the_draft() {
        let mut h = home();
        h.apply_dm(DmUpdate::Key(KeyStatus::Ready));
        h.on_dm_open("ali");
        assert_eq!(h.on_dm_send("  "), None);
        assert_eq!(h.on_dm_send(&"x".repeat(2001)), None);
        assert!(h.dm.msg.is_some());
        assert_eq!(h.on_dm_send(" selam "), Some(Cmd::DmSend { peer: "ali".into(), text: "selam".into() }));
        assert_eq!(h.on_dm_send("ikinci"), None, "gönderim sürerken ikinci yok");
        let draft = h.dm.draft_rev;
        h.apply_dm(DmUpdate::Sent { peer: "ali".into(), result: Ok(line("9", true, "2026-12-13T10:05:00.000Z")) });
        assert!(!h.dm.sending && h.dm.draft_rev == draft + 1 && h.dm.lines.len() == 1);
    }

    #[test]
    fn wrong_password_asks_again_and_unlock_loads_the_current_chat() {
        let mut h = home();
        h.apply_dm(DmUpdate::Key(KeyStatus::NeedPassword));
        h.modal = Modal::Community;
        h.on_dm_open("ali");
        h.dm_sync();
        assert_eq!(h.on_dm_unlock(""), None);
        assert_eq!(h.on_dm_unlock("x"), Some(Cmd::DmUnlock { password: "x".into() }));
        assert_eq!(h.on_dm_unlock("x"), None, "deneme sürerken ikinci yok");
        h.apply_dm(DmUpdate::Unlocked(Ok(false)));
        assert_eq!(h.dm.key, KeyStatus::NeedPassword);
        assert!(h.dm.unlock_msg.is_some());
        // açılırken başka kişiye geçildiyse o kişinin sohbeti yüklenir
        h.on_dm_unlock("y");
        h.on_dm_back();
        h.on_dm_open("veli");
        h.apply_dm(DmUpdate::Unlocked(Ok(true)));
        assert_eq!(h.dm_sync(), Some(Cmd::Many(vec![Cmd::DmFocus(Some("veli".into())), Cmd::DmOpen("veli".into())])));
    }

    #[test]
    fn local_time_reads_server_iso() {
        assert!(!local_time("2026-12-13T10:00:00.000Z").is_empty());
        assert_eq!(local_time("dün"), "");
    }

    #[test]
    fn remembers_peer_keys_and_reports_changes() {
        let d = tempfile::tempdir().unwrap();
        let sink: Sink = Arc::new(|_| {});
        let c = DmClient::new(Net::new().unwrap(), sink, d.path().join("dm-keys.json"));
        assert!(!c.remember("ben", "ali", "K1"), "ilk görülüş");
        assert!(!c.remember("ben", "ali", "K1"));
        assert!(c.remember("ben", "ali", "K2"), "değişti");
        let k = c.known("ben", "ali").unwrap();
        assert_eq!((k.public.as_str(), k.previous.as_slice()), ("K2", &["K1".to_string()][..]));
        assert!(c.known("baska", "ali").is_none(), "hesap başına");
    }

    #[test]
    fn reads_the_old_launchers_known_keys() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("dm-keys.json");
        std::fs::write(&path, r#"{"ben":{"ali":{"KeyId":"ab","PublicKey":"K1","Verified":true,"Previous":["K0"],"Changed":false}}}"#).unwrap();
        let sink: Sink = Arc::new(|_| {});
        let c = DmClient::new(Net::new().unwrap(), sink, path.clone());
        let k = c.known("ben", "ali").unwrap();
        assert_eq!((k.public.as_str(), k.previous.as_slice()), ("K1", &["K0".to_string()][..]));
        assert!(!c.remember("ben", "ali", "K1"));
        assert!(c.remember("ben", "ali", "K2"));
        let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(v["ben"]["ali"]["PublicKey"], "K2");
        assert_eq!(v["ben"]["ali"]["Previous"], serde_json::json!(["K1", "K0"]));
        assert_eq!(v["ben"]["ali"]["Changed"], true);
    }

    /// Uçtan uca: iki kişi sahte sunucu üzerinden yazışır (anahtar kurulumu, gönderme, yoklama, okundu bilgisi).
    mod flow {
        use super::*;
        use std::sync::Mutex;
        use vulu_auth::MemoryStore;
        use vulu_net::ServerConfig;
        use vulu_net::testsrv::{Reply, serve_body};

        #[derive(Default)]
        struct Fake {
            keys: HashMap<String, serde_json::Value>,
            msgs: Vec<serde_json::Value>,
            delivered: HashMap<String, usize>,
            read_seen: HashMap<String, usize>,
        }

        /// Her kullanıcıya ayrı bir sunucu (aynı depo): kimin çağırdığı sunucudan bellidir.
        async fn server_for(me: &'static str, db: Arc<Mutex<Fake>>) -> Net {
            let srv = serve_body(move |_, path, body| {
                let mut f = db.lock().unwrap();
                let path = path.strip_prefix("/api/messages").unwrap_or(path);
                let at = |i: usize| format!("2026-12-13T10:{i:02}:00.000Z");
                match path {
                    "/keys/me" if !body.is_empty() => {
                        f.keys.insert(me.into(), serde_json::from_str(body).unwrap());
                        Reply::json("{}")
                    }
                    "/keys/me" => match f.keys.get(me) {
                        Some(k) => Reply::json(&k.to_string()),
                        None => Reply::status(404, r#"{"error":"yok"}"#),
                    },
                    p if p.starts_with("/keys/") => match f.keys.get(&p[6..]) {
                        Some(k) => Reply::json(&serde_json::json!({ "publicKey": k["publicKey"] }).to_string()),
                        None => Reply::status(404, r#"{"error":"yok"}"#),
                    },
                    "" => {
                        let mut m: serde_json::Value = serde_json::from_str(body).unwrap();
                        let n = f.msgs.len();
                        m["id"] = format!("m{n}").into();
                        m["from"] = me.into();
                        m["createdAt"] = at(n).into();
                        m["readAt"] = serde_json::Value::Null;
                        f.msgs.push(m.clone());
                        Reply::json(&m.to_string())
                    }
                    "/conversations" => Reply::json("[]"),
                    p if p.starts_with("/with/") && p.ends_with("/read") => {
                        let peer = &p[6..p.len() - 5];
                        for m in f.msgs.iter_mut().filter(|m| m["from"] == peer && m["to"] == me) {
                            m["readAt"] = "2026-12-13T11:00:00.000Z".into();
                        }
                        Reply::json(r#"{"updated":1}"#)
                    }
                    p if p.starts_with("/with/") => {
                        let peer = p[6..].split('?').next().unwrap();
                        let list: Vec<_> = f.msgs.iter().rev().filter(|m| (m["from"] == me && m["to"] == peer) || (m["from"] == peer && m["to"] == me)).cloned().collect();
                        Reply::json(&serde_json::Value::from(list).to_string())
                    }
                    p if p.starts_with("/updates") => {
                        let from = *f.delivered.get(me).unwrap_or(&0);
                        let new: Vec<_> = f.msgs[from..].iter().filter(|m| m["to"] == me).cloned().collect();
                        let n = f.msgs.len();
                        f.delivered.insert(me.into(), n);
                        // okundu bilgisi: gönderdiklerimden okunan en yenisi (bir kez)
                        let reads: Vec<_> = f.msgs.iter().filter(|m| m["from"] == me && !m["readAt"].is_null()).map(|m| (m["to"].as_str().unwrap().to_string(), m["createdAt"].as_str().unwrap().to_string())).collect();
                        let seen = f.read_seen.entry(me.into()).or_default();
                        let fresh = &reads[(*seen).min(reads.len())..];
                        let out: Vec<_> = fresh.iter().map(|(p, u)| serde_json::json!({ "peer": p, "upTo": u })).collect();
                        *seen = reads.len();
                        Reply::json(&serde_json::json!({ "messages": new, "unread": 0, "now": at(n), "reads": out }).to_string())
                    }
                    _ => Reply::status(404, r#"{"error":"?"}"#),
                }
            })
            .await;
            Net::with_server(ServerConfig { base: format!("http://127.0.0.1:{}", srv.port), static_addrs: vec![], doh: vec![], relays: vec![], cache_path: None }).unwrap()
        }

        fn client(net: Net, dir: &std::path::Path) -> (Arc<DmClient>, Arc<Mutex<Vec<DmUpdate>>>) {
            let got = Arc::new(Mutex::new(vec![]));
            let g = got.clone();
            let sink: Sink = Arc::new(move |u| {
                if let Update::Dm(d) = u {
                    g.lock().unwrap().push(d);
                }
            });
            (DmClient::new(net, sink, dir.join("dm-keys.json")), got)
        }

        #[tokio::test]
        async fn two_people_talk_and_see_read_receipts() {
            let db = Arc::new(Mutex::new(Fake::default()));
            let (na, nv) = (server_for("ali", db.clone()).await, server_for("veli", db.clone()).await);
            let (da, dv) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
            let (ali, ali_got) = client(na.clone(), da.path());
            let (veli, veli_got) = client(nv.clone(), dv.path());
            ali.login(&Auth::new(na, MemoryStore::default()), "ali", "s1").await;
            veli.login(&Auth::new(nv, MemoryStore::default()), "veli", "s2").await;
            assert!(ali_got.lock().unwrap().iter().any(|u| matches!(u, DmUpdate::Key(KeyStatus::Ready))));

            ali.send_text("veli", "selam veli").await;
            let sent = ali_got.lock().unwrap().iter().find_map(|u| match u {
                DmUpdate::Sent { result, .. } => Some(result.clone()),
                _ => None,
            });
            assert_eq!(sent.unwrap().unwrap().text, "selam veli");

            veli.poll().await;
            let incoming = veli_got.lock().unwrap().iter().find_map(|u| match u {
                DmUpdate::Incoming { lines, .. } => Some(lines.clone()),
                _ => None,
            });
            let incoming = incoming.expect("veli mesajı aldı");
            assert_eq!((incoming[0].0.as_str(), incoming[0].1.text.as_str(), incoming[0].1.mine), ("ali", "selam veli", false));

            veli.focus(Some("ali".into()));
            veli.open("ali").await;
            let thread = veli_got.lock().unwrap().iter().find_map(|u| match u {
                DmUpdate::Thread { result, .. } => Some(result.clone()),
                _ => None,
            });
            assert_eq!(thread.unwrap().unwrap().iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["selam veli"]);

            // ali yoklayınca okundu bilgisini alır
            ali.poll().await;
            let reads = ali_got.lock().unwrap().iter().find_map(|u| match u {
                DmUpdate::Incoming { reads, .. } => Some(reads.clone()),
                _ => None,
            });
            assert_eq!(reads.unwrap(), [("veli".to_string(), "2026-12-13T10:00:00.000Z".to_string())]);
            // sunucu içeriği göremez
            assert!(!db.lock().unwrap().msgs[0].to_string().contains("selam"));
        }
    }
}
