//! Arayüz durumu ve geçişleri (saf; Slint'e bağlı değil). Arayüz iş parçacığında yaşar: düğmeler `Home`'u değiştirir,
//! gerekirse denetleyiciye `Cmd` döner; denetleyicinin cevapları `Update` olarak `apply` ile işlenir.

use std::collections::VecDeque;

use vulu_core::InstanceMeta;
use vulu_core::packs::SharedPack;
use vulu_core::ui_state::UiState;
use vulu_play::{Event, Stage};

pub use crate::controller::Cmd;

/// Ana ekrandaki bir instance.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InstanceView {
    pub folder: String,
    pub name: String,
    /// "26.3 · Fabric · rev 23"
    pub meta_line: String,
    pub update_available: bool,
    /// Elle indirilip yerine konması gereken dosyalar.
    pub pending_manual: Vec<ManualRow>,
    /// 0 = ayarlardaki.
    pub ram_gb: u32,
}

/// Elle indirilecek dosya (katmandaki satır).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ManualRow {
    pub title: String,
    pub url: String,
    /// "mods/ad.jar"
    pub file: String,
}

/// Paket ekle katmanındaki vulu Packs satırı.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PackRow {
    pub id: String,
    pub name: String,
    /// "26.3 · Fabric · 129 içerik"
    pub meta: String,
    pub installed: bool,
}

impl InstanceView {
    pub fn new(meta: &InstanceMeta, pack: Option<&SharedPack>) -> Self {
        let mut parts = vec![meta.mc_version.clone()];
        if meta.loader != "vanilla" {
            let mut l = meta.loader.clone();
            if let Some(first) = l.get_mut(0..1) {
                first.make_ascii_uppercase();
            }
            parts.push(l);
        }
        if meta.shared_pack_id.is_some() {
            parts.push(format!("rev {}", meta.shared_pack_revision));
        }
        Self {
            folder: meta.folder.clone(),
            name: if meta.name.is_empty() { meta.folder.clone() } else { meta.name.clone() },
            meta_line: parts.join(" · "),
            update_available: pack.is_some_and(|p| update_available(meta, p)),
            pending_manual: meta
                .pending_manual
                .iter()
                .map(|m| ManualRow { title: m.title.clone(), url: m.url.clone(), file: format!("{}/{}", m.folder, m.file_name) })
                .collect(),
            ram_gb: meta.ram_gb,
        }
    }
}

/// Sunucudaki paket kurulu revizyondan yeni mi.
pub fn update_available(meta: &InstanceMeta, pack: &SharedPack) -> bool {
    meta.shared_pack_id.as_deref() == Some(pack.id.as_str()) && pack.revision > meta.shared_pack_revision
}

/// Çevrimdışı oynama yalnız sahipliği kayıtlı hesaba.
pub fn offline_allowed(st: &UiState, user: &str) -> bool {
    st.can_play_offline(user)
}

/// Kayıtlı seçim hâlâ varsa o, yoksa ilk instance.
pub fn select_initial(list: &[InstanceView], saved: Option<&str>) -> usize {
    saved.and_then(|f| list.iter().position(|i| i.folder == f)).unwrap_or(0)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlayButton {
    Play,
    Busy { stage: Stage, pct: Option<u8> },
    InGame,
    Error(String),
    /// Ağ yok ve bu hesabın sahiplik kaydı yok.
    OfflineBlocked,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Screen {
    #[default]
    Connecting,
    Login,
    Home,
}

/// Açık katman. Sayılar Slint'teki `modal` değeriyle aynı.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Modal {
    #[default]
    None = 0,
    AddPack = 1,
    Instance = 2,
    Settings = 3,
    Account = 4,
    Announcement = 5,
    Console = 6,
    Manual = 7,
    UpdatePrompt = 8,
}

/// Süren kurulum/güncelleme işi.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    pub pack: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobUpdate {
    Progress { text: String },
    Done { folder: String },
    Cancelled,
    Failed(String),
}

/// Denetleyiciden arayüze.
#[derive(Debug, Clone)]
pub enum Update {
    NeedLogin(Option<String>),
    LoggedIn { user: String, online: bool, can_offline: bool },
    Instances(Vec<InstanceView>),
    Packs(Vec<PackRow>),
    Play(Event),
    PlayFailed(String),
    Job(JobUpdate),
}

