//! Arayüz durumu ve geçişleri (saf; Slint'e bağlı değil). Arayüz iş parçacığında yaşar: düğmeler `Home`'u değiştirir,
//! gerekirse denetleyiciye `Cmd` döner; denetleyicinin cevapları `Update` olarak `apply` ile işlenir.

use std::collections::VecDeque;

use vulu_core::InstanceMeta;
use vulu_core::backups::WorldInfo;
use vulu_core::packs::SharedPack;
use vulu_core::settings::Settings;
use vulu_core::ui_state::UiState;
use vulu_play::{Event, Stage};

pub use crate::controller::Cmd;
use crate::messages::{Msg, t};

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

/// Çevrimdışı oynanabilir mi (kural açıksa yalnız sahipliği kayıtlı hesap).
pub fn offline_allowed(st: &UiState, user: &str) -> bool {
    !OFFLINE_NEEDS_OWNERSHIP || st.can_play_offline(user)
}

/// Çevrimdışı oynama için Minecraft sahipliği kaydı aransın mı. Kapalı (kullanıcı kararı 2026-12-10: hesabı
/// Microsoft'a bağlamanın bir yolu yok, herkes oynayabilsin). Açılınca kayıt yine `ui-state.json`'dan okunur.
const OFFLINE_NEEDS_OWNERSHIP: bool = false;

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
    Backups = 9,
}

/// Ayarlar katmanının alanları (`settings.json`'a C# adlarıyla yazılır).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsForm {
    /// 0 = paketin önerdiği.
    pub ram_gb: u32,
    pub java_custom: bool,
    pub java_path: String,
    /// 0 = oyunun varsayılanı.
    pub width: u32,
    pub height: u32,
    pub fullscreen: bool,
    /// "tr" ya da "en".
    pub language: String,
    pub tray: bool,
    /// Beta güncelleme kanalı (settings.json `updateChannel: "beta"`).
    pub beta: bool,
}

impl Default for SettingsForm {
    fn default() -> Self {
        Self::from_settings(&Settings::default())
    }
}

impl SettingsForm {
    pub fn from_settings(s: &Settings) -> Self {
        Self {
            ram_gb: s.default_ram_gb,
            java_custom: s.java_mode() == "custom",
            java_path: s.custom_java_path.clone().unwrap_or_default(),
            width: s.game_width,
            height: s.game_height,
            fullscreen: s.fullscreen,
            language: if s.language.as_deref() == Some("en") { "en".into() } else { "tr".into() },
            tray: s.close_to_tray,
            beta: s.update_channel.as_deref() == Some("beta"),
        }
    }

    /// Bilinen alanları yazar; dosyadaki diğer alanlara dokunmaz.
    pub fn apply_to(&self, s: &mut Settings) {
        s.default_ram_gb = self.ram_gb;
        s.java_mode = Some(if self.java_custom { "custom" } else { "auto" }.into());
        s.custom_java_path = Some(self.java_path.clone()).filter(|p| !p.trim().is_empty());
        s.game_width = self.width;
        s.game_height = self.height;
        s.fullscreen = self.fullscreen;
        s.language = Some(self.language.clone());
        s.close_to_tray = self.tray;
        s.update_channel = self.beta.then(|| "beta".to_string());
    }
}

/// Sunucu duyurusu.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Announce {
    pub id: String,
    pub text: String,
    pub author: String,
    /// "2026-12-07"
    pub date: String,
}

/// Hesap katmanı: skin PNG'si (yoksa varsayılan) ve model.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Profile {
    pub skin: Option<Vec<u8>>,
    pub slim: bool,
}

/// Süren kurulum/güncelleme işi.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    pub pack: String,
    pub text: String,
    /// Dünya yedekleme / geri yükleme işi (kurulum değil).
    pub backup: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobUpdate {
    Progress { text: String },
    Done { folder: String },
    Cancelled,
    Failed(String),
    /// Yedekleme/geri yükleme işi bitti (kutlama yok; sonuç `BackupMsg` ile gelir).
    Finished,
}

/// Bulunan launcher güncellemesi ve uygulanma durumu (şerit).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct UpdateOffer {
    pub version: String,
    pub notes: String,
    /// Şeritteki sürüm notları açık mı (metne tıklanınca).
    pub notes_open: bool,
    /// "Güncelle"ye basıldı ama oyun/kurulum sürüyor: bitince kendiliğinden başlar.
    pub waiting: bool,
    /// İndirme/değiştirme sürüyor.
    pub applying: bool,
    /// İndirme ilerlemesi 0–1.
    pub progress: f32,
    pub failed: Option<String>,
}

