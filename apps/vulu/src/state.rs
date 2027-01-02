//! Arayüz durumu ve geçişleri (saf; Slint'e bağlı değil). Arayüz iş parçacığında yaşar: düğmeler `Home`'u değiştirir,
//! gerekirse denetleyiciye `Cmd` döner; denetleyicinin cevapları `Update` olarak `apply` ile işlenir.

use std::collections::VecDeque;

use vulu_core::InstanceMeta;
use vulu_core::backups::WorldInfo;
use vulu_core::content::Kind as ContentKind;
use vulu_core::packs::SharedPack;
use vulu_core::settings::Settings;
use vulu_core::ui_state::UiState;
use vulu_launch::catalog::{McKind, McVersion};
use vulu_play::{Event, Stage};

pub use crate::controller::Cmd;
use crate::messages::{Msg, t};

/// Ana ekrandaki bir instance.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InstanceView {
    pub folder: String,
    pub name: String,
    /// "26.3 · Fabric 0.18.4 · rev 23"
    pub meta_line: String,
    /// "142 mod · 3 dünya · son oyun dün" (boş olabilir)
    pub facts: String,
    pub update_available: bool,
    /// Güncelleme neyi değiştirecek (güncelleme yoksa boş).
    pub changes: vulu_core::packs::PackChanges,
    /// Elle indirilip yerine konması gereken dosyalar.
    pub pending_manual: Vec<ManualRow>,
    /// 0 = ayarlardaki.
    pub ram_gb: u32,
    /// CurseForge modpack'inden kurulmuş (sürüm değiştirilebilir).
    pub cf_modpack: bool,
    pub modpack_version: String,
    /// vulu Packs instance'ı: içeriği değiştirilemez.
    pub shared_pack: bool,
    /// vulu Packs kimliği (sunucuya Katıl bununla instance bulur).
    pub pack_id: Option<String>,
    /// Minecraft sürümü (paketsiz sunucuya Katıl uygun instance'ı bununla seçer).
    pub mc: String,
    pub vanilla: bool,
    pub loader: String,
    /// Boş: vanilla.
    pub loader_version: String,
    /// Modpack'ten kuruldu: sürümünü modpack belirler.
    pub modpack: bool,
    pub game: vulu_core::instances::PackGame,
}

/// Oyun açılınca doğrudan girilecek yer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Join {
    /// "host" ya da "host:port"
    Server(String),
    /// `saves/` altındaki klasör
    World(String),
}

impl Join {
    pub fn server(&self) -> Option<&str> {
        if let Join::Server(s) = self { Some(s) } else { None }
    }

    pub fn world(&self) -> Option<&str> {
        if let Join::World(w) = self { Some(w) } else { None }
    }
}

/// Oyun doğrudan bir dünyada açılabilir mi (`--quickPlaySingleplayer`: Minecraft 1.20 ve sonrası, yıl şeması dahil).
pub fn opens_worlds(mc: &str) -> bool {
    let mut p = mc.split(['.', '-']).map(|x| x.parse::<u32>().ok());
    match (p.next().flatten(), p.next().flatten()) {
        (Some(1), Some(minor)) => minor >= 20,
        (Some(major), Some(_)) => major > 1,
        _ => false,
    }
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
    /// görsel anahtarları (`art::icon`); yoksa boş
    pub icon: String,
    pub cover: String,
}

/// CurseForge arama sonucu satırı.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CfRow {
    pub id: u32,
    pub name: String,
    /// "yazar · 1.2M indirme"
    pub meta: String,
    pub summary: String,
    /// logo adresi (`art::icon` anahtarı); yoksa boş
    pub icon: String,
}

/// Modpack sürümü (dosyası). `kind`: 0 release, 1 beta, 2 alpha.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CfFileRow {
    pub id: u32,
    pub name: String,
    pub mc: String,
    pub kind: i32,
    /// CurseForge indirme adresi vermiyor (yapımcı izin vermiyor).
    pub manual_only: bool,
}

/// Modpack ayrıntısı: kısa açıklama ve sürümler.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CfDetail {
    pub id: u32,
    pub name: String,
    pub text: String,
    /// Yapımcı başka uygulamalardan indirmeye izin vermiyor.
    pub manual_only: bool,
    pub files: Vec<CfFileRow>,
    /// Seçili sürüm.
    pub sel: usize,
}

/// Bir aramanın süzgeçleri; cevap hangi isteğe ait (eski cevaplar atılsın).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CfKey {
    pub query: String,
    pub mc: String,
    pub loader: String,
    pub sort: String,
    pub page: u32,
}

/// Arama süzgeci seçenekleri: arayüzdeki sırayla (0 = varsayılan).
pub const CF_LOADERS: [&str; 5] = ["", "forge", "neoforge", "fabric", "quilt"];
pub const CF_SORTS: [&str; 5] = ["", "downloads", "newest", "updated", "relevance"];

/// CurseForge ekranının durumu.
#[derive(Debug, Clone, Default)]
pub struct CfState {
    pub query: String,
    pub mc: String,
    pub loader: usize,
    pub sort: usize,
    pub page: u32,
    pub rows: Vec<CfRow>,
    pub total: u32,
    pub loading: bool,
    pub loaded: bool,
    pub error: Option<String>,
    /// Son gönderilen arama; cevap bununla eşleşmezse atılır.
    requested: Option<CfKey>,
    pub detail: Option<CfDetail>,
    pub detail_id: Option<u32>,
    pub detail_loading: bool,
    pub detail_error: Option<String>,
    /// Açık instance'ın sürüm listesi.
    pub versions: Vec<CfFileRow>,
    pub versions_loading: bool,
    pub versions_error: Option<String>,
}

impl CfState {
    pub fn pages(&self) -> u32 {
        self.total.div_ceil(vulu_core::curseforge::PAGE_SIZE).max(1)
    }
}

/// İçerik listesindeki satır. `kind`: 0 mod, 1 kaynak paketi, 2 shader.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ContentRow {
    pub kind: u8,
    /// "mods/sodium.jar" (`.disabled` eki olmadan).
    pub file: String,
    pub title: String,
    /// "curseforge · 1.2 MB · paketten"
    pub meta: String,
    pub enabled: bool,
    pub locked: bool,
    /// CurseForge proje kimliği (yoksa 0).
    pub project_id: u32,
    pub can_rollback: bool,
    /// simge anahtarı (`art::icon`): adres ya da `jar:` yolu; yoksa boş
    pub icon: String,
    /// Kullanıcının koyduğu grup (yoksa boş).
    pub group: String,
    /// Güncellemesi kilitli.
    pub held: bool,
}

/// İçerik için CurseForge aramasının anahtarı (eski cevaplar atılsın).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CfContentKey {
    pub folder: String,
    pub kind: ContentKind,
    pub query: String,
    pub sort: String,
    pub page: u32,
}

/// Yükleyici sırası arayüzdeki gibi.
pub const CREATE_LOADERS: [&str; 5] = ["vanilla", "fabric", "forge", "neoforge", "quilt"];

/// "Kendi instance'ım" oluşturma formunun durumu (ad alanı arayüzde durur).
#[derive(Debug, Clone)]
pub struct CreateState {
    pub loaded: bool,
    pub loading: bool,
    /// Bütün sürümler; ekranda `kind` türündekiler (`mc`) durur.
    all: Vec<McVersion>,
    pub kind: McKind,
    pub mc: Vec<String>,
    pub mc_sel: Option<usize>,
    /// `CREATE_LOADERS` içinde sıra.
    pub loader: usize,
    pub lv: Vec<String>,
    pub lv_sel: Option<usize>,
    pub lv_loading: bool,
    pub error: Option<String>,
    pub busy: bool,
    /// Düzenlemede paketin şimdiki sürümleri: listeler gelince bunlar seçilir (listede yoksa başa eklenir).
    want: Option<(String, Option<String>)>,
    followup: Option<Cmd>,
}

impl CreateState {
    /// Düzenleme formu: paketin şimdiki değerleriyle dolu gelir, listeler sonra yüklenir.
    fn for_edit(v: &InstanceView) -> Self {
        let lv: Vec<String> = Some(v.loader_version.clone()).filter(|s| !s.is_empty()).into_iter().collect();
        Self {
            mc: vec![v.mc.clone()],
            mc_sel: Some(0),
            loader: CREATE_LOADERS.iter().position(|l| *l == v.loader).unwrap_or(0),
            lv_sel: (!lv.is_empty()).then_some(0),
            want: Some((v.mc.clone(), lv.first().cloned())),
            lv,
            ..Default::default()
        }
    }

    /// Seçili yükleyici ve Minecraft sürümü için yükleyici sürümlerini ister (vanilla: yok).
    fn lv_cmd(&mut self) -> Option<Cmd> {
        self.lv.clear();
        self.lv_sel = None;
        self.lv_loading = false;
        self.want_lv()
    }

    fn want_lv(&mut self) -> Option<Cmd> {
        let mc = self.mc.get(self.mc_sel?)?.clone();
        if self.loader == 0 {
            return None;
        }
        self.lv_loading = true;
        Some(Cmd::LoaderVersions { loader: CREATE_LOADERS[self.loader].into(), mc })
    }

    /// İstenen değerin sırası; listede yoksa başa eklenir.
    fn place(list: &mut Vec<String>, want: Option<String>) -> usize {
        let Some(w) = want else { return 0 };
        list.iter().position(|x| *x == w).unwrap_or_else(|| {
            list.insert(0, w);
            0
        })
    }

    fn of_kind(&self) -> Vec<String> {
        self.all.iter().filter(|v| v.kind == self.kind).map(|v| v.id.clone()).collect()
    }

    fn set_options(&mut self, result: Result<Vec<McVersion>, String>) {
        self.loading = false;
        match result {
            Ok(all) if !all.is_empty() => {
                self.loaded = true;
                self.all = all;
                // liste gelmeden seçim değişmiş olamaz: düzenlemede yalnız şimdiki sürüm vardı
                let want = self.want.as_ref().map(|w| w.0.clone());
                self.kind = self.all.iter().find(|v| Some(&v.id) == want.as_ref()).map(|v| v.kind).unwrap_or_default();
                let mut list = self.of_kind();
                self.mc_sel = Some(Self::place(&mut list, want));
                self.mc = list;
                self.error = None;
                self.followup = if self.want.is_some() { self.want_lv() } else { self.lv_cmd() };
            }
            Ok(_) => self.error = Some(t(Msg::CreateNoList).into()),
            Err(e) => self.error = Some(e),
        }
    }

    fn set_loader_versions(&mut self, loader: &str, mc: &str, result: Result<Vec<String>, String>) {
        let current_mc = self.mc_sel.and_then(|i| self.mc.get(i));
        if CREATE_LOADERS[self.loader] != loader || current_mc.map(String::as_str) != Some(mc) || !self.lv_loading {
            return;
        }
        self.lv_loading = false;
        match result {
            Ok(mut v) if !v.is_empty() => {
                self.lv_sel = Some(Self::place(&mut v, self.want.take().and_then(|w| w.1)));
                self.lv = v;
                self.error = None;
            }
            Ok(_) => self.error = Some(t(Msg::CreateLoaderMissing).replace("{}", mc)),
            Err(e) => self.error = Some(e),
        }
    }
}

/// Kendi paketinin adını ve sürümlerini düzenleme.
#[derive(Debug, Clone, Default)]
pub struct EditState {
    pub folder: String,
    pub form: CreateState,
    /// Modpack: yalnız adı değişir.
    pub name_only: bool,
}

impl Default for CreateState {
    fn default() -> Self {
        Self {
            loaded: false,
            loading: false,
            all: vec![],
            kind: McKind::Release,
            mc: vec![],
            mc_sel: None,
            loader: 1,
            lv: vec![],
            lv_sel: None,
            lv_loading: false,
            error: None,
            busy: false,
            want: None,
            followup: None,
        }
    }
}

/// İçerik katmanının durumu.
#[derive(Debug, Clone, Default)]
pub struct ContentState {
    pub folder: String,
    /// 0 modlar, 1 kaynak paketleri, 2 shader'lar.
    pub tab: usize,
    pub rows: Vec<ContentRow>,
    pub loading: bool,
    pub error: Option<String>,
    pub msg: Option<(bool, String)>,
    /// Silme onayı bekleyen dosya.
    pub confirm: Option<String>,
    /// Arama kutusundaki metin.
    pub filter: String,
    /// Yalnız bunlar görünsün (süzgeç çipleri).
    pub only: Option<Only>,
    /// Çoklu seçim açıkken seçilen dosyalar.
    pub picked: Option<std::collections::HashSet<String>>,
    pub cf_open: bool,
    pub cf: CfState,
    requested: Option<CfContentKey>,
    /// Son denetimde bulunan mod güncellemeleri.
    pub updates: Vec<vulu_core::content::ModUpdate>,
    pub checking: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Only {
    Updates,
    Off,
    /// `content_groups` sırasıyla.
    Group(usize),
}

/// Çoklu seçimde silme onayı beklerken `ContentState::confirm` (dosya adı olamaz).
const PICKED: &str = "*";

/// Uyarıda adı yazılan en çok mod.
const NEED_NAMES: usize = 5;

/// Aramada büyük/küçük harf ve ı/i ayrımı yok.
fn fold(s: &str) -> String {
    s.to_lowercase().chars().filter(|c| *c != '\u{307}').map(|c| if c == 'ı' { 'i' } else { c }).collect()
}

/// 950 → "950", 12 300 → "12.3K", 4 560 000 → "4.6M".
pub fn compact(n: u64) -> String {
    match n {
        0..=999 => n.to_string(),
        1_000..=999_999 => format!("{:.1}K", n as f64 / 1e3),
        1_000_000..=999_999_999 => format!("{:.1}M", n as f64 / 1e6),
        _ => format!("{:.1}B", n as f64 / 1e9),
    }
}

/// CurseForge açıklaması (HTML) → sade metin, en çok 700 karakter.
pub fn html_text(html: &str) -> String {
    let mut out = String::new();
    let lower = html.to_ascii_lowercase();
    // `html` ve `lower` aynı bayt dizilimine sahip (yalnız ASCII harfler küçülür)
    let mut skip_to = 0;
    for (i, c) in html.char_indices() {
        if i < skip_to {
            continue;
        }
        if c != '<' {
            out.push(c);
            continue;
        }
        let Some(close) = lower[i..].find('>') else { break };
        skip_to = i + close + 1;
        let closing = lower[i + 1..].starts_with('/');
        let name: String = lower[i + 1..i + close].trim_start_matches('/').chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
        if !closing && (name == "script" || name == "style") {
            let end = format!("</{name}>");
            skip_to = lower[skip_to..].find(&end).map_or(html.len(), |p| skip_to + p + end.len());
        } else if name == "br" || (closing && matches!(name.as_str(), "p" | "li" | "div" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "tr")) {
            out.push('\n');
        }
    }
    let mut text = out;
    for (from, to) in [("&nbsp;", " "), ("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&#39;", "'"), ("&amp;", "&")] {
        text = text.replace(from, to);
    }
    // 2'den fazla ardışık satır sonu 2'ye iner
    let mut collapsed = String::new();
    let mut run = 0;
    for c in text.chars() {
        run = if c == '\n' { run + 1 } else { 0 };
        if run <= 2 {
            collapsed.push(c);
        }
    }
    let collapsed = collapsed.trim();
    if collapsed.chars().count() > 700 {
        format!("{}…", collapsed.chars().take(700).collect::<String>())
    } else {
        collapsed.to_string()
    }
}

impl InstanceView {
    pub fn new(meta: &InstanceMeta, pack: Option<&SharedPack>) -> Self {
        let mut parts = vec![meta.mc_version.clone()];
        if meta.loader != "vanilla" {
            let version = meta.loader_version.as_deref().unwrap_or("");
            parts.push(format!("{} {version}", crate::pack_info::loader_name(&meta.loader)).trim_end().to_string());
        }
        if meta.shared_pack_id.is_some() {
            parts.push(format!("rev {}", meta.shared_pack_revision));
        }
        Self {
            folder: meta.folder.clone(),
            name: if meta.name.is_empty() { meta.folder.clone() } else { meta.name.clone() },
            meta_line: parts.join(" · "),
            facts: String::new(),
            update_available: pack.is_some_and(|p| update_available(meta, p)),
            changes: pack.filter(|p| update_available(meta, p)).map(|p| vulu_core::packs::changes(meta, p)).unwrap_or_default(),
            pending_manual: meta
                .pending_manual
                .iter()
                .map(|m| ManualRow { title: m.title.clone(), url: m.url.clone(), file: format!("{}/{}", m.folder, m.file_name) })
                .collect(),
            ram_gb: meta.ram_gb,
            cf_modpack: meta.modpack_project_id.as_deref().is_some_and(|r| r.starts_with("curseforge:")),
            modpack_version: meta.modpack_version.clone().unwrap_or_default(),
            shared_pack: meta.shared_pack_id.is_some(),
            pack_id: meta.shared_pack_id.clone(),
            mc: meta.mc_version.clone(),
            vanilla: meta.loader == "vanilla",
            loader: meta.loader.clone(),
            loader_version: meta.loader_version.clone().unwrap_or_default(),
            modpack: meta.modpack_project_id.is_some(),
            game: meta.game.clone(),
        }
    }
}

/// Açık mod sayısı (`mods/*.jar`).
pub fn mod_count(dir: &std::path::Path) -> usize {
    std::fs::read_dir(dir.join("mods"))
        .map_or(0, |rd| rd.flatten().filter(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("jar"))).count())
}

/// Oynama süresi: "35 dk", "3 sa 20 dk", on saatten sonra yalnız saat. Bir dakikadan azı gösterilmez.
fn play_time(secs: u64) -> Option<String> {
    let (h, m) = (secs / 3600, secs / 60 % 60);
    Some(match (h, m) {
        (0, 0) => return None,
        (0, m) => t(Msg::FactTimeMin).replace("{}", &m.to_string()),
        (1..10, 1..) => t(Msg::FactTimeHourMin).replace("{h}", &h.to_string()).replace("{m}", &m.to_string()),
        _ => t(Msg::FactTimeHour).replace("{}", &h.to_string()),
    })
}

/// Paketin özeti: mod ve dünya sayısı, toplam oynama süresi (`played` saniye), son oynanma (oyun günlüğünün tarihi).
pub fn facts(dir: &std::path::Path, now: std::time::SystemTime, played: u64) -> String {
    let mods = mod_count(dir);
    let worlds = std::fs::read_dir(dir.join("saves")).map_or(0, |rd| rd.flatten().filter(|e| e.path().join("level.dat").is_file()).count());
    let mut out = Vec::new();
    if mods > 0 {
        out.push(t(Msg::FactMods).replace("{}", &mods.to_string()));
    }
    if worlds > 0 {
        out.push(t(Msg::FactWorlds).replace("{}", &worlds.to_string()));
    }
    out.extend(play_time(played));
    if let Some(days) = std::fs::metadata(dir.join("logs/latest.log"))
        .and_then(|m| m.modified())
        .ok()
        .and_then(|m| now.duration_since(m).ok())
        .map(|d| d.as_secs() / 86_400)
    {
        out.push(match days {
            0 => t(Msg::FactPlayedToday).to_string(),
            1 => t(Msg::FactPlayedYesterday).to_string(),
            n => t(Msg::FactPlayedDays).replace("{}", &n.to_string()),
        });
    }
    out.join("  ·  ")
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

/// Süren açılış: ne zamandır, genelde ne kadar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Boot {
    pub folder: String,
    pub usual: Option<u32>,
    pub since: std::time::Instant,
    /// Pencere açıldı: süresi (kaydedilmeyi bekler).
    pub done: Option<u32>,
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
    CfVersions = 10,
    Content = 11,
    /// Bakım katmanı: çökme bulguları ya da eksik bağımlılık uyarısı.
    Care = 12,
    /// Kim oynuyor / arkadaşlar.
    Community = 13,
    /// Sunucular: durum, Katıl, sohbet.
    Servers = 14,
    /// Radyo: tür, istasyonlar, çalar.
    Radio = 15,
    /// Paket panelinin "Ayarlar" sekmesi.
    PackSettings = 16,
    /// Launcher'ın yeni sürümü.
    LauncherUpdate = 17,
}

