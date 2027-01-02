//! Denetleyici: arayüzden gelen komutları arka planda (tokio) çalıştırır, sonuçları `Update` olarak arayüze iletir.

use std::sync::{Arc, Mutex};

use tokio::sync::mpsc;
use vulu_auth::community::{self as community, ChatFrom, PresenceBody};
use vulu_auth::{Auth, KeyringStore};
use vulu_core::backups;
use vulu_core::cf_modpack;
use vulu_core::content::{self, Kind as ContentKind};
use vulu_core::curseforge::{self, CfFile, CfMod, PAGE_SIZE, Sort};
use vulu_core::pack_apply::{self, Job};
use vulu_core::settings::Settings;
use vulu_core::ui_state::UiState;
use vulu_core::{InstanceStore, Paths, packs};
use vulu_net::{CancellationToken, Net, ServerConfig};
use vulu_play::{Event, PlayError};

use crate::community::CommunityUpdate;
use crate::radio::RadioUpdate;
use crate::messages::{Msg, t};
use crate::state::{Join, 
    Announce, CfContentKey, CfDetail, CfFileRow, CfKey, CfRow, ContentRow, InstanceView, JobUpdate, PackRow, Profile, SettingsForm, Update, compact, html_text,
};

/// Arayüzden denetleyiciye.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cmd {
    Login { user: String, pass: String },
    Logout,
    /// Birkaç komut birden (her biri tek başına gönderilmiş gibi işlenir).
    Many(Vec<Cmd>),
    /// Direkt mesajlar: sohbeti aç, açık sohbeti bildir (gelenler okundu sayılır), gönder, bu cihazda anahtarı
    /// şifreyle aç, kurulamayan anahtarı yeniden dene.
    DmOpen(String),
    DmFocus(Option<String>),
    DmSend { peer: String, text: String },
    DmUnlock { password: String },
    DmRetry,
    /// `server`: açılınca bağlanılacak sunucu (Katıl).
    Play { folder: String, update: bool, join: Option<Join> },
    /// Eksik bağımlılık uyarısına rağmen oyna.
    PlayAnyway { folder: String, join: Option<Join> },
    /// Eksik modları CurseForge'dan kur (kimlikler mod kimliğidir).
    InstallMissing { folder: String, ids: Vec<String> },
    InstallPack(String),
    CancelJob,
    CancelInstall,
    /// Oyunun açılışını durdur.
    CancelPlay,
    /// Oyun penceresi bu kadar sürede açıldı (sonraki açılışın tahmini için).
    SaveBoot { folder: String, secs: u32 },
    /// Seçim değişti (ui-state.json'a yazılır).
    Select(String),
    LoadPacks,
    DeleteInstance(String),
    /// Paketi dünyaları ve modlarıyla kopyala.
    CopyInstance(String),
    SetRam { folder: String, gb: u32 },
    /// Kaplanan yeri ölç.
    LoadStorage,
    /// Bilgi sekmesi: paketin teknik bilgileri.
    LoadInfo(String),
    /// Kullanılmayan dosyaları sil.
    CleanStorage,
    /// Paketlerin yeni sırası (klasörler).
    SavePacks { order: Vec<String>, groups: Vec<vulu_core::ui_state::PackGroup> },
    /// Ana ekrandaki kutuların seçimi ve sırası.
    SaveBoxes(Vec<String>),
    /// Açık kutuların verisini oku.
    LoadBoxes { folder: String, kinds: Vec<crate::boxes::Kind> },
    /// Paketin içindeki dosya ya da klasörü aç; yoksa paketin klasörünü.
    OpenInside { folder: String, sub: &'static str },
    /// Pakete özel oyun ayarları.
    SetPackGame { folder: String, game: vulu_core::instances::PackGame },
    /// Dosya seçiciyle yalnız bu pakette kullanılacak Java.
    PickPackJava(String),
    /// Dosya seçiciyle paketin simgesi, arka planı ya da logosu.
    PickLook { folder: String, kind: crate::art::Kind },
    ClearLook { folder: String, kind: crate::art::Kind },
    OpenFolder(String),
    OpenUrl(String),
    RecheckManual(String),
    SaveSettings(SettingsForm),
    SeenAnnouncement(String),
    LoadProfile,
    ChangePassword { current: String, new: String },
    /// Dosya seçiciyle skin yükle (model: ince mi).
    /// `path` yoksa dosya seçici açılır (aşağıdaki iki komutta da).
    PickSkin { slim: bool, path: Option<std::path::PathBuf> },
    /// Skini Ely.by'daki bu addan al.
    ElySkin(String),
    ResetSkin,
    SetSkinModel(bool),
    /// Dosya seçiciyle Java seç.
    PickJava,
    OpenLogs,
    /// Çevrimdışıyken yeniden bağlanmayı dene (kayıtlı oturumla).
    Reconnect,
    /// Yedek galerisi: instance'ın dünyaları ve yedekleri.
    LoadBackups(String),
    BackupWorld { folder: String, world: String },
    RestoreBackup { folder: String, world: String, file: String },
    DeleteBackup { folder: String, world: String, file: String },
    /// Yedek klasörünü dosya yöneticisinde aç.
    OpenBackups { folder: String },
    /// Daha yeni bir launcher sürümü var mı (açılışta ve 6 saatte bir; yoksa sessiz).
    CheckUpdate,
    /// Ayarlardaki "Şimdi denetle": sonucu (güncel / sunu / hata) her zaman bildirilir.
    CheckUpdateNow,
    /// Bulunan sürümü indir, doğrula, yerine koy.
    ApplyUpdate,
    /// CurseForge modpack araması (süzgeçler arayüz adlarıyla; `loader`/`sort` boş = varsayılan).
    CfSearch { query: String, mc: String, loader: String, sort: String, page: u32 },
    /// Modpack ayrıntısı: açıklama ve sürümler.
    CfDetails(u32),
    /// Modpack'i yeni instance olarak kur (`file` yoksa en yeni release).
    CfInstall { id: u32, file: Option<u32> },
    /// Dosya seçiciyle CurseForge modpack zip'i içe aktar.
    CfImportZip(Option<std::path::PathBuf>),
    /// Instance'ın modpack sürümleri.
    CfVersions(String),
    CfSwitch { folder: String, file: u32 },
    /// Minecraft sürüm listesi (oluşturma formu).
    LoadCreateOptions,
    /// Yükleyici sürümleri (`loader`: fabric/forge/neoforge/quilt).
    LoaderVersions { loader: String, mc: String },
    CreateInstance { name: String, mc: String, loader: String, loader_version: Option<String> },
    /// Kendi paketinin adı ve sürümleri.
    EditInstance { folder: String, name: String, mc: String, loader: String, loader_version: Option<String> },
    LoadContent(String),
    SetContentEnabled { folder: String, kind: ContentKind, file: String, on: bool },
    /// Çoklu seçimle aç/kapat.
    SetManyEnabled { folder: String, kind: ContentKind, files: Vec<String>, on: bool },
    /// Modun güncellemesini kilitle/aç.
    HoldContent { folder: String, project_id: u32, on: bool },
    SetContentGroup { folder: String, kind: ContentKind, files: Vec<String>, group: Option<String> },
    /// Çökmenin suçlusu görünen modları kapat.
    TurnModsOff { folder: String, mods: Vec<content::Culprit> },
    RemoveContent { folder: String, kind: ContentKind, files: Vec<String> },
    /// Dosya seçiciyle bilgisayardan `.jar`/`.zip` ekle.
    AddLocalContent { folder: String, kind: ContentKind, paths: Vec<std::path::PathBuf> },
    CfContentSearch { folder: String, kind: ContentKind, query: String, sort: String, page: u32 },
    CfInstallContent { folder: String, id: u32, file: Option<u32> },
    CheckModUpdates { folder: String },
    /// Kayıtlı içerik ve paket dosyalarını doğrula, bozuk/eksik olanı yeniden indir.
    VerifyInstance(String),
    /// (proje, dosya) çiftlerini sırayla güncelle.
    UpdateMods { folder: String, items: Vec<(u32, u32)> },
    RollbackMod { folder: String, project_id: u32 },
    /// Kim oynuyor + arkadaşlar.
    LoadCommunity,
    /// Arkadaşlık isteği / kabul / ret / çıkarma.
    Friend { action: community::FriendAction, name: String },
    /// Sunucu listesi; ardından her sunucunun durumu ayrı ayrı gelir.
    LoadServers,
    LoadChat { id: String, from: ChatFrom },
    SendChat { id: String, text: String },
    /// Instance'ın latest.log'unu mclo.gs'ye yükle (kullanıcı onayladı).
    ShareLog(String),
    /// Türün istasyonları (vulu Radyo: şarkılar).
    RadioStations(String),
    /// Çal; tür ve istasyon hatırlanır.
    RadioPlay { run: u64, station: vulu_radio::stations::Station, genre: String },
    /// Durdur; bu çalış numarasından eski çalma istekleri artık çalmaz.
    RadioStop(u64),
    /// Ses düzeyi 0–100 (hemen uygulanır, kısa beklemeyle kaydedilir).
    RadioVolume(u8),
    SaveRadioFavorites(Vec<vulu_core::ui_state::RadioFavorite>),
    /// Masaüstüne kısayol; `icon_of`: simgesi alınacak instance.
    Shortcut { name: String, args: Vec<String>, icon_of: Option<String> },
}

/// Kendini güncelleme bağlamı; yalnız kurulu (Portable olmayan) çalışmada vardır.
#[derive(Clone)]
pub struct Updater {
    pub exe: std::path::PathBuf,
    /// Çalışan sürüm.
    pub version: String,
    /// Besleme adresi (`VULU_UPDATE_FEED`); yoksa varsayılan adresler.
    pub feed: Option<String>,
    /// Doğrulama anahtarı; yoksa gömülü yayın anahtarı (testler kendi anahtarını verir).
    pub key: Option<p256::ecdsa::VerifyingKey>,
}

impl Updater {
    /// Kurulu exe için; besleme ortamdan.
    pub fn for_exe(exe: std::path::PathBuf, version: &str) -> Self {
        let feed = std::env::var("VULU_UPDATE_FEED").ok().filter(|f| !f.trim().is_empty());
        Updater { exe, version: version.into(), feed, key: None }
    }
}

/// Bu oturumda yeni sürüm yerine kondu (UpdateApplied arayüze ulaşmadan da doğrudur): çıkışta sağlık işareti
/// konmamalı, yoksa yeni sürümün geri dönüş yedeği silinir.
static SWAPPED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn swapped() -> bool {
    SWAPPED.load(std::sync::atomic::Ordering::SeqCst)
}

/// Güncelleme denetim aralığı.
pub const UPDATE_CHECK_EVERY: std::time::Duration = std::time::Duration::from_secs(6 * 3600);

pub type Sink = Arc<dyn Fn(Update) + Send + Sync>;

/// Küçük görselleri (mod simgeleri, paket kartları, CurseForge logoları) önbellekten gönderir, eksikleri indirir ya da
/// jar'dan çıkarır (aynı anda en çok 6; her biri en çok 10 sn, 4 MB). Alınamayan görsel boş kalır, arayüz yer tutucu gösterir.
async fn fetch_icons(net: Net, sink: Sink, dir: std::path::PathBuf, reqs: Vec<crate::art::IconReq>) {
    use futures_util::StreamExt;
    let mut seen = std::collections::HashSet::new();
    let (have, need): (Vec<_>, Vec<_>) = reqs
        .into_iter()
        .filter(|r| !r.key.is_empty() && seen.insert(r.key.clone()) && !crate::art::no_icon_file(&dir, &r.key).exists())
        .map(|r| {
            let f = crate::art::icon_file(&dir, &r.key);
            (r, f)
        })
        .partition(|(_, f)| f.is_file());
    if !have.is_empty() {
        sink(Update::Icons(have.into_iter().map(|(r, f)| (r.key, f)).collect()));
    }
    let got: Vec<(String, std::path::PathBuf)> = futures_util::stream::iter(need)
        .map(|(r, f)| {
            let (net, none) = (net.clone(), crate::art::no_icon_file(&dir, &r.key));
            // görseli olmadığı kesinleşenler işaretlenir (ağ hatası işaretlenmez: sonra yeniden denenir)
            let mark = move || {
                let _ = std::fs::write(&none, b"");
            };
            async move {
                let bytes = if r.key.starts_with("jar:") {
                    let k = r.key.clone();
                    let b = tokio::task::spawn_blocking(move || crate::art::jar_icon(&k)).await.ok().flatten();
                    if b.is_none() {
                        mark();
                    }
                    b
                } else {
                    let url = if r.key.starts_with("https://") {
                        r.key.clone()
                    } else if r.key.starts_with('/') {
                        net.api_url(&r.key)
                    } else {
                        return None;
                    };
                    match tokio::time::timeout(std::time::Duration::from_secs(10), net.get_bytes(&url)).await {
                        Ok(Ok(b)) if b.len() <= 4 * 1024 * 1024 => Some(b.to_vec()),
                        _ => None,
                    }
                }?;
                let (file, bounds) = (f.clone(), r.bounds);
                match tokio::task::spawn_blocking(move || crate::art::store_sized(&bytes, bounds, &file)).await.ok()? {
                    Ok(()) => Some((r.key, f)),
                    // çözülemeyen biçim (webp, gif…)
                    Err(_) => {
                        mark();
                        None
                    }
                }
            }
        })
        .buffer_unordered(6)
        .filter_map(|x| async move { x })
        .collect()
        .await;
    if !got.is_empty() {
        sink(Update::Icons(got));
    }
}

/// Aynı anda tek görsel indirme turu; sürerken gelen istek bir tur daha ister.
static ART_BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static ART_AGAIN: Mutex<Option<ArtJob>> = Mutex::new(None);
/// (veri klasörü, paketler, sunucudaki paketler)
type ArtJob = (std::path::PathBuf, Vec<vulu_core::instances::InstanceMeta>, Vec<vulu_core::packs::SharedPack>);

/// Eksik paket görsellerini indirir (her biri en çok 15 sn, 8 MB). Bir paketin eski revizyonu ancak yeni revizyonun
/// bütün görselleri inince silinir: yarım inişte eski logo kaybolmaz.
async fn fetch_art(net: Net, sink: Sink, data: std::path::PathBuf, list: Vec<vulu_core::instances::InstanceMeta>, remote: Vec<vulu_core::packs::SharedPack>) {
    use std::sync::atomic::Ordering;
    if ART_BUSY.swap(true, Ordering::AcqRel) {
        *ART_AGAIN.lock().unwrap() = Some((data, list, remote));
        return;
    }
    let mut job = Some((data, list, remote));
    loop {
        let Some((data, list, remote)) = job.take() else {
            ART_BUSY.store(false, Ordering::Release);
            // bayrak inerken gelen istek kaybolmasın
            let late = ART_AGAIN.lock().unwrap().take();
            match late {
                Some(j) if !ART_BUSY.swap(true, Ordering::AcqRel) => {
                    job = Some(j);
                    continue;
                }
                Some(j) => {
                    *ART_AGAIN.lock().unwrap() = Some(j);
                    return;
                }
                None => return,
            }
        };
        let dir = crate::art::dir(&data);
        for m in &list {
            let pack = m.shared_pack_id.as_deref().and_then(|id| remote.iter().find(|p| p.id == id));
            let wants = crate::art::wants(m, pack, &dir);
            let mut got = false;
            for w in &wants {
                if w.file.is_file() {
                    continue;
                }
                let url = if w.source.starts_with("https://") { w.source.clone() } else { net.api_url(&w.source) };
                let bytes = match tokio::time::timeout(std::time::Duration::from_secs(15), net.get_bytes(&url)).await {
                    Ok(Ok(b)) if b.len() <= 8 * 1024 * 1024 => b,
                    Ok(Ok(_)) | Err(_) => continue,
                    Ok(Err(e)) => {
                        tracing::debug!("görsel inmedi ({url}): {e}");
                        continue;
                    }
                };
                let (kind, file) = (w.kind, w.file.clone());
                match tokio::task::spawn_blocking(move || crate::art::store(&bytes, kind, &file)).await {
                    Ok(Ok(())) => got = true,
                    Ok(Err(e)) => tracing::debug!("görsel okunamadı ({url}): {e}"),
                    Err(_) => {}
                }
            }
            if !got {
                continue;
            }
            let (m2, dir2, data2) = (m.clone(), dir.clone(), data.clone());
            let all = wants.iter().all(|w| w.file.is_file());
            let prune = m.shared_pack_id.clone().zip(pack.map(|p| p.revision)).filter(|_| all);
            let paths = tokio::task::spawn_blocking(move || {
                if let Some((id, rev)) = prune {
                    crate::art::prune(&dir2, &id, rev);
                }
                crate::look::paths(&m2, &data2)
            })
            .await
            .unwrap_or_default();
            sink(Update::Art { folder: m.folder.clone(), paths });
        }
        fetch_cf_covers(&net, &sink, &data, &list).await;
        job = ART_AGAIN.lock().unwrap().take();
    }
}

/// CurseForge modpack'lerinin kapağını proje sayfasındaki ekran görüntülerinden alır (eskiden kurulmuşlar dahil).
/// Bağlantı koparsa bir sonraki açılışta yeniden denenir.
async fn fetch_cf_covers(net: &Net, sink: &Sink, data: &std::path::Path, list: &[vulu_core::instances::InstanceMeta]) {
    let dir = crate::art::dir(data);
    let missing = crate::art::cf_covers_missing(list, &dir);
    if missing.is_empty() {
        return;
    }
    let projects = match vulu_core::curseforge::mods_by_ids(net, &missing).await {
        Ok(p) => p,
        Err(e) => {
            tracing::debug!("CurseForge görüntüleri alınamadı: {e}");
            return;
        }
    };
    for p in projects {
        let (mut found, mut failed) = (false, false);
        for url in p.screenshots.iter().filter_map(|s| s.url.as_deref()).filter(|u| u.starts_with("https://")).take(4) {
            let bytes = match tokio::time::timeout(std::time::Duration::from_secs(30), net.get_bytes(url)).await {
                Ok(Ok(b)) if b.len() <= 16 * 1024 * 1024 => b,
                Ok(Ok(_)) => continue,
                _ => {
                    failed = true;
                    continue;
                }
            };
            let file = crate::art::cf_cover_file(&dir, p.id);
            let stored = tokio::task::spawn_blocking(move || {
                crate::art::decode(&bytes).is_ok_and(|i| crate::art::fits_cover(&i)) && crate::art::store(&bytes, crate::art::Kind::Cover, &file).is_ok()
            });
            if stored.await.unwrap_or(false) {
                found = true;
                break;
            }
        }
        if !found {
            if !failed {
                let _ = std::fs::create_dir_all(&dir);
                let _ = std::fs::write(crate::art::cf_no_cover_file(&dir, p.id), b"");
            }
            continue;
        }
        for m in list.iter().filter(|m| crate::art::cf_project(m) == Some(p.id)) {
            sink(Update::Art { folder: m.folder.clone(), paths: crate::look::paths(m, data) });
        }
    }
}

/// Sistem dosya seçicisi (Linux: XDG portalı). Kapatılırsa `None`.
/// Silinenler Geri Dönüşüm Kutusu'na (testler kullanıcının kutusunu doldurmasın).
const BIN: vulu_core::trash::Remove = if cfg!(test) { vulu_core::trash::Remove::Forever } else { vulu_core::trash::Remove::Bin };

async fn pick_file(title: &str, filter: &str, ext: &[&str]) -> Option<std::path::PathBuf> {
    let mut d = rfd::AsyncFileDialog::new().set_title(title);
    if !ext.is_empty() {
        d = d.add_filter(filter, ext);
    }
    d.pick_file().await.map(|f| f.path().to_path_buf())
}

async fn pick_java() -> Option<String> {
    let ext: &[&str] = if cfg!(windows) { &["exe"] } else { &[] };
    pick_file(t(Msg::PickJava), "Java", ext).await.map(|p| p.display().to_string())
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
    /// Kurulu instance'lardaki işler (içerik, yedek, doğrulama, sürüm): aynı anda bir tane.
    job: Mutex<Option<CancellationToken>>,
    /// Yeni paket kurulumu: ayrı klasöre yazdığı için `job` ile aynı anda sürebilir.
    install_job: Mutex<Option<CancellationToken>>,
    /// Oyunun hazırlanması ve açılışı: pencere açılana kadar durdurulabilir.
    play_job: Mutex<CancellationToken>,
    /// Oyunu hazırlanan ya da açık olan instance klasörleri (o sırada dünya yedeklenmez/geri yüklenmez).
    playing: Mutex<Vec<String>>,
    /// Yedekleme/geri yükleme işi sürüyor (OYNA başlamaz). `playing` kilidi altında okunur/yazılır.
    backup_busy: std::sync::atomic::AtomicBool,
    /// Kanal değişince artar; eski kanalın yarım kalmış denetim sonucu atılır.
    channel_gen: std::sync::atomic::AtomicU64,
    /// Arka planda süren (kanal değişiminden doğan) denetimler.
    checks: std::sync::atomic::AtomicUsize,
    /// settings.json / ui-state.json oku-değiştir-yaz sırası (eşzamanlı yazımlar birbirini ezmesin).
    files: Mutex<()>,
    /// Kendini güncelleme; Portable çalışmada `None` (hiç denetlenmez).
    updater: Option<Updater>,
    /// Son denetimde bulunan sürüm.
    found: Mutex<Option<vulu_update::fetch::Latest>>,
    /// İndirme/değiştirme sürüyor (aynı anda tek).
    applying: Mutex<bool>,
    /// Sürüm listelerinin adresleri (testlerde yerel sunucu).
    sources: Mutex<vulu_launch::catalog::Sources>,
    /// Açık oyunlar, başlama sırasıyla: klasör, bildirilecek "oynuyor" durumu (yoksa launcher'da) ve açıldığı an. Sonuncusu görünür.
    playing_now: Arc<Mutex<Vec<(String, PresenceBody, i64)>>>,
    /// Durum değişti: bildirim döngüsü beklemeden çalışır.
    presence_wake: tokio::sync::Notify,
    /// Direkt mesajlar (anahtar, yoklama).
    dm: Arc<crate::dms::DmClient>,
    /// Bütün durum istekleri bununla sıralanır: çıkıştaki silme, yoldaki bir bildirimden sonra gider.
    presence_lock: tokio::sync::Mutex<()>,
    /// Launcher kapanıyor: artık durum bildirilmez.
    closing: std::sync::atomic::AtomicBool,
    /// Radyo: çalar (ilk çalışta açılır), tür listesi önbelleği, vulu Radyo şarkı önbelleği.
    radio: std::sync::OnceLock<vulu_radio::player::Player>,
    radio_dir: vulu_radio::stations::Directory,
    radio_songs: vulu_radio::songs::SongCache,
    /// En son çal/durdur isteğinin numarası (eski indirmeler çalmasın).
    radio_run: std::sync::atomic::AtomicU64,
    /// Ses düzeyi kaydının sırası (yalnız sonuncusu yazılır).
    volume_gen: std::sync::atomic::AtomicU64,
    /// Son seçilen ses düzeyi (kaydı beklerken açılan çalar da bunu kullansın); `u32::MAX` = ayarlardaki.
    radio_volume: std::sync::atomic::AtomicU32,
}