/// Denetleyiciden arayüze. (`Update*` adları görev tanımındaki adlardır.)
#[derive(Debug, Clone)]
#[allow(clippy::enum_variant_names)]
pub enum Update {
    /// Daha yeni bir sürüm var.
    UpdateAvailable { version: String, notes: String },
    UpdateProgress(f32),
    /// Denetim daha yeni sürüm bulamadı ya da kanal değişti: şerit kalkar.
    UpdateCleared,
    UpdateFailed(String),
    /// Yeni sürüm yerine kondu; arayüz yeniden başlatıp çıkar (`old`: şimdiki sürüm).
    UpdateApplied { old: String, new: String },
    /// Elle "Şimdi denetle"nin sonucu (güncel / sunu / hata); arka plan denetimleri bunu göndermez.
    CheckResult { error: bool, text: String },
    /// Bu açılış sağlıksız sürümden geri dönüşle geldi (kötü sürüm).
    RolledBack(String),
    /// Bu açılış güncellemeyle geldi (yeni sürüm).
    Updated(String),
    NeedLogin(Option<String>),
    LoggedIn { user: String, online: bool, can_offline: bool },
    Instances(Vec<InstanceView>),
    Packs(Vec<PackRow>),
    Play(Event),
    PlayFailed(String),
    Job(JobUpdate),
    Announcement(Option<Announce>),
    Profile(Profile),
    /// Hesap katmanındaki işin sonucu (şifre, skin).
    AccountMsg { ok: bool, text: String },
    /// Ayarlar dışarıda değişti (Java dosyası seçildi).
    Settings(SettingsForm),
    /// Bir instance'ın dünyaları ve yedekleri.
    Backups { folder: String, worlds: Vec<WorldInfo> },
    /// Yedek galerisindeki son işin sonucu.
    BackupMsg { ok: bool, text: String },
}

/// Oyun çıktısının son satırları.
#[derive(Debug, Clone, Default)]
pub struct Console {
    lines: VecDeque<String>,
    /// Her satırda artar (arayüz metni yalnız değişince yeniden kurar).
    rev: u64,
}

pub const CONSOLE_LINES: usize = 2000;

impl Console {
    pub fn push(&mut self, line: String) {
        if self.lines.len() == CONSOLE_LINES {
            self.lines.pop_front();
        }
        self.lines.push_back(line);
        self.rev += 1;
    }
    pub fn rev(&self) -> u64 {
        self.rev
    }
    pub fn text(&self) -> String {
        self.lines.iter().map(String::as_str).collect::<Vec<_>>().join("\n")
    }
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.lines.len()
    }
    #[cfg(test)]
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
    pub settings: SettingsForm,
    pub announcement: Option<Announce>,
    /// ui-state.json'daki son görülen duyuru.
    pub seen_announcement: Option<String>,
    pub profile: Option<Profile>,
    /// Her profil cevabında artar (skin görüntüsü yalnız değişince yeniden çizilir).
    pub profile_rev: u64,
    /// Hesap katmanındaki son mesaj: (başarılı mı, metin).
    pub account_msg: Option<(bool, String)>,
    pub account_busy: bool,
    pub update: Option<UpdateOffer>,
    /// Ayarlardaki "Şimdi denetle" sürüyor.
    pub checking_update: bool,
    /// Son elle denetimin sonucu: (hata mı, metin).
    pub check_status: Option<(bool, String)>,
    /// Şeritteki kısa bildirim (geri dönüldü / güncellendi); kapatılınca silinir.
    pub notice: Option<String>,
    /// Yedek galerisi: açık instance'ın dünyaları, seçili dünya, iki adımlı onay, son sonuç.
    pub worlds: Vec<WorldInfo>,
    pub world_sel: usize,
    pub backup_confirm: Option<BackupConfirm>,
    pub backup_msg: Option<(bool, String)>,
}