/// Oyun çıktısının son satırları.
#[derive(Debug, Clone, Default)]
pub struct Console {
    lines: VecDeque<String>,
}

pub const CONSOLE_LINES: usize = 2000;

impl Console {
    pub fn push(&mut self, line: String) {
        if self.lines.len() == CONSOLE_LINES {
            self.lines.pop_front();
        }
        self.lines.push_back(line);
    }
    pub fn len(&self) -> usize {
        self.lines.len()
    }
    pub fn lines(&self) -> impl DoubleEndedIterator<Item = &str> {
        self.lines.iter().map(String::as_str)
    }
}

#[derive(Debug, Clone)]
pub struct Home {
    pub screen: Screen,
    pub account: Option<String>,
    pub online: bool,
    pub can_offline: bool,
    pub instances: Vec<InstanceView>,
    pub selected: usize,
    pub play: PlayButton,
    pub modal: Modal,
    pub console: Console,
    pub console_open: bool,
    pub job: Option<Job>,
    pub job_error: Option<String>,
    pub login_error: Option<String>,
    /// Kurulum bitti kutlaması (arayüz bir kez oynatıp sıfırlar).
    pub celebrate: bool,
    /// ui-state.json'daki seçim (ilk liste gelene kadar).
    pub saved: Option<String>,
    pub packs: Vec<PackRow>,
}

impl Default for Home {
    fn default() -> Self {
        Self {
            screen: Screen::Connecting,
            account: None,
            online: true,
            can_offline: false,
            instances: vec![],
            selected: 0,
            play: PlayButton::Play,
            modal: Modal::None,
            console: Console::default(),
            console_open: false,
            job: None,
            job_error: None,
            login_error: None,
            celebrate: false,
            saved: None,
            packs: vec![],
        }
    }
}

impl Home {
    pub fn current(&self) -> Option<&InstanceView> {
        self.instances.get(self.selected)
    }

    pub fn select(&mut self, i: usize) {
        if i < self.instances.len() {
            self.selected = i;
        }
    }

    fn game_active(&self) -> bool {
        matches!(self.play, PlayButton::Busy { .. } | PlayButton::InGame)
    }

    /// Bekleme durumundaki düğme (çevrimdışı izni dahil).
    fn idle_button(&self) -> PlayButton {
        if !self.online && !self.can_offline { PlayButton::OfflineBlocked } else { PlayButton::Play }
    }

    fn start_play(&mut self, update: bool) -> Option<Cmd> {
        let folder = self.current()?.folder.clone();
        self.modal = Modal::None;
        self.play = PlayButton::Busy { stage: Stage::Java, pct: None };
        Some(Cmd::Play { folder, update })
    }

    /// Oyna düğmesi.
    pub fn on_play(&mut self) -> Option<Cmd> {
        if self.screen != Screen::Home || self.game_active() {
            return None;
        }
        let cur = self.current()?.clone();
        if self.idle_button() == PlayButton::OfflineBlocked {
            self.play = PlayButton::OfflineBlocked;
            return None;
        }
        if !cur.pending_manual.is_empty() {
            self.modal = Modal::Manual;
            return None;
        }
        if cur.update_available && self.online {
            self.modal = Modal::UpdatePrompt;
            return None;
        }
        self.start_play(false)
    }

    /// Güncelleme sorusunun cevabı: "Güncelle ve oyna" / "Şimdilik oyna".
    pub fn on_update_choice(&mut self, update: bool) -> Option<Cmd> {
        if self.game_active() {
            return None;
        }
        self.start_play(update)
    }

    pub fn on_install(&mut self, pack: &str) -> Option<Cmd> {
        if self.job.is_some() {
            return None;
        }
        self.job = Some(Job { pack: pack.into(), text: String::new() });
        self.job_error = None;
        Some(Cmd::InstallPack(pack.into()))
    }

    /// Seçili instance'ı siler (onay katmanda alınır). Oyun açıkken olmaz.
    pub fn on_delete(&mut self) -> Option<Cmd> {
        if self.game_active() {
            return None;
        }
        let folder = self.current()?.folder.clone();
        self.modal = Modal::None;
        Some(Cmd::DeleteInstance(folder))
    }