/// Bakım katmanının içeriği.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CareMode {
    #[default]
    Crash,
    /// OYNA öncesi eksik bağımlılık uyarısı.
    Missing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CareRowData {
    pub title: String,
    pub detail: String,
    pub fix: String,
    /// "Kur" ile kurulacak mod kimlikleri; boşsa düğme yok.
    pub install_ids: Vec<String>,
    /// "Modu kapat" ile kapatılacak modlar; boşsa düğme yok.
    pub culprits: Vec<vulu_core::content::Culprit>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CareState {
    pub mode: CareMode,
    pub folder: String,
    pub busy: bool,
    pub rows: Vec<CareRowData>,
    pub msg: Option<(bool, String)>,
    /// Eksik bağımlılık uyarısı araya girdiyse oyunun açılacağı sunucu ya da dünya.
    pub join: Option<Join>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StorageState {
    /// Ölçülmediyse yok.
    pub usage: Option<vulu_core::storage::Usage>,
    pub cleaning: bool,
    pub msg: Option<(bool, String)>,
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
    /// Oyun açılınca küçül (settings.json `onGameStart: "minimize"`).
    pub minimize: bool,
    /// Beta güncelleme kanalı (settings.json `updateChannel: "beta"`).
    pub beta: bool,
    /// "full", "online" ya da "hidden" (settings.json `presenceMode`).
    pub presence: String,
    /// Discord durumu (settings.json `discordPresence`).
    pub discord: bool,
    /// Windows bildirimi (settings.json `dmNotifications`).
    pub notify: bool,
    /// Paket geçiş efekti (settings.json `packFx`; yoksa açık).
    pub pack_fx: bool,
    /// Kuantum teması (settings.json `uiTheme: "kuantum"`; yoksa vulu teması).
    pub quantum: bool,
    /// Kullanıcı temasını seçti mi; seçmediyse ilk açılışta sorulur.
    pub theme_chosen: bool,
    /// Hata raporu izni (settings.json `errorReports`); sorulmadıysa yok.
    pub reports: Option<bool>,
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
            minimize: s.on_game_start.as_deref() == Some("minimize"),
            beta: s.update_channel.as_deref() == Some("beta"),
            presence: s.presence_mode().into(),
            discord: s.discord_enabled(),
            notify: s.notifications_enabled(),
            pack_fx: s.pack_fx_enabled(),
            quantum: s.quantum_theme(),
            theme_chosen: s.ui_theme.is_some(),
            reports: s.error_reports,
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
        s.on_game_start = self.minimize.then(|| "minimize".to_string());
        s.update_channel = self.beta.then(|| "beta".to_string());
        s.presence_mode = Some(self.presence.clone());
        s.discord_presence = Some(self.discord);
        s.dm_notifications = Some(self.notify);
        s.pack_fx = Some(self.pack_fx);
        s.error_reports = self.reports;
        if self.theme_chosen {
            s.ui_theme = Some(if self.quantum { "kuantum" } else { "vulu" }.into());
        }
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
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Job {
    pub pack: String,
    /// Kurulan paketin adı (kurulum işinde).
    pub title: String,
    pub text: String,
    /// Aşamanın yüzdesi (bilinmiyorsa yok).
    pub pct: Option<u8>,
    /// Dünya yedekleme / geri yükleme işi (kurulum değil).
    pub backup: bool,
}

/// Kopyalama işinin `Job::pack` değeri.
const COPY: &str = "copy";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobUpdate {
    Progress { text: String, pct: Option<u8> },
    Done { folder: String },
    Cancelled,
    Failed(String),
    /// Başka bir iş sürerken gelen istek reddedildi: yalnız hata gösterilir, çalışan işin şeridine dokunulmaz.
    Refused(String),
    /// Yedekleme/geri yükleme işi bitti (kutlama yok; sonuç `BackupMsg` ile gelir).
    Finished,
}

/// Bulunan launcher güncellemesi ve uygulanma durumu (katman ve üst şeritteki düğme).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct UpdateOffer {
    pub version: String,
    pub notes: String,
    /// Katman kendiliğinden bir kez açıldı.
    pub shown: bool,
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
    /// Paket görselleri önbellekte (arayüz yükler; durum değişmez).
    Art { folder: String, paths: crate::art::ArtPaths },
    /// Önbelleğe inmiş küçük görseller (anahtar, dosya).
    Icons(Vec<(String, std::path::PathBuf)>),
    /// Daha yeni bir sürüm var.
    UpdateAvailable { version: String, notes: String },
    UpdateProgress(f32),
    /// Denetim daha yeni sürüm bulamadı ya da kanal değişti: sunu kalkar.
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
    PacksFailed(String),
    /// Oyun süreci başlıyor; `usual`: bu instance'ın genelde kaç saniyede açıldığı.
    Boot { folder: String, usual: Option<u32> },
    /// Paket klasörü ve oyunun olayı.
    Play(String, Event),
    PlayFailed(String, String),
    /// Kurulu bir instance üzerindeki iş (içerik, yedek, doğrulama, sürüm değiştirme).
    Job(JobUpdate),
    /// Yeni paket kurulumu; başka instance'taki işlerle aynı anda yürür.
    Install(JobUpdate),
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
    /// Paket ayarlarındaki son işin sonucu (boş metin: ileti silinir).
    PackMsg { ok: bool, text: String },
    /// Dosya seçiciyle paketin Java'sı seçildi.
    PackJava { folder: String, path: String },
    /// CurseForge arama cevabı: (satırlar, toplam) ya da hata metni.
    CfResults { key: CfKey, result: Result<(Vec<CfRow>, u32), String> },
    CfDetails { id: u32, result: Result<CfDetail, String> },
    /// Instance'ın modpack sürümleri.
    CfVersions { folder: String, result: Result<Vec<CfFileRow>, String> },
    /// Minecraft sürüm listesi (oluşturma formu).
    CreateOptions { result: Result<Vec<McVersion>, String> },
    LoaderVersions { loader: String, mc: String, result: Result<Vec<String>, String> },
    Created { folder: String },
    /// Paket düzenlendi ya da düzenlenemedi.
    Edited(Result<(), String>),
    CreateFailed(String),
    Content { folder: String, result: Result<Vec<ContentRow>, String> },
    ContentMsg { ok: bool, text: String },
    /// Kapatılan ya da silinen moda bağlı, açık kalan modlar.
    ModsNeed { folder: String, mods: Vec<String> },
    /// Dosya doğrulama bitti.
    VerifyDone(Result<vulu_core::content::VerifyReport, String>),
    /// Güncelleme denetimi bitti.
    ModUpdates { folder: String, result: Result<Vec<vulu_core::content::ModUpdate>, String> },
    /// Güncelleme/geri alma bitti: `done` proje kimlikleri artık güncel sayılır.
    ModsChanged { done: Vec<u32> },
    /// OYNA öncesi denetim eksik bağımlılık buldu: (kimlik, isteyen modlar). Oyun açılmadı.
    /// `server`: Katıl'dan geldiyse "Yine de oyna" da o sunucuya bağlanır.
    MissingDeps { folder: String, items: Vec<(String, Vec<String>)>, join: Option<Join> },
    /// Bakım katmanındaki "Kur" bitti: `remaining` hâlâ eksik olan kimlikler.
    /// Çökme kartından modlar kapatıldı (adları) ya da kapatılamadı.
    CareModOff { files: Vec<String>, result: Result<String, String> },
    /// Bilgi sekmesinin verisi.
    Info(crate::pack_info::PackInfo),
    /// Ana ekrandaki kutuların verisi; klasör boyutu ölçülünce ayrıca gelir.
    Boxes(crate::boxes::Data),
    BoxDisk { folder: String, size: u64 },
    /// Kaplanan yer ölçüldü.
    Storage(vulu_core::storage::Usage),
    /// Temizlik bitti: açılan yer (bayt) ya da neden yapılamadığı.
    StorageCleaned(Result<u64, String>),
    CareDone { ok: bool, text: String, remaining: Vec<String> },
    /// CurseForge içerik kurulumu bitti (`manual`: elle indirilecek dosya sayısı).
    ContentInstalled { text: String, manual: usize },
    CfContentResults { key: CfContentKey, result: Result<(Vec<CfRow>, u32), String> },
    /// Topluluk / sunucular / sohbet cevapları.
    Community(crate::community::CommunityUpdate),
    Dm(crate::dms::DmUpdate),
    /// Günlük paylaşımı: bağlantı ya da hata metni.
    LogShared(Result<String, String>),
    /// Bildirim şeridinde gösterilecek metin.
    Notice(String),
    /// Radyo listesi ve çalar olayları.
    Radio(crate::radio::RadioUpdate),
    /// İndirilenler taraması bitti: satır başına durum ("mods/x.jar", metin).
    ManualStatus(Vec<(String, String)>),
}

/// Oyun çıktısının son satırları.
#[derive(Debug, Clone, Default)]
pub struct Console {
    lines: VecDeque<String>,
    /// Her satırda değişir, iki çıktıda aynı olmaz (arayüz metni yalnız değişince yeniden kurar).
    rev: u64,
}

pub const CONSOLE_LINES: usize = 2000;

impl Console {
    pub fn push(&mut self, line: String) {
        if self.lines.len() == CONSOLE_LINES {
            self.lines.pop_front();
        }
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        self.lines.push_back(line);
        self.rev = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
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

/// Bundan çok paket varsa listenin üstünde arama görünür.
pub const PACKS_TO_SEARCH: usize = 10;
/// Sol sütunda bir paketin kapladığı yer (boşluğuyla).
pub const PACK_STEP: f32 = 54.0;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PackLayout {
    /// `instances` sırasıyla; görünmeyen paketin yeri yok.
    pub rows: Vec<Option<f32>>,
    pub heads: Vec<crate::groups::Head>,
    pub height: f32,
}

#[derive(Debug, Clone)]
pub struct Home {
    /// İlk açılış: tema seçilmedi, sorulur.
    pub ask_theme: bool,
    /// Hata raporu izni hiç sorulmadı: (varsa tema sorusundan sonra) sorulur.
    pub ask_reports: bool,
    pub screen: Screen,
    pub account: Option<String>,
    pub online: bool,
    pub can_offline: bool,
    pub instances: Vec<InstanceView>,
    pub selected: usize,
    /// Paket aramasındaki metin.
    pub pack_filter: String,
    pub groups: Vec<vulu_core::ui_state::PackGroup>,
    pub play: PlayButton,
    pub modal: Modal,
    pub console: Console,
    pub console_open: bool,
    /// Konsolda çıktısı gösterilen paket.
    pub log_of: String,
    /// Arkasından başka paket başlatılan oyunlar (`runs.rs`).
    pub others: Vec<crate::runs::Run>,
    /// Oyunu en son başlatılan paket: açık oyun ve konsoldaki çıktı onundur.
    pub played: String,
    pub job: Option<Job>,
    pub job_error: Option<String>,
    /// Yeni paket kurulumu (`job` ile aynı anda sürebilir).
    pub install: Option<Job>,
    pub install_error: Option<String>,
    pub login_error: Option<String>,
    /// Kurulum bitti kutlaması (arayüz bir kez oynatıp sıfırlar).
    pub celebrate: bool,
    /// Oyun süreci başlıyor (pencere daha açılmadı).
    pub boot: Option<Boot>,
    /// ui-state.json'daki seçim (ilk liste gelene kadar).
    pub saved: Option<String>,
    /// Sağ tık menüsünün açıldığı paket (klasör): menü açıkken liste yenilense de eylem ona gider.
    pub menu: Option<String>,
    pub packs: Vec<PackRow>,
    /// Paket listesi alınamadı (kurulum hatasından ayrı).
    pub packs_error: String,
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
    /// Ana ekrandaki kısa bildirim (geri dönüldü / güncellendi); kapatılınca silinir.
    pub notice: Option<String>,
    /// Yedek galerisi: açık instance'ın dünyaları, seçili dünya, iki adımlı onay, son sonuç.
    pub worlds: Vec<WorldInfo>,
    pub world_sel: usize,
    pub backup_confirm: Option<BackupConfirm>,
    pub backup_msg: Option<(bool, String)>,
    pub cf: CfState,
    pub create: CreateState,
    pub content: ContentState,
    pub care: CareState,
    /// Son dosya doğrulamanın sonucu: (başarılı mı, özet).
    pub verify_msg: Option<(bool, String)>,
    /// Bilgi sekmesi (hangi paketin olduğu içinde yazar).
    pub info: crate::pack_info::PackInfo,
    /// Ana ekranın sağındaki kutular.
    pub boxes: crate::boxes::Boxes,
    pub community: crate::community::CommunityState,
    pub dm: crate::dms::DmState,
    pub radio: crate::radio::RadioState,
    /// Ayarlar'daki depolama bölümü.
    pub storage: StorageState,
    /// Paket ayarlarında açık düzenleme formu.
    pub edit: Option<EditState>,
    /// Formdaki ad alanına yazılacak metin; sayı artınca arayüz yazar.
    pub form_name: (u64, String),
    /// Paket ayarları sekmesindeki ileti: (başarılı mı, metin).
    pub pack_msg: Option<(bool, String)>,
    /// Oyun açılınca doğrudan girilecek sunucu ya da dünya (güncelleme sorusu arada kalabilir).
    pub join_to: Option<Join>,
    /// Gösterilmeyi bekleyen Windows bildirimleri.
    pub notes: Vec<crate::notify::Note>,
    pub log_share: LogShare,
    /// Kısayoldan / ikinci kopyadan gelen iş (giriş yapılıp liste gelince yapılır).
    pub pending_action: Option<crate::single::Action>,
    /// Instance listesi en az bir kez geldi.
    pub instances_loaded: bool,
    /// Elle indirilecek dosyaların son tarama durumu: ("mods/x.jar", metin).
    pub manual_status: Vec<(String, String)>,
    pub manual_scanning: bool,
    /// "Sırayla indir": paket ve sayfası açılmış dosyaları; sonuncusu yerine konunca sıradakinin sayfası açılır.
    pub manual_opened: (String, Vec<String>),
}

/// Konsoldaki "Günlüğü paylaş" akışı.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum LogShare {
    #[default]
    Idle,
    /// Yükleme onayı bekleniyor.
    Confirm,
    Busy,
    Done(String),
    Failed(String),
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
            ask_theme: false,
            ask_reports: false,
            screen: Screen::Connecting,
            account: None,
            online: true,
            can_offline: false,
            instances: vec![],
            selected: 0,
            pack_filter: String::new(),
            groups: Vec::new(),
            play: PlayButton::Play,
            modal: Modal::None,
            console: Console::default(),
            console_open: false,
            log_of: String::new(),
            others: Vec::new(),
            played: String::new(),
            job: None,
            job_error: None,
            install: None,
            install_error: None,
            login_error: None,
            celebrate: false,
            boot: None,
            saved: None,
            menu: None,
            packs: vec![],
            packs_error: String::new(),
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
            boxes: crate::boxes::Boxes { kinds: crate::boxes::Kind::DEFAULT.to_vec(), ..Default::default() },
            backup_confirm: None,
            backup_msg: None,
            cf: CfState::default(),
            create: CreateState::default(),
            content: ContentState::default(),
            care: CareState::default(),
            verify_msg: None,
            info: Default::default(),
            community: Default::default(),
            dm: Default::default(),
            radio: Default::default(),
            pack_msg: None,
            storage: Default::default(),
            edit: None,
            form_name: (0, String::new()),
            join_to: None,
            notes: vec![],
            log_share: LogShare::Idle,
            pending_action: None,
            instances_loaded: false,
            manual_status: Vec::new(),
            manual_scanning: false,
            manual_opened: Default::default(),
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

    /// Pakete sağ tıklandı; seçili paket değişmez.
    pub fn on_pack_menu(&mut self, i: usize) {
        self.menu = self.instances.get(i).map(|v| v.folder.clone());
    }

    /// Menüdeki "Oyna": paketi seçer. Oyun başlayamıyorsa seçim de değişmez; başlatma `on_play` ile ayrıca istenir.
    pub fn on_menu_select(&mut self) -> Option<Cmd> {
        let folder = self.menu_pack().filter(|f| !self.locked_for(f))?;
        self.selected = self.instances.iter().position(|v| v.folder == folder)?;
        Some(Cmd::Select(folder))
    }

    /// Menünün açıldığı paket (hâlâ listedeyse).
    pub fn menu_pack(&self) -> Option<String> {
        self.menu.clone().filter(|f| self.instances.iter().any(|v| v.folder == *f))
    }

    pub fn on_menu_copy(&mut self) -> Option<Cmd> {
        self.copy_pack(self.menu_pack()?)
    }

    pub fn on_menu_delete(&mut self) -> Option<Cmd> {
        self.delete_pack(self.menu_pack()?)
    }

    /// Sol sütun: paketlerin yeri (görünmeyenin yok) ve listenin yüksekliği.
    pub fn pack_layout(&self) -> PackLayout {
        let mut l = PackLayout::default();
        let q = if self.pack_search() { fold(self.pack_filter.trim()) } else { String::new() };
        for v in &self.instances {
            let seen = fold(&v.name).contains(&q) && (!q.is_empty() || self.group_of(&v.folder).is_none());
            l.rows.push(seen.then_some(l.height));
            l.height += if seen { PACK_STEP } else { 0.0 };
        }
        if q.is_empty() {
            l.heads = self.group_heads(&mut l.rows, &mut l.height);
        }
        l
    }

    /// Paket araması yalnız liste uzunken görünür.
    pub fn pack_search(&self) -> bool {
        self.instances.len() > PACKS_TO_SEARCH
    }

    /// Arama bitti: metin silinir; Enter'la bittiyse uyan ilk paket döner.
    pub fn on_pack_filter_done(&mut self, pick: bool) -> Option<usize> {
        let first = self.pack_layout().rows.iter().position(Option::is_some).filter(|_| pick && !self.pack_filter.trim().is_empty());
        self.pack_filter.clear();
        first
    }

    /// Görünen listede seçilinin önündeki ya da ardındaki paket.
    pub fn pack_beside(&self, by: i32) -> Option<usize> {
        let rows = self.pack_layout().rows;
        let seen = |i: &usize| rows[*i].is_some();
        if by < 0 { (0..self.selected.min(rows.len())).rev().find(seen) } else { (self.selected + 1..rows.len()).find(seen) }
    }

    /// Paket sürüklenip listenin `y` yüksekliğine bırakıldı; seçili paket aynı kalır.
    pub fn on_reorder(&mut self, from: usize, y: f32) -> Option<Cmd> {
        self.drop_pack(from, y)
    }

    /// Bekleme durumundaki düğme (çevrimdışı izni dahil).
    pub(crate) fn idle_button(&self) -> PlayButton {
        if !self.online && !self.can_offline { PlayButton::OfflineBlocked } else { PlayButton::Play }
    }

    fn start_play(&mut self, update: bool) -> Option<Cmd> {
        let folder = self.current()?.folder.clone();
        if self.modal == Modal::Servers {
            self.on_community_closed();
        }
        self.modal = Modal::None;
        self.to_front(&folder);
        Some(Cmd::Play { folder, update, join: self.join_to.take() })
    }

    /// Oyun açık ya da paket işi sürüyor: launcher yeniden başlatılamaz / güncelleme başlamaz.
    pub fn busy_for_update(&self) -> bool {
        self.game_active() || self.job.is_some() || self.install.is_some()
    }

    /// Dünya yedekleme/geri yükleme işi sürüyor: oyun başlayıp dünyaya yazmasın.
    pub(crate) fn backup_job_active(&self) -> bool {
        self.job.as_ref().is_some_and(|j| j.backup)
    }

    /// CurseForge sürüm değiştirme ya da kopyalama sürüyor: oyun başlamaz, instance silinmez.
    pub(crate) fn switch_job_active(&self) -> bool {
        self.job.as_ref().is_some_and(|j| j.pack.starts_with("cf-switch:") || j.pack == COPY)
    }

    pub(crate) fn update_applying(&self) -> bool {
        self.update.as_ref().is_some_and(|u| u.applying)
    }

    /// "Güncelle": oyun ya da kurulum sürerken başlamaz, bitince kendiliğinden başlar.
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

    /// Yeni sürüm, ana ekran boştayken bir kez kendiliğinden gösterilir (oyunun ya da açık bir katmanın üstüne çıkmaz).
    fn show_update(&mut self) {
        let free = self.screen == Screen::Home && self.modal == Modal::None && !self.game_active() && !self.ask_theme && !self.ask_reports;
        if let Some(u) = self.update.as_mut().filter(|u| free && !u.shown && !u.applying) {
            u.shown = true;
            self.modal = Modal::LauncherUpdate;
        }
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
        self.join_to = None;
        self.play_flow()
    }

    /// Bakılan paket başlatılamaz.
    pub(crate) fn play_locked(&self) -> bool {
        self.locked_for(self.current().map_or("", |c| c.folder.as_str()))
    }

    /// OYNA akışı (çevrimdışı izni, elle indirme, güncelleme sorusu); `join_to` korunur.
    pub(crate) fn play_flow(&mut self) -> Option<Cmd> {
        if self.play_locked() {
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
        if self.play_locked() {
            return None;
        }
        self.start_play(update)
    }

    pub fn on_install(&mut self, pack: &str) -> Option<Cmd> {
        if !self.can_install() {
            return None;
        }
        let title = self.packs.iter().find(|p| p.id == pack).map(|p| p.name.clone()).unwrap_or_default();
        self.start_install(pack.into(), title);
        Some(Cmd::InstallPack(pack.into()))
    }

    /// Yeni paket kurulumu başlayabilir mi (aynı anda tek kurulum).
    pub(crate) fn can_install(&self) -> bool {
        self.install.is_none() && !self.update_applying()
    }

    fn start_install(&mut self, pack: String, title: String) {
        self.install = Some(Job { pack, title, ..Default::default() });
        self.install_error = None;
    }

    pub fn on_cancel_install(&mut self) -> Option<Cmd> {
        self.install.as_ref().map(|_| Cmd::CancelInstall)
    }

    /// Açılışı durdur: yalnız pencere açılana kadar (açık oyun kapatılmaz, dünya bozulmasın).
    pub fn on_cancel_play(&self) -> Option<Cmd> {
        matches!(self.play, PlayButton::Busy { .. }).then_some(Cmd::CancelPlay)
    }

    /// Ana ekrandaki kurulum hatasını kapatır.
    pub fn on_dismiss_install_error(&mut self) {
        self.install_error = None;
    }

    /// Seçili instance'ı siler (onay katmanda alınır). Oyun açıkken olmaz.
    pub fn on_delete(&mut self) -> Option<Cmd> {
        self.delete_pack(self.current()?.folder.clone())
    }

    fn delete_pack(&mut self, folder: String) -> Option<Cmd> {
        if self.game_active() || self.switch_job_active() {
            return None;
        }
        self.modal = Modal::None;
        Some(Cmd::DeleteInstance(folder))
    }

    /// Seçili paketi kopyala; ilerleme sol altta görünür, bitince kopya seçilir.
    pub fn on_copy(&mut self) -> Option<Cmd> {
        self.copy_pack(self.current()?.folder.clone())
    }

    fn copy_pack(&mut self, folder: String) -> Option<Cmd> {
        if self.game_active() || self.job.is_some() || self.update_applying() {
            return None;
        }
        self.modal = Modal::None;
        self.job = Some(self.job_for(COPY.into(), &folder));
        Some(Cmd::CopyInstance(folder))
    }

    /// Paketin görselini seç (`pick`) ya da kaldır. vulu paketininki sunucudan gelir, değiştirilmez.
    pub fn on_look(&mut self, kind: usize, pick: bool) -> Option<Cmd> {
        let folder = self.current().filter(|c| !c.shared_pack)?.folder.clone();
        let kind = *crate::art::Kind::ALL.get(kind)?;
        self.pack_msg = None;
        Some(if pick { Cmd::PickLook { folder, kind } } else { Cmd::ClearLook { folder, kind } })
    }

    /// Pakete özel oyun ayarı değişti: hemen kaydedilir.
    pub fn on_pack_game(&mut self, f: impl FnOnce(&mut vulu_core::instances::PackGame)) -> Option<Cmd> {
        let v = self.instances.get_mut(self.selected)?;
        f(&mut v.game);
        Some(Cmd::SetPackGame { folder: v.folder.clone(), game: v.game.clone() })
    }

    /// "Yerine koydum, denetle" (ve liste açıkken 3 sn'de bir): İndirilenler'de ve instance'ta aranır.
    pub fn on_recheck(&mut self) -> Option<Cmd> {
        if self.manual_scanning {
            return None;
        }
        let folder = self.current()?.folder.clone();
        self.manual_scanning = true;
        Some(Cmd::RecheckManual(folder))
    }

    /// Liste açıkken tarama turu.
    pub fn on_manual_tick(&mut self) -> Option<Cmd> {
        if self.modal != Modal::Manual {
            // liste kapandı: yeniden açılınca kullanıcı istemeden sayfa açılmasın
            self.manual_opened.1.clear();
            return None;
        }
        let cur = self.current()?;
        let arrived = self.manual_opened.0 == cur.folder
            && self.manual_opened.1.last().is_some_and(|f| cur.pending_manual.iter().all(|m| m.file != *f));
        if arrived && let Some(c) = self.open_next_manual() {
            return Some(c);
        }
        self.on_recheck()
    }

    /// "Sırayla indir" / "Sıradakini aç": sayfası açılmamış ilk dosyayı açar; hepsi açıldıysa baştan başlar.
    pub fn on_manual_next(&mut self) -> Option<Cmd> {
        let folder = self.current()?.folder.clone();
        if self.manual_opened.0 != folder {
            self.manual_opened = (folder, vec![]);
        }
        self.open_next_manual().or_else(|| {
            self.manual_opened.1.clear();
            self.open_next_manual()
        })
    }

    fn open_next_manual(&mut self) -> Option<Cmd> {
        let next = self.current()?.pending_manual.iter().find(|m| !self.manual_opened.1.contains(&m.file))?.clone();
        self.manual_opened.1.push(next.file);
        Some(Cmd::OpenUrl(next.url))
    }

    /// Bu paketin sayfaları sırayla açılıyor mu.
    pub fn manual_running(&self) -> bool {
        !self.manual_opened.1.is_empty() && self.current().is_some_and(|c| c.folder == self.manual_opened.0)
    }

    /// Satırın durumu ("mods/x.jar" için).
    pub fn manual_status_of(&self, file: &str) -> &str {
        self.manual_status.iter().find(|(f, _)| f == file).map_or("", |(_, s)| s.as_str())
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

    /// Seçili dünya doğrudan açılabilir mi.
    pub fn can_play_world(&self) -> bool {
        !self.play_locked()
            && self.current().is_some_and(|c| opens_worlds(&c.mc))
            && self.worlds.get(self.world_sel).is_some_and(|w| !w.deleted)
    }

    /// Dünyalar sekmesindeki "Oyna": oyun menüye uğramadan seçili dünyada açılır.
    pub fn on_play_world(&mut self) -> Option<Cmd> {
        if !self.can_play_world() {
            return None;
        }
        self.join_to = Some(Join::World(self.worlds[self.world_sel].name.clone()));
        let cmd = self.play_flow();
        if cmd.is_none() && !matches!(self.modal, Modal::UpdatePrompt | Modal::Manual) {
            self.join_to = None;
        }
        cmd
    }

    pub fn on_cancel_confirm(&mut self) {
        self.backup_confirm = None;
    }

    fn start_backup_job(&mut self, text: String) {
        let folder = self.current().map(|c| c.folder.clone()).unwrap_or_default();
        self.job = Some(Job { text, backup: true, ..self.job_for(String::new(), &folder) });
        self.backup_msg = None;
        self.backup_confirm = None;
    }

    /// Kurulu bir paketteki iş; başlığı paketin adı (sol sütunda görünür).
    fn job_for(&self, pack: String, folder: &str) -> Job {
        let title = self.instances.iter().find(|i| i.folder == folder).map(|i| i.name.clone()).unwrap_or_default();
        Job { pack, title, ..Default::default() }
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

    /// Kısayoldan gelen iş: giriş yapılmış ve liste gelmişse şimdi, değilse sonra yapılır.
    pub fn take_action(&mut self) -> Option<Cmd> {
        if self.screen != Screen::Home || !self.instances_loaded {
            return None;
        }
        let r = match self.pending_action.take()? {
            crate::single::Action::Show => return None,
            crate::single::Action::Play(folder) => match self.instances.iter().position(|v| v.folder == folder) {
                None => Err(t(Msg::ShortcutNoInstance).replace("{}", &folder)),
                Some(_) if self.locked_for(&folder) => Err(t(Msg::JoinBusy).into()),
                Some(i) => {
                    self.select(i);
                    self.join_to = None;
                    Ok(self.play_flow())
                }
            },
            crate::single::Action::Join { address, pack, mc } => self.join_with(&address, pack.as_deref(), mc.as_deref().unwrap_or("")),
        };
        r.unwrap_or_else(|m| {
            self.notice = Some(m);
            None
        })
    }

    /// Seçili instance'a masaüstü kısayolu (`--play`).
    pub fn on_instance_shortcut(&mut self) -> Option<Cmd> {
        let c = self.current()?;
        Some(Cmd::Shortcut { name: c.name.clone(), args: vec!["--play".into(), c.folder.clone()], icon_of: Some(c.folder.clone()) })
    }

    /// Çökme kartında "Günlüğü paylaş": konsol açılır, onay orada sorulur.
    pub fn on_care_share(&mut self) -> Option<Cmd> {
        let folder = self.care.folder.clone();
        if let Some(i) = self.instances.iter().position(|v| v.folder == folder) {
            self.select(i);
        }
        let cmd = self.on_modal(Modal::Console);
        self.on_share_log_ask();
        cmd
    }

    /// "Günlüğü paylaş": önce onay.
    pub fn on_share_log_ask(&mut self) {
        if self.log_share != LogShare::Busy && self.current().is_some() {
            self.log_share = LogShare::Confirm;
        }
    }

    /// Onay cevabı: evet → yükle (çevrimiçiyken).
    pub fn on_share_log(&mut self, yes: bool) -> Option<Cmd> {
        if self.log_share != LogShare::Confirm {
            return None;
        }
        if !yes {
            self.log_share = LogShare::Idle;
            return None;
        }
        if !self.online {
            self.log_share = LogShare::Failed(t(Msg::ShareOffline).into());
            return None;
        }
        let shown = Some(&self.log_of).filter(|f| self.instances.iter().any(|v| v.folder == **f)).cloned();
        let folder = shown.or_else(|| self.current().map(|c| c.folder.clone()))?;
        self.log_share = LogShare::Busy;
        Some(Cmd::ShareLog(folder))
    }

    /// Katman açıldı/kapandı: açılan katmanın verisini ister.
    pub fn on_modal(&mut self, m: Modal) -> Option<Cmd> {
        if self.modal == Modal::Servers && m != Modal::Servers {
            self.on_community_closed();
        }
        // paket panelinin sekmeleri arasında gezinirken içerik listesi (arama, sekme, sonuçlar) yeniden kurulmaz
        let pack_tab = |m: Modal| matches!(m, Modal::Instance | Modal::Backups | Modal::CfVersions | Modal::Content | Modal::PackSettings);
        if m == Modal::Content
            && pack_tab(self.modal)
            && self.content.error.is_none()
            && !self.content.loading
            && self.current().is_some_and(|c| c.folder == self.content.folder)
        {
            self.modal = m;
            self.backup_confirm = None;
            return None;
        }
        self.modal = m;
        self.backup_confirm = None;
        self.pack_msg = None;
        self.on_edit_cancel();
        if m == Modal::Console {
            self.pick_log();
        }
        if m == Modal::Console && self.log_share != LogShare::Busy {
            self.log_share = LogShare::Idle;
        }
        match m {
            Modal::Settings => {
                self.storage = StorageState { cleaning: self.storage.cleaning, ..Default::default() };
                Some(Cmd::LoadStorage)
            }
            Modal::Instance => self.current().map(|c| Cmd::LoadInfo(c.folder.clone())),
            Modal::Community => self.on_community_open(),
            Modal::Radio => self.on_radio_open(),
            Modal::Servers => self.on_servers_open(),
            Modal::Backups => {
                self.backup_msg = None;
                self.world_sel = 0;
                self.worlds.clear();
                self.current().map(|c| Cmd::LoadBackups(c.folder.clone()))
            }
            Modal::CfVersions => {
                self.cf.versions.clear();
                self.cf.versions_error = None;
                let folder = self.current().filter(|c| c.cf_modpack).map(|c| c.folder.clone())?;
                self.cf.versions_loading = true;
                Some(Cmd::CfVersions(folder))
            }
            Modal::Content => self.on_content_open(),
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
                self.join_to = None;
                None
            }
            _ => None,
        }
    }

    /// Bakım katmanının ana düğmesi: çökmede konsolu açar.
    pub fn on_care_primary(&mut self) -> Option<Cmd> {
        match self.care.mode {
            CareMode::Crash => {
                self.log_of = self.care.folder.clone();
                self.console_open = true;
                self.modal = Modal::Console;
                None
            }
            CareMode::Missing => {
                if self.pack_busy(&self.care.folder) || self.care.busy {
                    return None;
                }
                let folder = self.care.folder.clone();
                self.modal = Modal::None;
                self.to_front(&folder);
                Some(Cmd::PlayAnyway { folder, join: self.care.join.clone() })
            }
        }
    }

    /// Bakım katmanındaki "Kur" (satır `i`).
    pub fn on_care_install(&mut self, i: usize) -> Option<Cmd> {
        if self.care.busy || self.pack_busy(&self.care.folder) {
            return None;
        }
        let ids = self.care.rows.get(i)?.install_ids.clone();
        if ids.is_empty() {
            return None;
        }
        self.care.busy = true;
        self.care.msg = Some((true, t(Msg::CareInstalling).to_string()));
        Some(Cmd::InstallMissing { folder: self.care.folder.clone(), ids })
    }

    /// Ayarlar'da "Temizle".
    pub fn on_storage_clean(&mut self) -> Option<Cmd> {
        if self.storage.cleaning || self.storage.usage.is_none_or(|u| u.unused == 0) {
            return None;
        }
        self.storage.cleaning = true;
        self.storage.msg = None;
        Some(Cmd::CleanStorage)
    }

    /// Çökme kartındaki "Modu kapat" (satır `i`).
    pub fn on_care_mod_off(&mut self, i: usize) -> Option<Cmd> {
        if self.care.busy || self.pack_busy(&self.care.folder) {
            return None;
        }
        let mods = self.care.rows.get(i)?.culprits.clone();
        if mods.is_empty() {
            return None;
        }
        self.care.busy = true;
        self.care.msg = None;
        Some(Cmd::TurnModsOff { folder: self.care.folder.clone(), mods })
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

    /// Tema seçildi (ilk açılıştaki soru ya da ayarlar).
    pub fn on_theme(&mut self, quantum: bool) -> Option<Cmd> {
        self.ask_theme = false;
        crate::light::set(quantum);
        self.on_settings(|f| {
            f.quantum = quantum;
            f.theme_chosen = true;
        })
    }

    /// Hata raporu izni verildi ya da verilmedi (açılıştaki soru ya da ayarlar).
    pub fn on_reports(&mut self, on: bool) -> Option<Cmd> {
        self.ask_reports = false;
        self.on_settings(|f| f.reports = Some(on))
    }

    // --- CurseForge ---

    fn cf_request(&mut self) -> Cmd {
        let key = CfKey {
            query: self.cf.query.clone(),
            mc: self.cf.mc.clone(),
            loader: CF_LOADERS[self.cf.loader].into(),
            sort: CF_SORTS[self.cf.sort].into(),
            page: self.cf.page,
        };
        self.cf.loading = true;
        self.cf.error = None;
        self.cf.requested = Some(key.clone());
        Cmd::CfSearch { query: key.query, mc: key.mc, loader: key.loader, sort: key.sort, page: key.page }
    }

    /// CurseForge kartı açıldı: sonuç yoksa varsayılan (popüler) arama.
    pub fn on_cf_open(&mut self) -> Option<Cmd> {
        if self.cf.loaded || self.cf.loading {
            return None;
        }
        self.cf.page = 0;
        Some(self.cf_request())
    }

    /// "Ara": adı ve Minecraft sürümünü alır, ilk sayfadan başlar.
    pub fn on_cf_search(&mut self, query: &str, mc: &str) -> Option<Cmd> {
        self.cf.query = query.trim().into();
        self.cf.mc = mc.trim().into();
        self.cf.page = 0;
        self.cf.detail = None;
        self.cf.detail_id = None;
        Some(self.cf_request())
    }

    pub fn on_cf_set_loader(&mut self, i: usize) -> Option<Cmd> {
        if i >= CF_LOADERS.len() {
            return None;
        }
        self.cf.loader = i;
        self.cf.page = 0;
        Some(self.cf_request())
    }

    pub fn on_cf_set_sort(&mut self, i: usize) -> Option<Cmd> {
        if i >= CF_SORTS.len() {
            return None;
        }
        self.cf.sort = i;
        self.cf.page = 0;
        Some(self.cf_request())
    }

    /// Sonraki (+1) / önceki (-1) sayfa.
    pub fn on_cf_page(&mut self, delta: i32) -> Option<Cmd> {
        if self.cf.loading {
            return None;
        }
        let page = if delta > 0 { self.cf.page + 1 } else { self.cf.page.checked_sub(1)? };
        if page >= self.cf.pages() {
            return None;
        }
        self.cf.page = page;
        Some(self.cf_request())
    }

    pub fn on_cf_details(&mut self, row: usize) -> Option<Cmd> {
        let id = self.cf.rows.get(row)?.id;
        self.cf.detail = None;
        self.cf.detail_error = None;
        self.cf.detail_id = Some(id);
        self.cf.detail_loading = true;
        Some(Cmd::CfDetails(id))
    }

    pub fn on_cf_back(&mut self) {
        self.cf.detail = None;
        self.cf.detail_id = None;
        self.cf.detail_error = None;
        self.cf.detail_loading = false;
    }

    pub fn on_cf_select_file(&mut self, i: usize) {
        if let Some(d) = self.cf.detail.as_mut().filter(|d| i < d.files.len()) {
            d.sel = i;
        }
    }


    /// Seçili sürüm kurulabilir mi (indirme adresi var mı).
    pub fn cf_can_install(&self) -> bool {
        self.can_install() && self.cf.detail.as_ref().and_then(|d| d.files.get(d.sel)).is_some_and(|f| !f.manual_only)
    }

    pub fn on_cf_install(&mut self) -> Option<Cmd> {
        if !self.cf_can_install() {
            return None;
        }
        let d = self.cf.detail.as_ref()?;
        let (id, file, title) = (d.id, d.files.get(d.sel)?.id, d.name.clone());
        self.start_install(format!("cf:{id}"), title);
        Some(Cmd::CfInstall { id, file: Some(file) })
    }

    /// `path`: pencereye bırakılan dosya; yoksa seçici açılır.
    pub fn on_cf_import_zip(&mut self, path: Option<std::path::PathBuf>) -> Option<Cmd> {
        if !self.can_install() {
            return None;
        }
        let name = path.as_ref().filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("zip"))).and_then(|p| p.file_stem());
        self.start_install("cf:zip".into(), name.map_or("Modpack".into(), |n| n.to_string_lossy().into()));
        Some(Cmd::CfImportZip(path))
    }

    /// Sürüm değiştirilebilir mi: başka iş ve oyun yokken, CurseForge instance'ında.
    pub fn cf_can_switch(&self) -> bool {
        self.job.is_none() && !self.update_applying() && !self.game_active() && self.current().is_some_and(|c| c.cf_modpack)
    }

    pub fn on_cf_switch(&mut self, i: usize) -> Option<Cmd> {
        if !self.cf_can_switch() {
            return None;
        }
        let file = self.cf.versions.get(i).filter(|f| !f.manual_only)?.id;
        let folder = self.current()?.folder.clone();
        self.job = Some(self.job_for(format!("cf-switch:{folder}"), &folder));
        self.job_error = None;
        Some(Cmd::CfSwitch { folder, file })
    }

    // --- Kendi instance'ım ---

    /// Ekrandaki form: düzenleme açıksa o, değilse oluşturma formu.
    pub fn form(&self) -> &CreateState {
        self.edit.as_ref().map_or(&self.create, |e| &e.form)
    }

    fn form_mut(&mut self) -> &mut CreateState {
        self.edit.as_mut().map_or(&mut self.create, |e| &mut e.form)
    }

    fn set_form_name(&mut self, name: &str) {
        self.form_name = (self.form_name.0 + 1, name.into());
    }

    /// Form açıldı: Minecraft sürümleri yoksa istenir.
    pub fn on_create_open(&mut self) -> Option<Cmd> {
        if self.edit.as_ref().is_some_and(|e| e.name_only) {
            return None;
        }
        let c = self.form_mut();
        if c.loaded || c.loading {
            return None;
        }
        c.loading = true;
        c.error = None;
        Some(Cmd::LoadCreateOptions)
    }

    pub fn on_create_mc(&mut self, i: usize) -> Option<Cmd> {
        let c = self.form_mut();
        if i >= c.mc.len() || c.loading {
            return None;
        }
        c.mc_sel = Some(i);
        c.error = None;
        c.want = None;
        c.lv_cmd()
    }

    /// Sürüm türü değişti (yayın, snapshot, alfa/beta): o türün en yenisi seçilir.
    pub fn on_create_kind(&mut self, i: usize) -> Option<Cmd> {
        let c = self.form_mut();
        let kind = [McKind::Release, McKind::Snapshot, McKind::Old].get(i).copied()?;
        if !c.loaded || c.loading || c.kind == kind {
            return None;
        }
        c.kind = kind;
        c.mc = c.of_kind();
        c.mc_sel = (!c.mc.is_empty()).then_some(0);
        c.error = None;
        c.want = None;
        c.lv_cmd()
    }

    pub fn on_create_loader(&mut self, i: usize) -> Option<Cmd> {
        let c = self.form_mut();
        if i >= CREATE_LOADERS.len() {
            return None;
        }
        c.loader = i;
        c.error = None;
        if let Some(w) = &mut c.want {
            w.1 = None;
        }
        c.lv_cmd()
    }

    pub fn on_create_lv(&mut self, i: usize) {
        let c = self.form_mut();
        if i < c.lv.len() {
            c.lv_sel = Some(i);
        }
    }

    /// Paket ayarlarında "Düzenle": form şimdiki değerlerle açılır.
    pub fn on_edit_open(&mut self) {
        if self.game_active() || self.job.is_some() {
            return;
        }
        let Some(v) = self.current().filter(|c| !c.shared_pack) else { return };
        let (name, edit) = (v.name.clone(), EditState { folder: v.folder.clone(), form: CreateState::for_edit(v), name_only: v.modpack });
        self.edit = Some(edit);
        self.pack_msg = None;
        self.set_form_name(&name);
    }

    pub fn on_edit_cancel(&mut self) {
        if self.edit.take().is_some() {
            self.set_form_name("");
        }
    }

    /// "Oluştur" / "Kaydet": ad, Minecraft sürümü ve (vanilla dışında) yükleyici sürümü gerekir.
    pub fn on_create_submit(&mut self, name: &str) -> Option<Cmd> {
        let folder = self.edit.as_ref().map(|e| e.folder.clone());
        if folder.is_some() && (self.game_active() || self.job.is_some()) {
            return None;
        }
        let c = self.form_mut();
        if c.busy {
            return None;
        }
        let name = name.trim();
        if name.is_empty() {
            c.error = Some(t(Msg::CreateNameRequired).into());
            return None;
        }
        let Some(mc) = c.mc_sel.and_then(|i| c.mc.get(i)).cloned() else {
            if c.error.is_none() {
                c.error = Some(t(if c.loaded { Msg::CreateNeedMc } else { Msg::CreateNoList }).into());
            }
            return None;
        };
        let loader = CREATE_LOADERS[c.loader];
        let loader_version = c.lv_sel.and_then(|i| c.lv.get(i)).cloned();
        if loader != "vanilla" && loader_version.is_none() {
            if c.error.is_none() {
                c.error = Some(t(Msg::CreateNeedLoaderVersion).into());
            }
            return None;
        }
        c.busy = true;
        c.error = None;
        let (name, loader, loader_version) = (name.to_string(), loader.to_string(), (loader != "vanilla").then_some(loader_version).flatten());
        Some(match folder {
            Some(folder) => Cmd::EditInstance { folder, name, mc, loader, loader_version },
            None => Cmd::CreateInstance { name, mc, loader, loader_version },
        })
    }

    /// `apply`'ın doğurduğu sıradaki komut (bekleyen güncelleme ya da yükleyici sürümleri).
    pub fn take_followup(&mut self) -> Option<Cmd> {
        self.show_update();
        if let Some(Boot { folder, done: Some(secs), .. }) = self.boot.take_if(|b| b.done.is_some()) {
            return Some(Cmd::SaveBoot { folder, secs });
        }
        self.create.followup.take().or_else(|| self.edit.as_mut()?.form.followup.take()).or_else(|| self.radio.followup.take()).or_else(|| self.take_deferred_update())
    }

    // --- İçerik ---

    fn content_kind(&self) -> ContentKind {
        [ContentKind::Mod, ContentKind::ResourcePack, ContentKind::Shader][self.content.tab.min(2)]
    }

    /// Açık sekmedeki, aramaya uyan satırlar.
    pub fn content_rows(&self) -> Vec<&ContentRow> {
        let q = fold(self.content.filter.trim());
        // süzgece uyan kalmadıysa hepsi görünür
        let only = self.content.only.filter(|o| self.content_count(*o) > 0);
        let fits = |r: &&ContentRow| self.in_tab(r) && only.is_none_or(|o| self.is_only(r, o)) && (q.is_empty() || fold(&r.title).contains(&q) || fold(&r.file).contains(&q));
        self.content.rows.iter().filter(fits).collect()
    }

    fn in_tab(&self, r: &ContentRow) -> bool {
        usize::from(r.kind) == self.content.tab
    }

    fn is_only(&self, r: &ContentRow, o: Only) -> bool {
        match o {
            Only::Updates => self.update_for(r).is_some(),
            Only::Off => !r.enabled,
            Only::Group(g) => !r.group.is_empty() && self.content_groups().get(g).is_some_and(|n| *n == r.group),
        }
    }

    /// Açık sekmedeki grupların adları.
    pub fn content_groups(&self) -> Vec<&str> {
        let names: std::collections::BTreeSet<&str> = self.content.rows.iter().filter(|r| self.in_tab(r) && !r.group.is_empty()).map(|r| r.group.as_str()).collect();
        names.into_iter().collect()
    }

    /// Seçilenlerde gruptan çıkarılacak var mı.
    pub fn content_picked_grouped(&self) -> bool {
        self.content.picked.as_ref().is_some_and(|p| self.content.rows.iter().any(|r| !r.group.is_empty() && p.contains(&r.file)))
    }

    /// Seçilenleri gruba alır; `None` gruptan çıkarır. Seçim biter.
    pub fn on_content_picked_group(&mut self, name: Option<&str>) -> Option<Cmd> {
        if !self.content_can_change() {
            return None;
        }
        let group = match name {
            Some(n) => Some(crate::groups::clean(n)?),
            None => None,
        };
        let picked = self.content.picked.as_ref().filter(|p| !p.is_empty())?;
        let files = self.content.rows.iter().filter(|r| self.in_tab(r) && !r.locked && picked.contains(&r.file)).map(|r| r.file.clone()).collect();
        self.content.picked = None;
        self.content.confirm = None;
        self.content.msg = None;
        // adların sırası değişebilir: açık grup süzgeci başkasını göstermesin
        self.content.only = None;
        Some(Cmd::SetContentGroup { folder: self.content.folder.clone(), kind: self.content_kind(), files, group })
    }

    /// Açık sekmede süzgece uyan dosya sayısı.
    pub fn content_count(&self, o: Only) -> usize {
        self.content.rows.iter().filter(|r| self.in_tab(r) && self.is_only(r, o)).count()
    }

    /// Süzgeç çipi: açıksa kapatır. Görünmeyen seçili kalmasın diye seçim boşalır.
    pub fn on_content_only(&mut self, o: Only) {
        let on = self.content.only != Some(o) || self.content_count(o) == 0;
        self.content.only = on.then_some(o);
        self.content.confirm = None;
        if let Some(p) = &mut self.content.picked {
            p.clear();
        }
    }

    pub fn on_content_filter(&mut self, text: &str) {
        self.content.filter = text.into();
        self.content.confirm = None;
    }

    /// Çoklu seçimi açar ya da kapatır.
    pub fn on_content_pick_mode(&mut self, on: bool) {
        self.content.picked = (on && self.content_editable()).then(Default::default);
        self.content.confirm = None;
    }

    pub fn on_content_pick(&mut self, i: usize) {
        self.content.confirm = None;
        let Some(file) = self.content_rows().get(i).filter(|r| !r.locked).map(|r| r.file.clone()) else { return };
        if let Some(p) = &mut self.content.picked
            && !p.remove(&file)
        {
            p.insert(file);
        }
    }

    /// Görünen satırların hepsi seçili mi.
    pub fn content_all_picked(&self) -> bool {
        let Some(p) = &self.content.picked else { return false };
        let rows = self.content_rows();
        rows.iter().any(|r| !r.locked) && rows.iter().all(|r| r.locked || p.contains(&r.file))
    }

    /// Görünen satırların hepsini seçer; hepsi seçiliyse seçimi boşaltır.
    pub fn on_content_pick_all(&mut self) {
        self.content.confirm = None;
        let all = self.content_all_picked();
        let files: Vec<String> = self.content_rows().iter().filter(|r| !r.locked).map(|r| r.file.clone()).collect();
        if let Some(p) = &mut self.content.picked {
            if all { p.clear() } else { p.extend(files) }
        }
    }

    /// Seçilenleri açar ya da kapatır; seçim biter.
    pub fn on_content_picked_enable(&mut self, on: bool) -> Option<Cmd> {
        if !self.content_can_change() {
            return None;
        }
        let picked = self.content.picked.as_ref().filter(|p| !p.is_empty())?;
        let kind = self.content_kind();
        let rows = self.content.rows.iter().filter(|r| usize::from(r.kind) == self.content.tab && r.enabled != on && picked.contains(&r.file));
        let files: Vec<String> = rows.map(|r| r.file.clone()).collect();
        self.content.picked = None;
        self.content.confirm = None;
        self.content.msg = None;
        (!files.is_empty()).then(|| Cmd::SetManyEnabled { folder: self.content.folder.clone(), kind, files, on })
    }

    /// Seçilenleri siler: ilk basış onay ister.
    pub fn on_content_picked_remove(&mut self) -> Option<Cmd> {
        if !self.content_can_change() {
            return None;
        }
        let picked = self.content.picked.as_ref().filter(|p| !p.is_empty())?;
        if !self.content_confirm_picked() {
            self.content.confirm = Some(PICKED.into());
            return None;
        }
        let files = self.content.rows.iter().filter(|r| self.in_tab(r) && !r.locked && picked.contains(&r.file)).map(|r| r.file.clone()).collect();
        self.content.picked = None;
        self.content.confirm = None;
        self.content.msg = None;
        Some(Cmd::RemoveContent { folder: self.content.folder.clone(), kind: self.content_kind(), files })
    }

    pub fn content_confirm_picked(&self) -> bool {
        self.content.confirm.as_deref() == Some(PICKED)
    }

    /// vulu Packs instance'ının içeriği salt okunur.
    pub fn content_editable(&self) -> bool {
        self.current().is_some_and(|c| !c.shared_pack)
    }

    /// Ekle / sil / aç-kapat: oyun ve başka iş yokken, düzenlenebilir instance'ta.
    pub fn content_can_change(&self) -> bool {
        self.content_editable() && !self.game_active() && self.job.is_none() && !self.update_applying()
    }

    /// CurseForge'dan ekleme açık mı (vanilla'ya mod kurulmaz).
    pub fn content_cf_enabled(&self) -> bool {
        self.content_editable() && !(self.current().is_some_and(|c| c.vanilla) && self.content.tab == 0)
    }

    /// İçerik katmanı açıldı: seçili instance'ın listesini ister.
    pub fn on_content_open(&mut self) -> Option<Cmd> {
        let folder = self.current()?.folder.clone();
        self.modal = Modal::Content;
        self.content = ContentState { folder: folder.clone(), loading: true, ..Default::default() };
        Some(Cmd::LoadContent(folder))
    }

    pub fn on_content_tab(&mut self, i: usize) {
        if i < 3 {
            self.content.tab = i;
            self.content.confirm = None;
            self.content.filter.clear();
            self.content.only = None;
            self.content.picked = None;
            self.content.cf_open = false;
            self.content.cf = CfState::default();
            self.content.requested = None;
        }
    }

    pub fn on_content_toggle(&mut self, i: usize) -> Option<Cmd> {
        self.content.confirm = None;
        if !self.content_can_change() {
            return None;
        }
        let row = (*self.content_rows().get(i)?).clone();
        if row.locked {
            return None;
        }
        self.content.msg = None;
        Some(Cmd::SetContentEnabled { folder: self.content.folder.clone(), kind: self.content_kind(), file: row.file, on: !row.enabled })
    }

    /// Silme iki adımlı: ilk dokunuş onay ister, aynı öğeye ikincisi siler.
    pub fn on_content_remove(&mut self, i: usize) -> Option<Cmd> {
        if !self.content_can_change() {
            self.content.confirm = None;
            return None;
        }
        let Some(row) = self.content_rows().get(i).map(|r| (*r).clone()).filter(|r| !r.locked) else {
            self.content.confirm = None;
            return None;
        };
        if self.content.confirm.as_deref() == Some(row.file.as_str()) {
            self.content.confirm = None;
            self.content.msg = None;
            return Some(Cmd::RemoveContent { folder: self.content.folder.clone(), kind: self.content_kind(), files: vec![row.file] });
        }
        self.content.confirm = Some(row.file);
        None
    }

    pub fn on_content_cancel_confirm(&mut self) {
        self.content.confirm = None;
    }

    pub fn on_content_add_local(&mut self, paths: Vec<std::path::PathBuf>) -> Option<Cmd> {
        if !self.content_can_change() {
            return None;
        }
        self.job = Some(self.job_for("content:add".into(), &self.content.folder));
        self.job_error = None;
        self.content.msg = None;
        Some(Cmd::AddLocalContent { folder: self.content.folder.clone(), kind: self.content_kind(), paths })
    }

    fn content_cf_request(&mut self) -> Cmd {
        let c = &mut self.content;
        let key = CfContentKey {
            folder: c.folder.clone(),
            kind: [ContentKind::Mod, ContentKind::ResourcePack, ContentKind::Shader][c.tab.min(2)],
            query: c.cf.query.clone(),
            sort: CF_SORTS[c.cf.sort].into(),
            page: c.cf.page,
        };
        c.cf.loading = true;
        c.cf.error = None;
        c.requested = Some(key.clone());
        Cmd::CfContentSearch { folder: key.folder, kind: key.kind, query: key.query, sort: key.sort, page: key.page }
    }

    /// "CurseForge'dan ekle": arama görünümüne geçer, sonuç yoksa popülerleri ister.
    pub fn on_content_cf_open(&mut self) -> Option<Cmd> {
        if !self.content_cf_enabled() {
            return None;
        }
        self.content.cf_open = true;
        if self.content.cf.loaded || self.content.cf.loading {
            return None;
        }
        self.content.cf.page = 0;
        Some(self.content_cf_request())
    }

    pub fn on_content_cf_back(&mut self) {
        self.content.cf_open = false;
    }

    pub fn on_content_cf_search(&mut self, query: &str) -> Option<Cmd> {
        if !self.content_cf_enabled() {
            return None;
        }
        self.content.cf_open = true;
        self.content.cf.query = query.trim().into();
        self.content.cf.page = 0;
        Some(self.content_cf_request())
    }

    pub fn on_content_cf_sort(&mut self, i: usize) -> Option<Cmd> {
        if i >= CF_SORTS.len() || !self.content_cf_enabled() {
            return None;
        }
        self.content.cf.sort = i;
        self.content.cf.page = 0;
        Some(self.content_cf_request())
    }

    pub fn on_content_cf_page(&mut self, delta: i32) -> Option<Cmd> {
        if self.content.cf.loading || !self.content_cf_enabled() {
            return None;
        }
        let page = if delta > 0 { self.content.cf.page + 1 } else { self.content.cf.page.checked_sub(1)? };
        if page >= self.content.cf.pages() {
            return None;
        }
        self.content.cf.page = page;
        Some(self.content_cf_request())
    }

    /// Sonuç satırındaki "Kur": en yeni uyumlu release, bağımlılıklarıyla.
    pub fn on_content_cf_install(&mut self, i: usize) -> Option<Cmd> {
        if !self.content_can_change() || !self.content_cf_enabled() {
            return None;
        }
        let id = self.content.cf.rows.get(i)?.id;
        let folder = self.content.folder.clone();
        self.job = Some(self.job_for(format!("content:{folder}"), &folder));
        self.job_error = None;
        self.content.msg = None;
        Some(Cmd::CfInstallContent { folder, id, file: None })
    }

    /// Güncellemeleri denetle (yalnız CurseForge kaynaklı içerik).
    pub fn on_content_check(&mut self) -> Option<Cmd> {
        if !self.content_can_change() || !self.online || self.content.checking {
            return None;
        }
        self.content.checking = true;
        self.content.msg = None;
        Some(Cmd::CheckModUpdates { folder: self.content.folder.clone() })
    }

    /// Satırdaki içerik için bulunan güncelleme.
    pub fn update_for(&self, row: &ContentRow) -> Option<&vulu_core::content::ModUpdate> {
        self.content.updates.iter().find(|u| u.file == row.file && !row.held)
    }

    /// Kilitli olmayan güncellemeler.
    pub fn open_updates(&self) -> impl Iterator<Item = &vulu_core::content::ModUpdate> {
        let held = |u: &vulu_core::content::ModUpdate| self.content.rows.iter().any(|r| r.held && r.project_id == u.project_id);
        self.content.updates.iter().filter(move |u| !held(u))
    }

    /// Satırdaki içeriğin güncellemesini kilitler ya da açar.
    pub fn on_content_hold(&mut self, i: usize) -> Option<Cmd> {
        if !self.content_can_change() {
            return None;
        }
        let row = self.content_rows().get(i).filter(|r| !r.locked && r.project_id > 0).map(|r| (r.project_id, !r.held))?;
        self.content.confirm = None;
        self.content.msg = None;
        Some(Cmd::HoldContent { folder: self.content.folder.clone(), project_id: row.0, on: row.1 })
    }

    pub fn on_content_update(&mut self, i: usize) -> Option<Cmd> {
        if !self.content_can_change() {
            return None;
        }
        let row = (*self.content_rows().get(i)?).clone();
        let u = self.update_for(&row)?;
        let items = vec![(u.project_id, u.file_id)];
        self.start_update_job(items)
    }

    /// Kararlı güncellemelerin hepsi (beta/alpha tek tek güncellenir).
    pub fn on_content_update_all(&mut self) -> Option<Cmd> {
        if !self.content_can_change() {
            return None;
        }
        let items: Vec<(u32, u32)> = self.open_updates().filter(|u| u.stable).map(|u| (u.project_id, u.file_id)).collect();
        if items.is_empty() {
            return None;
        }
        self.start_update_job(items)
    }

    fn start_update_job(&mut self, items: Vec<(u32, u32)>) -> Option<Cmd> {
        let folder = self.content.folder.clone();
        self.job = Some(self.job_for(format!("content:{folder}"), &folder));
        self.job_error = None;
        self.content.msg = None;
        Some(Cmd::UpdateMods { folder, items })
    }

    pub fn on_content_rollback(&mut self, i: usize) -> Option<Cmd> {
        if !self.content_can_change() {
            return None;
        }
        let row = (*self.content_rows().get(i)?).clone();
        if !row.can_rollback || row.project_id == 0 {
            return None;
        }
        self.content.msg = None;
        Some(Cmd::RollbackMod { folder: self.content.folder.clone(), project_id: row.project_id })
    }

    /// Instance katmanındaki "Dosyaları doğrula".
    pub fn on_verify(&mut self) -> Option<Cmd> {
        if self.screen != Screen::Home || self.game_active() || self.job.is_some() || self.update_applying() || !self.online {
            return None;
        }
        let folder = self.current()?.folder.clone();
        self.job = Some(self.job_for(format!("verify:{folder}"), &folder));
        self.job_error = None;
        self.verify_msg = None;
        Some(Cmd::VerifyInstance(folder))
    }

    pub fn on_cancel_job(&mut self) -> Option<Cmd> {
        self.job.as_ref().map(|_| Cmd::CancelJob)
    }

    pub fn apply(&mut self, u: Update) {
        // paketin dosyalarını değiştirmiş olabilecek her sonuç ana ekrandaki kutuları tazeler
        if matches!(
            u,
            Update::Instances(_)
                | Update::ContentMsg { .. }
                | Update::ModsNeed { .. }
                | Update::ModsChanged { .. }
                | Update::ContentInstalled { .. }
                | Update::CareModOff { .. }
                | Update::CareDone { .. }
                | Update::BackupMsg { .. }
                | Update::VerifyDone(_)
                | Update::Job(JobUpdate::Done { .. } | JobUpdate::Finished | JobUpdate::Cancelled | JobUpdate::Failed(_))
        ) {
            self.boxes.stale += 1;
        }
        match u {
            Update::Art { .. } | Update::Icons(_) => {}
            Update::Community(c) => self.apply_community(c),
            Update::Dm(d) => self.apply_dm(d),
            Update::Radio(r) => {
                if let Some(c) = self.apply_radio(r) {
                    self.radio.followup = Some(c);
                }
            }
            Update::Notice(n) => self.notice = Some(n),
            Update::ManualStatus(rows) => {
                self.manual_scanning = false;
                self.manual_status = rows;
            }
            Update::LogShared(r) => {
                self.log_share = match r {
                    Ok(url) => LogShare::Done(url),
                    Err(e) => LogShare::Failed(e),
                }
            }
            Update::UpdateAvailable { version, notes } => {
                // indirme sürerken ya da aynı sürüm için durum bozulmaz
                if !self.update_applying() && self.update.as_ref().is_none_or(|o| o.version != version) {
                    self.update = Some(UpdateOffer { version, notes, ..Default::default() });
                }
            }
            Update::UpdateCleared => {
                if !self.update_applying() {
                    self.update = None;
                    if self.modal == Modal::LauncherUpdate {
                        self.modal = Modal::None;
                    }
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
                self.community = Default::default();
                self.reset_dm();
                // radyo yalnız ana ekranda yönetilir: girişe dönünce susar
                if self.radio.playing || self.radio.starting {
                    self.radio.followup = self.radio_stop();
                }
                self.radio.now = None;
                self.join_to = None;
                self.screen = Screen::Login;
                self.account = None;
                self.login_error = err;
                self.modal = Modal::None;
            }
            Update::LoggedIn { user, online, can_offline } => {
                if self.account.as_deref() != Some(user.as_str()) {
                    self.community = Default::default();
                    self.reset_dm();
                }
                self.screen = Screen::Home;
                self.account = Some(user);
                self.online = online;
                self.can_offline = can_offline;
                self.login_error = None;
                if !matches!(self.play, PlayButton::Busy { .. } | PlayButton::InGame) {
                    self.play = self.idle_button();
                }
            }
            Update::Instances(list) => {
                let keep = self.current().map(|i| i.folder.clone()).or_else(|| self.saved.take());
                let found = keep.as_deref().and_then(|f| list.iter().position(|i| i.folder == f));
                // seçili silindiyse komşusu
                self.selected = found.unwrap_or_else(|| self.selected.min(list.len().saturating_sub(1)));
                self.instances = list;
                self.sort_by_group();
                self.instances_loaded = true;
                if self.modal == Modal::Manual && self.current().is_none_or(|c| c.pending_manual.is_empty()) {
                    self.modal = Modal::None;
                }
                if !matches!(self.play, PlayButton::Busy { .. } | PlayButton::InGame) {
                    self.play = self.idle_button();
                }
            }
            Update::Packs(p) => {
                self.packs = p;
                self.packs_error.clear();
            }
            Update::PacksFailed(e) => self.packs_error = e,
            Update::Boot { folder, usual } => {
                self.played = folder.clone();
                self.boot = Some(Boot { folder, usual, since: std::time::Instant::now(), done: None });
            }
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
            Update::PackJava { folder, path } => {
                if let Some(v) = self.instances.iter_mut().find(|v| v.folder == folder) {
                    v.game.java_path = Some(path);
                }
            }
            Update::PackMsg { ok, text } => self.pack_msg = (!text.is_empty()).then_some((ok, text)),
            Update::CfResults { key, result } => {
                if self.cf.requested.as_ref() != Some(&key) {
                    return;
                }
                self.cf.loading = false;
                match result {
                    Ok((rows, total)) => {
                        self.cf.rows = rows;
                        self.cf.total = total;
                        self.cf.loaded = true;
                        self.cf.error = None;
                    }
                    Err(e) => {
                        // sayfa geri alınır: ekrandaki sonuçlar eski sayfaya ait
                        self.cf.rows.clear();
                        self.cf.total = 0;
                        self.cf.loaded = false;
                        self.cf.error = Some(e);
                    }
                }
            }
            Update::CfDetails { id, result } => {
                if self.cf.detail_id == Some(id) {
                    self.cf.detail_loading = false;
                    match result {
                        Ok(d) => self.cf.detail = Some(d),
                        Err(e) => {
                            self.cf.detail = None;
                            self.cf.detail_error = Some(e);
                        }
                    }
                }
            }
            Update::CfVersions { folder, result } => {
                if self.current().is_some_and(|c| c.folder == folder) {
                    self.cf.versions_loading = false;
                    match result {
                        Ok(v) => self.cf.versions = v,
                        Err(e) => {
                            self.cf.versions.clear();
                            self.cf.versions_error = Some(e);
                        }
                    }
                }
            }
            Update::CreateOptions { result } => {
                for c in [Some(&mut self.create), self.edit.as_mut().map(|e| &mut e.form)].into_iter().flatten().filter(|c| c.loading) {
                    c.set_options(result.clone());
                }
            }
            Update::LoaderVersions { loader, mc, result } => {
                for c in [Some(&mut self.create), self.edit.as_mut().map(|e| &mut e.form)].into_iter().flatten() {
                    c.set_loader_versions(&loader, &mc, result.clone());
                }
            }
            Update::Edited(r) => match r {
                Ok(()) => {
                    self.on_edit_cancel();
                    self.pack_msg = Some((true, t(Msg::EditSaved).into()));
                }
                Err(e) => {
                    if let Some(x) = &mut self.edit {
                        x.form.busy = false;
                        x.form.error = Some(e);
                    }
                }
            },
            Update::Created { folder } => {
                self.create.busy = false;
                self.create.error = None;
                self.set_form_name("");
                self.modal = Modal::None;
                if let Some(i) = self.instances.iter().position(|v| v.folder == folder) {
                    self.selected = i;
                }
                self.celebrate = true;
            }
            Update::CreateFailed(e) => {
                self.create.busy = false;
                self.create.error = Some(e);
            }
            Update::Content { folder, result } => {
                if self.content.folder == folder {
                    self.content.loading = false;
                    self.content.confirm = None;
                    match result {
                        Ok(rows) => {
                            self.content.rows = rows;
                            self.content.error = None;
                        }
                        Err(e) => {
                            self.content.rows.clear();
                            self.content.error = Some(e);
                        }
                    }
                }
            }
            Update::ContentMsg { ok, text } => self.content.msg = Some((ok, text)),
            Update::ModsNeed { folder, mods } => {
                if self.content.folder == folder {
                    let more = if mods.len() > NEED_NAMES { "…" } else { "" };
                    let names = format!("{}{more}", mods.iter().take(NEED_NAMES).cloned().collect::<Vec<_>>().join(", "));
                    self.content.msg = Some((false, t(Msg::ModsNeed).replace("{}", &names)));
                }
            }
            Update::VerifyDone(result) => {
                self.job = None;
                self.verify_msg = Some(match result {
                    Ok(r) => (
                        r.failed.is_empty(),
                        {
                            let mut text = t(Msg::VerifyDone)
                                .replacen("{}", &r.checked.to_string(), 1)
                                .replacen("{}", &r.repaired.len().to_string(), 1)
                                .replacen("{}", &r.manual.len().to_string(), 1)
                                .replacen("{}", &r.failed.len().to_string(), 1);
                            if !r.failed.is_empty() {
                                text.push_str(&format!(" — {}", r.failed.join("; ")));
                            }
                            text
                        },
                    ),
                    Err(e) => (false, e),
                });
            }
            Update::ModUpdates { folder, result } => {
                if self.content.folder == folder {
                    self.content.checking = false;
                    match result {
                        Ok(v) => {
                            self.content.updates = v;
                            let n = self.open_updates().count();
                            self.content.msg = Some((true, if n == 0 { t(Msg::ContentUpToDate).to_string() } else { t(Msg::ContentUpdatesFound).replace("{}", &n.to_string()) }));
                        }
                        Err(e) => self.content.msg = Some((false, e)),
                    }
                }
            }
            Update::ModsChanged { done } => self.content.updates.retain(|u| !done.contains(&u.project_id)),
            Update::MissingDeps { folder, items, join } => {
                self.play = self.idle_button();
                self.care = CareState {
                    mode: CareMode::Missing,
                    folder,
                    busy: false,
                    rows: items
                        .into_iter()
                        .map(|(id, by)| CareRowData {
                            title: id.clone(),
                            detail: t(Msg::MissingRequiredBy).replace("{}", &by.join(", ")),
                            fix: String::new(),
                            install_ids: vec![id],
                            culprits: vec![],
                        })
                        .collect(),
                    msg: None,
                    join,
                };
                self.modal = Modal::Care;
            }
            Update::Storage(u) => self.storage.usage = Some(u),
            Update::Info(i) => self.info = i,
            Update::Boxes(d) => self.apply_boxes(d),
            Update::BoxDisk { folder, size } => self.apply_box_disk(&folder, size),
            Update::StorageCleaned(r) => {
                self.storage.cleaning = false;
                self.storage.msg = Some(match r {
                    Ok(n) => (true, t(Msg::StorageFreed).replace("{}", &crate::ui::size_label(n))),
                    Err(e) => (false, e),
                });
            }
            Update::CareModOff { files, result } => {
                self.care.busy = false;
                if result.is_ok() {
                    self.care.rows.iter_mut().for_each(|r| r.culprits.retain(|c| !files.contains(&c.file)));
                }
                self.care.msg = Some(match result {
                    Ok(names) => (true, t(Msg::CrashModOff).replace("{}", &names)),
                    Err(e) => (false, e),
                });
            }
            Update::CareDone { ok, text, remaining } => {
                self.care.busy = false;
                self.care.rows.retain(|r| r.install_ids.is_empty() || r.install_ids.iter().any(|i| remaining.iter().any(|x| x.eq_ignore_ascii_case(i))));
                self.care.msg = Some((ok, text));
            }
            Update::ContentInstalled { text, manual } => {
                self.content.msg = Some((true, text));
                if manual > 0 && self.current().is_some_and(|c| !c.pending_manual.is_empty()) {
                    self.modal = Modal::Manual;
                }
            }
            Update::CfContentResults { key, result } => {
                if self.content.requested.as_ref() != Some(&key) {
                    return;
                }
                self.content.cf.loading = false;
                match result {
                    Ok((rows, total)) => {
                        self.content.cf.rows = rows;
                        self.content.cf.total = total;
                        self.content.cf.loaded = true;
                        self.content.cf.error = None;
                    }
                    Err(e) => {
                        self.content.cf.rows.clear();
                        self.content.cf.total = 0;
                        self.content.cf.loaded = false;
                        self.content.cf.error = Some(e);
                    }
                }
            }
            Update::Play(folder, e) => {
                if !self.on_other_event(&folder, &e) {
                    self.on_event(&folder, e);
                }
            }
            Update::PlayFailed(folder, msg) => self.on_play_failed(&folder, msg),
            Update::Job(j) => self.apply_job(false, j),
            Update::Install(j) => self.apply_job(true, j),
        }
    }

    fn apply_job(&mut self, install: bool, j: JobUpdate) {
        // kurulum bitti: launcher önde değilse Windows bildirimi çıkar (main.rs)
        if install && let Some(title) = self.install.as_ref().map(|j| j.title.clone()) {
            let note = match &j {
                JobUpdate::Done { folder } => Some((t(Msg::NoteInstalled).to_string(), folder.clone())),
                JobUpdate::Failed(e) => Some((t(Msg::NoteNotInstalled).replace("{}", e), String::new())),
                _ => None,
            };
            if let Some((body, folder)) = note {
                self.notes.push(crate::notify::Note { title, body, opens: crate::notify::Opens::Pack(folder) });
            }
        }
        let (job, error) = if install { (&mut self.install, &mut self.install_error) } else { (&mut self.job, &mut self.job_error) };
        match j {
            JobUpdate::Progress { text, pct } => {
                if let Some(job) = job {
                    (job.text, job.pct) = (text, pct);
                }
            }
            JobUpdate::Done { folder } => {
                let done = job.take();
                let curseforge = done.as_ref().is_some_and(|j| j.pack.starts_with("cf"));
                let install = install || done.is_some_and(|j| j.pack == COPY);
                self.celebrate = true;
                // kurulum sürerken açılan başka katman (ör. başka paketin içeriği) yarıda bırakılmaz
                if install && !matches!(self.modal, Modal::None | Modal::AddPack) {
                    return;
                }
                if let Some(i) = self.instances.iter().position(|v| v.folder == folder) {
                    self.selected = i;
                }
                // CurseForge'un indirmeye izin vermediği dosyalar varsa liste hemen açılır
                if curseforge && self.current().is_some_and(|c| !c.pending_manual.is_empty()) {
                    self.modal = Modal::Manual;
                }
            }
            JobUpdate::Cancelled | JobUpdate::Finished => *job = None,
            JobUpdate::Refused(msg) => *error = Some(msg),
            JobUpdate::Failed(msg) => {
                *job = None;
                *error = Some(msg);
            }
        }
    }

    fn on_event(&mut self, folder: &str, e: Event) {
        match e {
            Event::Stage(stage) => self.play = PlayButton::Busy { stage, pct: None },
            Event::Progress { done, total } => {
                if let PlayButton::Busy { stage, .. } = self.play {
                    // toplam 0: iş sürüyor ama oranı bilinmiyor
                    let pct = done.saturating_mul(100).checked_div(total).map(|p| p.min(100) as u8);
                    self.play = PlayButton::Busy { stage, pct };
                }
            }
            Event::Log(l) | Event::GameLine(l) => {
                if !l.is_empty() {
                    self.console.push(l);
                }
            }
            Event::Started => {
                self.play = PlayButton::InGame;
                if let Some(b) = &mut self.boot {
                    b.done = Some(b.since.elapsed().as_secs() as u32);
                }
            }
            Event::Crash(c) => {
                self.care = CareState {
                    mode: CareMode::Crash,
                    folder: c.folder.clone(),
                    busy: false,
                    rows: c
                        .findings
                        .into_iter()
                        .map(|f| {
                            let (title, detail, fix) = crate::messages::crash_text(&f);
                            let missing = f.kind == vulu_core::crash::Kind::Missing;
                            let guilty = matches!(f.kind, vulu_core::crash::Kind::ModError | vulu_core::crash::Kind::Mixin);
                            let culprits = c.culprits.iter().filter(|x| guilty && f.mod_ids.contains(&x.id)).cloned().collect();
                            CareRowData { title, detail, fix, install_ids: if missing { f.mod_ids } else { vec![] }, culprits }
                        })
                        .collect(),
                    msg: None,
                    join: None,
                };
                self.modal = Modal::Care;
            }
            Event::Exited(info) => {
                self.play = self.idle_button();
                if info.crashed {
                    self.show_crash_log(folder);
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

    #[test]
    fn facts_count_mods_worlds_and_last_play() {
        crate::messages::set_lang(crate::messages::Lang::Tr);
        let d = tempfile::tempdir().unwrap();
        let now = std::time::SystemTime::now();
        assert_eq!(facts(d.path(), now, 59), "", "boş pakette satır yok");
        for f in ["mods/a.jar", "mods/b.JAR", "mods/c.jar.disabled", "saves/W/level.dat", "saves/bos/x", "logs/latest.log"] {
            let p = d.path().join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b"x").unwrap();
        }
        assert_eq!(facts(d.path(), now + std::time::Duration::from_secs(60), 0), "2 mod  ·  1 dünya  ·  bugün oynandı");
        assert!(facts(d.path(), now + std::time::Duration::from_secs(5 * 86_400 + 60), 0).ends_with("5 gün önce oynandı"));
        assert_eq!(facts(d.path(), now + std::time::Duration::from_secs(60), 12_000), "2 mod  ·  1 dünya  ·  3 sa 20 dk oynadın  ·  bugün oynandı");
        let times: Vec<_> = [60, 3599, 3600, 7259, 35_999, 36_000, 360_000].map(|s| play_time(s).unwrap()).into();
        assert_eq!(times, ["1 dk oynadın", "59 dk oynadın", "1 saat oynadın", "2 saat oynadın", "9 sa 59 dk oynadın", "10 saat oynadın", "100 saat oynadın"]);
    }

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
    fn storage_is_measured_on_open_and_cleaned_once() {
        let mut h = home(&["a"]);
        assert_eq!(h.on_modal(Modal::Settings), Some(Cmd::LoadStorage));
        assert!(h.on_storage_clean().is_none(), "ölçülmeden temizlenmez");
        h.apply(Update::Storage(vulu_core::storage::Usage { unused: 5 << 20, ..Default::default() }));
        assert_eq!(h.on_storage_clean(), Some(Cmd::CleanStorage));
        assert!(h.on_storage_clean().is_none());
        h.apply(Update::StorageCleaned(Ok(5 << 20)));
        assert_eq!(h.storage.msg, Some((true, t(Msg::StorageFreed).replace("{}", "5.0 MB"))));
    }

    #[test]
    fn menu_acts_on_the_clicked_pack_even_if_the_list_changes() {
        let mut h = home(&["a", "b", "c"]);
        h.on_pack_menu(1);
        assert_eq!(h.current().unwrap().folder, "a", "sağ tık seçimi değiştirmez");
        // menü açıkken liste değişti
        h.apply(Update::Instances(["yeni", "a", "b"].iter().map(|f| inst(f)).collect()));
        assert_eq!(h.on_menu_delete(), Some(Cmd::DeleteInstance("b".into())));
        assert!(matches!(h.on_menu_copy(), Some(Cmd::CopyInstance(f)) if f == "b"));
        assert_eq!(h.current().unwrap().folder, "a");
        h.job = None;
        h.play = PlayButton::InGame;
        assert!(h.on_menu_select().is_none() && h.on_menu_delete().is_none() && h.on_menu_copy().is_none());
        assert_eq!(h.current().unwrap().folder, "a");
        h.play = PlayButton::Play;
        assert_eq!(h.on_menu_select(), Some(Cmd::Select("b".into())));
        assert_eq!(h.current().unwrap().folder, "b");
        // paket bu arada silindiyse hiçbir şey olmaz
        h.apply(Update::Instances(vec![inst("a")]));
        assert!(h.on_menu_delete().is_none() && h.on_menu_select().is_none());
    }

    #[test]
    fn pack_search_appears_above_ten_packs_and_picks_the_first_match() {
        let names: Vec<String> = (0..11).map(|i| format!("paket{i}")).chain(["İnşaat".to_string()]).collect();
        let list: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut h = home(&list[..10]);
        h.pack_filter = "yok".into();
        assert!(!h.pack_search() && h.pack_layout().rows.iter().all(Option::is_some), "az pakette arama yok");
        let mut h = home(&list);
        assert!(h.pack_search());
        h.pack_filter = " inş".into();
        let l = h.pack_layout();
        assert_eq!((l.height, l.rows[11], l.rows[0]), (PACK_STEP, Some(0.0), None));
        assert_eq!(h.pack_beside(1), Some(11), "oklar görünmeyenleri atlar");
        assert_eq!(h.on_pack_filter_done(true), Some(11));
        assert!(h.pack_filter.is_empty() && h.on_pack_filter_done(true).is_none());
        h.pack_filter = "yok".into();
        assert!(h.on_pack_filter_done(true).is_none(), "uyan yoksa seçim değişmez");
    }

    #[test]
    fn dragging_a_pack_keeps_the_selection() {
        let mut h = home(&["a", "b", "c"]);
        h.select(1);
        assert_eq!(h.on_reorder(0, 999.0), Some(Cmd::SavePacks { order: vec!["b".into(), "c".into(), "a".into()], groups: vec![] }));
        assert_eq!(h.current().unwrap().folder, "b");
        h.on_reorder(0, 30.0);
        assert_eq!((h.selected, h.current().unwrap().folder.as_str()), (1, "b"));
        assert_eq!((h.pack_beside(-1), h.pack_beside(1)), (Some(0), Some(2)));
        h.select(2);
        assert_eq!(h.pack_beside(1), None, "listenin ucunda durur");
        assert!(h.on_reorder(2, 120.0).is_none() && h.on_reorder(5, 0.0).is_none());
    }

    #[test]
    fn play_state_rejects_second_play() {
        let mut h = home(&["a"]);
        assert!(matches!(h.on_play(), Some(Cmd::Play { ref folder, update: false, join: None }) if folder == "a"));
        assert!(matches!(h.play, PlayButton::Busy { .. }));
        assert!(h.on_play().is_none(), "hazırlanırken ikinci Oyna");
        h.apply(Update::Play(String::new(), Event::Started));
        assert_eq!(h.play, PlayButton::InGame);
        assert!(h.on_play().is_none(), "oyun açıkken ikinci Oyna");
        h.apply(Update::Play(String::new(), Event::Exited(ExitInfo { code: Some(0), crashed: false })));
        assert_eq!(h.play, PlayButton::Play);
        assert!(!h.console_open);
    }

    #[test]
    fn open_game_is_named_while_looking_at_another_pack() {
        let mut h = home(&["a", "b"]);
        h.on_play();
        h.apply(Update::Play(String::new(), Event::Started));
        assert_eq!(h.in_game_elsewhere(), None, "kendi paketinde yalnız Oyunda");
        h.select(1);
        assert_eq!(h.in_game_elsewhere().as_deref(), Some("a"));
        h.apply(Update::Play(String::new(), Event::Exited(ExitInfo { code: Some(0), crashed: false })));
        h.on_modal(Modal::Console);
        assert_eq!((h.in_game_elsewhere(), h.log().1), (None, "a"), "konsoldaki çıktı onun");
    }

    #[test]
    fn editing_keeps_the_current_versions_until_changed() {
        let mut h = home(&["a"]);
        let v = &mut h.instances[0];
        (v.name, v.mc, v.loader, v.loader_version) = ("Paket".into(), "1.20.1".into(), "fabric".into(), "0.15.1".into());
        h.on_modal(Modal::PackSettings);
        h.on_edit_open();
        assert_eq!(h.form_name.1, "Paket");
        assert!(matches!(h.on_create_open(), Some(Cmd::LoadCreateOptions)));
        assert_eq!((h.form().mc_sel, h.form().lv_sel), (Some(0), Some(0)), "liste gelmeden de ad değişebilir");
        h.apply(Update::CreateOptions { result: Ok(mc_list(&["1.21.1", "1.20.1"])) });
        assert_eq!(h.form().mc_sel, Some(1), "şimdiki sürüm seçili kalır");
        assert!(matches!(h.take_followup(), Some(Cmd::LoaderVersions { ref mc, .. }) if mc == "1.20.1"));
        h.apply(Update::LoaderVersions { loader: "fabric".into(), mc: "1.20.1".into(), result: Ok(vec!["0.16.0".into()]) });
        assert_eq!((h.form().lv.clone(), h.form().lv_sel), (vec!["0.15.1".to_string(), "0.16.0".into()], Some(0)), "listede olmayan sürüm korunur");
        let want = Cmd::EditInstance { folder: "a".into(), name: "Yeni".into(), mc: "1.20.1".into(), loader: "fabric".into(), loader_version: Some("0.15.1".into()) };
        assert_eq!(h.on_create_submit(" Yeni "), Some(want));
        h.apply(Update::Edited(Err("zaten var".into())));
        assert_eq!(h.form().error.as_deref(), Some("zaten var"));
        h.apply(Update::Edited(Ok(())));
        assert!(h.edit.is_none() && h.pack_msg.as_ref().unwrap().0 && h.form_name.1.is_empty());
        assert!(!h.create.loaded, "oluşturma formu karışmaz");
        h.instances[0].shared_pack = true;
        h.on_edit_open();
        assert!(h.edit.is_none(), "vulu paketi düzenlenmez");
    }

    #[test]
    fn progress_and_stage_shape_the_busy_button() {
        let mut h = home(&["a"]);
        h.on_play();
        assert!(matches!(h.on_cancel_play(), Some(Cmd::CancelPlay)), "hazırlanırken durdurulabilir");
        h.apply(Update::Play(String::new(), Event::Stage(Stage::Files)));
        h.apply(Update::Play(String::new(), Event::Progress { done: 42, total: 100 }));
        assert_eq!(h.play, PlayButton::Busy { stage: Stage::Files, pct: Some(42) });
        h.apply(Update::Play(String::new(), Event::Stage(Stage::Starting)));
        assert_eq!(h.play, PlayButton::Busy { stage: Stage::Starting, pct: None });
        h.apply(Update::Boot { folder: "a".into(), usual: Some(40) });
        assert!(h.take_followup().is_none(), "pencere açılmadan kaydedilmez");
        h.apply(Update::Play(String::new(), Event::Started));
        assert!(h.on_cancel_play().is_none(), "açık oyun buradan kapatılmaz");
        assert!(matches!(h.take_followup(), Some(Cmd::SaveBoot { ref folder, .. }) if folder == "a"));
        assert!(h.take_followup().is_none() && h.boot.is_none());
    }

    #[test]
    fn finished_install_leaves_a_note_that_opens_the_pack() {
        use crate::notify::Opens;
        let mut h = home(&["a", "b"]);
        h.on_install("p1");
        h.apply(Update::Install(JobUpdate::Cancelled));
        assert!(h.notes.is_empty(), "iptal bildirilmez");
        h.on_install("p1");
        h.apply(Update::Install(JobUpdate::Failed("disk dolu".into())));
        assert!(h.notes[0].body.contains("disk dolu"));
        let failed = h.notes.remove(0);
        assert!(h.on_note(&failed).is_none() && h.selected == 0);
        h.on_install("p1");
        h.apply(Update::Install(JobUpdate::Done { folder: "b".into() }));
        let done = h.notes.remove(0);
        assert_eq!(done.opens, Opens::Pack("b".into()));
        h.selected = 0;
        assert!(matches!(h.on_note(&done), Some(Cmd::Select(f)) if f == "b"));
        assert_eq!((h.selected, h.modal), (1, Modal::None), "Topluluk açılmaz");
        // mod işi bildirilmez
        h.apply(Update::Job(JobUpdate::Failed("x".into())));
        assert!(h.notes.is_empty());
    }

    #[test]
    fn install_cancel_returns_to_idle() {
        let mut h = home(&[]);
        assert!(matches!(h.on_install("p1"), Some(Cmd::InstallPack(ref id)) if id == "p1"));
        assert!(h.on_install("p2").is_none(), "aynı anda tek kurulum");
        h.apply(Update::Install(JobUpdate::Progress { text: "indiriliyor".into(), pct: Some(40) }));
        assert_eq!(h.install.as_ref().map(|j| (j.text.as_str(), j.pct)), Some(("indiriliyor", Some(40))));
        assert!(matches!(h.on_cancel_install(), Some(Cmd::CancelInstall)));
        h.apply(Update::Install(JobUpdate::Cancelled));
        assert_eq!(h.install, None);
        assert!(h.on_install("p1").is_some());
    }

    #[test]
    fn content_can_be_added_while_a_pack_installs() {
        let mut h = home(&["a"]);
        h.on_modal(Modal::Content);
        h.on_install("p1");
        assert!(h.content_can_change());
        assert!(matches!(h.on_content_add_local(vec![]), Some(Cmd::AddLocalContent { .. })));
        // biten iş ötekine dokunmaz
        h.apply(Update::Job(JobUpdate::Finished));
        assert!(h.job.is_none() && h.install.is_some());
        h.apply(Update::Instances(vec![inst("a"), inst("yeni")]));
        h.apply(Update::Install(JobUpdate::Done { folder: "yeni".into() }));
        assert_eq!(h.current().unwrap().folder, "a", "açık içerik katmanının paketi değişmez");
    }

    #[test]
    fn install_done_selects_new_instance() {
        let mut h = home(&["a"]);
        h.on_install("p1");
        h.apply(Update::Instances(vec![inst("a"), inst("yeni")]));
        h.apply(Update::Install(JobUpdate::Done { folder: "yeni".into() }));
        assert_eq!(h.install, None);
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
        h.apply(Update::Play(String::new(), Event::Exited(ExitInfo { code: Some(0), crashed: false })));
        h.on_play();
        assert!(matches!(h.on_update_choice(false), Some(Cmd::Play { update: false, .. })));
    }

    #[test]
    fn crash_event_opens_care_card_instead_of_console() {
        let mut h = home(&[]);
        h.apply(Update::Instances(vec![inst("a")]));
        let finding = vulu_core::crash::Finding { kind: vulu_core::crash::Kind::ModError, mod_ids: vec!["x".into()], args: vec![] };
        let culprit = vulu_core::content::Culprit { id: "x".into(), name: "X".into(), file: "mods/x.jar".into() };
        h.apply(Update::Instances(vec![inst("a"), inst("b")]));
        h.select(1); // oyuncu çöktükten sonra başka instance'a geçti
        h.apply(Update::Play(String::new(), Event::Crash(vulu_play::CrashReport { folder: "a".into(), report_name: None, findings: vec![finding], culprits: vec![culprit.clone()] })));
        assert_eq!(h.care.folder, "a", "Kur çöken instance'a gider");
        h.apply(Update::Play(String::new(), Event::Exited(ExitInfo { code: Some(1), crashed: true })));
        assert_eq!(h.modal, Modal::Care);
        assert_eq!(h.on_care_mod_off(0), Some(Cmd::TurnModsOff { folder: "a".into(), mods: vec![culprit] }));
        assert!(h.on_care_mod_off(0).is_none(), "iki kez basılmaz");
        h.apply(Update::CareModOff { files: vec!["mods/x.jar".into()], result: Ok("X".into()) });
        assert!(h.care.rows[0].culprits.is_empty() && h.care.msg.as_ref().unwrap().0);
        assert_eq!(h.care.rows[0].title, "x modu çöktü");
        h.on_care_primary();
        assert_eq!(h.modal, Modal::Console);
    }

    #[test]
    fn missing_deps_card_installs_and_plays_anyway() {
        let mut h = home(&[]);
        h.apply(Update::Instances(vec![inst("a")]));
        h.on_play();
        h.apply(Update::MissingDeps { folder: "a".into(), items: vec![("yacl".into(), vec!["A".into()]), ("lib".into(), vec!["B".into()])], join: None });
        assert_eq!((h.modal, h.play.clone()), (Modal::Care, PlayButton::Play));
        assert_eq!(h.care.rows.len(), 2);
        let Some(Cmd::InstallMissing { folder, ids }) = h.on_care_install(0) else { panic!() };
        assert_eq!((folder.as_str(), ids), ("a", vec!["yacl".to_string()]));
        assert!(h.on_care_install(1).is_none(), "kurulum sürerken ikincisi başlamaz");
        h.apply(Update::CareDone { ok: true, text: "tamam".into(), remaining: vec!["lib".into()] });
        assert_eq!(h.care.rows.len(), 1, "kurulan satır kalkar");
        assert!(matches!(h.on_care_primary(), Some(Cmd::PlayAnyway { folder, join: None }) if folder == "a"));
        assert_eq!(h.modal, Modal::None);
        assert!(matches!(h.play, PlayButton::Busy { .. }));
    }

    #[test]
    fn copying_locks_play_and_selects_the_copy() {
        let mut h = home(&["a", "b"]);
        h.modal = Modal::Content;
        assert!(matches!(h.on_copy(), Some(Cmd::CopyInstance(f)) if f == "a"));
        assert_eq!(h.modal, Modal::None);
        assert!(h.on_copy().is_none() && h.on_play().is_none() && h.on_delete().is_none());
        h.apply(Update::Instances(vec![inst("a"), inst("b"), inst("a-kopya")]));
        h.apply(Update::Job(JobUpdate::Done { folder: "a-kopya".into() }));
        assert_eq!(h.current().unwrap().folder, "a-kopya");
        assert!(h.on_play().is_some());
    }

    #[test]
    fn world_opens_directly_and_survives_the_update_question() {
        for (v, ok) in [("1.19.4", false), ("1.20", true), ("1.21.11", true), ("26.3", true), ("26.1-pre2", true), ("", false), ("b1.7", false)] {
            assert_eq!(opens_worlds(v), ok, "{v}");
        }
        let mut h = home(&[]);
        h.apply(Update::Instances(vec![InstanceView { mc: "1.21.1".into(), update_available: true, ..inst("a") }]));
        h.worlds = vec![WorldInfo { name: "Yeni Dünya".into(), ..Default::default() }, WorldInfo { name: "eski".into(), deleted: true, ..Default::default() }];
        h.modal = Modal::Backups;
        assert!(h.on_play_world().is_none());
        assert_eq!(h.modal, Modal::UpdatePrompt);
        let Some(Cmd::Play { join: Some(Join::World(w)), .. }) = h.on_update_choice(false) else { panic!() };
        assert_eq!(w, "Yeni Dünya");
        assert!(!h.can_play_world(), "oyun açılırken");
        // silinmiş dünya ve eski sürüm
        h.play = PlayButton::Play;
        h.world_sel = 1;
        assert!(h.on_play_world().is_none());
        h.world_sel = 0;
        h.instances[0].mc = "1.18.2".into();
        assert!(h.on_play_world().is_none());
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
        h.apply(Update::Play(String::new(), Event::GameLine("Exception in thread main".into())));
        h.apply(Update::Play(String::new(), Event::Exited(ExitInfo { code: Some(1), crashed: true })));
        assert!(h.console_open);
        assert_eq!(h.modal, Modal::Console);
        assert_eq!(h.play, PlayButton::Play);
    }

    #[test]
    fn play_failure_shows_error_then_allows_retry() {
        let mut h = home(&["a"]);
        h.on_play();
        h.apply(Update::PlayFailed(String::new(), "Java indirilemedi".into()));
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
    fn manual_pages_open_one_after_another() {
        let mut h = home(&[]);
        let with = |files: &[&str], folder: &str| Update::Instances(vec![InstanceView { pending_manual: files.iter().map(|f| manual(f)).collect(), ..inst(folder) }]);
        let page = |t: &str| Some(Cmd::OpenUrl(format!("https://www.curseforge.com/{t}")));
        h.apply(with(&["a", "b", "c"], "x"));
        h.on_play();
        assert!(matches!(h.on_manual_tick(), Some(Cmd::RecheckManual(_))), "istenmeden sayfa açılmaz");
        h.apply(Update::ManualStatus(vec![]));
        assert_eq!(h.on_manual_next(), page("a"));
        assert!(matches!(h.on_manual_tick(), Some(Cmd::RecheckManual(_))), "a daha inmedi");
        h.apply(Update::ManualStatus(vec![]));
        h.apply(with(&["b", "c"], "x"));
        assert_eq!(h.on_manual_tick(), page("b"), "a yerine kondu: sıradaki açılır");
        assert_eq!(h.on_manual_next(), page("c"), "b atlandı");
        assert_eq!(h.on_manual_next(), page("b"), "hepsi açıldı: baştan");
        // liste kapanınca durur
        h.modal = Modal::None;
        assert!(h.on_manual_tick().is_none() && !h.manual_running());
        // başka pakete geçilince de
        h.modal = Modal::Manual;
        h.on_manual_next();
        h.apply(with(&["z"], "y"));
        assert!(matches!(h.on_manual_tick(), Some(Cmd::RecheckManual(ref f)) if f == "y"));
    }

    #[test]
    fn crash_card_share_opens_console_with_confirm() {
        let mut h = home(&["a", "b"]);
        h.care = CareState { mode: CareMode::Crash, folder: "b".into(), ..Default::default() };
        h.modal = Modal::Care;
        h.on_care_share();
        assert_eq!((h.modal, h.log_share.clone(), h.current().unwrap().folder.as_str()), (Modal::Console, LogShare::Confirm, "b"));
        assert!(matches!(h.on_share_log(true), Some(Cmd::ShareLog(ref f)) if f == "b"));
    }

    #[test]
    fn recheck_removes_found_files() {
        let mut h = home(&[]);
        h.apply(Update::Instances(vec![InstanceView { pending_manual: vec![manual("a"), manual("b")], ..inst("x") }]));
        h.on_play();
        assert!(matches!(h.on_recheck(), Some(Cmd::RecheckManual(ref f)) if f == "x"));
        assert!(h.on_manual_tick().is_none(), "tarama sürerken yenisi başlamaz");
        h.apply(Update::ManualStatus(vec![("mods/a.jar".into(), "Yerine kondu ✓".into()), ("mods/b.jar".into(), "boş".into())]));
        assert_eq!(h.manual_status_of("mods/b.jar"), "boş");
        assert!(matches!(h.on_manual_tick(), Some(Cmd::RecheckManual(_))), "liste açıkken tarama sürer");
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
    fn update_pops_up_once_when_home_is_free() {
        let mut h = Home::default();
        offer(&mut h);
        h.take_followup();
        assert_eq!(h.modal, Modal::None, "giriş ekranında çıkmaz");
        h.apply(Update::LoggedIn { user: "ali".into(), online: true, can_offline: false });
        h.on_modal(Modal::Settings);
        h.take_followup();
        assert_eq!(h.modal, Modal::Settings, "açık katmanın yerini almaz");
        h.on_modal(Modal::None);
        h.take_followup();
        assert_eq!(h.modal, Modal::LauncherUpdate);
        h.on_modal(Modal::None); // "Sonra"
        offer(&mut h);
        h.take_followup();
        assert_eq!(h.modal, Modal::None, "aynı sürüm için yeniden çıkmaz");
        assert_eq!(crate::ui::banner_view(&h).0, 1, "düğme üst şeritte kalır");
        h.on_modal(Modal::LauncherUpdate);
        h.apply(Update::UpdateCleared);
        assert_eq!(h.modal, Modal::None);
    }

    #[test]
    fn update_does_not_pop_up_over_a_running_game() {
        let mut h = home(&["a"]);
        h.on_play();
        h.apply(Update::Play(String::new(), Event::Started));
        offer(&mut h);
        h.take_followup();
        assert_eq!(h.modal, Modal::None);
        h.apply(Update::Play(String::new(), Event::Exited(ExitInfo { code: Some(0), crashed: false })));
        h.take_followup();
        assert_eq!(h.modal, Modal::LauncherUpdate, "oyun kapanınca gösterilir");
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
        h.apply(Update::Play(String::new(), Event::Started));
        assert!(h.on_apply_update().is_none(), "oyun açıkken güncelleme başlamaz");
        assert!(h.update.as_ref().unwrap().waiting, "oyun kapanınca güncelleneceği söylenmeli");
        assert_eq!(crate::ui::banner_view(&h).1, "Oyun kapanınca güncellenecek");
        assert!(h.take_deferred_update().is_none(), "oyun hâlâ açık");
        h.apply(Update::Play(String::new(), Event::Exited(ExitInfo { code: Some(0), crashed: false })));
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
        h.apply(Update::Install(JobUpdate::Cancelled));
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
    fn theme_is_asked_until_chosen_and_then_kept() {
        let mut s = Settings::default();
        let form = SettingsForm::from_settings(&s);
        assert!(!form.quantum && !form.theme_chosen);
        // başka bir ayarı değiştirmek temayı seçilmiş saymaz
        form.apply_to(&mut s);
        assert_eq!(s.ui_theme, None);
        for (quantum, name) in [(true, "kuantum"), (false, "vulu")] {
            SettingsForm { quantum, theme_chosen: true, ..form.clone() }.apply_to(&mut s);
            assert_eq!(s.ui_theme.as_deref(), Some(name));
            let back = SettingsForm::from_settings(&s);
            assert_eq!((back.quantum, back.theme_chosen), (quantum, true));
        }
    }

    #[test]
    fn report_permission_is_unset_until_answered() {
        let mut h = Home { ask_reports: true, ..Home::default() };
        let mut s = Settings::default();
        h.settings.apply_to(&mut s);
        assert_eq!(s.error_reports, None, "sorulmadan başka ayar kaydedilince izin verilmiş sayılmaz");
        let Some(Cmd::SaveSettings(f)) = h.on_reports(false) else { panic!() };
        f.apply_to(&mut s);
        assert_eq!((s.error_reports, h.ask_reports), (Some(false), false));
        assert_eq!(SettingsForm::from_settings(&s).reports, Some(false));
    }

    #[test]
    fn settings_form_roundtrips_pack_fx() {
        let mut s = Settings { pack_fx: Some(false), ..Settings::default() };
        let mut form = SettingsForm::from_settings(&s);
        assert!(!form.pack_fx);
        form.pack_fx = true;
        form.apply_to(&mut s);
        assert_eq!(s.pack_fx, Some(true));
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
        h.apply(Update::Play(String::new(), Event::Started));
        assert!(!h.backups_enabled(), "oyundayken");
        assert!(h.on_backup("Dunya").is_none());
        assert!(h.on_restore(file).is_none() && h.on_restore(file).is_none());
        assert!(h.job.is_none());
        h.apply(Update::Play(String::new(), Event::Exited(ExitInfo { code: Some(0), crashed: false })));
        assert!(h.backups_enabled());
        assert!(matches!(h.on_backup("Dunya"), Some(Cmd::BackupWorld { ref folder, ref world }) if folder == "a" && world == "Dunya"));
        assert!(h.job.as_ref().is_some_and(|j| j.backup));
        assert!(!h.backups_enabled(), "iş sürerken");
        assert!(h.on_backup("Dunya").is_none(), "aynı anda tek iş");
        assert!(h.on_install("p1").is_some(), "yeni paket kurulumu yedekle aynı anda yürür");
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

    // --- CurseForge ---

    fn cf_instance(folder: &str) -> InstanceView {
        InstanceView { cf_modpack: true, modpack_version: "Paket 1.0".into(), ..inst(folder) }
    }

    fn cf_home() -> Home {
        let mut h = Home::default();
        h.apply(Update::LoggedIn { user: "ali".into(), online: true, can_offline: false });
        h.apply(Update::Instances(vec![cf_instance("cf"), inst("duz")]));
        h
    }

    fn cf_rows(n: usize) -> Vec<CfRow> {
        (0..n).map(|i| CfRow { id: i as u32 + 1, name: format!("Paket {i}"), ..Default::default() }).collect()
    }

    fn cf_file(id: u32, manual: bool) -> CfFileRow {
        CfFileRow { id, name: format!("sürüm {id}"), mc: "1.20.1".into(), kind: 0, manual_only: manual }
    }

    fn cf_detail(id: u32) -> CfDetail {
        CfDetail { id, name: "Paket".into(), text: "açıklama".into(), manual_only: false, files: vec![cf_file(11, false), cf_file(12, true)], sel: 0 }
    }

    /// Sonuç satırına tıklar, ayrıntı cevabını uygular.
    fn open_detail(h: &mut Home, id: u32) {
        h.cf.rows = vec![CfRow { id, ..Default::default() }];
        assert_eq!(h.on_cf_details(0), Some(Cmd::CfDetails(id)));
        h.apply(Update::CfDetails { id, result: Ok(cf_detail(id)) });
        assert!(h.cf.detail.is_some() && !h.cf.detail_loading);
    }

    /// Arama gönderir, sonucu uygular.
    fn searched(h: &mut Home, total: u32, rows: usize) -> CfKey {
        let Some(Cmd::CfSearch { query, mc, loader, sort, page }) = h.on_cf_search("x", "1.20.1") else { panic!("arama gitmedi") };
        let key = CfKey { query, mc, loader, sort, page };
        h.apply(Update::CfResults { key: key.clone(), result: Ok((cf_rows(rows), total)) });
        key
    }

    #[test]
    fn cf_install_and_switch_are_gated() {
        let mut h = cf_home();
        open_detail(&mut h, 5);
        // iş sürerken değiştirme yok
        h.apply(Update::Job(JobUpdate::Progress { text: String::new(), pct: None }));
        h.job = Some(Job { pack: "x".into(), ..Default::default() });
        assert!(h.on_cf_switch(0).is_none());
        h.job = None;
        // kurulum: ilk dosya seçili, iş şeridi açılır
        let cmd = h.on_cf_install();
        assert_eq!(cmd, Some(Cmd::CfInstall { id: 5, file: Some(11) }));
        assert!(h.install.is_some());
        assert!(h.on_cf_install().is_none(), "ikinci kurulum olmaz");
        h.apply(Update::Install(JobUpdate::Cancelled));
        // elle indirilecek dosya (indirme adresi yok) kurulamaz
        h.on_cf_select_file(1);
        assert!(h.on_cf_install().is_none());
        // zip içe aktarma da iş sürerken olmaz
        assert_eq!(h.on_cf_import_zip(None), Some(Cmd::CfImportZip(None)));
        assert!(h.on_cf_import_zip(None).is_none());
        h.apply(Update::Install(JobUpdate::Cancelled));

        // sürüm değiştirme: yalnız CurseForge instance'ı, oyun kapalıyken
        h.apply(Update::CfVersions { folder: "cf".into(), result: Ok(vec![cf_file(21, false), cf_file(22, true)]) });
        assert!(h.on_cf_switch(1).is_none(), "elle indirilecek sürüme geçilmez");
        h.play = PlayButton::InGame;
        assert!(h.on_cf_switch(0).is_none(), "oyun açıkken değiştirme yok");
        h.play = PlayButton::Play;
        h.select(1);
        assert!(h.on_cf_switch(0).is_none(), "CurseForge olmayan instance");
        h.select(0);
        assert_eq!(h.on_cf_switch(0), Some(Cmd::CfSwitch { folder: "cf".into(), file: 21 }));
        assert!(h.job.is_some() && !h.job.as_ref().unwrap().backup);
        assert!(h.on_play().is_none(), "değiştirme sürerken OYNA başlamaz");
        assert!(h.on_cf_switch(0).is_none());
        h.apply(Update::Job(JobUpdate::Done { folder: "cf".into() }));
        assert!(matches!(h.on_play(), Some(Cmd::Play { .. })));
    }

    #[test]
    fn cf_results_paginate_and_ignore_stale_answers() {
        let mut h = cf_home();
        let first = searched(&mut h, 45, 20);
        assert_eq!((h.cf.page, h.cf.rows.len(), h.cf.total), (0, 20, 45));
        assert!(h.on_cf_page(-1).is_none(), "ilk sayfadan geri yok");
        let Some(Cmd::CfSearch { page, query, .. }) = h.on_cf_page(1) else { panic!() };
        assert_eq!((page, query.as_str()), (1, "x"), "aynı süzgeçle sonraki sayfa");
        assert!(h.cf.loading);
        assert!(h.on_cf_page(1).is_none(), "yüklenirken sayfa değişmez");
        // eski (ilk sayfa) cevabı geç gelirse yoksayılır
        h.apply(Update::CfResults { key: first, result: Ok((cf_rows(3), 45)) });
        assert!(h.cf.loading && h.cf.rows.len() == 20);
        let key = CfKey { query: "x".into(), mc: "1.20.1".into(), loader: String::new(), sort: String::new(), page: 1 };
        h.apply(Update::CfResults { key, result: Ok((cf_rows(20), 45)) });
        assert!(!h.cf.loading);
        assert!(h.on_cf_page(1).is_some(), "son sayfa 40-44");
        h.apply(Update::CfResults {
            key: CfKey { query: "x".into(), mc: "1.20.1".into(), loader: String::new(), sort: String::new(), page: 2 },
            result: Ok((cf_rows(5), 45)),
        });
        assert!(h.on_cf_page(1).is_none(), "son sayfadan sonrası yok");
        assert!(h.on_cf_page(-1).is_some());
    }

    #[test]
    fn cf_filters_restart_the_search_from_page_zero() {
        let mut h = cf_home();
        searched(&mut h, 100, 20);
        h.on_cf_page(1);
        h.apply(Update::CfResults {
            key: CfKey { query: "x".into(), mc: "1.20.1".into(), loader: String::new(), sort: String::new(), page: 1 },
            result: Ok((cf_rows(20), 100)),
        });
        let Some(Cmd::CfSearch { loader, sort, page, .. }) = h.on_cf_set_loader(2) else { panic!() };
        assert_eq!((loader.as_str(), sort.as_str(), page), ("neoforge", "", 0));
        h.apply(Update::CfResults { key: CfKey { query: "x".into(), mc: "1.20.1".into(), loader: "neoforge".into(), sort: String::new(), page: 0 }, result: Ok((vec![], 0)) });
        let Some(Cmd::CfSearch { sort, .. }) = h.on_cf_set_sort(1) else { panic!() };
        assert_eq!(sort, "downloads");
        assert_eq!(h.cf.loader, 2, "süzgeçler yerinde");
    }

    #[test]
    fn cf_errors_are_shown_and_search_can_be_retried() {
        let mut h = cf_home();
        let Some(Cmd::CfSearch { query, mc, loader, sort, page }) = h.on_cf_search("", "") else { panic!() };
        let key = CfKey { query, mc, loader, sort, page };
        h.apply(Update::CfResults { key, result: Err("CurseForge için oturum gerekli".into()) });
        assert!(!h.cf.loading);
        assert_eq!(h.cf.error.as_deref(), Some("CurseForge için oturum gerekli"));
        assert!(h.cf.rows.is_empty());
        assert!(h.on_cf_search("a", "").is_some(), "yeniden denenebilir");
        assert!(h.cf.error.is_none());
        // ayrıntı hatası
        let Some(Cmd::CfDetails(7)) = ({ h.cf.rows = cf_rows(7); h.on_cf_details(6) }) else { panic!() };
        h.apply(Update::CfDetails { id: 7, result: Err("yok".into()) });
        assert_eq!(h.cf.detail_error.as_deref(), Some("yok"));
        assert!(h.cf.detail.is_none());
    }

    #[test]
    fn cf_open_searches_once() {
        let mut h = cf_home();
        assert!(matches!(h.on_cf_open(), Some(Cmd::CfSearch { page: 0, .. })));
        assert!(h.on_cf_open().is_none(), "yüklenirken ikincisi gitmez");
        let key = CfKey { query: String::new(), mc: String::new(), loader: String::new(), sort: String::new(), page: 0 };
        h.apply(Update::CfResults { key, result: Ok((cf_rows(2), 2)) });
        assert!(h.on_cf_open().is_none(), "yüklü sonuç varken yeniden aranmaz");
    }

    #[test]
    fn cf_install_done_opens_manual_list_when_files_are_pending() {
        let mut h = cf_home();
        open_detail(&mut h, 5);
        h.modal = Modal::AddPack;
        h.on_cf_install();
        let mut fresh = inst("yeni");
        fresh.pending_manual = vec![ManualRow { title: "x".into(), url: "u".into(), file: "mods/x.jar".into() }];
        h.apply(Update::Instances(vec![cf_instance("cf"), inst("duz"), fresh]));
        h.apply(Update::Install(JobUpdate::Done { folder: "yeni".into() }));
        assert_eq!(h.current().unwrap().folder, "yeni");
        assert_eq!(h.modal, Modal::Manual);
        // vulu Packs kurulumunda katman kendiliğinden açılmaz (OYNA zaten sorar)
        let mut h2 = home(&["a"]);
        h2.on_install("p1");
        let mut fresh = inst("b");
        fresh.pending_manual = vec![ManualRow::default()];
        h2.apply(Update::Instances(vec![inst("a"), fresh]));
        h2.apply(Update::Install(JobUpdate::Done { folder: "b".into() }));
        assert_eq!(h2.modal, Modal::None);
    }

    #[test]
    fn versions_modal_requests_list_only_for_curseforge_instances() {
        let mut h = cf_home();
        assert_eq!(h.on_modal(Modal::CfVersions), Some(Cmd::CfVersions("cf".into())));
        h.select(1);
        assert_eq!(h.on_modal(Modal::CfVersions), None);
        // başka instance'ın eski cevabı yoksayılır
        h.select(0);
        h.on_modal(Modal::CfVersions);
        h.apply(Update::CfVersions { folder: "baska".into(), result: Ok(vec![cf_file(1, false)]) });
        assert!(h.cf.versions.is_empty());
    }

    #[test]
    fn html_descriptions_become_plain_text() {
        let html = "<h2>Başlık</h2><p>Merhaba &amp; <b>dünya</b>&nbsp;!</p><ul><li>bir</li><li>iki</li></ul><script>x()</script><br><br><br><p>son</p>";
        assert_eq!(html_text(html), "Başlık\nMerhaba & dünya !\nbir\niki\n\nson");
        assert!(html_text(&"a".repeat(2000)).chars().count() <= 701);
    }

    #[test]
    fn compact_counts() {
        assert_eq!(compact(950), "950");
        assert_eq!(compact(12_300), "12.3K");
        assert_eq!(compact(4_560_000), "4.6M");
        assert_eq!(compact(1_200_000_000), "1.2B");
    }

    // --- F5c: kendi instance ve içerik ---

    fn content_row(kind: u8, file: &str, locked: bool) -> ContentRow {
        ContentRow { kind, file: file.into(), title: file.into(), meta: String::new(), enabled: true, locked, project_id: 0, can_rollback: false, icon: String::new(), group: String::new(), held: false }
    }

    fn own_home() -> Home {
        let mut h = Home::default();
        h.apply(Update::LoggedIn { user: "ali".into(), online: true, can_offline: false });
        let mut pk = inst("pk");
        pk.shared_pack = true;
        let mut van = inst("van");
        van.vanilla = true;
        h.apply(Update::Instances(vec![inst("own"), pk, van]));
        h
    }

    fn loaded(h: &mut Home, folder: &str) {
        let cmd = h.on_content_open();
        assert_eq!(cmd, Some(Cmd::LoadContent(folder.into())));
        h.apply(Update::Content {
            folder: folder.into(),
            result: Ok(vec![content_row(0, "mods/a.jar", false), content_row(0, "mods/b.jar", true), content_row(1, "resourcepacks/r.zip", false)]),
        });
    }

    #[test]
    fn picked_mods_go_into_a_group_that_filters_the_list() {
        let mut h = own_home();
        h.on_modal(Modal::Content);
        loaded(&mut h, "own");
        h.on_content_pick_mode(true);
        assert!(h.on_content_picked_group(Some("Hız")).is_none(), "seçim yokken olmaz");
        h.on_content_pick_all();
        assert!(h.on_content_picked_group(Some("  ")).is_none() && h.content.picked.is_some());
        let Some(Cmd::SetContentGroup { files, group, .. }) = h.on_content_picked_group(Some(" Hız ")) else { panic!() };
        assert_eq!((files, group.as_deref()), (vec!["mods/a.jar".to_string()], Some("Hız")), "paketten gelen alınmaz");
        h.content.rows[0].group = "Hız".into();
        h.content.rows[2].group = "Başka sekme".into();
        assert_eq!(h.content_groups(), ["Hız"]);
        h.on_content_only(Only::Group(0));
        assert_eq!(h.content_rows().len(), 1);
        h.on_content_pick_mode(true);
        assert!(!h.content_picked_grouped());
        h.on_content_pick_all();
        assert!(h.content_picked_grouped());
        assert!(matches!(h.on_content_picked_group(None), Some(Cmd::SetContentGroup { group: None, .. })));
    }

    #[test]
    fn held_mod_is_skipped_by_updates_until_unlocked() {
        let mut h = own_home();
        h.on_modal(Modal::Content);
        loaded(&mut h, "own");
        for (i, id) in [(0, 7), (1, 8)] {
            (h.content.rows[i].project_id, h.content.rows[i].locked) = (id, false);
        }
        assert!(matches!(h.on_content_hold(0), Some(Cmd::HoldContent { project_id: 7, on: true, .. })));
        h.content.rows[0].held = true;
        let u = |file: &str, id| vulu_core::content::ModUpdate { file: file.into(), title: String::new(), project_id: id, file_id: id * 10, from: "1".into(), to: "2".into(), stable: true };
        h.content.checking = true;
        h.apply(Update::ModUpdates { folder: "own".into(), result: Ok(vec![u("mods/a.jar", 7), u("mods/b.jar", 8)]) });
        assert_eq!(h.content.msg.as_ref().unwrap().1, t(Msg::ContentUpdatesFound).replace("{}", "1"), "kilitli sayılmaz");
        assert_eq!(h.content_count(Only::Updates), 1);
        assert!(h.on_content_update(0).is_none());
        assert!(matches!(h.on_content_update_all(), Some(Cmd::UpdateMods { items, .. }) if items == [(8, 80)]));
        h.job = None;
        h.content.rows[0].held = false;
        assert!(h.update_for(&h.content.rows[0]).is_some(), "kilit açılınca güncelleme yine görünür");
    }

    #[test]
    fn pack_tabs_keep_the_loaded_content_list() {
        let mut h = own_home();
        h.on_modal(Modal::Content);
        loaded(&mut h, "own");
        h.content.tab = 1;
        assert!(matches!(h.on_modal(Modal::Backups), Some(Cmd::LoadBackups(_))));
        assert_eq!(h.on_modal(Modal::Content), None, "sekme dönüşünde yeniden yüklenmez");
        assert_eq!(h.content.tab, 1);
        h.on_modal(Modal::None);
        assert_eq!(h.on_modal(Modal::Content), Some(Cmd::LoadContent("own".into())), "panel yeniden açılınca tazelenir");
    }

    #[test]
    fn verify_runs_as_a_job_and_reports_a_summary() {
        let mut h = own_home();
        assert!(matches!(h.on_verify(), Some(Cmd::VerifyInstance(f)) if f == "own"));
        assert!(h.job.is_some() && h.on_verify().is_none(), "iş sürerken ikinci doğrulama yok");
        let report = vulu_core::content::VerifyReport { checked: 5, repaired: vec!["a".into()], failed: vec!["b: hata".into()], manual: vec![] };
        h.apply(Update::VerifyDone(Ok(report)));
        assert!(h.job.is_none());
        let (ok, text) = h.verify_msg.clone().unwrap();
        assert!(!ok && text.starts_with("5 dosya denetlendi · 1 onarıldı · 0 elle indirilecek · 1 onarılamadı") && text.contains("b: hata"), "{text}");
        h.play = PlayButton::InGame;
        assert!(h.on_verify().is_none(), "oyun açıkken doğrulama yok");
    }

    #[test]
    fn mod_updates_flow_through_the_content_screen() {
        let mut h = own_home();
        loaded(&mut h, "own");
        let upd = |file: &str, project, stable| vulu_core::content::ModUpdate {
            file: file.into(),
            title: "A".into(),
            project_id: project,
            file_id: project * 10,
            from: "1".into(),
            to: "2".into(),
            stable,
        };
        let Some(Cmd::CheckModUpdates { folder }) = h.on_content_check() else { panic!() };
        assert_eq!(folder, "own");
        assert!(h.on_content_check().is_none(), "denetim sürerken ikincisi başlamaz");
        h.apply(Update::ModUpdates { folder: "own".into(), result: Ok(vec![upd("mods/a.jar", 7, true), upd("mods/b.jar", 8, false)]) });
        assert_eq!((h.content.checking, h.content.updates.len()), (false, 2));
        assert_eq!(h.update_for(h.content_rows()[0]).map(|u| u.file_id), Some(70));
        assert!(matches!(h.on_content_update_all(), Some(Cmd::UpdateMods { items, .. }) if items == [(7, 70)]), "yalnız kararlı olanlar");
        assert!(h.job.is_some() && h.on_content_update(0).is_none(), "iş sürerken yeni güncelleme yok");
        h.apply(Update::Job(JobUpdate::Finished));
        h.apply(Update::ModsChanged { done: vec![7] });
        assert_eq!(h.content.updates.len(), 1);
        assert!(h.on_content_rollback(0).is_none(), "geri alınacak kayıt yok");
        h.content.rows[0].can_rollback = true;
        h.content.rows[0].project_id = 7;
        assert!(matches!(h.on_content_rollback(0), Some(Cmd::RollbackMod { project_id: 7, .. })));
    }

    #[test]
    fn content_filters_bulk_remove_and_needed_warning() {
        let mut h = own_home();
        h.on_modal(Modal::Content);
        loaded(&mut h, "own");
        let seen = |h: &Home| h.content_rows().iter().map(|r| r.file.clone()).collect::<Vec<_>>();
        h.content.rows[0].enabled = false;
        h.on_content_only(Only::Off);
        let off: Vec<String> = h.content.rows.iter().filter(|r| r.kind == 0 && !r.enabled).map(|r| r.file.clone()).collect();
        assert!(!off.is_empty() && seen(&h) == off);
        h.content.rows.iter_mut().for_each(|r| r.enabled = true);
        assert_eq!(seen(&h).len(), 2, "kapalı kalmayınca liste boş durmaz");
        h.on_content_only(Only::Updates);
        assert_eq!(seen(&h).len(), 2, "güncelleme yokken süzülmez");
        // toplu silme: onay, kilitli olan atlanır
        loaded(&mut h, "own");
        h.content.only = None;
        let free: Vec<String> = h.content.rows.iter().filter(|r| r.kind == 0 && !r.locked).map(|r| r.file.clone()).collect();
        h.on_content_pick_mode(true);
        assert!(h.on_content_picked_remove().is_none() && !h.content_confirm_picked(), "seçim boş");
        h.on_content_pick_all();
        assert!(h.on_content_picked_remove().is_none() && h.content_confirm_picked());
        h.on_content_pick_all();
        assert!(!h.content_confirm_picked(), "seçim değişince onay düşer");
        h.on_content_pick_all();
        h.on_content_picked_remove();
        assert_eq!(h.on_content_picked_remove(), Some(Cmd::RemoveContent { folder: "own".into(), kind: ContentKind::Mod, files: free }));
        assert!(h.content.picked.is_none());
        // başka paketin uyarısı burada görünmez
        h.apply(Update::ModsNeed { folder: "b".into(), mods: vec!["X".into()] });
        assert!(h.content.msg.is_none());
        h.apply(Update::ModsNeed { folder: "own".into(), mods: (0..7).map(|i| format!("M{i}")).collect() });
        let msg = h.content.msg.clone().unwrap();
        assert!(!msg.0 && msg.1.contains("M4…") && !msg.1.contains("M5"), "{}", msg.1);
    }

    #[test]
    fn content_search_and_picking_several() {
        let mut h = own_home();
        loaded(&mut h, "own");
        h.content.rows[0].title = "Işık Modu".into();
        h.on_content_filter(" IŞIK");
        assert_eq!(h.content_rows().len(), 1);
        h.on_content_filter("isik");
        assert!(h.content_rows().is_empty(), "ş, s sayılmaz");
        h.on_content_filter("");
        h.on_content_pick(0);
        assert!(h.content.picked.is_none(), "seçim kapalıyken seçilmez");
        h.on_content_pick_mode(true);
        h.on_content_pick(1);
        assert!(h.content.picked.as_ref().unwrap().is_empty(), "kilitli öğe seçilmez");
        assert!(h.on_content_picked_enable(false).is_none() && h.content.picked.is_some(), "seçim boş");
        h.on_content_pick_all();
        assert!(h.content_all_picked());
        let want = Cmd::SetManyEnabled { folder: "own".into(), kind: vulu_core::content::Kind::Mod, files: vec!["mods/a.jar".into()], on: false };
        assert_eq!(h.on_content_picked_enable(false), Some(want));
        assert!(h.content.picked.is_none());
        h.on_content_pick_mode(true);
        h.on_content_pick_all();
        h.on_content_pick_all();
        assert!(h.content.picked.as_ref().unwrap().is_empty(), "ikincisi boşaltır");
        h.on_content_filter("x");
        h.on_content_tab(1);
        assert!(h.content.filter.is_empty() && h.content.picked.is_none());
    }

    #[test]
    fn content_changes_are_gated() {
        let mut h = own_home();
        loaded(&mut h, "own");
        assert_eq!(h.modal, Modal::Content);
        assert_eq!(h.content_rows().len(), 2, "mod sekmesi");
        let toggle = Cmd::SetContentEnabled { folder: "own".into(), kind: vulu_core::content::Kind::Mod, file: "mods/a.jar".into(), on: false };
        assert_eq!(h.on_content_toggle(0), Some(toggle.clone()));
        assert!(h.on_content_toggle(1).is_none(), "kilitli öğe kapatılamaz");
        assert!(h.on_content_remove(1).is_none() && h.content.confirm.is_none(), "kilitli öğe silinemez");
        // oyun açıkken
        h.play = PlayButton::InGame;
        assert!(h.on_content_toggle(0).is_none() && h.on_content_remove(0).is_none() && h.on_content_add_local(vec![]).is_none());
        assert!(!h.content_can_change());
        h.play = PlayButton::Play;
        // iş sürerken
        h.job = Some(Job { pack: "x".into(), ..Default::default() });
        assert!(h.on_content_toggle(0).is_none() && h.on_content_add_local(vec![]).is_none() && h.on_content_cf_install(0).is_none());
        h.job = None;
        assert_eq!(h.on_content_toggle(0), Some(toggle));
    }

    #[test]
    fn content_remove_takes_two_steps() {
        let mut h = own_home();
        loaded(&mut h, "own");
        assert!(h.on_content_remove(0).is_none());
        assert_eq!(h.content.confirm.as_deref(), Some("mods/a.jar"));
        h.on_content_cancel_confirm();
        assert!(h.content.confirm.is_none());
        h.on_content_remove(0);
        assert!(h.on_content_remove(1).is_none(), "başka öğeye geçince onay yeniden istenir");
        h.on_content_remove(0);
        assert_eq!(
            h.on_content_remove(0),
            Some(Cmd::RemoveContent { folder: "own".into(), kind: vulu_core::content::Kind::Mod, files: vec!["mods/a.jar".into()] })
        );
        assert!(h.content.confirm.is_none());
    }

    #[test]
    fn vulu_packs_instance_has_no_edit_buttons_and_vanilla_takes_no_mods() {
        let mut h = own_home();
        h.select(1);
        loaded(&mut h, "pk");
        assert!(!h.content_editable());
        assert!(h.on_content_toggle(0).is_none() && h.on_content_remove(0).is_none() && h.on_content_add_local(vec![]).is_none());
        assert!(h.on_content_cf_open().is_none(), "paket instance'ında CurseForge'dan ekleme yok");
        h.select(2);
        loaded(&mut h, "van");
        assert!(!h.content_cf_enabled(), "vanilla'ya mod yok");
        h.on_content_tab(1);
        assert!(h.content_cf_enabled(), "kaynak paketi kurulur");
        assert!(h.on_content_add_local(vec![]).is_some());
    }

    #[test]
    fn content_curseforge_search_and_install() {
        let mut h = own_home();
        loaded(&mut h, "own");
        let Some(Cmd::CfContentSearch { folder, kind, query, sort, page }) = h.on_content_cf_search("sodium") else { panic!() };
        assert_eq!((folder.as_str(), kind, query.as_str(), sort.as_str(), page), ("own", vulu_core::content::Kind::Mod, "sodium", "", 0));
        let key = CfContentKey { folder, kind, query, sort, page };
        h.apply(Update::CfContentResults {
            key: CfContentKey { page: 9, ..key.clone() },
            result: Ok((vec![CfRow { id: 1, ..Default::default() }], 1)),
        });
        assert!(h.content.cf.loading, "eski cevap yok sayılır");
        h.apply(Update::CfContentResults { key, result: Ok((vec![CfRow { id: 42, ..Default::default() }], 1)) });
        assert_eq!(h.content.cf.rows.len(), 1);
        assert_eq!(h.on_content_cf_install(0), Some(Cmd::CfInstallContent { folder: "own".into(), id: 42, file: None }));
        assert!(h.job.is_some());
        assert!(h.on_content_cf_install(0).is_none(), "ikinci kurulum olmaz");
        // bitti: bekleyen elle-indir dosyası varsa liste açılır
        let mut fresh = inst("own");
        fresh.pending_manual = vec![ManualRow { title: "x".into(), url: "u".into(), file: "mods/x.jar".into() }];
        h.apply(Update::Instances(vec![fresh]));
        h.apply(Update::Job(JobUpdate::Finished));
        h.apply(Update::ContentInstalled { text: "Kuruldu: Sodium".into(), manual: 1 });
        assert!(h.job.is_none());
        assert_eq!(h.content.msg, Some((true, "Kuruldu: Sodium".into())));
        assert_eq!(h.modal, Modal::Manual);
    }

    #[test]
    fn content_add_local_uses_the_job_slot() {
        let mut h = own_home();
        loaded(&mut h, "own");
        h.on_content_tab(2);
        assert_eq!(
            h.on_content_add_local(vec![]),
            Some(Cmd::AddLocalContent { folder: "own".into(), kind: vulu_core::content::Kind::Shader, paths: vec![] })
        );
        assert!(h.on_content_add_local(vec![]).is_none());
        h.apply(Update::Job(JobUpdate::Cancelled));
        assert!(h.on_content_add_local(vec![]).is_some());
    }

    fn versions(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    fn mc_list(v: &[&str]) -> Vec<McVersion> {
        v.iter().map(|s| McVersion { id: s.to_string(), kind: McKind::Release }).collect()
    }

    #[test]
    fn create_lists_one_kind_at_a_time_and_names_missing_loaders() {
        let mut h = own_home();
        h.on_create_open();
        let mut all = mc_list(&["1.21.1", "1.7.10"]);
        all.insert(0, McVersion { id: "25w01a".into(), kind: McKind::Snapshot });
        h.apply(Update::CreateOptions { result: Ok(all) });
        assert_eq!(h.create.mc, ["1.21.1", "1.7.10"]);
        assert!(h.on_create_kind(0).is_none(), "zaten seçili");
        assert_eq!(h.on_create_kind(1), Some(Cmd::LoaderVersions { loader: "fabric".into(), mc: "25w01a".into() }));
        assert_eq!((h.create.mc.len(), h.create.mc_sel), (1, Some(0)));
        assert!(h.on_create_kind(2).is_none(), "o türde sürüm yok");
        assert_eq!(h.create.mc_sel, None);
        h.on_create_kind(0);
        h.on_create_mc(1);
        h.apply(Update::LoaderVersions { loader: "fabric".into(), mc: "1.7.10".into(), result: Ok(vec![]) });
        assert!(h.create.error.as_deref().unwrap().contains("1.7.10"));
    }

    #[test]
    fn create_flow_loads_lists_validates_and_creates() {
        let mut h = own_home();
        assert_eq!(h.on_create_open(), Some(Cmd::LoadCreateOptions));
        assert!(h.on_create_open().is_none(), "yüklenirken ikinci istek yok");
        h.apply(Update::CreateOptions { result: Ok(mc_list(&["1.21.1", "1.20.1"])) });
        assert_eq!(h.create.mc_sel, Some(0));
        // varsayılan yükleyici Fabric: sürüm listesi kendiliğinden istenir
        assert_eq!(h.take_followup(), Some(Cmd::LoaderVersions { loader: "fabric".into(), mc: "1.21.1".into() }));
        assert!(h.take_followup().is_none());
        // eski (başka sürüm) cevabı yok sayılır
        h.apply(Update::LoaderVersions { loader: "fabric".into(), mc: "1.20.1".into(), result: Ok(versions(&["0.1"])) });
        assert!(h.create.lv.is_empty());
        h.apply(Update::LoaderVersions { loader: "fabric".into(), mc: "1.21.1".into(), result: Ok(versions(&["0.16.9", "0.16.5"])) });
        assert_eq!(h.create.lv_sel, Some(0));
        // doğrulama
        assert!(h.on_create_submit("  ").is_none());
        assert_eq!(h.create.error.as_deref(), Some(t(Msg::CreateNameRequired)));
        assert_eq!(
            h.on_create_submit("Benim"),
            Some(Cmd::CreateInstance { name: "Benim".into(), mc: "1.21.1".into(), loader: "fabric".into(), loader_version: Some("0.16.9".into()) })
        );
        assert!(h.create.busy && h.on_create_submit("Benim").is_none(), "çift tıklama ikinci instance açmaz");
        h.apply(Update::CreateFailed("zaten var".into()));
        assert!(!h.create.busy);
        assert_eq!(h.create.error.as_deref(), Some("zaten var"));
        // vanilla: yükleyici sürümü gerekmez
        assert!(h.on_create_loader(0).is_none());
        assert!(matches!(h.on_create_submit("V"), Some(Cmd::CreateInstance { loader_version: None, .. })));
        h.apply(Update::Instances(vec![inst("own"), inst("V")]));
        h.apply(Update::Created { folder: "V".into() });
        assert_eq!((h.modal, h.current().unwrap().folder.as_str(), h.create.busy), (Modal::None, "V", false));
    }

    #[test]
    fn create_needs_loader_version_and_survives_network_errors() {
        let mut h = own_home();
        h.on_create_open();
        h.apply(Update::CreateOptions { result: Err("Ağ yok".into()) });
        assert_eq!(h.create.error.as_deref(), Some("Ağ yok"));
        assert!(h.on_create_submit("x").is_none(), "sürüm listesi yokken oluşturulmaz");
        assert_eq!(h.on_create_open(), Some(Cmd::LoadCreateOptions), "yeniden denenebilir");
        h.apply(Update::CreateOptions { result: Ok(mc_list(&["1.21.1"])) });
        h.take_followup();
        h.apply(Update::LoaderVersions { loader: "fabric".into(), mc: "1.21.1".into(), result: Err("Ağ yok".into()) });
        assert!(h.on_create_submit("x").is_none());
        assert_eq!(h.create.error.as_deref(), Some("Ağ yok"));
        // yükleyici değişince o yükleyicinin listesi istenir
        assert_eq!(h.on_create_loader(3), Some(Cmd::LoaderVersions { loader: "neoforge".into(), mc: "1.21.1".into() }));
        assert!(h.create.lv.is_empty() && h.create.lv_loading);
    }
}