/// Onay bekleyen yedek eylemi (iki adımlı düğme).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupConfirm {
    /// true geri yükle, false sil.
    pub restore: bool,
    pub file: String,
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
            settings: SettingsForm::default(),
            announcement: None,
            seen_announcement: None,
            profile: None,
            profile_rev: 0,
            account_msg: None,
            account_busy: false,
            update: None,
            checking_update: false,
            check_status: None,
            notice: None,
            worlds: vec![],
            world_sel: 0,
            backup_confirm: None,
            backup_msg: None,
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

    /// Oyun açık ya da paket işi sürüyor: launcher yeniden başlatılamaz / güncelleme başlamaz.
    pub fn busy_for_update(&self) -> bool {
        self.game_active() || self.job.is_some()
    }

    /// Dünya yedekleme/geri yükleme işi sürüyor: oyun başlayıp dünyaya yazmasın.
    fn backup_job_active(&self) -> bool {
        self.job.as_ref().is_some_and(|j| j.backup)
    }

    fn update_applying(&self) -> bool {
        self.update.as_ref().is_some_and(|u| u.applying)
    }

    /// Şeritteki "Güncelle": oyun ya da kurulum sürerken başlamaz, bitince kendiliğinden başlar.
    pub fn on_apply_update(&mut self) -> Option<Cmd> {
        let busy = self.busy_for_update();
        let u = self.update.as_mut()?;
        if u.applying {
            return None;
        }
        if busy {
            u.waiting = true;
            return None;
        }
        u.waiting = false;
        u.applying = true;
        u.progress = 0.0;
        u.failed = None;
        Some(Cmd::ApplyUpdate)
    }

    /// Beklemedeki güncelleme, oyun/kurulum bitince başlatılır (her `apply`'dan sonra sorulur).
    pub fn take_deferred_update(&mut self) -> Option<Cmd> {
        if self.update.as_ref().is_some_and(|u| u.waiting) { self.on_apply_update() } else { None }
    }

    /// Şerit metnine tıklama: sürüm notlarını aç/kapat.
    pub fn on_toggle_notes(&mut self) -> Option<()> {
        let u = self.update.as_mut()?;
        u.notes_open = !u.notes_open;
        Some(())
    }

    /// Ayarlardaki "Şimdi denetle": sonucu her zaman bildirilen elle denetim.
    pub fn on_check_update(&mut self) -> Option<Cmd> {
        if self.checking_update {
            return None;
        }
        self.checking_update = true;
        self.check_status = None;
        Some(Cmd::CheckUpdateNow)
    }

    /// Bildirimi ya da başarısız güncelleme iletisini kapatır.
    pub fn on_dismiss_banner(&mut self) {
        self.notice = None;
        if let Some(u) = self.update.as_mut() {
            u.failed = None;
        }
    }

    /// Oyna düğmesi.
    pub fn on_play(&mut self) -> Option<Cmd> {
        if self.screen != Screen::Home || self.game_active() || self.update_applying() || self.backup_job_active() {
            return None;
        }
        let cur = self.current()?.clone();
        if self.idle_button() == PlayButton::OfflineBlocked {
            // "İnternete bağlanınca tekrar dene": OYNA yeniden bağlanmayı dener
            self.play = PlayButton::OfflineBlocked;
            return Some(Cmd::Reconnect);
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
        if self.game_active() || self.update_applying() || self.backup_job_active() {
            return None;
        }
        self.start_play(update)
    }

    pub fn on_install(&mut self, pack: &str) -> Option<Cmd> {
        if self.job.is_some() || self.update_applying() {
            return None;
        }
        self.job = Some(Job { pack: pack.into(), text: String::new(), backup: false });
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

    /// Yedekle / geri yükle yapılabilir mi: oyun hazırlanırken ya da açıkken (yazılan dünyadan bozuk zip çıkar)
    /// ve başka bir iş sürerken olmaz.
    pub fn backups_enabled(&self) -> bool {
        !self.game_active() && self.job.is_none()
    }

    fn selected_world(&self) -> Option<&WorldInfo> {
        self.worlds.get(self.world_sel)
    }

    pub fn on_select_world(&mut self, i: usize) {
        if i < self.worlds.len() {
            self.world_sel = i;
        }
        self.backup_confirm = None;
        self.backup_msg = None;
    }

    pub fn on_cancel_confirm(&mut self) {
        self.backup_confirm = None;
    }

    fn start_backup_job(&mut self, text: String) {
        self.job = Some(Job { pack: String::new(), text, backup: true });
        self.backup_msg = None;
        self.backup_confirm = None;
    }

    /// "Yedekle": seçili instance'taki dünyayı elle yedekler.
    pub fn on_backup(&mut self, world: &str) -> Option<Cmd> {
        if !self.backups_enabled() || !self.worlds.iter().any(|w| w.name == world && !w.deleted) {
            return None;
        }
        let folder = self.current()?.folder.clone();
        self.start_backup_job(String::new());
        Some(Cmd::BackupWorld { folder, world: world.into() })
    }

    /// İki adımlı: ilk basış onay ister, aynı yedeğe ikinci basış başlatır.
    fn confirm_step(&mut self, restore: bool, file: &str) -> Option<(String, String)> {
        let world = self.selected_world().filter(|w| w.backups.iter().any(|b| b.file == file))?.name.clone();
        if self.backup_confirm.as_ref().is_some_and(|c| c.restore == restore && c.file == file) {
            self.backup_confirm = None;
            return Some((self.current()?.folder.clone(), world));
        }
        self.backup_confirm = Some(BackupConfirm { restore, file: file.into() });
        None
    }

    pub fn on_restore(&mut self, file: &str) -> Option<Cmd> {
        if !self.backups_enabled() {
            return None;
        }
        let (folder, world) = self.confirm_step(true, file)?;
        self.start_backup_job(String::new());
        Some(Cmd::RestoreBackup { folder, world, file: file.into() })
    }

    pub fn on_delete_backup(&mut self, file: &str) -> Option<Cmd> {
        if self.job.is_some() {
            return None;
        }
        let (folder, world) = self.confirm_step(false, file)?;
        Some(Cmd::DeleteBackup { folder, world, file: file.into() })
    }

    pub fn on_open_backups_folder(&self) -> Option<Cmd> {
        self.current().map(|c| Cmd::OpenBackups { folder: c.folder.clone() })
    }

    /// Katman açıldı/kapandı: açılan katmanın verisini ister.
    pub fn on_modal(&mut self, m: Modal) -> Option<Cmd> {
        self.modal = m;
        self.backup_confirm = None;
        match m {
            Modal::Backups => {
                self.backup_msg = None;
                self.world_sel = 0;
                self.worlds.clear();
                self.current().map(|c| Cmd::LoadBackups(c.folder.clone()))
            }
            Modal::AddPack => Some(Cmd::LoadPacks),
            Modal::Account => {
                self.account_msg = None;
                Some(Cmd::LoadProfile)
            }
            Modal::Announcement => {
                let id = self.announcement.as_ref().map(|a| a.id.clone()).filter(|_| self.has_unseen())?;
                self.seen_announcement = Some(id.clone());
                Some(Cmd::SeenAnnouncement(id))
            }
            Modal::None => {
                self.account_msg = None;
                None
            }
            _ => None,
        }
    }

    /// Görülmemiş duyuru var mı (zil noktası).
    pub fn has_unseen(&self) -> bool {
        self.announcement.as_ref().is_some_and(|a| self.seen_announcement.as_deref() != Some(a.id.as_str()))
    }

    /// Şifre değiştir: alanlar boşsa ya da yeni şifreler aynı değilse istek gitmez.
    pub fn on_change_password(&mut self, current: &str, new: &str, again: &str) -> Option<Cmd> {
        if self.account_busy {
            return None;
        }
        let err = if current.is_empty() || new.is_empty() {
            Some(t(Msg::PasswordEmpty))
        } else if new != again {
            Some(t(Msg::PasswordMismatch))
        } else {
            None
        };
        if let Some(e) = err {
            self.account_msg = Some((false, e.into()));
            return None;
        }
        self.account_busy = true;
        self.account_msg = None;
        Some(Cmd::ChangePassword { current: current.into(), new: new.into() })
    }

    /// Hesap katmanında sunucuya giden diğer işler (skin yükle/sıfırla/model).
    pub fn on_account(&mut self, cmd: Cmd) -> Option<Cmd> {
        if self.account_busy {
            return None;
        }
        self.account_busy = true;
        self.account_msg = None;
        Some(cmd)
    }

    /// Ayar değişti: bütün form kaydedilir.
    pub fn on_settings(&mut self, f: impl FnOnce(&mut SettingsForm)) -> Option<Cmd> {
        f(&mut self.settings);
        Some(Cmd::SaveSettings(self.settings.clone()))
    }

    pub fn on_cancel_job(&mut self) -> Option<Cmd> {
        self.job.as_ref().map(|_| Cmd::CancelJob)
    }

    pub fn apply(&mut self, u: Update) {
        match u {
            Update::UpdateAvailable { version, notes } => {
                // indirme sürerken ya da aynı sürüm için durum bozulmaz
                if !self.update_applying() && self.update.as_ref().is_none_or(|o| o.version != version) {
                    self.update = Some(UpdateOffer { version, notes, ..Default::default() });
                }
            }
            Update::UpdateCleared => {
                if !self.update_applying() {
                    self.update = None;
                }
            }
            Update::UpdateProgress(p) => {
                if let Some(o) = self.update.as_mut() {
                    o.progress = p.clamp(0.0, 1.0);
                }
            }
            Update::UpdateFailed(msg) => {
                if let Some(o) = self.update.as_mut() {
                    o.applying = false;
                    o.waiting = false;
                    o.failed = Some(msg);
                }
            }
            // arayüz iş parçacığı bunu yakalayıp yeniden başlatır; durumda iz kalmaz
            Update::UpdateApplied { .. } => {}
            Update::CheckResult { error, text } => {
                self.checking_update = false;
                self.check_status = Some((error, text));
            }
            Update::RolledBack(v) => self.notice = Some(t(Msg::RolledBackNotice).replace("{}", &v)),
            Update::Updated(v) => self.notice = Some(t(Msg::UpdatedNotice).replace("{}", &v)),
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
            Update::Announcement(a) => self.announcement = a,
            Update::Profile(p) => {
                self.profile = Some(p);
                self.profile_rev += 1;
            }
            Update::AccountMsg { ok, text } => {
                self.account_busy = false;
                // boş metin: iş bitti, gösterilecek bir şey yok (ör. dosya seçici kapatıldı)
                self.account_msg = (!text.is_empty()).then_some((ok, text));
            }
            Update::Settings(f) => self.settings = f,
            Update::Backups { folder, worlds } => {
                if self.current().is_some_and(|c| c.folder == folder) {
                    let keep = self.selected_world().map(|w| w.name.clone());
                    self.world_sel = keep.and_then(|k| worlds.iter().position(|w| w.name == k)).unwrap_or(0);
                    self.worlds = worlds;
                    self.backup_confirm = None;
                }
            }
            Update::BackupMsg { ok, text } => self.backup_msg = Some((ok, text)),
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
                JobUpdate::Cancelled | JobUpdate::Finished => self.job = None,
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
        let mut h = Home { saved: Some("silinmis".into()), ..Default::default() };
        h.apply(Update::Instances(vec![inst("a"), inst("b")]));
        assert_eq!(h.current().unwrap().folder, "a", "kayıtlı klasör yoksa ilki");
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
        let mut h = Home::default();
        h.apply(Update::LoggedIn { user: "ali".into(), online: false, can_offline: false });
        h.apply(Update::Instances(vec![inst("a")]));
        assert_eq!(h.play, PlayButton::OfflineBlocked);
        assert!(matches!(h.on_play(), Some(Cmd::Reconnect)), "oyun değil, yeniden bağlanma");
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

    #[test]
    fn password_mismatch_never_sends() {
        let mut h = home(&["a"]);
        assert!(h.on_change_password("eski", "yeni123", "yeni124").is_none());
        assert_eq!(h.account_msg, Some((false, "Yeni şifreler aynı değil".into())));
        assert!(h.on_change_password("", "yeni123", "yeni123").is_none(), "boş mevcut şifre");
        assert!(h.on_change_password("eski", "", "").is_none(), "boş yeni şifre");
        assert!(matches!(
            h.on_change_password("eski", "yeni123", "yeni123"),
            Some(Cmd::ChangePassword { ref current, ref new }) if current == "eski" && new == "yeni123"
        ));
        assert!(h.account_busy);
        assert!(h.on_change_password("eski", "yeni123", "yeni123").is_none(), "istek sürerken ikincisi gitmez");
        h.apply(Update::AccountMsg { ok: true, text: "Şifre değişti".into() });
        assert!(!h.account_busy);
    }

    #[test]
    fn seen_announcement_clears_dot() {
        let mut h = Home { seen_announcement: Some("eski".into()), ..home(&["a"]) };
        assert!(!h.has_unseen(), "duyuru yokken nokta yok");
        let ann = Announce { id: "d2".into(), text: "Bakım".into(), author: "vulu".into(), date: "2026-12-07".into() };
        h.apply(Update::Announcement(Some(ann.clone())));
        assert!(h.has_unseen());
        assert!(matches!(h.on_modal(Modal::Announcement), Some(Cmd::SeenAnnouncement(ref id)) if id == "d2"));
        assert!(!h.has_unseen());
        assert!(h.on_modal(Modal::Announcement).is_none(), "ikinci açılışta yazılmaz");
        h.apply(Update::Announcement(Some(ann)));
        assert!(!h.has_unseen(), "aynı duyuru yeniden gelince nokta yanmaz");
    }

    #[test]
    fn opening_modals_requests_their_data() {
        let mut h = home(&["a"]);
        assert!(matches!(h.on_modal(Modal::AddPack), Some(Cmd::LoadPacks)));
        assert!(matches!(h.on_modal(Modal::Account), Some(Cmd::LoadProfile)));
        assert_eq!(h.modal, Modal::Account);
        assert!(h.on_modal(Modal::None).is_none());
        assert_eq!(h.account_msg, None, "katman kapanınca mesaj silinir");
    }

    #[test]
    fn settings_changes_save_whole_form() {
        let mut h = home(&["a"]);
        let cmd = h.on_settings(|f| {
            f.width = 1280;
            f.height = 720;
        });
        assert!(matches!(cmd, Some(Cmd::SaveSettings(ref f)) if f.width == 1280 && f.height == 720));
        let mut s = vulu_core::settings::Settings::default();
        h.settings.apply_to(&mut s);
        assert_eq!((s.game_width, s.game_height), (1280, 720));
        assert_eq!(SettingsForm::from_settings(&s), h.settings);
    }

    #[test]
    fn offline_blocked_play_asks_to_reconnect() {
        let mut h = Home::default();
        h.apply(Update::LoggedIn { user: "ali".into(), online: false, can_offline: false });
        h.apply(Update::Instances(vec![inst("a")]));
        assert!(matches!(h.on_play(), Some(Cmd::Reconnect)), "OYNA yeniden bağlanmayı denemeli");
        h.apply(Update::LoggedIn { user: "ali".into(), online: true, can_offline: false });
        assert!(matches!(h.on_play(), Some(Cmd::Play { .. })));
    }

    #[test]
    fn offline_play_allowed_without_owner_record() {
        // kullanıcı kararı 2026-12-10: hesabı Microsoft'a bağlamanın yolu yok, çevrimdışı herkes oynar
        assert!(offline_allowed(&UiState::default(), "ali"));
        let mut st = UiState::default();
        st.set_owner("ali", false);
        assert!(offline_allowed(&st, "ali"));
    }

    fn offer(h: &mut Home) {
        h.apply(Update::UpdateAvailable { version: "0.5.0".into(), notes: "yenilikler".into() });
    }

    #[test]
    fn banner_notes_toggle_and_survive_same_offer() {
        let mut h = home(&["a"]);
        assert!(h.on_toggle_notes().is_none(), "sunu yokken bir şey olmaz");
        offer(&mut h);
        assert!(!h.update.as_ref().unwrap().notes_open);
        h.on_toggle_notes();
        assert!(h.update.as_ref().unwrap().notes_open);
        assert_eq!(h.update.as_ref().unwrap().notes, "yenilikler");
        offer(&mut h); // aynı sürüm yeniden sunuldu: açık kalır
        assert!(h.update.as_ref().unwrap().notes_open);
        h.on_toggle_notes();
        assert!(!h.update.as_ref().unwrap().notes_open);
    }

    #[test]
    fn manual_check_flow_sets_status() {
        let mut h = home(&["a"]);
        assert!(matches!(h.on_check_update(), Some(Cmd::CheckUpdateNow)));
        assert!(h.checking_update);
        assert!(h.on_check_update().is_none(), "denetim sürerken ikincisi başlamaz");
        h.apply(Update::CheckResult { error: false, text: "vulu güncel".into() });
        assert!(!h.checking_update);
        assert_eq!(h.check_status, Some((false, "vulu güncel".to_string())));
        assert!(matches!(h.on_check_update(), Some(Cmd::CheckUpdateNow)));
        assert!(h.check_status.is_none(), "yeni denetim eski sonucu siler");
        h.apply(Update::CheckResult { error: true, text: "imza".into() });
        assert_eq!(h.check_status, Some((true, "imza".to_string())));
    }

    #[test]
    fn update_waits_while_game_running() {
        let mut h = home(&["a"]);
        offer(&mut h);
        h.on_play();
        h.apply(Update::Play(Event::Started));
        assert!(h.on_apply_update().is_none(), "oyun açıkken güncelleme başlamaz");
        assert!(h.update.as_ref().unwrap().waiting, "şerit oyun kapanınca güncelleneceğini söylemeli");
        assert_eq!(crate::ui::banner_view(&h).1, "Oyun kapanınca güncellenecek");
        assert!(h.take_deferred_update().is_none(), "oyun hâlâ açık");
        h.apply(Update::Play(Event::Exited(ExitInfo { code: Some(0), crashed: false })));
        assert!(matches!(h.take_deferred_update(), Some(Cmd::ApplyUpdate)), "oyun kapanınca kendiliğinden başlar");
        assert!(h.update.as_ref().unwrap().applying);
    }

    #[test]
    fn update_waits_while_install_job() {
        let mut h = home(&["a"]);
        offer(&mut h);
        h.on_install("p1");
        assert!(h.on_apply_update().is_none(), "paket kurulurken güncelleme başlamaz");
        assert!(h.update.as_ref().unwrap().waiting);
        h.apply(Update::Job(JobUpdate::Cancelled));
        assert!(matches!(h.take_deferred_update(), Some(Cmd::ApplyUpdate)));
    }

    #[test]
    fn update_apply_progress_and_failure() {
        let mut h = home(&["a"]);
        offer(&mut h);
        assert!(matches!(h.on_apply_update(), Some(Cmd::ApplyUpdate)));
        assert!(h.on_apply_update().is_none(), "ikinci kez başlamaz");
        assert!(h.on_play().is_none(), "güncellenirken oyun açılmaz");
        h.apply(Update::UpdateProgress(0.5));
        assert_eq!(crate::ui::banner_view(&h).2, 0.5);
        h.apply(Update::UpdateFailed("imza".into()));
        let (kind, text, _) = crate::ui::banner_view(&h);
        assert_eq!(kind, 4);
        assert!(text.contains("imza"), "{text}");
        assert!(matches!(h.on_apply_update(), Some(Cmd::ApplyUpdate)), "başarısızdan sonra yeniden denenebilir");
    }

    #[test]
    fn rolled_back_shows_notice() {
        let mut h = home(&["a"]);
        h.apply(Update::RolledBack("0.4.0".into()));
        let (kind, text, _) = crate::ui::banner_view(&h);
        assert_eq!((kind, text.as_str()), (5, "0.4.0 sürümü sorun çıkardı, geri dönüldü"));
        h.on_dismiss_banner();
        assert_eq!(crate::ui::banner_view(&h).0, 0);
        h.apply(Update::Updated("0.5.0".into()));
        assert_eq!(crate::ui::banner_view(&h).1, "vulu 0.5.0 sürümüne güncellendi");
    }

    #[test]
    fn beta_form_roundtrip() {
        let mut s = Settings::default();
        assert!(!SettingsForm::from_settings(&s).beta);
        let f = SettingsForm { beta: true, ..SettingsForm::default() };
        f.apply_to(&mut s);
        assert_eq!(s.update_channel.as_deref(), Some("beta"));
        assert!(SettingsForm::from_settings(&s).beta);
        SettingsForm { beta: false, ..f }.apply_to(&mut s);
        assert_eq!(s.update_channel, None);
    }

    #[test]
    fn update_choice_ignored_while_applying() {
        let mut h = home(&["a"]);
        offer(&mut h);
        assert!(matches!(h.on_apply_update(), Some(Cmd::ApplyUpdate)));
        assert!(h.on_update_choice(true).is_none(), "launcher iner ve değişirken Güncelle ve oyna başlamaz");
        assert!(h.on_update_choice(false).is_none());
        assert!(matches!(h.play, PlayButton::Play));
    }

    #[test]
    fn update_cleared_drops_offer_unless_applying() {
        let mut h = home(&["a"]);
        offer(&mut h);
        h.apply(Update::UpdateCleared);
        assert!(h.update.is_none());
        offer(&mut h);
        h.on_apply_update();
        h.apply(Update::UpdateCleared);
        assert!(h.update.is_some(), "iniyorken teklif silinmez");
    }

    #[test]
    fn busy_for_update_covers_game_and_job() {
        let mut h = home(&["a"]);
        assert!(!h.busy_for_update());
        h.on_install("p1");
        assert!(h.busy_for_update());
    }

    fn world(name: &str) -> vulu_core::backups::WorldInfo {
        use vulu_core::backups::{BackupInfo, Kind};
        vulu_core::backups::WorldInfo {
            name: name.into(),
            size: 10,
            deleted: false,
            backups: vec![
                BackupInfo { file: format!("{name}-elle-20260101-000002.zip"), kind: Kind::Manual, when: "2026-01-01 00:00".into(), size: 5 },
                BackupInfo { file: format!("{name}-otomatik-20260101-000001.zip"), kind: Kind::Auto, when: "2026-01-01 00:00".into(), size: 5 },
            ],
        }
    }

    fn home_with_worlds() -> Home {
        let mut h = home(&["a"]);
        h.apply(Update::Backups { folder: "a".into(), worlds: vec![world("Dunya"), world("Obur")] });
        h
    }

    #[test]
    fn backups_disabled_while_game_running() {
        let mut h = home_with_worlds();
        let file = "Dunya-elle-20260101-000002.zip";
        assert!(h.backups_enabled());
        h.on_play();
        assert!(!h.backups_enabled(), "oyun hazırlanırken");
        assert!(h.on_backup("Dunya").is_none());
        assert!(h.on_restore(file).is_none() && h.on_restore(file).is_none());
        h.apply(Update::Play(Event::Started));
        assert!(!h.backups_enabled(), "oyundayken");
        assert!(h.on_backup("Dunya").is_none());
        assert!(h.on_restore(file).is_none() && h.on_restore(file).is_none());
        assert!(h.job.is_none());
        h.apply(Update::Play(Event::Exited(ExitInfo { code: Some(0), crashed: false })));
        assert!(h.backups_enabled());
        assert!(matches!(h.on_backup("Dunya"), Some(Cmd::BackupWorld { ref folder, ref world }) if folder == "a" && world == "Dunya"));
        assert!(h.job.as_ref().is_some_and(|j| j.backup));
        assert!(!h.backups_enabled(), "iş sürerken");
        assert!(h.on_backup("Dunya").is_none(), "aynı anda tek iş");
        assert!(h.on_install("p1").is_none());
        h.apply(Update::Job(JobUpdate::Finished));
        assert!(h.job.is_none() && h.backups_enabled());
    }

    #[test]
    fn restore_needs_confirm() {
        let mut h = home_with_worlds();
        let file = "Dunya-elle-20260101-000002.zip";
        let other = "Dunya-otomatik-20260101-000001.zip";
        assert!(h.on_restore(file).is_none(), "ilk basış yalnız onay ister");
        assert_eq!(h.backup_confirm.as_ref().map(|c| (c.restore, c.file.as_str())), Some((true, file)));
        assert!(h.job.is_none());
        assert!(h.on_restore(other).is_none(), "başka yedeğe basış onayı oraya taşır");
        assert_eq!(h.backup_confirm.as_ref().map(|c| c.file.as_str()), Some(other));
        h.on_cancel_confirm();
        assert!(h.backup_confirm.is_none());
        assert!(h.on_restore(file).is_none());
        let cmd = h.on_restore(file);
        assert!(
            matches!(cmd, Some(Cmd::RestoreBackup { ref folder, ref world, file: ref f }) if folder == "a" && world == "Dunya" && f == file),
            "{cmd:?}"
        );
        assert!(h.job.is_some() && h.backup_confirm.is_none());
        h.apply(Update::Job(JobUpdate::Finished));
        // silme de iki adımlı; restore onayı silmeye geçmez
        assert!(h.on_restore(file).is_none());
        assert!(h.on_delete_backup(file).is_none(), "farklı eylemin onayı geçerli değil");
        let cmd = h.on_delete_backup(file);
        assert!(matches!(cmd, Some(Cmd::DeleteBackup { ref world, file: ref f, .. }) if world == "Dunya" && f == file), "{cmd:?}");
        // listede olmayan dosya, dünya değişince onay sıfırlanır
        assert!(h.on_delete_backup("x-elle-20260101-000000.zip").is_none() && h.on_delete_backup("x-elle-20260101-000000.zip").is_none());
        h.on_restore(file);
        h.on_select_world(1);
        assert!(h.backup_confirm.is_none());
        assert_eq!(h.world_sel, 1);
    }

    #[test]
    fn play_blocked_while_backup_job_runs() {
        let mut h = home_with_worlds();
        assert!(matches!(h.on_backup("Dunya"), Some(Cmd::BackupWorld { .. })));
        assert!(h.on_play().is_none(), "yedek sürerken OYNA başlamaz");
        assert!(h.on_update_choice(true).is_none() && h.on_update_choice(false).is_none());
        assert!(matches!(h.play, PlayButton::Play), "düğme durumu değişmemeli");
        h.apply(Update::Job(JobUpdate::Cancelled));
        assert!(matches!(h.on_play(), Some(Cmd::Play { .. })));
    }

    #[test]
    fn deleted_world_can_restore_but_not_backup() {
        let mut h = home(&["a"]);
        let mut w = world("Silinmis");
        w.deleted = true;
        h.apply(Update::Backups { folder: "a".into(), worlds: vec![w] });
        assert!(h.on_backup("Silinmis").is_none());
        let file = "Silinmis-elle-20260101-000002.zip";
        assert!(h.on_restore(file).is_none());
        assert!(matches!(h.on_restore(file), Some(Cmd::RestoreBackup { .. })));
    }
}