    /// "Yerine koydum, denetle".
    pub fn on_recheck(&mut self) -> Option<Cmd> {
        self.current().map(|c| Cmd::RecheckManual(c.folder.clone()))
    }

    pub fn on_cancel_job(&mut self) -> Option<Cmd> {
        self.job.as_ref().map(|_| Cmd::CancelJob)
    }

    pub fn apply(&mut self, u: Update) {
        match u {
            Update::NeedLogin(err) => {
                self.screen = Screen::Login;
                self.account = None;
                self.login_error = err;
                self.modal = Modal::None;
            }
            Update::LoggedIn { user, online, can_offline } => {
                self.screen = Screen::Home;
                self.account = Some(user);
                self.online = online;
                self.can_offline = can_offline;
                self.login_error = None;
                if !self.game_active() {
                    self.play = self.idle_button();
                }
            }
            Update::Instances(list) => {
                let keep = self.current().map(|i| i.folder.clone()).or_else(|| self.saved.take());
                let found = keep.as_deref().and_then(|f| list.iter().position(|i| i.folder == f));
                // seçili silindiyse komşusu
                self.selected = found.unwrap_or_else(|| self.selected.min(list.len().saturating_sub(1)));
                self.instances = list;
                if self.modal == Modal::Manual && self.current().is_none_or(|c| c.pending_manual.is_empty()) {
                    self.modal = Modal::None;
                }
                if !self.game_active() {
                    self.play = self.idle_button();
                }
            }
            Update::Packs(p) => self.packs = p,
            Update::Play(e) => self.on_event(e),
            Update::PlayFailed(msg) => self.play = PlayButton::Error(msg),
            Update::Job(j) => match j {
                JobUpdate::Progress { text } => {
                    if let Some(job) = &mut self.job {
                        job.text = text;
                    }
                }
                JobUpdate::Done { folder } => {
                    self.job = None;
                    if let Some(i) = self.instances.iter().position(|v| v.folder == folder) {
                        self.selected = i;
                    }
                    self.celebrate = true;
                }
                JobUpdate::Cancelled => self.job = None,
                JobUpdate::Failed(msg) => {
                    self.job = None;
                    self.job_error = Some(msg);
                }
            },
        }
    }