/// Durum bildirimi aralığı (sunucu 2 dk ses gelmeyeni çevrimdışı sayar).
const PRESENCE_EVERY: std::time::Duration = std::time::Duration::from_secs(45);
/// Tek bir durum isteğinin süresi (kilit uzun tutulmasın).
const PRESENCE_REQ: std::time::Duration = std::time::Duration::from_secs(4);

/// İşçiyi başlatır; açılışta kayıtlı oturumla şifresiz giriş dener.
pub fn spawn(rt: &tokio::runtime::Runtime, paths: Paths, sink: Sink, updater: Option<Updater>) -> anyhow::Result<(mpsc::UnboundedSender<Cmd>, Shutdown)> {
    let net = Net::with_server(ServerConfig::vulu(Some(paths.server_address())))?;
    let w = Worker::new(paths, net, sink, updater);
    let (tx, rx) = mpsc::unbounded_channel::<Cmd>();
    if w.updater.is_some() {
        // açılışta bir kez, sonra 6 saatte bir
        let tx2 = tx.clone();
        rt.spawn(async move {
            let mut tick = tokio::time::interval(UPDATE_CHECK_EVERY);
            loop {
                tick.tick().await;
                if tx2.send(Cmd::CheckUpdate).is_err() {
                    break;
                }
            }
        });
    }
    rt.spawn(w.clone().presence_loop());
    rt.spawn(crate::reports::send_loop(w.net.clone()));
    let w2 = w.clone();
    rt.spawn(async move {
        // Çökmüş kurulumların yarım instance'ları: yalnız burada, hiçbir komut işlenmeden ve liste ilk gönderilmeden
        // önce süpürülür (Reconnect'in startup'ı sürerken kurulum olabilir, orada süpürülmez).
        for folder in w2.store().sweep_unfinished() {
            tracing::info!("yarım kurulum klasörü silindi: {folder}");
        }
        // Çökmüş kurulum/sürüm değişikliğinden kalan geçici dosyalar (başlangıçta iş yoktur).
        if w2.job.lock().unwrap().is_none() {
            let n = cf_modpack::sweep_stale_temp(&w2.store(), std::time::Duration::from_secs(3600));
            if n > 0 {
                tracing::info!("{n} eski geçici girdi silindi");
            }
        }
        w2.clone().startup().await;
        run_loop(w2, rx).await;
    });
    Ok((tx, Shutdown(w)))
}

/// Komut döngüsü: dosya yazan kısa komutlar sırayla (gönderildiği sırada) işlenir, uzun işler ayrı görevde.
async fn run_loop(w: Arc<Worker>, mut rx: mpsc::UnboundedReceiver<Cmd>) {
    while let Some(cmd) = rx.recv().await {
        let cmds = match cmd {
            Cmd::Many(v) => v,
            c => vec![c],
        };
        for cmd in cmds {
            dispatch(&w, cmd).await;
        }
    }
}