    fn on_event(&mut self, e: Event) {
        match e {
            Event::Stage(stage) => self.play = PlayButton::Busy { stage, pct: None },
            Event::Progress { done, total } => {
                if let PlayButton::Busy { stage, .. } = self.play {
                    let pct = (done.saturating_mul(100) / total.max(1)).min(100) as u8;
                    self.play = PlayButton::Busy { stage, pct: Some(pct) };
                }
            }
            Event::Log(l) | Event::GameLine(l) => {
                if !l.is_empty() {
                    self.console.push(l);
                }
            }
            Event::Started => self.play = PlayButton::InGame,
            Event::Exited(info) => {
                self.play = self.idle_button();
                if info.crashed {
                    self.console_open = true;
                    self.modal = Modal::Console;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vulu_core::InstanceMeta;
    use vulu_core::packs::SharedPack;
    use vulu_core::ui_state::UiState;
    use vulu_play::{Event, ExitInfo, Stage};

    fn inst(folder: &str) -> InstanceView {
        InstanceView { folder: folder.into(), name: folder.into(), ..Default::default() }
    }

    fn home(list: &[&str]) -> Home {
        let mut h = Home::default();
        h.apply(Update::LoggedIn { user: "ali".into(), online: true, can_offline: false });
        h.apply(Update::Instances(list.iter().map(|f| inst(f)).collect()));
        h
    }

    #[test]
    fn play_state_rejects_second_play() {
        let mut h = home(&["a"]);
        assert!(matches!(h.on_play(), Some(Cmd::Play { ref folder, update: false }) if folder == "a"));
        assert!(matches!(h.play, PlayButton::Busy { .. }));
        assert!(h.on_play().is_none(), "hazırlanırken ikinci Oyna");
        h.apply(Update::Play(Event::Started));
        assert_eq!(h.play, PlayButton::InGame);
        assert!(h.on_play().is_none(), "oyun açıkken ikinci Oyna");
        h.apply(Update::Play(Event::Exited(ExitInfo { code: Some(0), crashed: false })));
        assert_eq!(h.play, PlayButton::Play);
        assert!(!h.console_open);
    }

    #[test]
    fn progress_and_stage_shape_the_busy_button() {
        let mut h = home(&["a"]);
        h.on_play();
        h.apply(Update::Play(Event::Stage(Stage::Files)));
        h.apply(Update::Play(Event::Progress { done: 42, total: 100 }));
        assert_eq!(h.play, PlayButton::Busy { stage: Stage::Files, pct: Some(42) });
        h.apply(Update::Play(Event::Stage(Stage::Starting)));
        assert_eq!(h.play, PlayButton::Busy { stage: Stage::Starting, pct: None });
    }

    #[test]
    fn install_cancel_returns_to_idle() {
        let mut h = home(&[]);
        assert!(matches!(h.on_install("p1"), Some(Cmd::InstallPack(ref id)) if id == "p1"));
        assert!(h.on_install("p2").is_none(), "aynı anda tek kurulum");
        h.apply(Update::Job(JobUpdate::Progress { text: "indiriliyor".into() }));
        assert!(matches!(h.on_cancel_job(), Some(Cmd::CancelJob)));
        h.apply(Update::Job(JobUpdate::Cancelled));
        assert_eq!(h.job, None);
        assert!(h.on_install("p1").is_some());
    }

    #[test]
    fn install_done_selects_new_instance() {
        let mut h = home(&["a"]);
        h.on_install("p1");
        h.apply(Update::Instances(vec![inst("a"), inst("yeni")]));
        h.apply(Update::Job(JobUpdate::Done { folder: "yeni".into() }));
        assert_eq!(h.job, None);
        assert_eq!(h.current().unwrap().folder, "yeni");
        assert!(h.celebrate);
    }

    #[test]
    fn session_expired_goes_to_login() {
        let mut h = home(&["a"]);
        h.apply(Update::NeedLogin(Some("oturumun süresi dolmuş, yeniden giriş yap".into())));
        assert_eq!(h.screen, Screen::Login);
        assert_eq!(h.account, None);
        assert_eq!(h.login_error.as_deref(), Some("oturumun süresi dolmuş, yeniden giriş yap"));
        assert!(h.on_play().is_none());
    }

    #[test]
    fn selection_falls_back_when_missing() {
        let list = vec![inst("a"), inst("b")];
        assert_eq!(select_initial(&list, Some("b")), 1);
        assert_eq!(select_initial(&list, Some("silinmis")), 0);
        assert_eq!(select_initial(&list, None), 0);
        assert_eq!(select_initial(&[], Some("a")), 0);
        // Liste yenilenince seçim klasöre göre korunur
        let mut h = home(&["a", "b"]);
        h.select(1);
        h.apply(Update::Instances(vec![inst("x"), inst("a"), inst("b")]));
        assert_eq!(h.current().unwrap().folder, "b");
    }

    #[test]
    fn saved_selection_used_on_first_list() {
        let mut h = Home { saved: Some("b".into()), ..Default::default() };
        h.apply(Update::Instances(vec![inst("a"), inst("b")]));
        assert_eq!(h.current().unwrap().folder, "b");
    }

    #[test]
    fn update_prompt_only_when_revision_newer() {
        let meta = InstanceMeta { shared_pack_id: Some("p".into()), shared_pack_revision: 5, ..Default::default() };
        let pack = |rev| SharedPack { id: "p".into(), revision: rev, ..Default::default() };
        assert!(!update_available(&meta, &pack(5)));
        assert!(update_available(&meta, &pack(6)));
        assert!(!update_available(&InstanceMeta::default(), &pack(6)), "paketsiz instance");
        let mut h = home(&[]);
        h.apply(Update::Instances(vec![InstanceView { update_available: true, ..inst("a") }]));
        assert!(h.on_play().is_none());
        assert_eq!(h.modal, Modal::UpdatePrompt);
        assert!(matches!(h.on_update_choice(true), Some(Cmd::Play { update: true, .. })));
        h.apply(Update::Play(Event::Exited(ExitInfo { code: Some(0), crashed: false })));
        h.on_play();
        assert!(matches!(h.on_update_choice(false), Some(Cmd::Play { update: false, .. })));
    }

    #[test]
    fn offline_blocked_without_owner_record() {
        let mut st = UiState::default();
        assert!(!offline_allowed(&st, "ali"));
        st.set_owner("ali", true);
        assert!(offline_allowed(&st, "ali"));
        let mut h = Home::default();
        h.apply(Update::LoggedIn { user: "ali".into(), online: false, can_offline: false });
        h.apply(Update::Instances(vec![inst("a")]));
        assert_eq!(h.play, PlayButton::OfflineBlocked);
        assert!(h.on_play().is_none());
        h.apply(Update::LoggedIn { user: "ali".into(), online: false, can_offline: true });
        assert_eq!(h.play, PlayButton::Play);
        assert!(matches!(h.on_play(), Some(Cmd::Play { update: false, .. })), "güncelleme sorusu çevrimdışında sorulmaz");
    }

    #[test]
    fn crash_exit_opens_console() {
        let mut h = home(&["a"]);
        h.on_play();
        h.apply(Update::Play(Event::GameLine("Exception in thread main".into())));
        h.apply(Update::Play(Event::Exited(ExitInfo { code: Some(1), crashed: true })));
        assert!(h.console_open);
        assert_eq!(h.modal, Modal::Console);
        assert_eq!(h.play, PlayButton::Play);
    }

    #[test]
    fn play_failure_shows_error_then_allows_retry() {
        let mut h = home(&["a"]);
        h.on_play();
        h.apply(Update::PlayFailed("Java indirilemedi".into()));
        assert_eq!(h.play, PlayButton::Error("Java indirilemedi".into()));
        assert!(h.on_play().is_some(), "hatadan sonra yeniden denenebilir");
    }

    fn manual(title: &str) -> ManualRow {
        ManualRow { title: title.into(), url: format!("https://www.curseforge.com/{title}"), file: format!("mods/{title}.jar") }
    }

    #[test]
    fn pending_manual_blocks_play_and_opens_modal() {
        let mut h = home(&[]);
        h.apply(Update::Instances(vec![InstanceView { pending_manual: vec![manual("a"), manual("b")], ..inst("x") }]));
        assert!(h.on_play().is_none());
        assert_eq!(h.modal, Modal::Manual);
        assert_eq!(h.play, PlayButton::Play, "oyun başlamadı");
    }

    #[test]
    fn recheck_removes_found_files() {
        let mut h = home(&[]);
        h.apply(Update::Instances(vec![InstanceView { pending_manual: vec![manual("a"), manual("b")], ..inst("x") }]));
        h.on_play();
        assert!(matches!(h.on_recheck(), Some(Cmd::RecheckManual(ref f)) if f == "x"));
        h.apply(Update::Instances(vec![InstanceView { pending_manual: vec![manual("b")], ..inst("x") }]));
        assert_eq!(h.modal, Modal::Manual, "biri eksik: katman açık kalır");
        h.apply(Update::Instances(vec![inst("x")]));
        assert_eq!(h.modal, Modal::None, "hepsi yerinde: katman kapanır");
    }

    #[test]
    fn delete_selected_moves_selection() {
        let mut h = home(&["a", "b", "c"]);
        h.select(2);
        h.modal = Modal::Instance;
        assert!(matches!(h.on_delete(), Some(Cmd::DeleteInstance(ref f)) if f == "c"));
        assert_eq!(h.modal, Modal::None);
        h.apply(Update::Instances(vec![inst("a"), inst("b")]));
        assert_eq!(h.current().unwrap().folder, "b", "silinenin komşusu");
        assert!(h.on_delete().is_some());
        h.apply(Update::Instances(vec![]));
        assert!(h.current().is_none());
        assert!(h.on_delete().is_none());
    }

    #[test]
    fn delete_refused_while_playing() {
        let mut h = home(&["a"]);
        h.on_play();
        assert!(h.on_delete().is_none());
    }

    #[test]
    fn console_keeps_last_2000_lines() {
        let mut c = Console::default();
        for i in 0..2500 {
            c.push(format!("satır {i}"));
        }
        assert_eq!(c.len(), 2000);
        assert_eq!(c.lines().next().unwrap(), "satır 500");
        assert_eq!(c.lines().last().unwrap(), "satır 2499");
    }
}