async fn dispatch(w: &Arc<Worker>, cmd: Cmd) {
    {
        let w = w.clone();
        // açık sohbet hemen bildirilir: ardından gelen yükleme okundu işaretini buna göre koyar
        if matches!(cmd, Cmd::SaveSettings(_) | Cmd::SetPackGame { .. } | Cmd::SavePacks { .. } | Cmd::SaveBoxes(_) | Cmd::SaveRadioFavorites(_) | Cmd::SeenAnnouncement(_) | Cmd::Select(_) | Cmd::CancelJob | Cmd::CancelInstall | Cmd::CancelPlay | Cmd::DmFocus(_)) {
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
    fn new(paths: Paths, net: Net, sink: Sink, updater: Option<Updater>) -> Arc<Self> {
        let radio_cache = paths.data.join("cache").join("radio");
        let dm = crate::dms::DmClient::new(net.clone(), sink.clone(), paths.data.join("dm-keys.json"));
        Arc::new(Worker {
            paths,
            net,
            sink,
            user: Mutex::new(None),
            online: Mutex::new(true),
            job: Mutex::new(None),
            install_job: Mutex::new(None),
            play_job: Mutex::new(CancellationToken::new()),
            playing: Mutex::new(Vec::new()),
            backup_busy: std::sync::atomic::AtomicBool::new(false),
            channel_gen: std::sync::atomic::AtomicU64::new(0),
            checks: std::sync::atomic::AtomicUsize::new(0),
            files: Mutex::new(()),
            updater,
            found: Mutex::new(None),
            applying: Mutex::new(false),
            sources: Mutex::new(Default::default()),
            playing_now: Arc::default(),
            presence_wake: tokio::sync::Notify::new(),
            dm,
            presence_lock: tokio::sync::Mutex::new(()),
            closing: std::sync::atomic::AtomicBool::new(false),
            // testler gerçek İndirilenler'e dokunmaz
            radio: std::sync::OnceLock::new(),
            radio_dir: Default::default(),
            radio_songs: vulu_radio::songs::SongCache::new(radio_cache),
            radio_run: Default::default(),
            volume_gen: Default::default(),
            radio_volume: std::sync::atomic::AtomicU32::new(u32::MAX),
        })
    }

    /// Arka plandaki denetimlerin bitmesini bekler (testler).
    #[cfg(test)]
    async fn wait_checks(&self) {
        for _ in 0..500 {
            if self.checks.load(std::sync::atomic::Ordering::SeqCst) == 0 {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    }

    fn auth(&self) -> Auth<KeyringStore> {
        Auth::new(self.net.clone(), KeyringStore::default()).with_lock(&self.paths.data.join("auth.lock"))
    }

    fn send(&self, u: Update) {
        (self.sink)(u)
    }

    /// Kurulum sürüyorsa iptal eder, yarım instance temizlenene kadar (en çok `limit`) bekler.
    async fn shutdown(&self, limit: std::time::Duration) {
        // pencere kapanınca ses hemen kesilir
        if let Some(p) = self.radio.get() {
            p.shutdown();
        }
        for slot in [&self.job, &self.install_job] {
            if let Some(t) = slot.lock().unwrap().as_ref() {
                t.cancel();
            }
        }
        // önce bildirim kapanır, sonra (yoldaki bildirim bitince) listeden düşülür
        self.closing.store(true, std::sync::atomic::Ordering::SeqCst);
        if self.user.lock().unwrap().is_some() {
            self.drop_presence().await;
        }
        let until = std::time::Instant::now() + limit;
        let busy = || self.job.lock().unwrap().is_some() || self.install_job.lock().unwrap().is_some();
        while busy() && std::time::Instant::now() < until {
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
            Some(Ok(acc)) => {
                self.logged_in(acc.username.clone()).await;
                self.dm.resume(&self.auth(), &acc.username).await;
            }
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
        // Geliştirme: VULU_DEV_SCREEN verildiyse oturumsuz da liste yüklensin (görsel denetim)
        if cfg!(debug_assertions) && std::env::var_os("VULU_DEV_SCREEN").is_some() && self.user.lock().unwrap().is_none() {
            self.refresh_instances().await;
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
        self.presence_wake.notify_one();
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
        // sol alttaki hesap kutusunda skin'in başı görünsün
        self.load_profile().await;
    }

    async fn refresh_instances(&self) {
        let store = InstanceStore::new(&self.paths.instances());
        let mut list = store.list();
        let st = self.ui_state();
        list.sort_by_key(|m| st.rank(&m.folder));
        let online = *self.online.lock().unwrap();
        let remote = if online { packs::list(&self.net).await.unwrap_or_default() } else { vec![] };
        let played = vulu_core::playtime::load(&self.paths.playtime());
        let views: Vec<InstanceView> = list
            .iter()
            .map(|m| {
                let mut v = InstanceView::new(m, m.shared_pack_id.as_deref().and_then(|id| remote.iter().find(|p| p.id == id)));
                let played = played.get(&m.folder).copied().unwrap_or(0);
                v.facts = crate::state::facts(&store.path_of(&m.folder), std::time::SystemTime::now(), played);
                v
            })
            .collect();
        self.send(Update::Instances(views));
        // önbellektekiler hemen (boşsa da: aynı klasör adıyla yeni instance eskinin görselini taşımasın)
        for m in &list {
            self.send(Update::Art { folder: m.folder.clone(), paths: crate::look::paths(m, &self.paths.data) });
        }
        // eksikler arka planda iner: kurulum/doğrulama gibi işlerin "bitti" iletisi görselleri beklemesin
        let (net, sink, data) = (self.net.clone(), self.sink.clone(), self.paths.data.clone());
        tokio::spawn(async move {
            // paketin kendi menü görseli (internet gerekmez)
            let (s, d) = (sink.clone(), data.clone());
            let list = tokio::task::spawn_blocking(move || {
                for m in &list {
                    if crate::menu_art::refresh(m, &store.path_of(&m.folder), &crate::art::dir(&d)) {
                        s(Update::Art { folder: m.folder.clone(), paths: crate::look::paths(m, &d) });
                    }
                }
                list
            });
            if let (Ok(list), true) = (list.await, online) {
                fetch_art(net, sink, data, list, remote).await;
            }
        });
    }

    async fn measure_storage(&self) {
        let (paths, store) = (self.paths.clone(), self.store());
        if let Ok(u) = tokio::task::spawn_blocking(move || vulu_core::storage::usage(&paths, &store.list())).await {
            self.send(Update::Storage(u));
        }
    }

    /// Hiçbir oyun, iş ya da kurulum sürmezken; bitene kadar yenisi başlayamaz.
    async fn clean_storage(&self) -> Result<u64, String> {
        let busy = || t(Msg::StorageBusy).to_string();
        {
            let playing = self.playing.lock().unwrap();
            let (mut job, mut install) = (self.job.lock().unwrap(), self.install_job.lock().unwrap());
            if !playing.is_empty() || job.is_some() || install.is_some() || self.store().list().iter().any(|m| self.game_open(&playing, &m.folder)) {
                return Err(busy());
            }
            *job = Some(CancellationToken::new());
            *install = Some(CancellationToken::new());
            self.backup_busy.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        let (paths, store) = (self.paths.clone(), self.store());
        let r = tokio::task::spawn_blocking(move || vulu_core::storage::clean(&paths, &store.list())).await;
        *self.install_job.lock().unwrap() = None;
        self.end_content_job();
        r.map_err(|e| e.to_string())
    }

    fn save_pack_game(&self, folder: &str, f: impl FnOnce(&mut vulu_core::instances::PackGame)) {
        let store = self.store();
        let Ok(mut meta) = store.get(folder) else { return };
        f(&mut meta.game);
        if let Err(e) = store.save(&meta) {
            tracing::error!("paket ayarları kaydedilemedi: {e}");
        }
    }

    /// Paketin görselleri değişti.
    fn send_look(&self, folder: &str) {
        if let Some(m) = self.store().try_load(folder) {
            self.send(Update::Art { folder: folder.into(), paths: crate::look::paths(&m, &self.paths.data) });
        }
    }

    async fn handle(self: Arc<Self>, cmd: Cmd) {
        match cmd {
            Cmd::Login { user, pass } => match self.auth().login(&user, &pass).await {
                Ok(acc) => {
                    self.logged_in(acc.username.clone()).await;
                    self.dm.login(&self.auth(), &acc.username, &pass).await;
                }
                Err(e) => self.send(Update::NeedLogin(Some(auth_error_text(&e)))),
            },
            Cmd::Many(list) => {
                for c in list {
                    Box::pin(self.clone().handle(c)).await;
                }
            }
            Cmd::DmOpen(peer) => self.dm.open(&peer).await,
            Cmd::DmFocus(peer) => self.dm.focus(peer),
            Cmd::DmSend { peer, text } => self.dm.send_text(&peer, &text).await,
            Cmd::DmUnlock { password } => {
                let Some(user) = self.user.lock().unwrap().clone() else { return };
                self.dm.unlock(&self.auth(), &user, &password).await;
            }
            Cmd::DmRetry => {
                let Some(user) = self.user.lock().unwrap().clone() else { return };
                self.dm.resume(&self.auth(), &user).await;
            }
            Cmd::Logout => {
                self.dm.stop();
                self.leave_presence().await;
                if let Err(e) = self.auth().logout().await {
                    tracing::warn!("çıkış: {e}");
                }
                *self.user.lock().unwrap() = None;
                self.send(Update::NeedLogin(None));
            }
            Cmd::Play { folder, update, join } => self.play(folder, update, true, join).await,
            Cmd::PlayAnyway { folder, join } => self.play(folder, false, false, join).await,
            Cmd::Friend { action, name } => {
                let r = async {
                    community::friend_action(&self.net, action, &name).await?;
                    community::friends(&self.net).await
                };
                let result = r.await.map_err(|e| auth_error_text(&e));
                self.send(Update::Community(CommunityUpdate::Friend { action, name, result }));
            }
            Cmd::LoadCommunity => {
                let r = tokio::try_join!(community::presence(&self.net), community::friends(&self.net));
                self.send(Update::Community(CommunityUpdate::People(r.map_err(|e| auth_error_text(&e)))));
            }
            Cmd::LoadServers => self.load_servers().await,
            Cmd::RadioStations(genre) => {
                let result = if genre == vulu_radio::stations::VULU {
                    vulu_radio::stations::songs(&self.net).await
                } else {
                    self.radio_dir.stations(&self.net, &genre).await
                };
                self.send(Update::Radio(RadioUpdate::Stations { genre, result }));
            }
            Cmd::RadioPlay { run, station, genre } => {
                self.radio_run.fetch_max(run, std::sync::atomic::Ordering::SeqCst);
                {
                    let _f = self.files.lock().unwrap();
                    let mut st = self.ui_state();
                    st.radio_genre = Some(genre);
                    st.radio_station = Some(station.id.clone());
                    let _ = st.save(&self.paths.ui_state());
                }
                let src = match &station.url {
                    Some(u) => Ok(vulu_radio::player::Source::Url(u.clone())),
                    None => self.radio_songs.open(&self.net, &station.id, &station.content_type).await,
                };
                // indirme sürerken durdurulduysa ya da başka istasyon seçildiyse çalınmaz
                if self.radio_run.load(std::sync::atomic::Ordering::SeqCst) != run {
                    return;
                }
                match src {
                    Ok(src) => self.player().play(run, src),
                    Err(e) => self.send(Update::Radio(RadioUpdate::Player(vulu_radio::player::Event::Failed(run, e)))),
                }
            }
            Cmd::RadioStop(run) => {
                self.radio_run.fetch_max(run, std::sync::atomic::Ordering::SeqCst);
                // çalar henüz yoksa da açılır (aygıt açılmaz): yoldaki ilk çalma isteği durdurmayı geçemesin
                self.player().stop(run);
            }
            Cmd::RadioVolume(volume) => {
                self.radio_volume.store(volume as u32, std::sync::atomic::Ordering::SeqCst);
                if let Some(p) = self.radio.get() {
                    p.set_volume(volume as f32 / 100.0);
                }
                // kaydırırken her adımda yazılmaz: 1 sn içinde yenisi gelmediyse son değer kaydedilir
                let seq = self.volume_gen.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                if !cfg!(test) {
                    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                }
                if self.volume_gen.load(std::sync::atomic::Ordering::SeqCst) == seq {
                    let _f = self.files.lock().unwrap();
                    let path = self.paths.settings();
                    let mut s = Settings::load_or_default(&path);
                    s.music_volume = Some(volume as i64);
                    if let Err(e) = s.save(&path) {
                        tracing::warn!("ses düzeyi kaydedilemedi: {e}");
                    }
                }
            }
            Cmd::LoadChat { id, from } => {
                let r = community::chat(&self.net, &id, from).await.map_err(|e| auth_error_text(&e));
                self.send(Update::Community(CommunityUpdate::Chat { id, from, result: r }));
            }
            Cmd::SendChat { id, text } => {
                let r = community::send_chat(&self.net, &id, &text).await.map_err(|e| auth_error_text(&e));
                self.send(Update::Community(CommunityUpdate::ChatSent { id, result: r }));
            }
            Cmd::InstallMissing { folder, ids } => self.install_missing(folder, ids).await,
            Cmd::InstallPack(id) => self.install(id).await,
            Cmd::CancelJob => {
                if let Some(t) = self.job.lock().unwrap().as_ref() {
                    t.cancel();
                }
            }
            Cmd::CancelPlay => self.play_job.lock().unwrap().cancel(),
            Cmd::CancelInstall => {
                if let Some(t) = self.install_job.lock().unwrap().as_ref() {
                    t.cancel();
                }
            }
            Cmd::Select(folder) => {
                let _f = self.files.lock().unwrap();
                let mut st = self.ui_state();
                st.selected = Some(folder);
                let _ = st.save(&self.paths.ui_state());
            }
            Cmd::LoadStorage => self.measure_storage().await,
            Cmd::LoadInfo(folder) => {
                let store = self.store();
                let Some(meta) = store.try_load(&folder) else { return };
                let (paths, dir) = (self.paths.clone(), store.path_of(&folder));
                let read = move || crate::pack_info::collect(&meta, &vulu_core::settings::Settings::load_or_default(&paths.settings()), &paths, &dir);
                if let Ok(i) = tokio::task::spawn_blocking(read).await {
                    self.send(Update::Info(i));
                }
            }
            Cmd::LoadBoxes { folder, kinds } => {
                let store = self.store();
                let Some(meta) = store.try_load(&folder) else { return };
                let (paths, dir) = (self.paths.clone(), store.path_of(&folder));
                let measure = kinds.contains(&crate::boxes::Kind::Tech);
                let read = move || crate::boxes::collect(&meta, &Settings::load_or_default(&paths.settings()), &paths, &kinds);
                if let Ok(d) = tokio::task::spawn_blocking(read).await {
                    self.send(Update::Boxes(d));
                }
                if measure && let Ok(size) = tokio::task::spawn_blocking(move || vulu_core::storage::size(&dir)).await {
                    self.send(Update::BoxDisk { folder, size });
                }
            }
            Cmd::SaveBoxes(kinds) => {
                let _f = self.files.lock().unwrap();
                let mut st = self.ui_state();
                st.home_boxes = Some(kinds);
                if let Err(e) = st.save(&self.paths.ui_state()) {
                    tracing::warn!("ui-state yazılamadı: {e}");
                }
            }
            Cmd::CleanStorage => {
                let r = self.clean_storage().await;
                self.measure_storage().await;
                self.send(Update::StorageCleaned(r));
            }
            Cmd::SavePacks { order, groups } => {
                let _f = self.files.lock().unwrap();
                let mut st = self.ui_state();
                (st.order, st.groups) = (order, groups);
                let _ = st.save(&self.paths.ui_state());
            }
            Cmd::SaveRadioFavorites(list) => {
                let _f = self.files.lock().unwrap();
                let mut st = self.ui_state();
                st.radio_favorites = list;
                let _ = st.save(&self.paths.ui_state());
            }
            Cmd::LoadPacks => self.load_packs().await,
            Cmd::DeleteInstance(folder) => {
                // oyun açıkken silinmez (launcher arada kapatılıp açıldıysa da): açık dünya bozulur
                if self.game_open(&self.playing.lock().unwrap(), &folder) {
                    self.send(Update::Notice(t(Msg::DeleteGameRunning).into()));
                    return;
                }
                let name = self.store().try_load(&folder).map(|m| m.name);
                let (store, f) = (self.store(), folder.clone());
                let r = tokio::task::spawn_blocking(move || store.delete(&f, BIN)).await.unwrap_or_else(|e| Err(vulu_core::Error::Invalid(e.to_string())));
                match r {
                    Err(e) => {
                        tracing::error!("silinemedi ({folder}): {e}");
                        self.send(Update::Notice(e.to_string()));
                    }
                    Ok(()) => {
                        vulu_core::playtime::remove(&self.paths.playtime(), &folder);
                        vulu_core::last_run::remove(&self.paths.last_run(), &folder);
                        crate::look::clear_all(&self.paths.data, &folder);
                        if let Some(n) = name.filter(|_| !cfg!(test)) {
                            Self::remove_shortcuts(&n, &folder);
                        }
                    }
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
            Cmd::SetPackGame { folder, game } => self.save_pack_game(&folder, |g| *g = game),
            Cmd::PickPackJava(folder) => {
                if let Some(path) = pick_java().await {
                    self.save_pack_game(&folder, |g| g.java_path = Some(path.clone()));
                    self.send(Update::PackJava { folder, path });
                }
            }
            Cmd::PickLook { folder, kind } => {
                let Some(from) = pick_file(t(Msg::PickPicture), "PNG, JPG, WebP", &crate::look::TYPES).await else { return };
                let (data, f) = (self.paths.data.clone(), folder.clone());
                let r = tokio::task::spawn_blocking(move || crate::look::set(&data, &f, kind, &from)).await.unwrap_or_else(|e| Err(e.to_string()));
                self.send(Update::PackMsg { ok: r.is_ok(), text: r.err().unwrap_or_default() });
                self.send_look(&folder);
            }
            Cmd::ClearLook { folder, kind } => {
                crate::look::clear(&self.paths.data, &folder, kind);
                self.send_look(&folder);
            }
            Cmd::OpenInside { folder, sub } => {
                let dir = self.store().path_of(&folder);
                let target = Some(dir.join(sub)).filter(|p| p.exists()).unwrap_or(dir);
                // Gezgin yolu yalnız ters eğik çizgiyle tanır
                open_url(&target.components().collect::<std::path::PathBuf>().display().to_string());
            }
            Cmd::OpenFolder(folder) => open_url(&self.store().path_of(&folder).display().to_string()),
            Cmd::OpenUrl(url) => open_url(&url),
            Cmd::RecheckManual(folder) => {
                // İndirilenler'de bulunan doğru dosyalar yerine konur; instance'a elle konanlar da sayılır
                let store = self.store();
                // her seferinde yeniden bulunur: klasör sonradan oluşmuş ya da değişmiş olabilir
                let sources = if cfg!(test) { vec![] } else { vulu_core::manual::download_dirs() };
                let r = tokio::task::spawn_blocking(move || vulu_core::manual::place(&store, &folder, &sources)).await;
                let rows = match r {
                    Ok(Ok(rows)) => rows,
                    Ok(Err(e)) => {
                        tracing::warn!("elle indirilen dosyalar: {e}");
                        Vec::new()
                    }
                    Err(_) => Vec::new(),
                };
                let placed = rows.iter().any(|(_, s)| *s == vulu_core::manual::ManualStatus::Placed);
                let status = rows
                    .into_iter()
                    .map(|(m, s)| {
                        let text = match s {
                            vulu_core::manual::ManualStatus::Waiting => t(Msg::ManualWaiting).to_string(),
                            vulu_core::manual::ManualStatus::Placed => t(Msg::ManualPlaced).to_string(),
                            vulu_core::manual::ManualStatus::Problem(p) => p,
                        };
                        (format!("{}/{}", m.folder, m.file_name), text)
                    })
                    .collect();
                self.send(Update::ManualStatus(status));
                if placed {
                    self.refresh_instances().await;
                }
            }
            Cmd::SaveSettings(form) => {
                let _f = self.files.lock().unwrap();
                let path = self.paths.settings();
                let mut s = Settings::load_or_default(&path);
                let before = s.update_channel.clone();
                form.apply_to(&mut s);
                let channel_changed = self.updater.is_some() && before != s.update_channel;
                if channel_changed {
                    // kanal değişti: eski kanalda bulunan sürüm artık geçerli değil; sürmekte olan denetimin sonucu da atılır
                    let mut found = self.found.lock().unwrap();
                    self.channel_gen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    *found = None;
                    drop(found);
                    self.send(Update::UpdateCleared);
                }
                if let Err(e) = s.save(&path) {
                    tracing::error!("ayarlar kaydedilemedi: {e}");
                }
                self.presence_wake.notify_one();
                crate::discord::send(crate::discord::DMsg::Enabled(s.discord_enabled()));
                if channel_changed {
                    // yenisi arka planda aranır; kayıttan sonra, yoksa eski kanal okunurdu
                    let w = self.clone();
                    w.checks.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    tokio::spawn(async move {
                        w.check_update().await;
                        w.checks.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
                    });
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
            Cmd::SaveBoot { folder, secs } => {
                let _f = self.files.lock().unwrap();
                let mut st = self.ui_state();
                st.record_boot(&folder, secs);
                if let Err(e) = st.save(&self.paths.ui_state()) {
                    tracing::warn!("ui-state yazılamadı: {e}");
                }
            }
            Cmd::LoadProfile => self.load_profile().await,
            Cmd::ChangePassword { current, new } => {
                let r = self.auth().change_password(&current, &new).await.map(|_| t(Msg::PasswordChanged).to_string());
                // mesaj anahtarının yedeği yeni şifreyle (eski mesajlar okunur kalır)
                let user = self.user.lock().unwrap().clone();
                if r.is_ok()
                    && let Some(user) = user
                    && let Err(e) = self.auth().dm_rewrap(&user, &current, &new).await
                {
                    tracing::warn!("mesaj anahtarı yeni şifreyle kilitlenemedi: {e}");
                }
                self.account_done(r, false).await;
            }
            Cmd::PickSkin { slim, path } => {
                let path = match path {
                    Some(p) => Some(p),
                    None => pick_file(t(Msg::PickSkin), "PNG", &["png"]).await,
                };
                let r = match path {
                    None => Ok(String::new()),
                    Some(path) => self.upload_skin(&path, slim).await,
                };
                self.account_done(r, true).await;
            }
            Cmd::ElySkin(nick) => {
                let r = match vulu_auth::ely_skin(&self.net, vulu_auth::ELY_URL, &nick).await {
                    Ok((png, slim)) => vulu_auth::upload_skin(&self.net, png, slim).await.map(|_| t(Msg::SkinUploaded).to_string()),
                    Err(e) => Err(e),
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
                if let Some(path) = pick_java().await {
                    let _f = self.files.lock().unwrap();
                    let p = self.paths.settings();
                    let mut s = Settings::load_or_default(&p);
                    s.java_mode = Some("custom".into());
                    s.custom_java_path = Some(path);
                    if let Err(e) = s.save(&p) {
                        tracing::error!("ayarlar kaydedilemedi: {e}");
                    }
                    self.send(Update::Settings(SettingsForm::from_settings(&s)));
                }
            }
            Cmd::LoadBackups(folder) => self.load_backups(&folder).await,
            Cmd::BackupWorld { folder, world } => self.backup_world(&folder, &world).await,
            Cmd::RestoreBackup { folder, world, file } => self.restore_backup(&folder, &world, &file).await,
            Cmd::DeleteBackup { folder, world, file } => self.delete_backup(&folder, &world, &file).await,
            Cmd::OpenBackups { folder } => {
                match backups::instance_backups(&self.paths, &folder) {
                    Ok(dir) => {
                        let _ = std::fs::create_dir_all(&dir);
                        open_url(&dir.display().to_string());
                    }
                    Err(e) => tracing::warn!("yedek klasörü açılamadı ({folder}): {e}"),
                }
            }
            Cmd::OpenLogs => open_url(&self.paths.logs().display().to_string()),
            Cmd::Shortcut { name, args, icon_of } => {
                let text = match self.make_shortcut(&name, &args, icon_of.as_deref()).await {
                    Ok(p) => t(Msg::ShortcutMade).replace("{}", &p.display().to_string()),
                    Err(e) => t(Msg::ShortcutFailed).replace("{}", &e),
                };
                self.send(Update::Notice(text));
            }
            Cmd::ShareLog(folder) => {
                let log = self.store().path_of(&folder).join("logs").join("latest.log");
                let users = vulu_play::logshare::os_users();
                let r = vulu_play::logshare::share(&self.net, &log, vulu_play::logshare::ENDPOINT, &users).await;
                self.send(Update::LogShared(r));
            }
            Cmd::Reconnect => self.clone().startup().await,
            Cmd::CheckUpdate => self.check_update().await,
            Cmd::CheckUpdateNow => self.check_update_now().await,
            Cmd::ApplyUpdate => self.apply_update().await,
            Cmd::CfSearch { query, mc, loader, sort, page } => self.cf_search(CfKey { query, mc, loader, sort, page }).await,
            Cmd::CfDetails(id) => self.cf_details(id).await,
            Cmd::CfInstall { id, file } => self.cf_install(id, file).await,
            Cmd::CfImportZip(path) => self.cf_import_zip(path).await,
            Cmd::CfVersions(folder) => self.cf_versions(folder).await,
            Cmd::CfSwitch { folder, file } => self.cf_switch(folder, file).await,
            Cmd::LoadCreateOptions => self.load_create_options().await,
            Cmd::LoaderVersions { loader, mc } => self.load_loader_versions(loader, mc).await,
            Cmd::CreateInstance { name, mc, loader, loader_version } => self.create_instance(name, mc, loader, loader_version).await,
            Cmd::EditInstance { folder, name, mc, loader, loader_version } => {
                let r = self.edit_instance(&folder, name, mc, loader, loader_version).await;
                self.send(Update::Edited(r));
            }
            Cmd::LoadContent(folder) => self.load_content(&folder).await,
            Cmd::SetContentEnabled { folder, kind, file, on } => {
                let ids = self.ids_of(&folder, kind, if on { vec![] } else { vec![file.clone()] }).await;
                self.content_change(&folder, move |s, f| content::set_enabled(s, f, kind, &file, on).map(|_| ())).await;
                self.warn_needed(folder, ids).await;
            }
            Cmd::SetManyEnabled { folder, kind, files, on } => {
                let ids = self.ids_of(&folder, kind, if on { vec![] } else { files.clone() }).await;
                // biri olmazsa ötekiler yine yapılır; ilk hata gösterilir
                let each = move |s: &InstanceStore, f: &str| files.iter().map(|x| content::set_enabled(s, f, kind, x, on).map(|_| ())).fold(Ok(()), |a, r| a.and(r));
                self.content_change(&folder, each).await;
                self.warn_needed(folder, ids).await;
            }
            Cmd::HoldContent { folder, project_id, on } => self.content_change(&folder, move |s, f| content::set_held(s, f, project_id, on)).await,
            Cmd::SetContentGroup { folder, kind, files, group } => {
                self.content_change(&folder, move |s, f| content::set_group(s, f, kind, &files, group.as_deref())).await;
            }
            Cmd::TurnModsOff { folder, mods } => {
                let result = self.turn_mods_off(&folder, mods.clone()).await;
                self.send(Update::CareModOff { files: mods.into_iter().map(|m| m.file).collect(), result });
                self.load_content(&folder).await;
            }
            Cmd::RemoveContent { folder, kind, files } => {
                let ids = self.ids_of(&folder, kind, files.clone()).await;
                let each = move |s: &InstanceStore, f: &str| files.iter().map(|x| content::remove(s, f, kind, x, BIN)).fold(Ok(()), |a, r| a.and(r));
                self.content_change(&folder, each).await;
                self.warn_needed(folder, ids).await;
            }
            Cmd::AddLocalContent { folder, kind, paths } => self.add_local_content(folder, kind, paths).await,
            Cmd::CfContentSearch { folder, kind, query, sort, page } => self.cf_content_search(CfContentKey { folder, kind, query, sort, page }).await,
            Cmd::CfInstallContent { folder, id, file } => self.cf_install_content(folder, id, file).await,
            Cmd::VerifyInstance(folder) => self.verify_instance(folder).await,
            Cmd::CopyInstance(folder) => self.copy_instance(folder).await,
            Cmd::CheckModUpdates { folder } => self.check_mod_updates(folder).await,
            Cmd::UpdateMods { folder, items } => self.update_mods(folder, items).await,
            Cmd::RollbackMod { folder, project_id } => self.rollback_mod(folder, project_id).await,
        }
    }

    /// En yeni sürümü sorar (kanal ayardan). Daha yeni değilse ya da ağ yoksa sessiz; hata yalnız günlüğe.
    async fn check_update(&self) {
        if !*self.applying.lock().unwrap() {
            self.find_update(false).await;
        }
    }

    /// Elle denetim: sonuç her zaman arayüze gider (güncel / sunu / hata).
    async fn check_update_now(&self) {
        if self.updater.is_none() {
            self.send(Update::CheckResult { error: true, text: t(Msg::UpdateCheckFailed).into() });
            return;
        }
        if *self.applying.lock().unwrap() {
            return;
        }
        let r = self.find_update(true).await;
        if let Some(l) = r {
            let text = t(Msg::UpdateAvailable).replace("{}", &l.feed.version);
            self.send(Update::CheckResult { error: false, text });
        }
    }

    /// Sunulacak sürümü arar. `manual` doluysa güncel/hata sonuçları `CheckResult` olarak bildirilir;
    /// değilse yalnız yeni sürüm sunulur, hata günlüğe yazılır.
    async fn find_update(&self, manual: bool) -> Option<vulu_update::fetch::Latest> {
        let u = self.updater.as_ref()?;
        let ch = if Settings::load_or_default(&self.paths.settings()).update_channel.as_deref() == Some("beta") {
            vulu_update::feed::Channel::Beta
        } else {
            vulu_update::feed::Channel::Stable
        };
        let generation = self.channel_gen.load(std::sync::atomic::Ordering::SeqCst);
        let r = match &u.key {
            None => vulu_update::fetch::latest(&self.net, ch).await,
            Some(k) => vulu_update::fetch::latest_in(&self.net, ch, u.feed.as_deref(), k).await,
        };
        // arama sürerken kanal değiştiyse sonuç eski kanalındır: atılır (yenisi ayrıca aranıyor)
        if self.channel_gen.load(std::sync::atomic::Ordering::SeqCst) != generation {
            return None;
        }
        let skipped = vulu_update::swap::skipped_version(&u.exe);
        match r {
            // geri dönülen kötü sürüm yeniden sunulmaz
            Ok(Some(l)) if skipped.as_deref() == Some(l.feed.version.as_str()) => {
                self.up_to_date(manual);
                None
            }
            Ok(Some(l)) if vulu_update::version::is_newer(&l.feed.version, &u.version) => {
                // daha yeni bir sürüm çıktı: eski atlama işareti artık gereksiz
                if skipped.as_deref().is_none_or(|sk| vulu_update::version::is_newer(&l.feed.version, sk)) {
                    vulu_update::swap::clear_skipped(&u.exe);
                }
                {
                    // kanal değişimi `found`'u aynı kilit altında temizler; kontrol ve yazma ayrılmaz
                    let mut found = self.found.lock().unwrap();
                    if self.channel_gen.load(std::sync::atomic::Ordering::SeqCst) != generation {
                        return None;
                    }
                    *found = Some(l.clone());
                }
                self.send(Update::UpdateAvailable { version: l.feed.version.clone(), notes: l.feed.notes.clone() });
                Some(l)
            }
            Ok(_) => {
                self.up_to_date(manual);
                None
            }
            Err(e) => {
                tracing::warn!("güncelleme denetlenemedi: {e}");
                if manual {
                    self.send(Update::CheckResult { error: true, text: check_error_text(&e) });
                }
                None
            }
        }
    }

    /// Daha yeni sürüm yok: eski bulgu ve sunu kalkar (ör. beta bulunmuştu, kanal kararlıya döndü).
    fn up_to_date(&self, manual: bool) {
        if self.found.lock().unwrap().take().is_some() {
            self.send(Update::UpdateCleared);
        }
        if manual {
            self.send(Update::CheckResult { error: false, text: t(Msg::UpdateUpToDate).into() });
        }
    }

    /// İndirir, doğrular, yerine koyar. Başarısızlıkta çalışan exe'ye dokunulmaz; `UpdateFailed` gider.
    /// Başarıda `UpdateApplied`: yeni sürümü başlatmak arayüzün işi (tek kopya kilidi bırakıldıktan sonra).
    async fn apply_update(&self) {
        let Some(u) = self.updater.as_ref() else { return };
        {
            let mut a = self.applying.lock().unwrap();
            if *a {
                return;
            }
            *a = true;
        }
        let r = self.download_and_swap(u).await;
        *self.applying.lock().unwrap() = false;
        match r {
            Ok(new) => self.send(Update::UpdateApplied { old: u.version.clone(), new }),
            Err(e) => {
                tracing::warn!("güncelleme uygulanamadı: {e}");
                self.send(Update::UpdateFailed(e));
            }
        }
    }

    /// Yeni sürümün sürümünü döner (yerine kondu).
    async fn download_and_swap(&self, u: &Updater) -> Result<String, String> {
        let found = self.found.lock().unwrap().clone();
        let latest = match found {
            Some(l) => l,
            None => self.find_update(false).await.ok_or_else(|| t(Msg::UpdateFailedBanner).to_string())?,
        };
        let staged = vulu_update::swap::stage_path(&u.exe);
        let sink = self.sink.clone();
        let last = std::sync::atomic::AtomicU32::new(u32::MAX);
        let progress = move |done: u64, total: u64| {
            let pct = (done.saturating_mul(100) / total.max(1)).min(100) as u32;
            if last.swap(pct, std::sync::atomic::Ordering::Relaxed) != pct {
                sink(Update::UpdateProgress(pct as f32 / 100.0));
            }
        };
        vulu_update::fetch::download_asset(&self.net, &latest, &staged, &progress).await.map_err(|e| e.to_string())?;
        // Yerine koymadan önce yeni ikili çalıştırılıp sınanır: açılmayan sürüm kurulumu bozmasın.
        if let Err(why) = vulu_update::selftest::check(&staged, &latest.feed.version, vulu_update::selftest::TIMEOUT).await {
            tracing::warn!("yeni sürüm kendini sınamada tutmadı: {why}");
            let _ = std::fs::remove_file(&staged);
            let blocked = why.starts_with(vulu_update::selftest::BLOCKED);
            return Err(t(if blocked { Msg::UpdateBlocked } else { Msg::UpdateSelfTestFailed }).into());
        }
        let (exe, staged2) = (u.exe.clone(), staged.clone());
        let applied = tokio::task::spawn_blocking(move || vulu_update::swap::apply(&exe, &staged2)).await;
        match applied {
            Ok(Ok(())) => {
                SWAPPED.store(true, std::sync::atomic::Ordering::SeqCst);
                // bu sürüm sunuldu ve uygulandı: eski atlama işareti kalmasın
                vulu_update::swap::clear_skipped(&u.exe);
                Ok(latest.feed.version.clone())
            }
            Ok(Err(e)) => {
                let _ = std::fs::remove_file(&staged);
                Err(e.to_string())
            }
            Err(e) => Err(e.to_string()),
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
                        let art = |flag: &str, kind: &str| {
                            if p.extra.get(flag).and_then(|v| v.as_bool()) == Some(true) {
                                format!("/packs/{}/{kind}?v={}", crate::art::escape(&p.id), p.revision)
                            } else {
                                String::new()
                            }
                        };
                        PackRow {
                            id: p.id.clone(),
                            name: p.name.clone(),
                            meta: meta.join(" · "),
                            installed: installed.iter().any(|m| m.shared_pack_id.as_deref() == Some(p.id.as_str())),
                            icon: art("hasIcon", "icon"),
                            cover: art("hasCover", "cover"),
                        }
                    })
                    .collect::<Vec<PackRow>>();
                let mut reqs = Vec::new();
                for r in &rows {
                    reqs.push(crate::art::IconReq::new(r.icon.clone(), 96, 96));
                    reqs.push(crate::art::IconReq::new(r.cover.clone(), 520, 220));
                }
                self.send(Update::Packs(rows));
                self.icons(reqs);
            }
            Err(e) => self.send(Update::PacksFailed(format!("{}: {e}", t(Msg::PacksFailed)))),
        }
    }


    // --- CurseForge ---

    /// CurseForge hatasının kullanıcıya gösterilen metni: ağ kopması çevrilmiş, gerisi sunucunun/çekirdeğin metni.
    fn cf_error(e: &vulu_core::Error) -> String {
        match e {
            vulu_core::Error::Net(n) if n.is_transient() => t(Msg::NoNetwork).into(),
            other => other.to_string(),
        }
    }

    fn cf_online(&self) -> bool {
        *self.online.lock().unwrap()
    }

    async fn cf_search(&self, key: CfKey) {
        let result = if !self.cf_online() {
            Err(t(Msg::CfOffline).to_string())
        } else {
            fn opt(s: &str) -> Option<&str> {
                Some(s).filter(|s| !s.is_empty())
            }
            curseforge::search(&self.net, curseforge::MODPACK_CLASS, &key.query, opt(&key.mc), opt(&key.loader), Sort::from_name(&key.sort), key.page * PAGE_SIZE)
                .await
                .map(|(hits, total)| (hits.iter().map(cf_row).collect(), total))
                .map_err(|e| Self::cf_error(&e))
        };
        let reqs = cf_icon_reqs(&result);
        self.send(Update::CfResults { key, result });
        self.icons(reqs);
    }

    async fn cf_details(&self, id: u32) {
        let result = if !self.cf_online() {
            Err(t(Msg::CfOffline).to_string())
        } else {
            async {
                let m = curseforge::modpack(&self.net, id).await?;
                let files = curseforge::files(&self.net, id).await?;
                // Açıklama gelmezse (ya da boşsa) kısa özet gösterilir
                let desc = curseforge::description(&self.net, id).await.map(|d| html_text(&d)).unwrap_or_default();
                let sel = files.iter().position(|f| f.release_type == 1).unwrap_or(0);
                Ok::<_, vulu_core::Error>(CfDetail {
                    id,
                    text: if desc.is_empty() { m.summary.clone() } else { desc },
                    manual_only: m.allow_mod_distribution == Some(false),
                    name: m.name,
                    files: files.iter().map(cf_file_row).collect(),
                    sel,
                })
            }
            .await
            .map_err(|e| Self::cf_error(&e))
        };
        self.send(Update::CfDetails { id, result });
    }

    async fn cf_versions(&self, folder: String) {
        let result = if !self.cf_online() {
            Err(t(Msg::CfOffline).to_string())
        } else {
            async {
                let meta = self.store().get(&folder)?;
                let id = meta
                    .modpack_project_id
                    .as_deref()
                    .and_then(|r| r.strip_prefix("curseforge:"))
                    .and_then(|i| i.parse::<u32>().ok())
                    .ok_or_else(|| vulu_core::Error::Invalid("Bu paket bir CurseForge modpack'i değil.".into()))?;
                Ok::<_, vulu_core::Error>(curseforge::files(&self.net, id).await?.iter().map(cf_file_row).collect())
            }
            .await
            .map_err(|e| Self::cf_error(&e))
        };
        self.send(Update::CfVersions { folder, result });
    }

    /// Kurulum yuvası: boşsa alır (aynı anda tek kurulum).
    fn take_install_job(&self) -> Option<CancellationToken> {
        let mut job = self.install_job.lock().unwrap();
        if job.is_some() {
            drop(job);
            self.send(Update::Install(JobUpdate::Refused(t(Msg::BackupBusy).into())));
            return None;
        }
        let c = CancellationToken::new();
        *job = Some(c.clone());
        Some(c)
    }

    /// İşin ilerlemesini arayüze yollayan günlük (`wrap`: `Update::Job` ya da `Update::Install`).
    fn job_log(&self, wrap: fn(JobUpdate) -> Update) -> Box<dyn Fn(&str, Option<u8>) + Send + Sync> {
        let sink = self.sink.clone();
        Box::new(move |s, pct| sink(wrap(JobUpdate::Progress { text: s.to_string(), pct })))
    }

    /// İşi bitirir: iş yuvası bırakılır, liste yenilenir, sonuç bildirilir.
    async fn finish_job(
        &self,
        slot: &Mutex<Option<CancellationToken>>,
        wrap: fn(JobUpdate) -> Update,
        r: vulu_core::Result<String>,
        cancel: &CancellationToken,
    ) {
        *slot.lock().unwrap() = None;
        self.send(wrap(match r {
            Ok(folder) => {
                self.refresh_instances().await;
                JobUpdate::Done { folder }
            }
            Err(_) if cancel.is_cancelled() => JobUpdate::Cancelled,
            Err(e) => JobUpdate::Failed(Self::cf_error(&e)),
        }));
    }

    /// Yeni pakete son oynanan paketteki dil, ses, tuş gibi ayarlar taşınır (en iyi çaba: olmazsa oyunun varsayılanı kalır).
    async fn carry_options(&self, folder: &str) {
        let (store, f) = (self.store(), folder.to_string());
        let r = tokio::task::spawn_blocking(move || {
            vulu_core::pack_options::last_played(&store, &f).map_or(Ok(false), |from| vulu_core::pack_options::carry(&from, &store.path_of(&f)))
        })
        .await;
        if let Ok(Err(e)) = r {
            tracing::warn!("oyun ayarları taşınamadı: {e}");
        }
    }

    async fn finish_install(&self, r: vulu_core::Result<vulu_core::instances::InstanceMeta>, cancel: &CancellationToken) {
        if let Ok(m) = &r {
            self.carry_options(&m.folder).await;
        }
        self.finish_job(&self.install_job, Update::Install, r.map(|m| m.folder), cancel).await;
    }

    async fn cf_install(&self, id: u32, file: Option<u32>) {
        let Some(cancel) = self.take_install_job() else { return };
        let log = self.job_log(Update::Install);
        let r = cf_modpack::install_modpack(&self.net, &self.store(), id, file, &Job { cancel: &cancel, log: &*log }).await;
        self.finish_install(r, &cancel).await;
    }

    async fn cf_import_zip(&self, path: Option<std::path::PathBuf>) {
        let path = match path {
            Some(p) => Some(p),
            None => pick_file(t(Msg::PickModpack), "zip, instance.cfg", &["zip", "cfg"]).await,
        };
        let Some(path) = path else {
            // seçici kapatıldı: arayüzün açtığı iş kapanır
            self.send(Update::Install(JobUpdate::Cancelled));
            return;
        };
        let Some(cancel) = self.take_install_job() else { return };
        if self.import_foreign(&path, &cancel).await {
            return;
        }
        let log = self.job_log(Update::Install);
        let r = cf_modpack::import_zip(&self.net, &self.store(), &path, &Job { cancel: &cancel, log: &*log }).await;
        self.finish_install(r, &cancel).await;
    }

    /// Prism, MultiMC ya da Technic paketi: kurar ve işi bitirir. Dosya başka biçimdeyse `false`.
    async fn import_foreign(&self, path: &std::path::Path, cancel: &CancellationToken) -> bool {
        let (store, p, c, log) = (self.store(), path.to_path_buf(), cancel.clone(), self.job_log(Update::Install));
        let r = tokio::task::spawn_blocking(move || vulu_core::prism::import(&store, &p, &Job { cancel: &c, log: &*log })).await.expect("içe aktarma görevi");
        let done = match r {
            Ok(None) => return false,
            Ok(Some(i)) => i,
            Err(e) => {
                self.finish_job(&self.install_job, Update::Install, Err(e), cancel).await;
                return true;
            }
        };
        let folder = done.meta.folder.clone();
        if let Some(icon) = done.icon
            && let Err(e) = crate::look::set_bytes(&self.paths.data, &folder, crate::art::Kind::Icon, &icon)
        {
            tracing::warn!("paketin simgesi alınamadı: {e}");
        }
        // Kendi ayarlarıyla gelen paketin dili, sesi, tuşları değişmez
        if self.store().path_of(&folder).join("options.txt").exists() {
            self.finish_job(&self.install_job, Update::Install, Ok(folder), cancel).await;
        } else {
            self.finish_install(Ok(done.meta), cancel).await;
        }
        if !done.unsupported.is_empty() {
            self.send(Update::Notice(t(Msg::ImportParts).replace("{}", &done.unsupported.join(", "))));
        }
        true
    }

    /// Bir instance'ta uzun iş başlatır: oyun o instance'ta açıksa `game_msg` ile `Failed`, başka iş sürüyorsa `Refused`.
    /// Alınan iş sürerken OYNA başlamaz (`backup_busy`); iş bitince `end_instance_job` ile bırakılır.
    fn take_instance_job(&self, folder: &str, game_msg: Msg) -> Option<CancellationToken> {
        match self.try_take_instance_job(folder, game_msg) {
            Ok(c) => Some(c),
            Err((m, busy)) => {
                let msg = t(m).to_string();
                self.send(Update::Job(if busy { JobUpdate::Refused(msg) } else { JobUpdate::Failed(msg) }));
                None
            }
        }
    }

    /// Bu paketin oyunu açık mı: bu oturumda başlatılan ya da launcher yeniden açılmadan önce başlatılıp süren.
    fn game_open(&self, playing: &[String], folder: &str) -> bool {
        playing.iter().any(|f| f == folder) || (!cfg!(test) && vulu_core::game_marker::running(&self.store().path_of(folder)))
    }

    /// Oyun ve iş yuvası kilitleri birlikte alınır. Reddedilirse (mesaj, başka iş sürüyor mu) döner.
    fn try_take_instance_job(&self, folder: &str, game_msg: Msg) -> Result<CancellationToken, (Msg, bool)> {
        let playing = self.playing.lock().unwrap();
        let mut job = self.job.lock().unwrap();
        if self.game_open(&playing, folder) {
            return Err((game_msg, job.is_some()));
        }
        if job.is_some() {
            return Err((Msg::BackupBusy, true));
        }
        let c = CancellationToken::new();
        *job = Some(c.clone());
        self.backup_busy.store(true, std::sync::atomic::Ordering::SeqCst);
        Ok(c)
    }

    async fn cf_switch(&self, folder: String, file: u32) {
        let Some(cancel) = self.take_instance_job(&folder, Msg::CfGameRunning) else { return };
        let log = self.job_log(Update::Job);
        let r = cf_modpack::switch_version(&self.net, &self.store(), &self.paths, &folder, file, &Job { cancel: &cancel, log: &*log }).await;
        self.backup_busy.store(false, std::sync::atomic::Ordering::SeqCst);
        self.finish_job(&self.job, Update::Job, r.map(|m| m.folder), &cancel).await;
    }

    /// Paketi kopyalar. Sürerken asıl paketin oyunu ve içerik işleri bekler: yarım yazılmış dosya kopyalanmasın.
    async fn copy_instance(&self, folder: String) {
        let cancel = match self.try_take_instance_job(&folder, Msg::CopyGameRunning) {
            Ok(c) => c,
            Err((m, _)) => {
                self.send(Update::Job(JobUpdate::Finished));
                self.send(Update::Notice(t(m).into()));
                return;
            }
        };
        let shared = self.store().try_load(&folder).is_some_and(|m| m.shared_pack_id.is_some());
        let (store, c, f, progress) = (self.store(), cancel.clone(), folder.clone(), self.backup_progress(t(Msg::Copying).into()));
        let r = tokio::task::spawn_blocking(move || store.duplicate(&f, &c, &progress)).await;
        self.backup_busy.store(false, std::sync::atomic::Ordering::SeqCst);
        *self.job.lock().unwrap() = None;
        let failed = match r {
            Ok(Ok(meta)) => {
                if !shared {
                    crate::look::copy(&self.paths.data, &folder, &meta.folder);
                }
                self.refresh_instances().await;
                self.send(Update::Job(JobUpdate::Done { folder: meta.folder }));
                return;
            }
            Ok(Err(_)) if cancel.is_cancelled() => None,
            Ok(Err(e)) => Some(e.to_string()),
            Err(e) => Some(e.to_string()),
        };
        self.send(Update::Job(JobUpdate::Cancelled));
        if let Some(e) = failed {
            self.send(Update::Notice(t(Msg::CopyFailed).replace("{}", &e)));
        }
    }

    // --- Kendi instance'ım ve içerik ---

    /// Katalog hatasının kullanıcıya gösterilen metni.
    fn catalog_error(e: &vulu_launch::Error) -> String {
        match e {
            vulu_launch::Error::Net(n) if n.is_transient() => t(Msg::NoNetwork).into(),
            other => other.to_string(),
        }
    }

    async fn load_create_options(&self) {
        let src = self.sources.lock().unwrap().clone();
        let result = vulu_launch::catalog::minecraft_versions_from(&self.net, &src).await.map_err(|e| Self::catalog_error(&e));
        self.send(Update::CreateOptions { result });
    }

    async fn load_loader_versions(&self, loader: String, mc: String) {
        let src = self.sources.lock().unwrap().clone();
        let result = match vulu_launch::loader::Loader::parse(&loader) {
            Some(l) => vulu_launch::catalog::loader_versions_from(&self.net, &src, l, &mc).await.map_err(|e| Self::catalog_error(&e)),
            None => Err(format!("{loader}: bilinmeyen mod yükleyici")),
        };
        self.send(Update::LoaderVersions { loader, mc, result });
    }

    async fn create_instance(&self, name: String, mc: String, loader: String, lv: Option<String>) {
        let store = self.store();
        let r = tokio::task::spawn_blocking(move || store.create_custom(&name, &mc, &loader, lv.as_deref())).await;
        match r {
            Ok(Ok(meta)) => {
                self.carry_options(&meta.folder).await;
                self.refresh_instances().await;
                self.send(Update::Created { folder: meta.folder });
            }
            Ok(Err(e)) => self.send(Update::CreateFailed(Self::cf_error(&e))),
            Err(e) => self.send(Update::CreateFailed(e.to_string())),
        }
    }

    async fn edit_instance(&self, folder: &str, name: String, mc: String, loader: String, lv: Option<String>) -> Result<(), String> {
        self.try_take_instance_job(folder, Msg::EditGameRunning).map_err(|(m, _)| t(m).to_string())?;
        let old = self.store().try_load(folder).map(|m| m.name);
        let (store, f) = (self.store(), folder.to_string());
        let r = tokio::task::spawn_blocking(move || store.edit(&f, &name, &mc, &loader, lv.as_deref())).await;
        self.end_content_job();
        let meta = r.map_err(|e| e.to_string())?.map_err(|e| Self::cf_error(&e))?;
        // masaüstündeki kısayol da yeni adını alır
        if let Some(old) = old.filter(|o| *o != meta.name && !cfg!(test))
            && Self::remove_shortcuts(&old, folder)
            && let Err(e) = self.make_shortcut(&meta.name, &["--play".into(), folder.into()], Some(folder)).await
        {
            tracing::warn!("kısayol yenilenemedi: {e}");
        }
        self.refresh_instances().await;
        Ok(())
    }

    /// Küçük görselleri arka planda getirir.
    fn icons(&self, reqs: Vec<crate::art::IconReq>) {
        if reqs.is_empty() {
            return;
        }
        let (net, sink, dir) = (self.net.clone(), self.sink.clone(), crate::art::dir(&self.paths.data));
        tokio::spawn(fetch_icons(net, sink, dir, reqs));
    }

    async fn load_content(&self, folder: &str) {
        let (store, f) = (self.store(), folder.to_string());
        let base = store.path_of(folder);
        let r = tokio::task::spawn_blocking(move || content::list(&store, &f)).await;
        let result: Result<Vec<ContentRow>, String> = match r {
            Ok(Ok(items)) => Ok(items.iter().map(|i| content_row(i, &base)).collect()),
            Ok(Err(e)) => Err(e.to_string()),
            Err(e) => Err(e.to_string()),
        };
        let reqs = result.as_ref().map(|rows| rows.iter().map(|r| crate::art::IconReq::new(r.icon.clone(), 64, 64)).collect()).unwrap_or_default();
        self.send(Update::Content { folder: folder.to_string(), result });
        self.icons(reqs);
    }

    /// Aç-kapat / sil: oyun o instance'ta açıkken ve başka iş sürerken reddedilir.
    async fn content_change(&self, folder: &str, f: impl FnOnce(&InstanceStore, &str) -> vulu_core::Result<()> + Send + 'static) {
        // Yuva işlem boyunca tutulur: yeniden adlandırma sürerken Oyna başlayamaz
        if let Err((m, _)) = self.try_take_instance_job(folder, Msg::ContentGameRunning) {
            self.send(Update::ContentMsg { ok: false, text: t(m).into() });
            return;
        }
        let (store, name) = (self.store(), folder.to_string());
        let r = tokio::task::spawn_blocking(move || f(&store, &name)).await;
        self.end_content_job();
        match r {
            Ok(Ok(())) => {}
            Ok(Err(e)) => self.send(Update::ContentMsg { ok: false, text: e.to_string() }),
            Err(e) => self.send(Update::ContentMsg { ok: false, text: e.to_string() }),
        }
        self.load_content(folder).await;
    }

    /// Kapatılacak ya da silinecek modların kimlikleri (`warn_needed` için önceden okunur).
    async fn ids_of(&self, folder: &str, kind: ContentKind, files: Vec<String>) -> Vec<String> {
        let store = self.store();
        let Some(meta) = store.try_load(folder).filter(|m| kind == ContentKind::Mod && !files.is_empty() && m.loader != "vanilla") else { return vec![] };
        let dir = store.path_of(folder);
        tokio::task::spawn_blocking(move || vulu_core::modscan::ids_of(&dir, &meta.loader, &files)).await.unwrap_or_default()
    }

    /// Kapatılan ya da silinen moda bağlı açık mod kaldıysa söyler.
    async fn warn_needed(&self, folder: String, ids: Vec<String>) {
        let store = self.store();
        let Some(meta) = store.try_load(&folder).filter(|_| !ids.is_empty()) else { return };
        let dir = store.path_of(&folder);
        let mods = tokio::task::spawn_blocking(move || vulu_core::modscan::needing(&dir, &meta.loader, &ids)).await.unwrap_or_default();
        if !mods.is_empty() {
            self.send(Update::ModsNeed { folder, mods });
        }
    }

    async fn turn_mods_off(&self, folder: &str, mods: Vec<content::Culprit>) -> Result<String, String> {
        self.try_take_instance_job(folder, Msg::ContentGameRunning).map_err(|(m, _)| t(m).to_string())?;
        let (store, f) = (self.store(), folder.to_string());
        let r = tokio::task::spawn_blocking(move || {
            for m in &mods {
                content::set_enabled(&store, &f, ContentKind::Mod, &m.file, false).map_err(|e| e.to_string())?;
            }
            Ok(mods.into_iter().map(|m| m.name).collect::<Vec<_>>().join(", "))
        });
        let r = r.await.unwrap_or_else(|e| Err(e.to_string()));
        self.end_content_job();
        r
    }

    async fn add_local_content(&self, folder: String, kind: ContentKind, mut paths: Vec<std::path::PathBuf>) {
        if paths.is_empty() {
            paths.extend(pick_file(t(Msg::PickContent), "jar / zip", &["jar", "zip"]).await);
        }
        if paths.is_empty() {
            self.send(Update::Job(JobUpdate::Cancelled));
            return;
        }
        let Some(_cancel) = self.take_instance_job(&folder, Msg::ContentGameRunning) else { return };
        let (store, f) = (self.store(), folder.clone());
        let r = tokio::task::spawn_blocking(move || {
            paths.iter().map(|p| content::add_local(&store, &f, p, kind).map(|i| i.title)).collect::<vulu_core::Result<Vec<_>>>()
        })
        .await;
        self.end_content_job();
        match r {
            Ok(Ok(titles)) => {
                self.send(Update::Job(JobUpdate::Finished));
                self.send(Update::ContentMsg { ok: true, text: t(Msg::ContentAdded).replace("{}", &titles.join(", ")) });
            }
            Ok(Err(e)) => self.send(Update::Job(JobUpdate::Failed(e.to_string()))),
            Err(e) => self.send(Update::Job(JobUpdate::Failed(e.to_string()))),
        }
        self.load_content(&folder).await;
    }

    fn end_content_job(&self) {
        *self.job.lock().unwrap() = None;
        self.backup_busy.store(false, std::sync::atomic::Ordering::SeqCst);
    }

    async fn cf_content_search(&self, key: CfContentKey) {
        let result = if !self.cf_online() {
            Err(t(Msg::CfOffline).to_string())
        } else {
            async {
                let meta = self.store().get(&key.folder)?;
                let (class, loader) = match key.kind {
                    ContentKind::Mod => (curseforge::MOD_CLASS, Some(if meta.loader == "quilt" { "fabric" } else { meta.loader.as_str() })),
                    ContentKind::ResourcePack => (curseforge::RESOURCE_PACK_CLASS, None),
                    ContentKind::Shader => (curseforge::SHADER_CLASS, None),
                };
                let q = key.query.trim();
                curseforge::search(&self.net, class, q, Some(meta.mc_version.as_str()), loader, Sort::from_name(&key.sort), key.page * PAGE_SIZE)
                    .await
                    .map(|(hits, total)| (hits.iter().map(cf_row).collect(), total))
            }
            .await
            .map_err(|e| Self::cf_error(&e))
        };
        let reqs = cf_icon_reqs(&result);
        self.send(Update::CfContentResults { key, result });
        self.icons(reqs);
    }

    async fn cf_install_content(&self, folder: String, id: u32, file: Option<u32>) {
        let Some(cancel) = self.take_instance_job(&folder, Msg::ContentGameRunning) else { return };
        let log = self.job_log(Update::Job);
        let r = content::install_cf(&self.net, &self.store(), &folder, id, file, &Job { cancel: &cancel, log: &*log }).await;
        self.end_content_job();
        match r {
            Ok((installed, manual)) => {
                self.refresh_instances().await;
                self.send(Update::Job(JobUpdate::Finished));
                let mut text = if installed.is_empty() { t(Msg::ContentNothing).to_string() } else { t(Msg::ContentInstalled).replace("{}", &installed.join(", ")) };
                if !manual.is_empty() {
                    text.push_str(&format!(" ({})", t(Msg::CfManualNote)));
                }
                self.send(Update::ContentInstalled { text, manual: manual.len() });
            }
            Err(_) if cancel.is_cancelled() => self.send(Update::Job(JobUpdate::Cancelled)),
            Err(e) => self.send(Update::Job(JobUpdate::Failed(Self::cf_error(&e)))),
        }
        self.load_content(&folder).await;
    }

    async fn verify_instance(&self, folder: String) {
        let cancel = match self.try_take_instance_job(&folder, Msg::ContentGameRunning) {
            Ok(c) => c,
            Err((m, _)) => {
                self.send(Update::VerifyDone(Err(t(m).into())));
                return;
            }
        };
        let log = self.job_log(Update::Job);
        let r = content::verify(&self.net, &self.store(), &folder, &Job { cancel: &cancel, log: &*log }).await;
        self.end_content_job();
        self.refresh_instances().await;
        self.send(Update::VerifyDone(r.map_err(|e| Self::cf_error(&e))));
    }

    async fn check_mod_updates(&self, folder: String) {
        let result = if !self.cf_online() {
            Err(t(Msg::CfOffline).to_string())
        } else {
            content::check_updates(&self.net, &self.store(), &folder).await.map_err(|e| Self::cf_error(&e))
        };
        self.send(Update::ModUpdates { folder, result });
    }

    /// Güncellemeleri sırayla uygular; biri başarısız olursa diğerlerine devam edilir, hatalar özetlenir.
    async fn update_mods(&self, folder: String, items: Vec<(u32, u32)>) {
        let Some(cancel) = self.take_instance_job(&folder, Msg::ContentGameRunning) else { return };
        let log = self.job_log(Update::Job);
        let (mut done, mut names, mut errors) = (Vec::<u32>::new(), Vec::<String>::new(), Vec::<String>::new());
        let mut manual_count = 0usize;
        for (project, file) in items {
            if cancel.is_cancelled() {
                break;
            }
            match content::update(&self.net, &self.store(), &folder, project, file, &Job { cancel: &cancel, log: &*log }).await {
                // Elle indirilecek dosya çıktıysa mod güncellenmedi: "güncel" sayılmaz
                Ok((installed, manual)) => {
                    names.extend(installed);
                    if manual.is_empty() {
                        done.push(project);
                    } else {
                        manual_count += 1;
                    }
                }
                Err(_) if cancel.is_cancelled() => break,
                Err(e) => errors.push(format!("{project}: {}", Self::cf_error(&e))),
            }
        }
        self.end_content_job();
        self.refresh_instances().await;
        self.send(Update::Job(JobUpdate::Finished));
        self.send(Update::ModsChanged { done });
        let ok = errors.is_empty();
        let mut text = if names.is_empty() { String::new() } else { t(Msg::ContentUpdated).replace("{}", &names.join(", ")) };
        for e in errors {
            if !text.is_empty() {
                text.push_str(" · ");
            }
            text.push_str(&e);
        }
        if manual_count > 0 {
            if !text.is_empty() {
                text.push_str(" · ");
            }
            text.push_str(&t(Msg::ContentUpdateManual).replace("{}", &manual_count.to_string()));
            self.send(Update::ContentInstalled { text, manual: manual_count });
        } else if !text.is_empty() {
            self.send(Update::ContentMsg { ok, text });
        }
        self.load_content(&folder).await;
    }

    async fn rollback_mod(&self, folder: String, project_id: u32) {
        if let Err((m, _)) = self.try_take_instance_job(&folder, Msg::ContentGameRunning) {
            self.send(Update::ContentMsg { ok: false, text: t(m).into() });
            return;
        }
        let (store, f) = (self.store(), folder.clone());
        let r = tokio::task::spawn_blocking(move || content::rollback(&store, &f, project_id)).await;
        self.end_content_job();
        match r {
            Ok(Ok(rec)) => {
                self.send(Update::ModsChanged { done: vec![project_id] });
                self.send(Update::ContentMsg { ok: true, text: t(Msg::ContentRolledBack).replacen("{}", &rec.title, 1).replacen("{}", &rec.from, 1) });
            }
            Ok(Err(e)) => self.send(Update::ContentMsg { ok: false, text: e.to_string() }),
            Err(e) => self.send(Update::ContentMsg { ok: false, text: e.to_string() }),
        }
        self.refresh_instances().await;
        self.load_content(&folder).await;
    }

    // --- dünya yedekleri ---

    async fn load_backups(&self, folder: &str) {
        let (paths, dir, name) = (self.paths.clone(), self.store().path_of(folder), folder.to_string());
        let listed = tokio::task::spawn_blocking(move || backups::list(&paths, &dir, &name)).await;
        match listed {
            Ok(Ok(worlds)) => self.send(Update::Backups { folder: folder.to_string(), worlds }),
            Ok(Err(e)) => self.send(Update::BackupMsg { ok: false, text: e.to_string() }),
            Err(e) => self.send(Update::BackupMsg { ok: false, text: e.to_string() }),
        }
    }

    /// Yedekle/geri yükle başlayabilir mi; başlayacaksa işin iptal anahtarını kaydeder. Oyun ve iş denetimi tek
    /// seferde (iki kilit birlikte) yapılır; `play` aynı `playing` kilidiyle `backup_busy`'ye bakar.
    fn begin_backup_job(&self, folder: &str) -> Option<CancellationToken> {
        let (refusal, cancel) = {
            let playing = self.playing.lock().unwrap();
            let mut job = self.job.lock().unwrap();
            if self.game_open(&playing, folder) {
                (Some(Msg::BackupGameRunning), None)
            } else if job.is_some() {
                (Some(Msg::BackupBusy), None)
            } else {
                let c = CancellationToken::new();
                *job = Some(c.clone());
                self.backup_busy.store(true, std::sync::atomic::Ordering::SeqCst);
                (None, Some(c))
            }
        };
        if let Some(m) = refusal {
            self.send(Update::BackupMsg { ok: false, text: t(m).into() });
            self.send(Update::Job(JobUpdate::Finished));
        }
        cancel
    }

    /// Ad doğrulaması başarısızsa: hata bildirilir, arayüzdeki iş kapatılır (iş yuvası hiç alınmadı).
    fn reject_backup(&self, text: String) {
        self.send(Update::BackupMsg { ok: false, text });
        self.send(Update::Job(JobUpdate::Finished));
    }

    /// İşi bitirir: iş anahtarı bırakılır, sonuç bildirilir, liste yenilenir.
    async fn end_backup_job(&self, folder: &str, cancel: &CancellationToken, r: Result<String, String>) {
        *self.job.lock().unwrap() = None;
        self.backup_busy.store(false, std::sync::atomic::Ordering::SeqCst);
        match r {
            Ok(text) => {
                self.send(Update::Job(JobUpdate::Finished));
                self.send(Update::BackupMsg { ok: true, text });
            }
            Err(_) if cancel.is_cancelled() => self.send(Update::Job(JobUpdate::Cancelled)),
            Err(text) => {
                self.send(Update::Job(JobUpdate::Finished));
                self.send(Update::BackupMsg { ok: false, text });
            }
        }
        self.load_backups(folder).await;
    }

    /// İlerleme bildirimi: yüzde değiştikçe iş şeridi metni güncellenir.
    fn backup_progress(&self, label: String) -> impl Fn(u64, u64) + Send + 'static {
        let sink = self.sink.clone();
        let last = std::sync::atomic::AtomicU8::new(u8::MAX);
        move |done, total| {
            let pct = (done.saturating_mul(100) / total.max(1)).min(100) as u8;
            if last.swap(pct, std::sync::atomic::Ordering::Relaxed) != pct {
                sink(Update::Job(JobUpdate::Progress { text: label.clone(), pct: Some(pct) }));
            }
        }
    }

    async fn backup_world(&self, folder: &str, world: &str) {
        let bd = match backups::backup_dir(&self.paths, folder, world) {
            Ok(bd) => bd,
            Err(e) => return self.reject_backup(e.to_string()),
        };
        let Some(cancel) = self.begin_backup_job(folder) else { return };
        let world_dir = self.store().path_of(folder).join("saves").join(world);
        self.send(Update::Job(JobUpdate::Progress { text: t(Msg::BackingUp).replace("{}", world), pct: None }));
        let progress = self.backup_progress(t(Msg::BackingUp).replace("{}", world));
        let c = cancel.clone();
        let r = tokio::task::spawn_blocking(move || backups::backup(&world_dir, &bd, backups::Kind::Manual, &c, &progress)).await;
        let r = match r {
            Ok(Ok(_)) => Ok(t(Msg::BackupDone).replace("{}", world)),
            Ok(Err(e)) => Err(e.to_string()),
            Err(e) => Err(e.to_string()),
        };
        self.end_backup_job(folder, &cancel, r).await;
    }

    async fn restore_backup(&self, folder: &str, world: &str, file: &str) {
        let Ok(bd) = backups::backup_dir(&self.paths, folder, world) else {
            return self.reject_backup(t(Msg::BackupBadName).into());
        };
        let Ok(zip) = backups::backup_file(&bd, file) else {
            return self.reject_backup(t(Msg::BackupBadName).into());
        };
        let Some(cancel) = self.begin_backup_job(folder) else { return };
        let world_dir = self.store().path_of(folder).join("saves").join(world);
        self.send(Update::Job(JobUpdate::Progress { text: t(Msg::Restoring).replace("{}", world), pct: None }));
        let progress = self.backup_progress(t(Msg::Restoring).replace("{}", world));
        let c = cancel.clone();
        let r = tokio::task::spawn_blocking(move || backups::restore(&zip, &world_dir, &bd, &c, &progress)).await;
        let r = match r {
            Ok(Ok(())) => Ok(t(Msg::RestoreDone).replace("{}", world)),
            Ok(Err(e)) => Err(e.to_string()),
            Err(e) => Err(e.to_string()),
        };
        self.end_backup_job(folder, &cancel, r).await;
    }

    async fn delete_backup(&self, folder: &str, world: &str, file: &str) {
        let r = backups::backup_dir(&self.paths, folder, world).and_then(|bd| backups::delete(&bd, file));
        if let Err(e) = r {
            self.send(Update::BackupMsg { ok: false, text: e.to_string() });
        }
        self.load_backups(folder).await;
    }

    /// Paket güncellemesi: önce instance'taki dünyalar yedeklenir; yedek alınamazsa güncelleme yapılmaz.
    /// Hata metni oyna düğmesinde gösterilir.
    async fn update_pack(&self, folder: &str, events: &vulu_play::Events, cancel: &CancellationToken) -> Result<(), String> {
        let store = InstanceStore::new(&self.paths.instances());
        let backup = {
            let (paths, dir, name, c, ev) = (self.paths.clone(), store.path_of(folder), folder.to_string(), cancel.clone(), events.clone());
            tokio::task::spawn_blocking(move || {
                let say = |world: &str| ev(Event::Log(t(Msg::BackingUp).replace("{}", world)));
                backups::backup_all_before_update(&paths, &dir, &name, &c, &say)
            })
            .await
        };
        match backup {
            Ok(Ok(_)) => {}
            Ok(Err(e)) => return Err(format!("{}: {e}", t(Msg::BackupFailedUpdate))),
            Err(e) => return Err(format!("{}: {e}", t(Msg::BackupFailedUpdate))),
        }
        let ev = events.clone();
        ev(Event::Stage(vulu_play::Stage::Pack));
        let log: Box<dyn Fn(&str, Option<u8>) + Send + Sync> = Box::new(move |s, pct| match pct {
            Some(p) => ev(Event::Progress { done: p.into(), total: 100 }),
            None => ev(Event::Log(s.to_string())),
        });
        let key = store.try_load(folder).and_then(|m| m.shared_pack_id).unwrap_or_default();
        pack_apply::update(&self.net, &store, &key, &Job { cancel, log: &*log })
            .await
            .map(|_| ())
            .map_err(|e| format!("{}: {e}", t(Msg::UpdateFailed)))
    }

    /// Sunucu listesi, sonra her sunucunun durumu (eşzamanlı, en çok 4 sn).
    async fn load_servers(&self) {
        match community::servers(&self.net).await {
            Ok(list) => {
                self.send(Update::Community(CommunityUpdate::Servers(Ok(list.clone()))));
                for s in list {
                    let sink = self.sink.clone();
                    tokio::spawn(async move {
                        let r = vulu_net::ping::ping(&s.address, std::time::Duration::from_secs(4)).await.map_err(|e| e.to_string());
                        sink(Update::Community(CommunityUpdate::Status { id: s.id, result: r }));
                    });
                }
            }
            Err(e) => self.send(Update::Community(CommunityUpdate::Servers(Err(auth_error_text(&e))))),
        }
    }

    /// Oynanan instance'ın durum bilgisi.
    fn playing_body(&self, folder: &str, server: Option<&str>) -> PresenceBody {
        let meta = self.store().get(folder).ok();
        PresenceBody {
            state: "playing".into(),
            instance: Some(meta.as_ref().map(|m| if m.name.is_empty() { m.folder.clone() } else { m.name.clone() }).unwrap_or_else(|| folder.to_string())),
            mc_version: meta.as_ref().map(|m| m.mc_version.clone()),
            loader: meta.as_ref().map(|m| m.loader.clone()),
            pack_id: meta.as_ref().and_then(|m| m.shared_pack_id.clone()),
            server: server.map(str::to_string),
        }
    }

    fn set_playing(&self, folder: &str, body: Option<PresenceBody>) {
        use crate::discord::{DMsg, Playing, send};
        // iki oyundan biri kapanınca öteki görünmeye devam eder
        let mut open = self.playing_now.lock().unwrap();
        open.retain(|(f, ..)| f != folder);
        open.extend(body.map(|b| (folder.to_string(), b, crate::discord::now())));
        let (folder, body, since) = open.last().cloned().map_or((folder.to_string(), None, 0), |(f, b, s)| (f, Some(b), s));
        let folder = folder.as_str();
        let shown = body.as_ref().map(|b| Playing {
            instance: b.instance.clone().unwrap_or_default(),
            mc: b.mc_version.clone().unwrap_or_default(),
            loader: b.loader.clone().unwrap_or_default(),
            on_server: b.server.is_some(),
            mods: crate::state::mod_count(&self.store().path_of(folder)),
            since,
            image: None,
        });
        send(DMsg::Playing(shown.clone()));
        drop(open);
        self.presence_wake.notify_one();
        // paketin resmi ayrıca gelir: adres girişsiz açılıyorsa Discord da görebilir
        let (Some(shown), Some(url)) = (shown, self.public_image(folder)) else { return };
        let now = self.playing_now.clone();
        tokio::spawn(async move {
            // girişsiz istemci: kullanıcının oturumu bu denemeye karışmasın
            let Ok(net) = Net::new() else { return };
            let got = tokio::time::timeout(std::time::Duration::from_secs(10), net.get_bytes(&url)).await;
            if matches!(got, Ok(Ok(b)) if !b.is_empty()) && now.lock().unwrap().last().map(|(_, b, _)| b) == body.as_ref() {
                send(DMsg::Playing(Some(Playing { image: Some(url), ..shown })));
            }
        });
    }

    /// Paketin herkese açık olabilecek resim adresi: CurseForge logosu ya da sunucudaki paket simgesi/kapağı.
    fn public_image(&self, folder: &str) -> Option<String> {
        let meta = self.store().get(folder).ok()?;
        let Some(id) = meta.shared_pack_id.as_deref() else { return meta.icon_url.clone().filter(|u| u.starts_with("https://")) };
        let art = crate::art::cached(&meta, &crate::art::dir(&self.paths.data));
        let kind = if art.icon.is_some() { "icon" } else { art.cover.as_ref().map(|_| "cover")? };
        Some(self.net.api_url(&format!("/packs/{}/{kind}?v={}", crate::art::escape(id), meta.shared_pack_revision)))
    }

    /// Bildirilecek durum (ayara göre); `None` = gizli.
    fn presence_body(&self) -> Option<PresenceBody> {
        match Settings::load_or_default(&self.paths.settings()).presence_mode() {
            "hidden" => None,
            "online" => Some(PresenceBody { state: "online".into(), ..Default::default() }),
            _ => Some(self.playing_now.lock().unwrap().last().map(|(_, b, _)| b.clone()).unwrap_or_else(|| PresenceBody { state: "launcher".into(), ..Default::default() })),
        }
    }

    /// Bir bildirim turu. `hidden_sent`: gizli moda geçince silme bir kez gönderildi.
    async fn presence_tick(&self, hidden_sent: &mut bool) {
        let _g = self.presence_lock.lock().await;
        if !*self.online.lock().unwrap() || self.user.lock().unwrap().is_none() || self.closing.load(std::sync::atomic::Ordering::SeqCst) {
            *hidden_sent = false;
            return;
        }
        match self.presence_body() {
            None => {
                if !*hidden_sent && matches!(tokio::time::timeout(PRESENCE_REQ, community::clear_presence(&self.net)).await, Ok(Ok(()))) {
                    *hidden_sent = true;
                }
            }
            Some(body) => {
                *hidden_sent = false;
                match tokio::time::timeout(PRESENCE_REQ, community::post_presence(&self.net, &body)).await {
                    Ok(Ok(())) => {}
                    Ok(Err(e)) => tracing::debug!("durum bildirilemedi: {e}"),
                    Err(_) => tracing::debug!("durum bildirimi zaman aşımı"),
                }
            }
        }
    }

    /// Yeni arkadaşlık isteği var mı (durum bildirimiyle aynı turda).
    async fn friends_tick(&self) {
        let user = self.user.lock().unwrap().clone();
        if user.is_none() || !*self.online.lock().unwrap() || self.closing.load(std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        if let Ok(Ok(f)) = tokio::time::timeout(PRESENCE_REQ, community::friends(&self.net)).await
            && *self.user.lock().unwrap() == user
        {
            self.send(Update::Community(CommunityUpdate::Friends(f)));
        }
    }

    /// Girişten sonra 45 sn'de bir ve durum değişince bildirir (art arda değişiklikler 2 sn'de birleşir).
    async fn presence_loop(self: Arc<Self>) {
        let mut hidden_sent = false;
        loop {
            self.presence_tick(&mut hidden_sent).await;
            self.friends_tick().await;
            tokio::select! {
                _ = self.presence_wake.notified() => tokio::time::sleep(std::time::Duration::from_secs(2)).await,
                _ = tokio::time::sleep(PRESENCE_EVERY) => {}
            }
        }
    }

    /// Kısayolu masaüstüne yazar; simge paket görselinden (indirilebilir ve uygunsa).
    async fn make_shortcut(&self, name: &str, args: &[String], icon_of: Option<&str>) -> Result<std::path::PathBuf, String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let dir = vulu_update::shortcut::desktop_dir().ok_or_else(|| "masaüstü klasörü bulunamadı".to_string())?;
        let url = icon_of.and_then(|f| self.store().try_load(f)).and_then(|m| m.icon_url);
        let icon = match url {
            Some(u) if u.starts_with("https://") => {
                match tokio::time::timeout(std::time::Duration::from_secs(10), self.net.send(vulu_net::Request::get(&u))).await {
                    Ok(Ok(r)) if r.status().is_success() => r.bytes().await.ok().filter(|b| b.len() <= 2 * 1024 * 1024),
                    _ => None,
                }
            }
            _ => None,
        };
        // kullanıcının seçtiği simge önce gelir
        let own = icon_of.and_then(|f| crate::look::own(&self.paths.data, f, crate::art::Kind::Icon)).and_then(|p| std::fs::read(p).ok());
        let icon = own.or_else(|| icon.map(|b| b.to_vec()));
        // büyük logo ya da JPEG de simge olabilsin: 256 px kareye sığdırılır
        let icon = icon.and_then(|b| icon_png(&b));
        let icons = self.paths.data.join("shortcuts");
        let sc = vulu_update::shortcut::Shortcut { name, args, icon_png: icon.as_deref() };
        // birkaç küçük dosya: doğrudan yazılır
        let made = vulu_update::shortcut::create(&dir, &icons, &exe, &sc).map_err(|e| e.to_string())?;
        // Linux: uygulama menüsünde de (masaüstünde simge göstermeyen ortamlar için)
        if let Some(menu) = vulu_update::shortcut::menu_dir()
            && let Err(e) = vulu_update::shortcut::create(&menu, &icons, &exe, &sc)
        {
            tracing::warn!("kısayol menüye eklenemedi: {e}");
        }
        Ok(made)
    }

    /// Paketin kısayollarını siler (masaüstü ve menü); vardıysa true.
    fn remove_shortcuts(name: &str, folder: &str) -> bool {
        let dirs = vulu_update::shortcut::desktop_dir().into_iter().chain(vulu_update::shortcut::menu_dir());
        dirs.filter(|d| vulu_update::shortcut::remove_play(d, name, folder)).count() > 0
    }

    /// Radyo çaları; ilk çağrıda kaydedilen ses düzeyiyle açılır.
    fn player(&self) -> &vulu_radio::player::Player {
        self.radio.get_or_init(|| {
            let sink = self.sink.clone();
            let v = self.radio_volume.load(std::sync::atomic::Ordering::SeqCst);
            let v = if v == u32::MAX { Settings::load_or_default(&self.paths.settings()).music_volume() as u32 } else { v };
            let vol = v as f32 / 100.0;
            vulu_radio::player::Player::new(
                tokio::runtime::Handle::current(),
                self.net.clone(),
                Arc::new(move |e| sink(Update::Radio(RadioUpdate::Player(e)))),
                vol,
            )
        })
    }

    /// Çıkış: kullanıcı önce düşer (döngü artık bildirmez), sonra silme gider; token logout'a kadar geçerli.
    async fn leave_presence(&self) {
        if self.user.lock().unwrap().take().is_some() {
            self.drop_presence().await;
        }
    }

    /// Çıkışta ve kapanırken: çevrimiçi listesinden hemen düş (en çok 3 sn). Çağıran önce bildirimi kapatır
    /// (`user` boş ya da `closing`); kilit yoldaki bildirimin bitmesini bekletir.
    async fn drop_presence(&self) {
        let _g = self.presence_lock.lock().await;
        if !*self.online.lock().unwrap() {
            return;
        }
        let _ = tokio::time::timeout(std::time::Duration::from_secs(3), community::clear_presence(&self.net)).await;
    }

    async fn play(&self, folder: String, update: bool, check: bool, join: Option<Join>) {
        {
            // backup_busy `playing` kilidi altında okunur: begin_backup_job ile yarışmaz
            let mut playing = self.playing.lock().unwrap();
            if self.backup_busy.load(std::sync::atomic::Ordering::SeqCst) {
                drop(playing);
                self.send(Update::PlayFailed(folder, t(Msg::BackupBusyPlay).into()));
                return;
            }
            // launcher yeniden açılmadan önce başlatılan oyun hâlâ açık: ikinci kopya aynı dünyayı bozar
            if self.game_open(&playing, &folder) {
                drop(playing);
                self.send(Update::PlayFailed(folder, t(Msg::GameAlreadyOpen).into()));
                return;
            }
            playing.push(folder.clone());
        }
        let cancel = CancellationToken::new();
        *self.play_job.lock().unwrap() = cancel.clone();
        self.play_inner(&folder, update, check, join, &cancel).await;
        let mut p = self.playing.lock().unwrap();
        if let Some(i) = p.iter().position(|f| *f == folder) {
            p.remove(i);
        }
    }

    async fn play_inner(&self, folder: &str, update: bool, check: bool, join: Option<Join>, cancel: &CancellationToken) {
        let folder = folder.to_string();
        let Some(user) = self.user.lock().unwrap().clone() else { return };
        let sink = self.sink.clone();
        let usual = self.ui_state().boot_secs.get(&folder).copied();
        let f = folder.clone();
        let events: vulu_play::Events = Arc::new(move |e| {
            if matches!(e, Event::Stage(vulu_play::Stage::Starting)) {
                sink(Update::Boot { folder: f.clone(), usual });
            }
            sink(Update::Play(f.clone(), e));
        });
        // Paket dosyası diskten kaybolmuşsa (ör. antivirüs karantinası) oyun eksik modla açılmaz: eksikler önce iner.
        let missing = { let (store, f) = (self.store(), folder.clone());
            tokio::task::spawn_blocking(move || store.try_load(&f).filter(|m| m.shared_pack_id.is_some()).map(|m| pack_apply::missing_files(&store.path_of(&f), &m)).unwrap_or_default())
                .await
                .unwrap_or_default()
        };
        if !missing.is_empty() {
            tracing::warn!("paket dosyaları eksik, onarılıyor: {}", missing.join(", "));
            if !*self.online.lock().unwrap() {
                self.send(Update::PlayFailed(folder, t(Msg::PackFilesMissingOffline).replace("{}", &missing.len().to_string())));
                return;
            }
        }
        let update = update || !missing.is_empty();
        let stopped = || Update::Play(folder.clone(), Event::Exited(vulu_play::ExitInfo { code: None, crashed: false }));
        if update && let Err(msg) = self.update_pack(&folder, &events, cancel).await {
            self.send(if cancel.is_cancelled() { stopped() } else { Update::PlayFailed(folder, msg) });
            return;
        }
        if cancel.is_cancelled() {
            self.send(stopped());
            return;
        }
        if check && self.warn_missing(&folder, join.as_ref()).await {
            return;
        }
        let settings = Settings::load_or_default(&self.paths.settings());
        let play = vulu_play::Play {
            net: &self.net,
            paths: &self.paths,
            settings: &settings,
            account: &user,
            offline: !*self.online.lock().unwrap(),
            existing: vulu_net::Existing::Size,
            quick_play_world: join.as_ref().and_then(Join::world).map(str::to_string),
            quick_play_server: join.as_ref().and_then(Join::server).map(str::to_string),
            events,
        };
        let launched = tokio::select! {
            r = vulu_play::launch(&play, &folder) => r,
            _ = cancel.cancelled() => {
                self.send(stopped());
                return;
            }
        };
        let played = launched.is_ok();
        match launched {
            Ok(running) => {
                self.set_playing(&folder, Some(self.playing_body(&folder, join.as_ref().and_then(Join::server))));
                let opts = vulu_play::RunOpts { cancel: cancel.clone(), ..Default::default() };
                let (file, every) = (self.paths.playtime(), vulu_core::playtime::EVERY);
                let began = std::time::SystemTime::now();
                let r = vulu_core::playtime::track(&file, &folder, every, running.wait_opts(&opts)).await;
                // açılırken durdurulan oyun çalıştırma sayılmaz
                if let Ok(info) = &r
                    && !cancel.is_cancelled()
                {
                    let (path, dir, f, info) = (self.paths.last_run(), self.store().path_of(&folder), folder.clone(), *info);
                    let _ = tokio::task::spawn_blocking(move || vulu_core::last_run::record(&path, &f, &dir, began, info.code, info.crashed)).await;
                }
                self.set_playing(&folder, None);
                if let Err(e) = r {
                    self.send(Update::PlayFailed(folder.clone(), format!("{e:#}")));
                }
            }
            Err(PlayError::Other(e)) => {
                tracing::error!("oyun açılamadı: {e:#}");
                self.send(Update::PlayFailed(folder.clone(), format!("{e:#}")));
            }
            Err(PlayError::Ownership) => self.send(Update::PlayFailed(folder.clone(), t(Msg::Ownership).into())),
            Err(e) => self.send(Update::PlayFailed(folder.clone(), e.to_string())),
        }
        // paket yenilendi ya da oynandı: adının altındaki bilgiler (süre, son oynanma) tazelenir
        if update || played {
            self.refresh_instances().await;
        }
    }

    /// OYNA öncesi eksik bağımlılık denetimi (vulu Packs dışındaki instance'larda). Eksik varsa uyarıyı gönderir, true döner.
    async fn warn_missing(&self, folder: &str, join: Option<&Join>) -> bool {
        let (store, f) = (self.store(), folder.to_string());
        let found = tokio::task::spawn_blocking(move || {
            let meta = store.get(&f).ok()?;
            if meta.shared_pack_id.is_some() {
                return None;
            }
            let missing = vulu_core::modscan::missing_dependencies(&store.path_of(&f), &meta.loader);
            (!missing.is_empty()).then_some(missing)
        })
        .await
        .ok()
        .flatten();
        let Some(missing) = found else { return false };
        self.send(Update::MissingDeps {
            folder: folder.to_string(),
            items: missing.into_iter().map(|m| (m.id, m.required_by)).collect(),
            join: join.cloned(),
        });
        true
    }

    /// Bakım katmanındaki "Kur": kimlikleri CurseForge'da bulur, kurar; kurulanların yeni eksikleri için en çok 3 tur.
    async fn install_missing(&self, folder: String, ids: Vec<String>) {
        let cancel = match self.try_take_instance_job(&folder, Msg::ContentGameRunning) {
            Ok(c) => c,
            Err((m, _)) => {
                self.send(Update::CareDone { ok: false, text: t(m).into(), remaining: ids });
                return;
            }
        };
        let result = self.install_missing_rounds(&folder, ids.clone(), &cancel).await;
        self.end_content_job();
        let remaining = {
            let (store, f) = (self.store(), folder.clone());
            tokio::task::spawn_blocking(move || {
                let loader = store.get(&f).map(|m| m.loader).unwrap_or_default();
                vulu_core::modscan::missing_dependencies(&store.path_of(&f), &loader).into_iter().map(|m| m.id).collect::<Vec<_>>()
            })
            .await
            .unwrap_or_default()
        };
        let (ok, text) = match result {
            Ok((installed, not_found)) if not_found.is_empty() => {
                (true, if installed.is_empty() { t(Msg::ContentNothing).to_string() } else { t(Msg::CareInstalled).replace("{}", &installed.join(", ")) })
            }
            Ok((_, not_found)) => (false, t(Msg::CareNotFound).replace("{}", &not_found.join(", "))),
            Err(e) => (false, Self::cf_error(&e)),
        };
        self.refresh_instances().await;
        self.send(Update::CareDone { ok, text, remaining });
    }

    async fn install_missing_rounds(&self, folder: &str, mut ids: Vec<String>, cancel: &CancellationToken) -> vulu_core::Result<(Vec<String>, Vec<String>)> {
        let store = self.store();
        let meta = store.get(folder)?;
        let (mut installed, mut tried, mut not_found) = (Vec::<String>::new(), Vec::<String>::new(), Vec::<String>::new());
        let mut last_missing = ids.clone();
        for _ in 0..3 {
            ids.retain(|i| !tried.iter().any(|t| t.eq_ignore_ascii_case(i)));
            if ids.is_empty() {
                break;
            }
            tried.extend(ids.iter().cloned());
            let found = vulu_core::modscan::resolve_cf(&self.net, &meta.mc_version, &meta.loader, &ids).await?;
            not_found.extend(ids.iter().filter(|i| !found.iter().any(|(f, _)| f == *i)).cloned());
            for (_, project) in found {
                let log: Box<dyn Fn(&str, Option<u8>) + Send + Sync> = Box::new(|_, _| {});
                let (done, _) = content::install_cf(&self.net, &store, folder, project.id, None, &Job { cancel, log: &*log }).await?;
                installed.extend(done);
            }
            // Kurulanların eksik bağımlılıkları da kurulur (yeniden sorulmaz)
            let (s, f, l) = (self.store(), folder.to_string(), meta.loader.clone());
            ids = tokio::task::spawn_blocking(move || vulu_core::modscan::missing_dependencies(&s.path_of(&f), &l).into_iter().map(|m| m.id).collect())
                .await
                .unwrap_or_default();
            last_missing = ids.clone();
        }
        // Sonradan kurulup artık eksik olmayanlar "bulunamadı" sayılmaz
        not_found.retain(|n| last_missing.iter().any(|i| i.eq_ignore_ascii_case(n)));
        Ok((installed, not_found))
    }

    async fn install(&self, id: String) {
        let Some(cancel) = self.take_install_job() else { return };
        let log = self.job_log(Update::Install);
        let r = pack_apply::install(&self.net, &self.store(), &id, &Job { cancel: &cancel, log: &*log }).await;
        let ok = r.is_ok();
        self.finish_install(r, &cancel).await;
        if ok {
            self.load_packs().await;
        }
    }
}

fn content_row(i: &content::ContentItem, base: &std::path::Path) -> ContentRow {
    let mut meta = Vec::new();
    if let Some(s) = &i.source {
        meta.push(s.clone());
    }
    meta.push(crate::ui::size_label(i.size));
    if i.locked {
        meta.push(t(Msg::ContentFromPack).into());
    }
    ContentRow {
        kind: match i.kind {
            ContentKind::Mod => 0,
            ContentKind::ResourcePack => 1,
            ContentKind::Shader => 2,
        },
        file: i.file.clone(),
        title: i.title.clone(),
        meta: meta.join(" · "),
        enabled: i.enabled,
        locked: i.locked,
        project_id: i.project_id.as_deref().and_then(|p| p.parse().ok()).filter(|_| i.source.as_deref() == Some("curseforge")).unwrap_or(0),
        can_rollback: i.can_rollback,
        group: i.group.clone().unwrap_or_default(),
        held: i.held,
        // adres varsa oradan; yoksa mod ya da kaynak paketi dosyasının içindeki simge (shader'da yok)
        icon: match &i.icon_url {
            Some(u) if u.starts_with("https://") => u.clone(),
            _ if i.kind != ContentKind::Shader => crate::art::jar_key(&base.join(&i.file), i.size),
            _ => String::new(),
        },
    }
}

fn cf_icon_reqs(result: &Result<(Vec<CfRow>, u32), String>) -> Vec<crate::art::IconReq> {
    result.as_ref().map(|(rows, _)| rows.iter().map(|r| crate::art::IconReq::new(r.icon.clone(), 64, 64)).collect()).unwrap_or_default()
}

/// Arama sonucu satırı.
fn cf_row(m: &CfMod) -> CfRow {
    let author = m.authors.first().map(|a| a.name.as_str()).filter(|a| !a.is_empty());
    let downloads = format!("{} ↓", compact(m.download_count));
    CfRow {
        id: m.id,
        name: m.name.clone(),
        meta: author.map_or(downloads.clone(), |a| format!("{a} · {downloads}")),
        summary: m.summary.clone(),
        icon: m.icon().filter(|u| u.starts_with("https://")).unwrap_or_default(),
    }
}

/// Sürüm satırı: Minecraft sürümleri (en çok 3) ve yayın türü.
fn cf_file_row(f: &CfFile) -> CfFileRow {
    let versions: Vec<&str> = f.game_versions.iter().map(String::as_str).filter(|v| v.starts_with(|c: char| c.is_ascii_digit()) && v.contains('.')).collect();
    let shown = versions.iter().rev().take(3).rev().copied().collect::<Vec<_>>().join(", ");
    CfFileRow {
        id: f.id,
        name: f.display_name.clone(),
        mc: shown,
        kind: (f.release_type.clamp(1, 3) - 1) as i32,
        manual_only: f.manual_only(),
    }
}

/// Elle denetimde gösterilen hata metni: imza hataları C# launcher'daki metinlerle, diğerleri genel iletiyle + ayrıntı.
fn check_error_text(e: &vulu_update::Error) -> String {
    match e {
        vulu_update::Error::Signature(m) if m.contains("bulunamadı") => t(Msg::UpdateSigMissing).into(),
        vulu_update::Error::Signature(_) => t(Msg::UpdateSigBad).into(),
        other => format!("{}: {other}", t(Msg::UpdateCheckFailed)),
    }
}


/// Kısayol simgesi: görsel (PNG/JPEG, her boyut) şeffaf 256 px kareye ortalanıp sığdırılır.
fn icon_png(bytes: &[u8]) -> Option<Vec<u8>> {
    if vulu_update::shortcut::usable_icon(bytes) {
        return Some(bytes.to_vec());
    }
    let img = image::load_from_memory(bytes).ok()?;
    let fit = img.resize(256, 256, image::imageops::FilterType::Triangle).to_rgba8();
    let mut canvas = image::RgbaImage::new(256, 256);
    let (x, y) = ((256 - fit.width()) / 2, (256 - fit.height()) / 2);
    image::imageops::overlay(&mut canvas, &fit, x as i64, y as i64);
    let mut out = std::io::Cursor::new(Vec::new());
    canvas.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

#[cfg(test)]
mod icon_tests {
    #[test]
    fn wide_logo_becomes_a_square_icon() {
        let mut b = std::io::Cursor::new(Vec::new());
        image::RgbaImage::new(600, 150).write_to(&mut b, image::ImageFormat::Png).unwrap();
        let icon = super::icon_png(b.get_ref()).unwrap();
        assert_eq!(vulu_update::shortcut::png_size(&icon), Some((256, 256)));
        assert!(super::icon_png(b"bozuk").is_none());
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
        let w = Worker::new(Paths::under(dir), net, Arc::new(move |u| g.lock().unwrap().push(u)), None);
        (w, got)
    }

    // --- kendini güncelleme ---

    use p256::ecdsa::{Signature, SigningKey, signature::Signer};
    use sha2::{Digest, Sha256};

    fn sign(k: &SigningKey, data: &[u8]) -> String {
        use base64::{Engine, engine::general_purpose::STANDARD};
        let s: Signature = k.sign(data);
        STANDARD.encode(s.to_bytes())
    }

    fn feed_json(version: &str, claimed: &[u8]) -> String {
        format!(
            r#"{{"version":"{version}","notes":"yenilikler","publishedAt":"2026-12-11","asset":"vulu.bin","sha256":"{}","size":{}}}"#,
            hex::encode(Sha256::digest(claimed)),
            claimed.len()
        )
    }

    /// Yerel besleme: kararlı `/rs/vulu-linux.json` (+ `.sig`), beta `…-beta.json`, paket `/rs/vulu.bin`.
    /// `served` paketin gerçekte sunulan baytları, `claimed` beslemede yazan.
    async fn feed_server(
        signer: &SigningKey,
        stable: &str,
        beta: Option<&str>,
        served: &'static [u8],
        claimed: &'static [u8],
    ) -> vulu_net::testsrv::Server {
        let sf = feed_json(stable, claimed);
        let ss = sign(signer, sf.as_bytes());
        let bf = beta.map(|v| feed_json(v, claimed));
        let bs = bf.as_ref().map(|f| sign(signer, f.as_bytes()));
        serve(move |_, p| match p {
            "/rs/vulu-linux.json" => Reply::json(&sf),
            "/rs/vulu-linux.json.sig" => Reply::json(&ss),
            "/rs/vulu-linux-beta.json" if bf.is_some() => Reply::json(bf.as_ref().unwrap()),
            "/rs/vulu-linux-beta.json.sig" if bs.is_some() => Reply::json(bs.as_ref().unwrap()),
            "/rs/vulu.bin" => Reply { status: 200, content_type: "application/octet-stream", body: served.to_vec() },
            _ => Reply::status(404, "{}"),
        })
        .await
    }

    /// Yeni sürüm olarak sunulan sahte ikili: `--self-test` ile sürümünü yazan kabuk betiği.
    const GOOD: &[u8] = b"#!/bin/sh\necho 99.0.0\n";

    fn updater(dir: &std::path::Path, port: u16, key: &SigningKey, version: &str) -> Updater {
        let exe = dir.join("kurulu").join(if cfg!(windows) { "vulu.exe" } else { "vulu" });
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::write(&exe, "ESKI").unwrap();
        Updater {
            exe,
            version: version.into(),
            feed: Some(format!("http://127.0.0.1:{port}/rs/vulu-linux.json")),
            key: Some(*key.verifying_key()),
        }
    }

    fn worker_with(dir: &std::path::Path, u: Option<Updater>) -> (Arc<Worker>, Arc<StdMutex<Vec<Update>>>) {
        let (w, got) = worker(closed_port(), dir);
        let w = Worker::new(w.paths.clone(), w.net.clone(), w.sink.clone(), u);
        (w, got)
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn update_available_from_local_feed() {
        let key = SigningKey::random(&mut rand_core::OsRng);
        let srv = feed_server(&key, "99.0.0", None, b"YENI", b"YENI").await;
        let dir = tempfile::tempdir().unwrap();
        let (w, got) = worker_with(dir.path(), Some(updater(dir.path(), srv.port, &key, "0.1.0")));
        w.clone().handle(Cmd::CheckUpdate).await;
        let ups = got.lock().unwrap();
        assert!(
            ups.iter().any(|u| matches!(u, Update::UpdateAvailable { version, notes } if version == "99.0.0" && notes == "yenilikler")),
            "{ups:?}"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn same_or_older_version_is_silent() {
        let key = SigningKey::random(&mut rand_core::OsRng);
        let srv = feed_server(&key, "0.1.0", None, b"YENI", b"YENI").await;
        let dir = tempfile::tempdir().unwrap();
        let (w, got) = worker_with(dir.path(), Some(updater(dir.path(), srv.port, &key, "0.1.0")));
        w.clone().handle(Cmd::CheckUpdate).await;
        assert!(got.lock().unwrap().is_empty());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn portable_never_checks() {
        let key = SigningKey::random(&mut rand_core::OsRng);
        let srv = feed_server(&key, "99.0.0", None, b"YENI", b"YENI").await;
        let dir = tempfile::tempdir().unwrap();
        let (w, got) = worker_with(dir.path(), None);
        w.clone().handle(Cmd::CheckUpdate).await;
        w.clone().handle(Cmd::ApplyUpdate).await;
        assert!(got.lock().unwrap().is_empty());
        assert_eq!(srv.hits(), 0, "kurulu olmayan sürüm ağa hiç çıkmaz");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn beta_channel_follows_setting() {
        let key = SigningKey::random(&mut rand_core::OsRng);
        let srv = feed_server(&key, "1.0.0", Some("1.1.0-beta.1"), b"YENI", b"YENI").await;
        let dir = tempfile::tempdir().unwrap();
        let (w, got) = worker_with(dir.path(), Some(updater(dir.path(), srv.port, &key, "1.0.0")));
        w.clone().handle(Cmd::CheckUpdate).await;
        assert!(got.lock().unwrap().is_empty(), "kararlı kanalda beta görünmez");
        std::fs::create_dir_all(&w.paths.data).unwrap();
        std::fs::write(w.paths.settings(), r#"{"updateChannel":"beta"}"#).unwrap();
        w.clone().handle(Cmd::CheckUpdate).await;
        let ups = got.lock().unwrap();
        assert!(ups.iter().any(|u| matches!(u, Update::UpdateAvailable { version, .. } if version == "1.1.0-beta.1")), "{ups:?}");
    }

    // yeni sürüm denemesi bir kabuk betiği çalıştırır: yalnız Unix
    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn apply_downloads_swaps_and_reports() {
        let key = SigningKey::random(&mut rand_core::OsRng);
        let srv = feed_server(&key, "99.0.0", None, GOOD, GOOD).await;
        let dir = tempfile::tempdir().unwrap();
        let up = updater(dir.path(), srv.port, &key, "0.1.0");
        let exe = up.exe.clone();
        let (w, got) = worker_with(dir.path(), Some(up));
        w.clone().handle(Cmd::ApplyUpdate).await; // önce denetim yapılmamış: kendisi bulur
        let ups = got.lock().unwrap();
        assert!(ups.iter().any(|u| matches!(u, Update::UpdateApplied { old, new } if old == "0.1.0" && new == "99.0.0")), "{ups:?}");
        assert!(ups.iter().any(|u| matches!(u, Update::UpdateProgress(_))), "{ups:?}");
        assert_eq!(std::fs::read(&exe).unwrap(), GOOD);
        assert_eq!(std::fs::read_to_string(vulu_update::swap::old_path(&exe)).unwrap(), "ESKI");
    }

    /// Sunulan paket çalışmıyor ya da yanlış sürüm yazıyor: değiştirme hiç yapılmaz.
    async fn apply_with_binary(body: &'static [u8]) -> (std::path::PathBuf, Vec<Update>) {
        let key = SigningKey::random(&mut rand_core::OsRng);
        let srv = feed_server(&key, "99.0.0", None, body, body).await;
        let dir = tempfile::tempdir().unwrap();
        let up = updater(dir.path(), srv.port, &key, "0.1.0");
        let exe = up.exe.clone();
        let (w, got) = worker_with(dir.path(), Some(up));
        w.clone().handle(Cmd::ApplyUpdate).await;
        let ups = got.lock().unwrap().clone();
        // geçici klasör düşmeden dosya durumunu burada denetle
        assert_eq!(std::fs::read_to_string(&exe).unwrap(), "ESKI", "çalışan exe'ye dokunulmamalı");
        assert!(!vulu_update::swap::stage_path(&exe).exists(), "hazırlanan dosya silinmeli");
        assert!(!vulu_update::swap::old_path(&exe).exists());
        (exe, ups)
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn wrong_version_self_test_blocks_swap() {
        let (_, ups) = apply_with_binary(b"#!/bin/sh\necho 1.0.0\n").await;
        assert!(ups.iter().any(|u| matches!(u, Update::UpdateFailed(_))), "{ups:?}");
        assert!(!ups.iter().any(|u| matches!(u, Update::UpdateApplied { .. })));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn failing_self_test_blocks_swap() {
        let (_, ups) = apply_with_binary(b"#!/bin/sh\nexit 7\n").await;
        assert!(ups.iter().any(|u| matches!(u, Update::UpdateFailed(_))), "{ups:?}");
        let (_, ups) = apply_with_binary(b"bu bir ikili degil").await;
        assert!(ups.iter().any(|u| matches!(u, Update::UpdateFailed(_))), "{ups:?}");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn manual_check_up_to_date_reports() {
        let key = SigningKey::random(&mut rand_core::OsRng);
        let srv = feed_server(&key, "0.1.0", None, GOOD, GOOD).await;
        let dir = tempfile::tempdir().unwrap();
        let (w, got) = worker_with(dir.path(), Some(updater(dir.path(), srv.port, &key, "0.1.0")));
        w.clone().handle(Cmd::CheckUpdateNow).await;
        let ups = got.lock().unwrap();
        assert!(
            ups.iter().any(|u| matches!(u, Update::CheckResult { error: false, text } if *text == t(Msg::UpdateUpToDate))),
            "{ups:?}"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn manual_check_offer_is_reported_too() {
        let key = SigningKey::random(&mut rand_core::OsRng);
        let srv = feed_server(&key, "99.0.0", None, GOOD, GOOD).await;
        let dir = tempfile::tempdir().unwrap();
        let (w, got) = worker_with(dir.path(), Some(updater(dir.path(), srv.port, &key, "0.1.0")));
        w.clone().handle(Cmd::CheckUpdateNow).await;
        let ups = got.lock().unwrap();
        assert!(ups.iter().any(|u| matches!(u, Update::UpdateAvailable { .. })), "{ups:?}");
        assert!(ups.iter().any(|u| matches!(u, Update::CheckResult { error: false, text } if text.contains("99.0.0"))), "{ups:?}");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn manual_check_bad_signature_shows_error_background_stays_quiet() {
        let key = SigningKey::random(&mut rand_core::OsRng);
        let other = SigningKey::random(&mut rand_core::OsRng);
        let srv = feed_server(&other, "99.0.0", None, GOOD, GOOD).await;
        let dir = tempfile::tempdir().unwrap();
        let (w, got) = worker_with(dir.path(), Some(updater(dir.path(), srv.port, &key, "0.1.0")));
        w.clone().handle(Cmd::CheckUpdate).await;
        assert!(got.lock().unwrap().is_empty(), "arka plan denetimi sessiz kalmalı: {:?}", got.lock().unwrap());
        w.clone().handle(Cmd::CheckUpdateNow).await;
        let ups = got.lock().unwrap();
        assert!(
            ups.iter().any(|u| matches!(u, Update::CheckResult { error: true, text } if *text == t(Msg::UpdateSigBad))),
            "{ups:?}"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn manual_check_network_error_is_reported() {
        let key = SigningKey::random(&mut rand_core::OsRng);
        let dir = tempfile::tempdir().unwrap();
        let (w, got) = worker_with(dir.path(), Some(updater(dir.path(), closed_port(), &key, "0.1.0")));
        w.clone().handle(Cmd::CheckUpdateNow).await;
        let ups = got.lock().unwrap();
        assert!(ups.iter().any(|u| matches!(u, Update::CheckResult { error: true, .. })), "{ups:?}");
    }

    /// Geri dönülen sürüm yeniden sunulmaz; daha yeni bir sürüm çıkınca sunulur ve işaret silinir.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn rolled_back_version_is_not_offered_again() {
        let key = SigningKey::random(&mut rand_core::OsRng);
        let srv = feed_server(&key, "99.0.0", None, GOOD, GOOD).await;
        let dir = tempfile::tempdir().unwrap();
        let up = updater(dir.path(), srv.port, &key, "0.1.0");
        std::fs::write(vulu_update::swap::skip_path(&up.exe), "99.0.0").unwrap();
        let exe = up.exe.clone();
        let (w, got) = worker_with(dir.path(), Some(up));
        w.clone().handle(Cmd::CheckUpdate).await;
        assert!(!got.lock().unwrap().iter().any(|u| matches!(u, Update::UpdateAvailable { .. })), "{:?}", got.lock().unwrap());
        assert!(vulu_update::swap::skip_path(&exe).exists());
        // daha yeni sürüm: sunulur, işaret silinir
        let srv2 = feed_server(&key, "100.0.0", None, GOOD, GOOD).await;
        let up2 = Updater { feed: Some(format!("http://127.0.0.1:{}/rs/vulu-linux.json", srv2.port)), ..updater_for(&exe, &key) };
        let (w2, got2) = worker_with(dir.path(), Some(up2));
        w2.clone().handle(Cmd::CheckUpdate).await;
        assert!(got2.lock().unwrap().iter().any(|u| matches!(u, Update::UpdateAvailable { version, .. } if version == "100.0.0")));
        assert!(!vulu_update::swap::skip_path(&exe).exists());
    }

    fn updater_for(exe: &std::path::Path, key: &SigningKey) -> Updater {
        Updater { exe: exe.to_path_buf(), version: "0.1.0".into(), feed: None, key: Some(*key.verifying_key()) }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn corrupt_download_keeps_current_exe() {
        let key = SigningKey::random(&mut rand_core::OsRng);
        // beslemede "YENI" yazıyor, sunucu başka bayt veriyor
        let srv = feed_server(&key, "99.0.0", None, b"BOZK", b"YENI").await;
        let dir = tempfile::tempdir().unwrap();
        let up = updater(dir.path(), srv.port, &key, "0.1.0");
        let exe = up.exe.clone();
        let (w, got) = worker_with(dir.path(), Some(up));
        w.clone().handle(Cmd::ApplyUpdate).await;
        let ups = got.lock().unwrap();
        assert!(ups.iter().any(|u| matches!(u, Update::UpdateFailed(_))), "{ups:?}");
        assert!(!ups.iter().any(|u| matches!(u, Update::UpdateApplied { .. })));
        assert_eq!(std::fs::read_to_string(&exe).unwrap(), "ESKI");
        assert!(!vulu_update::swap::old_path(&exe).exists());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn bad_signature_never_applies() {
        let key = SigningKey::random(&mut rand_core::OsRng);
        let other = SigningKey::random(&mut rand_core::OsRng);
        let srv = feed_server(&other, "99.0.0", None, b"YENI", b"YENI").await;
        let dir = tempfile::tempdir().unwrap();
        let up = updater(dir.path(), srv.port, &key, "0.1.0");
        let exe = up.exe.clone();
        let (w, got) = worker_with(dir.path(), Some(up));
        w.clone().handle(Cmd::ApplyUpdate).await;
        let ups = got.lock().unwrap();
        assert!(ups.iter().any(|u| matches!(u, Update::UpdateFailed(_))), "{ups:?}");
        assert_eq!(std::fs::read_to_string(&exe).unwrap(), "ESKI");
        assert_eq!(srv.seen.lock().unwrap().iter().filter(|s| s.path.ends_with("vulu.bin")).count(), 0, "paket hiç indirilmemeli");
    }

    #[tokio::test]
    async fn beta_setting_roundtrip_keeps_unknown_fields() {
        let dir = tempfile::tempdir().unwrap();
        let (w, _) = worker(closed_port(), dir.path());
        std::fs::create_dir_all(&w.paths.data).unwrap();
        std::fs::write(w.paths.settings(), r#"{"theme":"neon","uiScale":1.25}"#).unwrap();
        let on = SettingsForm { beta: true, ..SettingsForm::default() };
        w.clone().handle(Cmd::SaveSettings(on.clone())).await;
        let v: serde_json::Value = serde_json::from_slice(&std::fs::read(w.paths.settings()).unwrap()).unwrap();
        assert_eq!(v["updateChannel"], "beta");
        assert_eq!((v["theme"].as_str(), v["uiScale"].as_f64()), (Some("neon"), Some(1.25)));
        assert!(SettingsForm::from_settings(&Settings::load(&w.paths.settings()).unwrap()).beta);
        w.clone().handle(Cmd::SaveSettings(SettingsForm { beta: false, ..on })).await;
        let v: serde_json::Value = serde_json::from_slice(&std::fs::read(w.paths.settings()).unwrap()).unwrap();
        assert!(v.get("updateChannel").is_none(), "kararlıya dönünce alan silinir");
        assert_eq!(v["theme"], "neon");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn install_cancel_cleans_up_and_reports() {
        let port = pack_server(std::time::Duration::from_secs(3)).await;
        let dir = tempfile::tempdir().unwrap();
        let (w, got) = worker(port, dir.path());
        let w2 = w.clone();
        let job = tokio::spawn(async move { w2.handle(Cmd::InstallPack("p1".into())).await });
        tokio::time::sleep(std::time::Duration::from_millis(400)).await;
        // kurulum sürerken başka instance'ta iş başlayabilir
        assert!(w.begin_backup_job("inst").is_some());
        w.clone().handle(Cmd::CancelInstall).await;
        job.await.unwrap();
        let ups = got.lock().unwrap();
        assert!(ups.iter().any(|u| matches!(u, Update::Install(JobUpdate::Cancelled))), "{ups:?}");
        assert!(w.job.lock().unwrap().is_some(), "öteki iş sürer");
        assert!(InstanceStore::new(&dir.path().join("instances")).list().is_empty(), "yarım instance silinmeli");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn install_done_reports_folder_and_marks_installed() {
        let port = pack_server(std::time::Duration::ZERO).await;
        let dir = tempfile::tempdir().unwrap();
        let (w, got) = worker(port, dir.path());
        w.clone().handle(Cmd::InstallPack("p1".into())).await;
        let ups = got.lock().unwrap();
        assert!(ups.iter().any(|u| matches!(u, Update::Install(JobUpdate::Done { folder }) if !folder.is_empty())), "{ups:?}");
        assert!(ups.iter().any(|u| matches!(u, Update::Packs(p) if p.len() == 1 && p[0].installed)), "{ups:?}");
    }

    /// Paketi kurar, instance klasörünü döner (testler için).
    async fn installed(w: &Arc<Worker>, dir: &std::path::Path) -> (String, std::path::PathBuf) {
        w.clone().handle(Cmd::InstallPack("p1".into())).await;
        let folder = InstanceStore::new(&dir.join("instances")).list().remove(0).folder;
        let inst = dir.join("instances").join(&folder);
        (folder, inst)
    }

    fn events_sink() -> (vulu_play::Events, Arc<StdMutex<Vec<Event>>>) {
        let got = Arc::new(StdMutex::new(Vec::new()));
        let g = got.clone();
        (Arc::new(move |e| g.lock().unwrap().push(e)), got)
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn update_backs_up_worlds_first() {
        let port = pack_server(std::time::Duration::ZERO).await;
        let dir = tempfile::tempdir().unwrap();
        let (w, _) = worker(port, dir.path());
        let (folder, inst) = installed(&w, dir.path()).await;
        std::fs::create_dir_all(inst.join("saves/Yeni Dünya")).unwrap();
        std::fs::write(inst.join("saves/Yeni Dünya/level.dat"), b"dunya").unwrap();
        let (ev, got) = events_sink();
        w.update_pack(&folder, &ev, &CancellationToken::new()).await.expect("güncelleme");
        let bd = dir.path().join("backups").join(&folder).join("Yeni Dünya");
        let files: Vec<_> = std::fs::read_dir(&bd).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        assert!(files.len() == 1 && files[0].starts_with("Yeni Dünya-otomatik-") && files[0].ends_with(".zip"), "{files:?}");
        let logs: Vec<String> = got.lock().unwrap().iter().filter_map(|e| if let Event::Log(l) = e { Some(l.clone()) } else { None }).collect();
        let pos = |needle: &str| logs.iter().position(|l| l.contains(needle));
        assert!(pos("Yeni Dünya yedekleniyor") < pos("güncelleniyor") && pos("güncelleniyor").is_some(), "yedek, güncellemeden önce: {logs:?}");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn update_without_saves_skips_backup() {
        let port = pack_server(std::time::Duration::ZERO).await;
        let dir = tempfile::tempdir().unwrap();
        let (w, _) = worker(port, dir.path());
        let (folder, _inst) = installed(&w, dir.path()).await;
        let (ev, got) = events_sink();
        w.update_pack(&folder, &ev, &CancellationToken::new()).await.expect("dünyasız güncelleme sürer");
        assert!(got.lock().unwrap().iter().any(|e| matches!(e, Event::Log(l) if l.contains("güncelleniyor"))), "güncelleme çalıştı");
        assert!(!dir.path().join("backups").exists());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn backup_failure_blocks_update() {
        let port = pack_server(std::time::Duration::ZERO).await;
        let dir = tempfile::tempdir().unwrap();
        let (w, got) = worker(port, dir.path());
        *w.user.lock().unwrap() = Some("ali".into());
        let (folder, inst) = installed(&w, dir.path()).await;
        std::fs::create_dir_all(inst.join("saves/Dunya")).unwrap();
        std::fs::write(inst.join("saves/Dunya/level.dat"), b"dunya").unwrap();
        // yedek klasörü yerine dosya: yazılamaz
        std::fs::write(dir.path().join("backups"), b"engel").unwrap();
        w.play(folder.clone(), true, true, None).await;
        let ups = got.lock().unwrap();
        assert!(!ups.iter().any(|u| matches!(u, Update::Play(_, Event::Log(l)) if l.contains("güncelleniyor"))), "güncelleme başlamamalı: {ups:?}");
        assert!(
            ups.iter().any(|u| matches!(u, Update::PlayFailed(_, m) if m.starts_with("Dünyalar yedeklenemedi, paket güncellenmedi"))),
            "{ups:?}"
        );
        assert_eq!(std::fs::read(inst.join("saves/Dunya/level.dat")).unwrap(), b"dunya");
    }

    fn world_in(dir: &std::path::Path, folder: &str, name: &str) -> std::path::PathBuf {
        let w = dir.join("instances").join(folder).join("saves").join(name);
        std::fs::create_dir_all(&w).unwrap();
        std::fs::write(w.join("level.dat"), b"v1").unwrap();
        w
    }

    fn backup_worlds(got: &Arc<StdMutex<Vec<Update>>>) -> Vec<vulu_core::backups::WorldInfo> {
        got.lock().unwrap().iter().rev().find_map(|u| if let Update::Backups { worlds, .. } = u { Some(worlds.clone()) } else { None }).unwrap_or_default()
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn backup_restore_delete_commands_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let (w, got) = worker(closed_port(), dir.path());
        let world = world_in(dir.path(), "inst", "Yeni Dünya");
        w.clone().handle(Cmd::BackupWorld { folder: "inst".into(), world: "Yeni Dünya".into() }).await;
        {
            let ups = got.lock().unwrap();
            assert!(ups.iter().any(|u| matches!(u, Update::Job(JobUpdate::Finished))), "{ups:?}");
            assert!(ups.iter().any(|u| matches!(u, Update::BackupMsg { ok: true, text } if text.contains("Yeni Dünya"))), "{ups:?}");
        }
        assert!(w.job.lock().unwrap().is_none(), "iş anahtarı bırakılmalı");
        let worlds = backup_worlds(&got);
        assert_eq!(worlds.len(), 1);
        let file = worlds[0].backups[0].file.clone();
        assert!(file.starts_with("Yeni Dünya-elle-"), "{file}");
        // dünya değişir, geri yüklenir
        std::fs::write(world.join("level.dat"), b"v2").unwrap();
        w.clone().handle(Cmd::RestoreBackup { folder: "inst".into(), world: "Yeni Dünya".into(), file: file.clone() }).await;
        assert_eq!(std::fs::read(world.join("level.dat")).unwrap(), b"v1");
        let worlds = backup_worlds(&got);
        assert_eq!(worlds[0].backups.len(), 2, "elle + geri yükleme öncesi");
        // sil
        w.clone().handle(Cmd::DeleteBackup { folder: "inst".into(), world: "Yeni Dünya".into(), file }).await;
        assert_eq!(backup_worlds(&got)[0].backups.len(), 1);
        // geçersiz ad reddedilir, dosya silinmez
        w.clone().handle(Cmd::DeleteBackup { folder: "inst".into(), world: "Yeni Dünya".into(), file: "../../x.zip".into() }).await;
        assert!(got.lock().unwrap().iter().any(|u| matches!(u, Update::BackupMsg { ok: false, .. })));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn backup_refused_while_game_runs_or_job_busy() {
        let dir = tempfile::tempdir().unwrap();
        let (w, got) = worker(closed_port(), dir.path());
        let world = world_in(dir.path(), "inst", "Dunya");
        w.playing.lock().unwrap().push("inst".into());
        w.clone().handle(Cmd::BackupWorld { folder: "inst".into(), world: "Dunya".into() }).await;
        assert!(!dir.path().join("backups").exists(), "oyun açıkken yedek yazılmaz");
        assert!(got.lock().unwrap().iter().any(|u| matches!(u, Update::BackupMsg { ok: false, .. })));
        w.playing.lock().unwrap().clear();
        *w.job.lock().unwrap() = Some(CancellationToken::new());
        w.clone().handle(Cmd::RestoreBackup { folder: "inst".into(), world: "Dunya".into(), file: "Dunya-elle-20260101-000000.zip".into() }).await;
        assert_eq!(std::fs::read(world.join("level.dat")).unwrap(), b"v1");
        assert!(w.job.lock().unwrap().is_some(), "başka işin anahtarına dokunulmaz");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn cancelled_backup_reports_cancel_and_leaves_no_zip() {
        let dir = tempfile::tempdir().unwrap();
        let (w, got) = worker(closed_port(), dir.path());
        let world = world_in(dir.path(), "inst", "Dunya");
        std::fs::write(world.join("buyuk.mca"), vec![3u8; 8 * 1024 * 1024]).unwrap();
        let w2 = w.clone();
        let h = tokio::spawn(async move { w2.handle(Cmd::BackupWorld { folder: "inst".into(), world: "Dunya".into() }).await });
        // iş anahtarı kaydolunca iptal et
        for _ in 0..200 {
            if let Some(t) = w.job.lock().unwrap().as_ref() {
                t.cancel();
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(1)).await;
        }
        h.await.unwrap();
        let bd = dir.path().join("backups/inst/Dunya");
        let left: Vec<_> = std::fs::read_dir(&bd).map(|r| r.map(|e| e.unwrap().file_name()).collect()).unwrap_or_default();
        let ups = got.lock().unwrap();
        // iptal zamanında yetişmediyse iş tamamlanmış olabilir; yarım dosya hiçbir durumda kalmamalı
        assert!(left.iter().all(|f: &std::ffi::OsString| !f.to_string_lossy().ends_with(".part")), "{left:?}");
        assert!(ups.iter().any(|u| matches!(u, Update::Job(JobUpdate::Cancelled) | Update::Job(JobUpdate::Finished))), "{ups:?}");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn play_refused_while_backup_job_runs() {
        let dir = tempfile::tempdir().unwrap();
        let (w, got) = worker(closed_port(), dir.path());
        *w.user.lock().unwrap() = Some("ali".into());
        world_in(dir.path(), "inst", "Dunya");
        let cancel = w.begin_backup_job("inst").expect("iş başlar");
        w.clone().handle(Cmd::Play { folder: "inst".into(), update: false, join: None }).await;
        assert!(got.lock().unwrap().iter().any(|u| matches!(u, Update::PlayFailed(_, m) if *m == t(Msg::BackupBusyPlay))), "{:?}", got.lock().unwrap());
        assert!(w.playing.lock().unwrap().is_empty(), "oyun işaretlenmemeli");
        // iş bitince tekrar yedek başlayabilir; oyun varken başlayamaz
        w.end_backup_job("inst", &cancel, Ok(String::new())).await;
        assert!(w.begin_backup_job("inst").is_some());
        assert!(w.begin_backup_job("inst").is_none(), "aynı anda tek iş");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn bad_names_do_not_leak_job_slot() {
        let dir = tempfile::tempdir().unwrap();
        let (w, got) = worker(closed_port(), dir.path());
        w.clone().handle(Cmd::BackupWorld { folder: "inst".into(), world: "../x".into() }).await;
        assert!(w.job.lock().unwrap().is_none(), "iş yuvası sızmamalı");
        {
            let ups = got.lock().unwrap();
            assert!(ups.iter().any(|u| matches!(u, Update::BackupMsg { ok: false, .. })), "{ups:?}");
            assert!(ups.iter().any(|u| matches!(u, Update::Job(JobUpdate::Finished))), "arayüz işi kapanmalı: {ups:?}");
        }
        w.clone().handle(Cmd::RestoreBackup { folder: "inst".into(), world: "Dunya".into(), file: "../a.zip".into() }).await;
        assert!(w.job.lock().unwrap().is_none());
        assert!(w.begin_backup_job("inst").is_some(), "sonraki iş başlayabilmeli");
    }

    /// Kanal değişince eski kanalın yarım kalmış denetimi sonucu yazamaz.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn stale_check_result_is_discarded_after_channel_switch() {
        let key = SigningKey::random(&mut rand_core::OsRng);
        let sf = feed_json("1.0.0", b"YENI");
        let ss = sign(&key, sf.as_bytes());
        let bf = feed_json("1.1.0-beta.1", b"YENI");
        let bs = sign(&key, bf.as_bytes());
        let srv = serve(move |_, p| match p {
            "/rs/vulu-linux.json" => Reply::json(&sf),
            "/rs/vulu-linux.json.sig" => Reply::json(&ss),
            "/rs/vulu-linux-beta.json" => {
                std::thread::sleep(std::time::Duration::from_millis(400));
                Reply::json(&bf)
            }
            "/rs/vulu-linux-beta.json.sig" => Reply::json(&bs),
            _ => Reply::status(404, "{}"),
        })
        .await;
        let dir = tempfile::tempdir().unwrap();
        let (w, got) = worker_with(dir.path(), Some(updater(dir.path(), srv.port, &key, "1.0.0")));
        std::fs::create_dir_all(&w.paths.data).unwrap();
        // beta açılır: arka plan denetimi yavaş beta beslemesini bekler
        w.clone().handle(Cmd::SaveSettings(SettingsForm { beta: true, ..SettingsForm::default() })).await;
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        // beta denetimi sürerken kararlıya dönülür
        w.clone().handle(Cmd::SaveSettings(SettingsForm { beta: false, ..SettingsForm::default() })).await;
        w.wait_checks().await;
        assert!(w.found.lock().unwrap().is_none(), "bayat beta sonucu yazılmamalı");
        assert!(!got.lock().unwrap().iter().any(|u| matches!(u, Update::UpdateAvailable { .. })), "{:?}", got.lock().unwrap());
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
            minimize: true,
            notify: false,
            beta: false,
            presence: "online".into(),
            discord: false,
            pack_fx: false,
            quantum: false,
            theme_chosen: false,
            reports: None,
        };
        w.clone().handle(Cmd::SaveSettings(form.clone())).await;
        let v: serde_json::Value = serde_json::from_slice(&std::fs::read(w.paths.settings()).unwrap()).unwrap();
        assert_eq!(v["theme"], "neon");
        assert_eq!(v["uiScale"], 1.25);
        assert_eq!(v["defaultRamGb"], 8);
        assert_eq!(v["javaMode"], "custom");
        assert_eq!(v["onGameStart"], "minimize");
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
        assert!(got.lock().unwrap().iter().any(|u| matches!(u, Update::Install(JobUpdate::Cancelled))));
        job.await.unwrap();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn channel_switch_clears_found_beta() {
        let key = SigningKey::random(&mut rand_core::OsRng);
        let srv = feed_server(&key, "1.0.0", Some("1.1.0-beta.1"), b"YENI", b"YENI").await;
        let dir = tempfile::tempdir().unwrap();
        let (w, got) = worker_with(dir.path(), Some(updater(dir.path(), srv.port, &key, "1.0.0")));
        std::fs::create_dir_all(&w.paths.data).unwrap();
        w.clone().handle(Cmd::SaveSettings(SettingsForm { beta: true, ..SettingsForm::default() })).await;
        w.wait_checks().await;
        w.clone().handle(Cmd::CheckUpdate).await;
        assert!(w.found.lock().unwrap().is_some(), "beta bulundu");
        got.lock().unwrap().clear();
        w.clone().handle(Cmd::SaveSettings(SettingsForm { beta: false, ..SettingsForm::default() })).await;
        w.wait_checks().await;
        assert!(w.found.lock().unwrap().is_none(), "kanal değişince eski bulgu silinir");
        assert!(got.lock().unwrap().iter().any(|u| matches!(u, Update::UpdateCleared)));
        // eski sunudan Güncelle: beta indirilmez
        w.clone().handle(Cmd::ApplyUpdate).await;
        let ups = got.lock().unwrap();
        assert!(!ups.iter().any(|u| matches!(u, Update::UpdateApplied { .. })), "{ups:?}");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn check_with_nothing_newer_clears_found() {
        let key = SigningKey::random(&mut rand_core::OsRng);
        let srv = feed_server(&key, "1.0.0", None, b"YENI", b"YENI").await;
        let dir = tempfile::tempdir().unwrap();
        let (w, got) = worker_with(dir.path(), Some(updater(dir.path(), srv.port, &key, "1.0.0")));
        let l = vulu_update::fetch::latest_in(&w.net, vulu_update::feed::Channel::Stable, w.updater.as_ref().unwrap().feed.as_deref(), &key.verifying_key().to_owned())
            .await.unwrap().unwrap();
        *w.found.lock().unwrap() = Some(l);
        w.clone().handle(Cmd::CheckUpdate).await;
        assert!(w.found.lock().unwrap().is_none());
        assert!(got.lock().unwrap().iter().any(|u| matches!(u, Update::UpdateCleared)));
    }

    // yeni sürüm denemesi bir kabuk betiği çalıştırır: yalnız Unix
    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn successful_swap_sets_swapped_flag() {
        let key = SigningKey::random(&mut rand_core::OsRng);
        let srv = feed_server(&key, "99.0.0", None, b"YENI", b"YENI").await;
        let dir = tempfile::tempdir().unwrap();
        let (w, _) = worker_with(dir.path(), Some(updater(dir.path(), srv.port, &key, "0.1.0")));
        w.clone().handle(Cmd::ApplyUpdate).await;
        assert!(swapped(), "yerine koyma başarılı olunca UpdateApplied'dan önce bayrak kalkar");
    }

    #[tokio::test]
    async fn prism_folder_import_brings_icon_and_warns_about_custom_parts() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("prism/Paket");
        std::fs::create_dir_all(src.join(".minecraft")).unwrap();
        std::fs::write(src.join(".minecraft/options.txt"), "lang:tr_tr\n").unwrap();
        std::fs::write(src.join("instance.cfg"), "name=Paket\niconKey=benim\n").unwrap();
        let parts = r#"{"components":[{"uid":"net.minecraft","version":"1.7.10"},{"uid":"custom.jarmod.1","cachedName":"OptiFine"}]}"#;
        std::fs::write(src.join("mmc-pack.json"), parts).unwrap();
        image::RgbImage::from_pixel(32, 32, image::Rgb([9, 8, 7])).save(src.join("benim.png")).unwrap();
        let (w, got) = worker_with(dir.path(), None);
        let cancel = w.take_install_job().unwrap();
        assert!(w.import_foreign(&src.join("instance.cfg"), &cancel).await);
        let ups = updates(&got);
        let folder = ups.iter().find_map(|u| if let Update::Install(JobUpdate::Done { folder }) = u { Some(folder.clone()) } else { None }).expect("kuruldu");
        assert!(crate::look::own(&w.paths.data, &folder, crate::art::Kind::Icon).is_some());
        assert_eq!(std::fs::read_to_string(w.store().path_of(&folder).join("options.txt")).unwrap(), "lang:tr_tr\n");
        assert!(ups.iter().any(|u| matches!(u, Update::Notice(n) if n.contains("OptiFine"))));
        assert!(w.take_install_job().is_some(), "iş yuvası bırakıldı");
    }

    // --- CurseForge ---

    use crate::state::CfKey;

    fn cf_key(page: u32) -> CfKey {
        CfKey { query: "paket".into(), mc: "1.20.1".into(), loader: "forge".into(), sort: "downloads".into(), page }
    }

    async fn cf_server() -> vulu_net::testsrv::Server {
        serve(|_, path| {
            let ok = |v: serde_json::Value| Reply::json(&v.to_string());
            if path.starts_with("/api/curseforge/search?") {
                assert!(path.contains("index=20") && path.contains("modLoaderType=1") && path.contains("sortField=6"), "{path}");
                ok(serde_json::json!({"data": [{"id": 5, "name": "Paket", "classId": 4471, "summary": "özet", "downloadCount": 12300,
                    "authors": [{"name": "ali"}]}], "pagination": {"totalCount": 41}}))
            } else if path == "/api/curseforge/mods/5" {
                ok(serde_json::json!({"data": {"id": 5, "name": "Paket", "classId": 4471, "summary": "özet", "allowModDistribution": false}}))
            } else if path == "/api/curseforge/mods/5/description" {
                ok(serde_json::json!({"data": "<p>Uzun <b>açıklama</b></p>"}))
            } else if path == "/api/curseforge/mods/5/files?pageSize=50" {
                ok(serde_json::json!({"data": [
                    {"id": 51, "modId": 5, "displayName": "Paket 1.0", "releaseType": 2, "gameVersions": ["Forge", "1.20.1"], "fileDate": "2026-01-01T00:00:00Z"},
                    {"id": 52, "modId": 5, "displayName": "Paket 0.9", "releaseType": 1, "downloadUrl": "https://edge.forgecdn.net/x.zip", "fileDate": "2025-01-01T00:00:00Z"}
                ]}))
            } else {
                Reply::status(401, r#"{"error":"giriş gerekli"}"#)
            }
        })
        .await
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn cf_search_details_and_versions_reach_the_ui() {
        let srv = cf_server().await;
        let dir = tempfile::tempdir().unwrap();
        let (w, got) = worker(srv.port, dir.path());
        w.clone().handle(Cmd::CfSearch { query: "paket".into(), mc: "1.20.1".into(), loader: "forge".into(), sort: "downloads".into(), page: 1 }).await;
        w.clone().handle(Cmd::CfDetails(5)).await;
        // CurseForge instance'ı olmadan sürüm listesi hata verir; olunca dosyalar gelir
        let store = InstanceStore::new(&w.paths.instances());
        let mut m = store.create("Paket", "1.20.1", "forge", Some("47.2.0")).unwrap();
        m.modpack_project_id = Some("curseforge:5".into());
        store.save(&m).unwrap();
        w.clone().handle(Cmd::CfVersions("Paket".into())).await;
        let ups = got.lock().unwrap();
        let Some(Update::CfResults { key, result: Ok((rows, total)) }) = ups.iter().find(|u| matches!(u, Update::CfResults { .. })) else {
            panic!("{ups:?}")
        };
        assert_eq!((key, *total), (&cf_key(1), 41));
        assert_eq!((rows[0].id, rows[0].meta.as_str()), (5, "ali · 12.3K ↓"));
        let Some(Update::CfDetails { id: 5, result: Ok(d) }) = ups.iter().find(|u| matches!(u, Update::CfDetails { .. })) else { panic!("{ups:?}") };
        assert_eq!((d.text.as_str(), d.manual_only, d.sel), ("Uzun açıklama", true, 1), "release olan sürüm seçili gelir");
        assert_eq!((d.files[0].kind, d.files[0].manual_only, d.files[0].mc.as_str()), (1, true, "1.20.1"));
        let Some(Update::CfVersions { folder, result: Ok(v) }) = ups.iter().find(|u| matches!(u, Update::CfVersions { .. })) else { panic!("{ups:?}") };
        assert_eq!((folder.as_str(), v.len()), ("Paket", 2));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn cf_search_failures_show_a_clear_error_instead_of_crashing() {
        let dir = tempfile::tempdir().unwrap();
        let no_filters = || Cmd::CfSearch { query: String::new(), mc: String::new(), loader: String::new(), sort: String::new(), page: 0 };
        let last_error = |g: &StdMutex<Vec<Update>>| match g.lock().unwrap().last().cloned() {
            Some(Update::CfResults { result: Err(e), .. }) | Some(Update::CfDetails { result: Err(e), .. }) => e,
            other => panic!("{other:?}"),
        };
        // oturum yok: sunucu 401 döner
        let srv = cf_server().await;
        let (w, got) = worker(srv.port, dir.path());
        w.clone().handle(Cmd::CfDetails(99)).await;
        assert!(last_error(&got).contains("oturum gerekli"), "{}", last_error(&got));
        // sunucuya hiç ulaşılamıyor
        let (w2, got2) = worker(closed_port(), dir.path());
        w2.clone().handle(no_filters()).await;
        assert_eq!(last_error(&got2), t(Msg::NoNetwork));
        // çevrimdışı mod ağa hiç çıkmaz
        *w.online.lock().unwrap() = false;
        let before = srv.hits();
        w.clone().handle(no_filters()).await;
        assert_eq!(srv.hits(), before);
        assert_eq!(last_error(&got), t(Msg::CfOffline));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn cf_switch_is_refused_while_the_game_runs_or_a_job_is_busy() {
        let dir = tempfile::tempdir().unwrap();
        let (w, got) = worker(closed_port(), dir.path());
        w.playing.lock().unwrap().push("Paket".into());
        w.clone().handle(Cmd::CfSwitch { folder: "Paket".into(), file: 1 }).await;
        assert!(w.job.lock().unwrap().is_none() && !w.backup_busy.load(std::sync::atomic::Ordering::SeqCst));
        w.playing.lock().unwrap().clear();
        *w.job.lock().unwrap() = Some(CancellationToken::new());
        *w.install_job.lock().unwrap() = Some(CancellationToken::new());
        w.clone().handle(Cmd::CfSwitch { folder: "Paket".into(), file: 1 }).await;
        w.clone().handle(Cmd::CfInstall { id: 1, file: None }).await;
        assert!(w.job.lock().unwrap().is_some(), "çalışan işin yuvası bozulmaz");
        let fails: Vec<String> = got
            .lock()
            .unwrap()
            .iter()
            .filter_map(|u| match u {
                Update::Job(JobUpdate::Failed(m)) => Some(m.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(fails, [t(Msg::CfGameRunning)], "meşgulken Failed gönderilmez (çalışan işin şeridi silinirdi)");
        let got = got.lock().unwrap();
        assert!(got.iter().any(|u| matches!(u, Update::Job(JobUpdate::Refused(m)) if *m == t(Msg::BackupBusy))));
        assert!(got.iter().any(|u| matches!(u, Update::Install(JobUpdate::Refused(m)) if *m == t(Msg::BackupBusy))), "ikinci kurulum");
    }

    // --- F5c: kendi instance ve içerik ---

    fn updates(got: &StdMutex<Vec<Update>>) -> Vec<Update> {
        got.lock().unwrap().clone()
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn create_lists_and_creation_reach_the_ui() {
        let srv = serve(|_, path| match path {
            "/manifest" => Reply::json(
                r#"{"latest":{"release":"1.21.1","snapshot":"x"},"versions":[
                {"id":"1.21.1","type":"release","url":"u","sha1":"s","releaseTime":"2024-08-08T00:00:00+00:00"},
                {"id":"25w01a","type":"snapshot","url":"u","sha1":"s","releaseTime":"2025-01-01T00:00:00+00:00"}]}"#,
            ),
            "/fabric/versions/loader/1.21.1" => Reply::json(r#"[{"loader":{"version":"0.16.9","stable":true}}]"#),
            _ => Reply::status(404, r#"{"error":"yok"}"#),
        })
        .await;
        let dir = tempfile::tempdir().unwrap();
        let (w, got) = worker(srv.port, dir.path());
        let b = format!("http://127.0.0.1:{}", srv.port);
        *w.sources.lock().unwrap() = vulu_launch::catalog::Sources {
            manifest: format!("{b}/manifest"),
            fabric_meta: format!("{b}/fabric"),
            ..Default::default()
        };
        w.clone().handle(Cmd::LoadCreateOptions).await;
        w.clone().handle(Cmd::LoaderVersions { loader: "fabric".into(), mc: "1.21.1".into() }).await;
        w.clone().handle(Cmd::CreateInstance { name: "Benim".into(), mc: "1.21.1".into(), loader: "fabric".into(), loader_version: Some("0.16.9".into()) }).await;
        w.clone().handle(Cmd::CreateInstance { name: "benim".into(), mc: "1.21.1".into(), loader: "vanilla".into(), loader_version: None }).await;
        let ups = updates(&got);
        assert!(ups.iter().any(|u| matches!(u, Update::CreateOptions { result: Ok(v) } if v.iter().map(|x| x.id.as_str()).eq(["25w01a", "1.21.1"]))), "{ups:?}");
        assert!(ups.iter().any(|u| matches!(u, Update::LoaderVersions { result: Ok(v), .. } if v == &["0.16.9"])));
        assert!(ups.iter().any(|u| matches!(u, Update::Created { folder } if folder == "Benim")));
        assert!(ups.iter().any(|u| matches!(u, Update::CreateFailed(e) if e.contains("zaten var"))), "çakışan ad");
        assert_eq!(w.store().list().len(), 1, "çakışan ad yarım instance bırakmaz");
        // ağ yokken liste: açık hata
        let (w2, got2) = worker(closed_port(), dir.path());
        w2.sources.lock().unwrap().manifest = format!("http://127.0.0.1:{}/manifest", closed_port());
        w2.clone().handle(Cmd::LoadCreateOptions).await;
        assert!(matches!(updates(&got2).last(), Some(Update::CreateOptions { result: Err(e) }) if *e == t(Msg::NoNetwork)));
    }

    fn put(w: &Worker, folder: &str, rel: &str, body: &[u8]) {
        let p = w.store().path_of(folder).join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, body).unwrap();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn content_commands_list_toggle_remove_and_respect_the_game() {
        let dir = tempfile::tempdir().unwrap();
        let (w, got) = worker(closed_port(), dir.path());
        let m = w.store().create("Deneme", "1.21.1", "fabric", Some("0.16.9")).unwrap();
        put(&w, &m.folder, "mods/a.jar", b"a");
        w.clone().handle(Cmd::LoadContent(m.folder.clone())).await;
        let rows = match updates(&got).last() {
            Some(Update::Content { result: Ok(r), .. }) => r.clone(),
            other => panic!("{other:?}"),
        };
        assert_eq!((rows.len(), rows[0].file.as_str(), rows[0].enabled), (1, "mods/a.jar", true));
        let off = Cmd::SetContentEnabled { folder: m.folder.clone(), kind: ContentKind::Mod, file: "mods/a.jar".into(), on: false };
        w.clone().handle(off.clone()).await;
        assert!(w.store().path_of(&m.folder).join("mods/a.jar.disabled").exists());
        assert!(matches!(updates(&got).last(), Some(Update::Content { result: Ok(r), .. }) if !r[0].enabled));
        // oyun o instance'ta açıkken değişiklik yok
        w.playing.lock().unwrap().push(m.folder.clone());
        w.clone().handle(Cmd::RemoveContent { folder: m.folder.clone(), kind: ContentKind::Mod, files: vec!["mods/a.jar".into()] }).await;
        assert!(matches!(updates(&got).last(), Some(Update::ContentMsg { ok: false, text }) if *text == t(Msg::ContentGameRunning)));
        assert!(w.store().path_of(&m.folder).join("mods/a.jar.disabled").exists());
        w.playing.lock().unwrap().clear();
        // başka iş sürerken de yok
        *w.job.lock().unwrap() = Some(CancellationToken::new());
        w.clone().handle(Cmd::RemoveContent { folder: m.folder.clone(), kind: ContentKind::Mod, files: vec!["mods/a.jar".into()] }).await;
        assert!(matches!(updates(&got).last(), Some(Update::ContentMsg { ok: false, text }) if *text == t(Msg::BackupBusy)));
        *w.job.lock().unwrap() = None;
        w.clone().handle(Cmd::RemoveContent { folder: m.folder.clone(), kind: ContentKind::Mod, files: vec!["mods/a.jar".into()] }).await;
        assert!(!w.store().path_of(&m.folder).join("mods/a.jar.disabled").exists());
        // kilitli içerik core'da da silinmez: hata kullanıcıya gider
        let mut meta = w.store().get(&m.folder).unwrap();
        meta.shared_pack_id = Some("p".into());
        w.store().save(&meta).unwrap();
        put(&w, &m.folder, "mods/p.jar", b"p");
        w.clone().handle(Cmd::RemoveContent { folder: m.folder.clone(), kind: ContentKind::Mod, files: vec!["mods/p.jar".into()] }).await;
        assert!(matches!(updates(&got).iter().rev().find(|u| matches!(u, Update::ContentMsg { .. })), Some(Update::ContentMsg { ok: false, .. })));
        assert!(w.store().path_of(&m.folder).join("mods/p.jar").exists());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn content_change_holds_the_job_slot_while_it_runs() {
        let dir = tempfile::tempdir().unwrap();
        let (w, _got) = worker(closed_port(), dir.path());
        let m = w.store().create("Deneme", "1.21.1", "vanilla", None).unwrap();
        let (w2, seen) = (w.clone(), Arc::new(std::sync::atomic::AtomicBool::new(false)));
        let seen2 = seen.clone();
        w.content_change(&m.folder, move |_, _| {
            // işlem sürerken yuva dolu: Oyna / başka iş araya giremez
            let held = w2.job.lock().unwrap().is_some() && w2.backup_busy.load(std::sync::atomic::Ordering::SeqCst);
            seen2.store(held, std::sync::atomic::Ordering::SeqCst);
            Ok(())
        })
        .await;
        assert!(seen.load(std::sync::atomic::Ordering::SeqCst), "işlem sürerken iş yuvası alınmamış");
        assert!(w.job.lock().unwrap().is_none(), "yuva bırakılmalı");
        assert!(!w.backup_busy.load(std::sync::atomic::Ordering::SeqCst));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn cf_content_install_search_and_refusals() {
        let srv = serve_body_cf().await;
        let dir = tempfile::tempdir().unwrap();
        let (w, got) = worker(srv.port, dir.path());
        let m = w.store().create("Deneme", "1.21.1", "fabric", Some("0.16.9")).unwrap();
        w.clone().handle(Cmd::CfContentSearch { folder: m.folder.clone(), kind: ContentKind::Mod, query: "x".into(), sort: "downloads".into(), page: 0 }).await;
        assert!(matches!(updates(&got).last(), Some(Update::CfContentResults { result: Ok((rows, 1)), .. }) if rows[0].id == 10));
        {
            let seen = srv.seen.lock().unwrap();
            let p = &seen[0].path;
            assert!(p.contains("classId=6&") && p.contains("gameVersion=1.21.1") && p.contains("modLoaderType=4") && p.contains("searchFilter=x"), "{p}");
        }
        // oyun açıkken ve iş sürerken kurulum reddedilir, yuva bozulmaz
        w.playing.lock().unwrap().push(m.folder.clone());
        w.clone().handle(Cmd::CfInstallContent { folder: m.folder.clone(), id: 10, file: None }).await;
        assert!(w.job.lock().unwrap().is_none() && !w.backup_busy.load(std::sync::atomic::Ordering::SeqCst));
        assert!(matches!(updates(&got).last(), Some(Update::Job(JobUpdate::Failed(msg))) if *msg == t(Msg::ContentGameRunning)));
        w.playing.lock().unwrap().clear();
        // izinsiz dosya: elle-indir listesine, iş yuvası bırakılır
        w.clone().handle(Cmd::CfInstallContent { folder: m.folder.clone(), id: 10, file: None }).await;
        assert!(w.job.lock().unwrap().is_none() && !w.backup_busy.load(std::sync::atomic::Ordering::SeqCst));
        let ups = updates(&got);
        assert!(ups.iter().any(|u| matches!(u, Update::ContentInstalled { manual: 1, .. })), "{ups:?}");
        assert_eq!(w.store().get(&m.folder).unwrap().pending_manual.len(), 1);
        assert!(ups.iter().any(|u| matches!(u, Update::Instances(v) if v[0].pending_manual.len() == 1)));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn update_needing_manual_download_is_not_marked_done() {
        let srv = serve_body_cf().await;
        let dir = tempfile::tempdir().unwrap();
        let (w, got) = worker(srv.port, dir.path());
        let m = w.store().create("Deneme", "1.21.1", "fabric", Some("0.16.9")).unwrap();
        let mods = dir.path().join("instances").join(&m.folder).join("mods");
        std::fs::create_dir_all(&mods).unwrap();
        std::fs::write(mods.join("eski.jar"), b"eski").unwrap();
        let mut meta = w.store().get(&m.folder).unwrap();
        meta.content.push(vulu_core::instances::InstalledContent {
            source: Some("curseforge".into()),
            project_id: "10".into(),
            version_id: "99".into(),
            title: "Mod".into(),
            file: "mods/eski.jar".into(),
            ..Default::default()
        });
        w.store().save(&meta).unwrap();
        w.clone().handle(Cmd::UpdateMods { folder: m.folder.clone(), items: vec![(10, 100)] }).await;
        let ups = updates(&got);
        assert!(ups.iter().any(|u| matches!(u, Update::ModsChanged { done } if done.is_empty())), "{ups:?}");
        assert!(ups.iter().any(|u| matches!(u, Update::ContentInstalled { manual: 1, text } if text.contains(&t(Msg::ContentUpdateManual).replace("{}", "1")))), "{ups:?}");
    }

    fn put_jar(dir: &std::path::Path, folder: &str, name: &str, json: &str) {
        use std::io::Write;
        let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        w.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default()).unwrap();
        w.write_all(json.as_bytes()).unwrap();
        let bytes = w.finish().unwrap().into_inner();
        let mods = dir.join("instances").join(folder).join("mods");
        std::fs::create_dir_all(&mods).unwrap();
        std::fs::write(mods.join(name), bytes).unwrap();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn play_with_missing_dependency_warns_instead_of_launching() {
        let dir = tempfile::tempdir().unwrap();
        let (w, got) = worker(closed_port(), dir.path());
        *w.user.lock().unwrap() = Some("ali".into());
        let m = w.store().create("Deneme", "1.21.1", "fabric", Some("0.16.9")).unwrap();
        put_jar(dir.path(), &m.folder, "a.jar", r#"{"id":"a","name":"A","depends":{"yacl":"*","minecraft":"1.21"}}"#);
        w.clone().handle(Cmd::Play { folder: m.folder.clone(), update: false, join: None }).await;
        let ups = updates(&got);
        assert!(ups.iter().any(|u| matches!(u, Update::MissingDeps { items, .. } if items == &[("yacl".to_string(), vec!["A".to_string()])])), "{ups:?}");
        assert!(!ups.iter().any(|u| matches!(u, Update::PlayFailed(..))), "uyarı hata değil");
        assert!(w.playing.lock().unwrap().is_empty());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn install_missing_reports_unresolved_and_refuses_while_game_runs() {
        let srv = serve_body_cf().await;
        let dir = tempfile::tempdir().unwrap();
        let (w, got) = worker(srv.port, dir.path());
        let m = w.store().create("Deneme", "1.21.1", "fabric", Some("0.16.9")).unwrap();
        put_jar(dir.path(), &m.folder, "a.jar", r#"{"id":"a","name":"A","depends":{"zzz":"*"}}"#);
        w.playing.lock().unwrap().push(m.folder.clone());
        w.clone().handle(Cmd::InstallMissing { folder: m.folder.clone(), ids: vec!["zzz".into()] }).await;
        assert!(matches!(updates(&got).last(), Some(Update::CareDone { ok: false, text, .. }) if *text == t(Msg::ContentGameRunning)));
        w.playing.lock().unwrap().clear();
        w.clone().handle(Cmd::InstallMissing { folder: m.folder.clone(), ids: vec!["zzz".into()] }).await;
        let ups = updates(&got);
        let Some(Update::CareDone { ok, text, remaining }) = ups.iter().rev().find(|u| matches!(u, Update::CareDone { .. })) else { panic!("{ups:?}") };
        assert!(!ok && text.contains("zzz") && remaining == &["zzz".to_string()], "{text} {remaining:?}");
        assert!(w.job.lock().unwrap().is_none(), "yuva bırakılmalı");
        // bulunan proje kurulur (burada izinsiz dosya: elle-indir listesine girer)
        w.clone().handle(Cmd::InstallMissing { folder: m.folder.clone(), ids: vec!["mod".into()] }).await;
        assert_eq!(w.store().get(&m.folder).unwrap().pending_manual.len(), 1);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn verify_refuses_while_game_runs_and_clean_instance_reports_zero() {
        let dir = tempfile::tempdir().unwrap();
        let (w, got) = worker(closed_port(), dir.path());
        let m = w.store().create("Deneme", "1.21.1", "fabric", Some("0.16.9")).unwrap();
        w.playing.lock().unwrap().push(m.folder.clone());
        w.clone().handle(Cmd::VerifyInstance(m.folder.clone())).await;
        assert!(matches!(updates(&got).last(), Some(Update::VerifyDone(Err(e))) if *e == t(Msg::ContentGameRunning)));
        w.playing.lock().unwrap().clear();
        w.clone().handle(Cmd::VerifyInstance(m.folder.clone())).await;
        assert!(matches!(updates(&got).last(), Some(Update::VerifyDone(Ok(r))) if r.checked == 0));
        assert!(w.job.lock().unwrap().is_none(), "yuva bırakılmalı");
    }

    async fn serve_body_cf() -> vulu_net::testsrv::Server {
        vulu_net::testsrv::serve_body(|_, path, _| {
            let ok = |v: serde_json::Value| Reply::json(&v.to_string());
            if path.starts_with("/api/curseforge/search?") {
                ok(serde_json::json!({"data": [{"id": 10, "name": "Mod", "classId": 6}], "pagination": {"totalCount": 1}}))
            } else if path == "/api/curseforge/mods" {
                ok(serde_json::json!({"data": [{"id": 10, "name": "Mod", "slug": "mod", "classId": 6}]}))
            } else if path.starts_with("/api/curseforge/mods/10/files?") {
                ok(serde_json::json!({"data": [{"id": 100, "modId": 10, "displayName": "Mod 1", "fileName": "mod.jar", "downloadUrl": null,
                    "releaseType": 1, "fileDate": "2026-01-01T00:00:00Z", "gameVersions": ["1.21.1", "Fabric"]}]}))
            } else {
                Reply::status(404, r#"{"error":"yok"}"#)
            }
        })
        .await
    }

    #[tokio::test]
    async fn presence_follows_setting_and_game_state() {
        let srv = vulu_net::testsrv::serve(|_, _| vulu_net::testsrv::Reply::json(r#"{"ok":true}"#)).await;
        let dir = tempfile::tempdir().unwrap();
        let (w, _) = worker(srv.port, dir.path());
        let mut hidden = false;
        w.presence_tick(&mut hidden).await;
        assert_eq!(srv.hits(), 0, "giriş yokken bildirim yok");
        *w.user.lock().unwrap() = Some("ben".into());
        w.presence_tick(&mut hidden).await;
        w.set_playing("smp", Some(PresenceBody { state: "playing".into(), instance: Some("SMP".into()), server: Some("oyun.vulu".into()), ..Default::default() }));
        w.presence_tick(&mut hidden).await;
        std::fs::create_dir_all(&w.paths.data).unwrap();
        std::fs::write(w.paths.settings(), r#"{"presenceMode":"online"}"#).unwrap();
        w.presence_tick(&mut hidden).await;
        std::fs::write(w.paths.settings(), r#"{"presenceMode":"hidden"}"#).unwrap();
        w.presence_tick(&mut hidden).await;
        w.presence_tick(&mut hidden).await;
        let seen = srv.seen.lock().unwrap().clone();
        let bodies: Vec<(String, String)> = seen.iter().map(|s| (s.method.clone(), s.body.clone())).collect();
        assert_eq!(bodies.len(), 4, "gizli modda silme bir kez: {bodies:?}");
        assert_eq!(bodies[0].1, r#"{"state":"launcher"}"#);
        assert_eq!(bodies[1].1, r#"{"state":"playing","instance":"SMP","server":"oyun.vulu"}"#);
        assert_eq!(bodies[2].1, r#"{"state":"online"}"#);
        assert_eq!(bodies[3].0, "DELETE");
    }

    #[tokio::test]
    async fn presence_returns_to_the_other_open_game() {
        let dir = tempfile::tempdir().unwrap();
        let (w, _) = worker(1, dir.path());
        let body = |n: &str| Some(PresenceBody { state: "playing".into(), instance: Some(n.into()), ..Default::default() });
        let shown = || w.presence_body().unwrap().instance;
        w.set_playing("a", body("A"));
        w.set_playing("b", body("B"));
        assert_eq!(shown().as_deref(), Some("B"));
        w.set_playing("b", None);
        assert_eq!(shown().as_deref(), Some("A"));
        w.set_playing("a", None);
        assert_eq!(w.presence_body().unwrap().state, "launcher");
    }

    #[tokio::test]
    async fn servers_list_then_status_per_server() {
        let srv = vulu_net::testsrv::serve(|_, _| {
            vulu_net::testsrv::Reply::json(
                r#"[{"id":"65a1b2c3d4e5f60718293a4b","name":"Kapalı","address":"127.0.0.1:1","description":"","packId":null,"mcVersion":"","chat":false}]"#,
            )
        })
        .await;
        let dir = tempfile::tempdir().unwrap();
        let (w, got) = worker(srv.port, dir.path());
        w.clone().handle(Cmd::LoadServers).await;
        for _ in 0..100 {
            if updates(&got).len() >= 2 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        let u = updates(&got);
        assert!(matches!(&u[0], Update::Community(CommunityUpdate::Servers(Ok(l))) if l.len() == 1));
        assert!(matches!(&u[1], Update::Community(CommunityUpdate::Status { result: Err(_), .. })));
    }

    #[tokio::test]
    async fn logout_delete_is_the_last_presence_request() {
        let srv = vulu_net::testsrv::serve(|_, _| vulu_net::testsrv::Reply::json(r#"{"ok":true}"#)).await;
        let dir = tempfile::tempdir().unwrap();
        let (w, _) = worker(srv.port, dir.path());
        *w.user.lock().unwrap() = Some("ben".into());
        let mut hidden = false;
        w.presence_tick(&mut hidden).await;
        // Cmd::Logout'un durum kısmı (keyring'e dokunan auth().logout testte çağrılmaz)
        w.leave_presence().await;
        w.presence_tick(&mut hidden).await;
        let seen = srv.seen.lock().unwrap().clone();
        let presence: Vec<&str> = seen.iter().filter(|s| s.path.ends_with("/me/presence")).map(|s| s.method.as_str()).collect();
        assert_eq!(presence, ["POST", "DELETE"]);
    }

    #[tokio::test]
    async fn radio_songs_list_and_bad_song_fails_cleanly() {
        let srv = vulu_net::testsrv::serve(|_, path| match path {
            "/api/radio/songs" => vulu_net::testsrv::Reply::json(
                r#"{"songs":[{"id":"65a1b2c3d4e5f60718293a4b","title":"Şarkı","artist":"vulu","size":3,"contentType":"audio/mpeg"},{"id":"../x","title":"kötü"}],"usedBytes":3,"capBytes":10,"ready":true}"#,
            ),
            _ => vulu_net::testsrv::Reply::status(404, r#"{"error":"Şarkı bulunamadı."}"#),
        })
        .await;
        let dir = tempfile::tempdir().unwrap();
        let (w, ups) = worker(srv.port, dir.path());
        w.clone().handle(Cmd::RadioStations(vulu_radio::stations::VULU.into())).await;
        let list = ups.lock().unwrap().iter().find_map(|u| match u {
            Update::Radio(RadioUpdate::Stations { result: Ok(l), .. }) => Some(l.clone()),
            _ => None,
        });
        let list = list.expect("liste geldi");
        assert_eq!(list.len(), 1, "geçersiz kimlik atılır");
        assert!(list[0].is_song());
        // dosya yok (404): çalar açılmadan hata olarak döner
        w.clone().handle(Cmd::RadioPlay { run: 7, station: list[0].clone(), genre: "vulu".into() }).await;
        assert!(ups.lock().unwrap().iter().any(|u| matches!(u, Update::Radio(RadioUpdate::Player(vulu_radio::player::Event::Failed(7, _))))));
        assert!(w.radio.get().is_none(), "ses aygıtı açılmadı");
        // durdurulduktan sonra biten eski istek ne çalar ne hata gösterir
        w.clone().handle(Cmd::RadioStop(9)).await;
        ups.lock().unwrap().clear();
        w.clone().handle(Cmd::RadioPlay { run: 8, station: list[0].clone(), genre: "vulu".into() }).await;
        assert!(!ups.lock().unwrap().iter().any(|u| matches!(u, Update::Radio(_))));
        let st = UiState::load(&w.paths.ui_state());
        assert_eq!((st.radio_genre.as_deref(), st.radio_station.as_deref()), (Some("vulu"), Some("65a1b2c3d4e5f60718293a4b")));
    }
}
