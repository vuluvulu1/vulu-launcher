//! Rust tarafında üretilen arayüz metinleri (TR kaynak, EN çeviri). Slint metinleri `@tr()` + `lang/` ile çevrilir.

use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    Tr,
    En,
}

impl Lang {
    /// Ayardaki kod ("en" dışındaki her şey Türkçe).
    pub fn from_code(code: &str) -> Self {
        if code == "en" { Lang::En } else { Lang::Tr }
    }

    /// Kurulum/kaldırma penceresinin dil kodu: ayarda seçilmişse o, yoksa sistem dili ("en-US" → "en").
    pub fn window_code(saved: Option<&str>, locale: Option<&str>) -> &'static str {
        let code = saved.or_else(|| locale.map(|l| l.split(['-', '_', '@', '.']).next().unwrap_or(l)));
        if code == Some("en") { "en" } else { "tr" }
    }
}

static LANG: AtomicU8 = AtomicU8::new(0);

/// Geçerli dil (arayüz ve işçi iş parçacıkları paylaşır).
pub fn set_lang(l: Lang) {
    LANG.store(l as u8, Ordering::Relaxed);
}

pub fn lang() -> Lang {
    if LANG.load(Ordering::Relaxed) == Lang::En as u8 { Lang::En } else { Lang::Tr }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Msg {
    Play,
    StagePack,
    StageJava,
    StageLoader,
    StageFiles,
    StageSkins,
    StageStarting,
    BootUsual,
    BootFor,
    ChangeAdded,
    ChangeUpdated,
    ChangeRemoved,
    ChangeLoader,
    ChangeGameOnly,
    ChangeFilesOnly,
    InGame,
    Retry,
    OfflineBlocked,
    PasswordEmpty,
    PasswordMismatch,
    PasswordChanged,
    SkinUploaded,
    SkinReset,
    PickSkin,
    PickJava,
    FileUnreadable,
    PacksFailed,
    UpdateFailed,
    /// "129 içerik"
    ContentCount,
    SessionExpired,
    NoNetwork,
    Ownership,
    TrayShow,
    TrayQuit,
    PickInstallDir,
    IssueNotWritable,
    IssueNeedsAdmin,
    IssueLowSpace,
    IssueNotEmpty,
    IssueSynced,
    IssueNetwork,
    IssueNonAscii,
    IssueSpaces,
    IssueLongPath,
    InstallFailed,
    UninstallFailed,
    CloseLauncherFirst,
    GameAlreadyOpen,
    PackFilesMissingOffline,
    CopyGameRunning,
    Copying,
    CopyFailed,
    InfoLoader,
    InfoNone,
    InfoJavaLater,
    InfoJvm,
    InfoSource,
    InfoOwnPack,
    InfoPackVersion,
    InfoMemory,
    InfoMemoryGeneral,
    InfoMods,
    InfoModsOff,
    InfoResourcePacks,
    InfoShaders,
    InfoWorlds,
    InfoDisk,
    BoxDurSec,
    BoxDurMin,
    BoxDurHour,
    BoxNoBackup,
    BoxLastBackup,
    BoxRunResult,
    BoxRunOk,
    BoxRunBad,
    BoxRunCode,
    BoxRunWhen,
    BoxRunTook,
    BoxRunIssues,
    BoxTimeTotal,
    BoxTimeSessions,
    BoxTimeLast,
    FactMods,
    FactWorlds,
    FactTimeMin,
    FactTimeHourMin,
    FactTimeHour,
    FactPlayedToday,
    FactPlayedYesterday,
    FactPlayedDays,
    TakeoverDone,
    TakeoverWaiting,
    TakeoverPartial,
    DeleteGameRunning,
    UpdateAvailable,
    UpdateWaiting,
    UpdateDownloading,
    UpdateFailedBanner,
    RolledBackNotice,
    UpdatedNotice,
    UpdateUpToDate,
    UpdateChecking,
    UpdateCheckFailed,
    UpdateSigMissing,
    UpdateSigBad,
    UpdateSelfTestFailed,
    UpdateBlocked,
    IssueNotAbsolute,
    /// "{} yedekleniyor" (dünya adı)
    BackingUp,
    BackupFailedUpdate,
    /// "{} geri yükleniyor"
    Restoring,
    /// "{} yedeklendi"
    BackupDone,
    /// "{} geri yüklendi"
    RestoreDone,
    BackupGameRunning,
    BackupBusy,
    BackupBadName,
    BackupBusyPlay,
    BackupKindManual,
    BackupKindAuto,
    BackupKindPre,
    CfOffline,
    CfGameRunning,
    PickModpack,
    /// Paketin kurulamayan özel parçaları.
    ImportParts,
    CfSearching,
    CfNoResults,
    /// "{} sonuç · sayfa {}/{}"
    CfCount,
    CfLoading,
    CfNoVersions,
    CfManualNote,
    ContentGameRunning,
    ModsNeed,
    NoteInstalled,
    NoteNotInstalled,
    DropModpack,
    DropContent,
    DropSkin,
    DropSkinHere,
    DropNoPack,
    DropSharedPack,
    DropZipTab,
    DropUnknown,
    CrashHeading,
    CrashOpenConsole,
    MissingHeading,
    MissingPlayAnyway,
    MissingRequiredBy,
    CareInstalling,
    CareInstalled,
    CareNotFound,
    PickContent,
    ContentAdded,
    ContentInstalled,
    ContentNothing,
    VerifyDone,
    ContentUpdatesFound,
    ContentUpToDate,
    ContentUpdated,
    ContentUpdateManual,
    ContentRolledBack,
    CreateNameRequired,
    CreateNeedMc,
    CreateNeedLoaderVersion,
    CreateNoList,
    CreateLoaderMissing,
    ContentFromPack,
    PresenceLauncher,
    PresenceOnline,
    PresenceOffline,
    CommunityOffline,
    ServersOffline,
    FriendRequest,
    FriendRequestFrom,
    FriendSelf,
    FriendAlready,
    FriendPending,
    FriendNow,
    FriendSent,
    FriendWantsYou,
    FriendWaiting,
    ServerDown,
    JoinNeedPack,
    JoinNoInstance,
    JoinBusy,
    ChatTooLong,
    DmUnreadable,
    DmImage,
    DmCard,
    DmNoKey,
    DmWrongPassword,
    DmTooLong,
    DmKeyFailed,
    DmNotReady,
    DmKeyChangedNote,
    ChatJoined,
    ChatLeft,
    ShareOffline,
    JoinBadAddress,
    JoinNoVersion,
    DiscordMenu,
    DiscordOnServer,
    DiscordDownload,
    ShortcutMade,
    ShortcutFailed,
    StorageNothing,
    StorageUnused,
    StorageMeasuring,
    StorageUsage,
    StorageBusy,
    StorageFreed,
    ContentNoMatch,
    CrashModOff,
    RamTooMuch,
    SecondGame,
    SecondGameTight,
    EditGameRunning,
    EditSaved,
    PickPicture,
    LookTooSmall,
    LookTooBig,
    LookUnreadable,
    ShortcutNoInstance,
    ManualWaiting,
    ManualPlaced,
    Radio,
    RadioOffline,
    RadioNoSongs,
    RadioNoStations,
    RadioStreamEnded,
    RadioConnecting,
    RadioGenreGame,
    RadioGenreTurkPop,
    RadioGenreElectronic,
}

#[cfg(test)]
pub const ALL: &[Msg] = &[
    Msg::Play,
    Msg::StagePack,
    Msg::StageJava,
    Msg::StageLoader,
    Msg::StageFiles,
    Msg::StageSkins,
    Msg::StageStarting,
    Msg::BootUsual,
    Msg::BootFor,
    Msg::ChangeAdded,
    Msg::ChangeUpdated,
    Msg::ChangeRemoved,
    Msg::ChangeLoader,
    Msg::ChangeGameOnly,
    Msg::ChangeFilesOnly,
    Msg::InGame,
    Msg::Retry,
    Msg::OfflineBlocked,
    Msg::PasswordEmpty,
    Msg::PasswordMismatch,
    Msg::PasswordChanged,
    Msg::SkinUploaded,
    Msg::SkinReset,
    Msg::PickSkin,
    Msg::PickJava,
    Msg::FileUnreadable,
    Msg::PacksFailed,
    Msg::UpdateFailed,
    Msg::ContentCount,
    Msg::SessionExpired,
    Msg::NoNetwork,
    Msg::Ownership,
    Msg::TrayShow,
    Msg::TrayQuit,
    Msg::PickInstallDir,
    Msg::IssueNotWritable,
    Msg::IssueNeedsAdmin,
    Msg::IssueLowSpace,
    Msg::IssueNotEmpty,
    Msg::IssueSynced,
    Msg::IssueNetwork,
    Msg::IssueNonAscii,
    Msg::IssueSpaces,
    Msg::IssueLongPath,
    Msg::InstallFailed,
    Msg::UninstallFailed,
    Msg::CloseLauncherFirst,
    Msg::GameAlreadyOpen,
    Msg::PackFilesMissingOffline,
    Msg::CopyGameRunning,
    Msg::Copying,
    Msg::CopyFailed,
    Msg::InfoLoader,
    Msg::InfoNone,
    Msg::InfoJavaLater,
    Msg::InfoJvm,
    Msg::InfoSource,
    Msg::InfoOwnPack,
    Msg::InfoPackVersion,
    Msg::InfoMemory,
    Msg::InfoMemoryGeneral,
    Msg::InfoMods,
    Msg::InfoModsOff,
    Msg::InfoResourcePacks,
    Msg::InfoShaders,
    Msg::InfoWorlds,
    Msg::InfoDisk,
    Msg::BoxDurSec,
    Msg::BoxDurMin,
    Msg::BoxDurHour,
    Msg::BoxNoBackup,
    Msg::BoxLastBackup,
    Msg::BoxRunResult,
    Msg::BoxRunOk,
    Msg::BoxRunBad,
    Msg::BoxRunCode,
    Msg::BoxRunWhen,
    Msg::BoxRunTook,
    Msg::BoxRunIssues,
    Msg::BoxTimeTotal,
    Msg::BoxTimeSessions,
    Msg::BoxTimeLast,
    Msg::FactMods,
    Msg::FactWorlds,
    Msg::FactTimeMin,
    Msg::FactTimeHourMin,
    Msg::FactTimeHour,
    Msg::FactPlayedToday,
    Msg::FactPlayedYesterday,
    Msg::FactPlayedDays,
    Msg::TakeoverDone,
    Msg::TakeoverWaiting,
    Msg::TakeoverPartial,
    Msg::DeleteGameRunning,
    Msg::UpdateAvailable,
    Msg::UpdateWaiting,
    Msg::UpdateDownloading,
    Msg::UpdateFailedBanner,
    Msg::RolledBackNotice,
    Msg::UpdatedNotice,
    Msg::UpdateUpToDate,
    Msg::UpdateChecking,
    Msg::UpdateCheckFailed,
    Msg::UpdateSigMissing,
    Msg::UpdateSigBad,
    Msg::UpdateSelfTestFailed,
    Msg::UpdateBlocked,
    Msg::IssueNotAbsolute,
    Msg::BackingUp,
    Msg::BackupFailedUpdate,
    Msg::Restoring,
    Msg::BackupDone,
    Msg::RestoreDone,
    Msg::BackupGameRunning,
    Msg::BackupBusy,
    Msg::BackupBadName,
    Msg::BackupBusyPlay,
    Msg::BackupKindManual,
    Msg::BackupKindAuto,
    Msg::BackupKindPre,
    Msg::CfOffline,
    Msg::CfGameRunning,
    Msg::PickModpack,
    Msg::ImportParts,
    Msg::CfSearching,
    Msg::CfNoResults,
    Msg::CfCount,
    Msg::CfLoading,
    Msg::CfNoVersions,
    Msg::CfManualNote,
    Msg::ContentGameRunning,
    Msg::ModsNeed,
    Msg::NoteInstalled,
    Msg::NoteNotInstalled,
    Msg::DropModpack,
    Msg::DropContent,
    Msg::DropSkin,
    Msg::DropSkinHere,
    Msg::DropNoPack,
    Msg::DropSharedPack,
    Msg::DropZipTab,
    Msg::DropUnknown,
    Msg::CrashHeading,
    Msg::CrashOpenConsole,
    Msg::MissingHeading,
    Msg::MissingPlayAnyway,
    Msg::MissingRequiredBy,
    Msg::CareInstalling,
    Msg::CareInstalled,
    Msg::CareNotFound,
    Msg::PickContent,
    Msg::ContentAdded,
    Msg::ContentInstalled,
    Msg::ContentNothing,
    Msg::VerifyDone,
    Msg::ContentUpdatesFound,
    Msg::ContentUpToDate,
    Msg::ContentUpdated,
    Msg::ContentUpdateManual,
    Msg::ContentRolledBack,
    Msg::CreateNameRequired,
    Msg::CreateNeedMc,
    Msg::CreateNeedLoaderVersion,
    Msg::CreateNoList,
    Msg::CreateLoaderMissing,
    Msg::ContentFromPack,
    Msg::PresenceLauncher,
    Msg::PresenceOnline,
    Msg::PresenceOffline,
    Msg::CommunityOffline,
    Msg::ServersOffline,
    Msg::FriendRequest,
    Msg::FriendRequestFrom,
    Msg::FriendSelf,
    Msg::FriendAlready,
    Msg::FriendPending,
    Msg::FriendNow,
    Msg::FriendSent,
    Msg::FriendWantsYou,
    Msg::FriendWaiting,
    Msg::ServerDown,
    Msg::JoinNeedPack,
    Msg::JoinNoInstance,
    Msg::JoinBusy,
    Msg::ChatTooLong,
    Msg::DmUnreadable,
    Msg::DmImage,
    Msg::DmCard,
    Msg::DmNoKey,
    Msg::DmWrongPassword,
    Msg::DmTooLong,
    Msg::DmKeyFailed,
    Msg::DmNotReady,
    Msg::DmKeyChangedNote,
    Msg::ChatJoined,
    Msg::ChatLeft,
    Msg::ShareOffline,
    Msg::JoinBadAddress,
    Msg::JoinNoVersion,
    Msg::DiscordMenu,
    Msg::DiscordOnServer,
    Msg::DiscordDownload,
    Msg::ShortcutMade,
    Msg::ShortcutFailed,
    Msg::StorageNothing,
    Msg::StorageUnused,
    Msg::StorageMeasuring,
    Msg::StorageUsage,
    Msg::StorageBusy,
    Msg::StorageFreed,
    Msg::ContentNoMatch,
    Msg::CrashModOff,
    Msg::RamTooMuch,
    Msg::SecondGame,
    Msg::SecondGameTight,
    Msg::EditGameRunning,
    Msg::EditSaved,
    Msg::PickPicture,
    Msg::LookTooSmall,
    Msg::LookTooBig,
    Msg::LookUnreadable,
    Msg::ShortcutNoInstance,
    Msg::ManualWaiting,
    Msg::ManualPlaced,
    Msg::Radio,
    Msg::RadioOffline,
    Msg::RadioNoSongs,
    Msg::RadioNoStations,
    Msg::RadioStreamEnded,
    Msg::RadioConnecting,
    Msg::RadioGenreGame,
    Msg::RadioGenreTurkPop,
    Msg::RadioGenreElectronic,
];

pub fn text(key: Msg, lang: Lang) -> &'static str {
    let (tr, en) = match key {
        Msg::Play => ("OYNA", "PLAY"),
        Msg::StagePack => ("Paket güncelleniyor", "Updating the pack"),
        Msg::StageJava => ("Java hazırlanıyor", "Preparing Java"),
        Msg::StageLoader => ("Mod yükleyici hazırlanıyor", "Preparing mod loader"),
        Msg::StageFiles => ("Dosyalar denetleniyor", "Checking files"),
        Msg::StageSkins => ("Skinler hazırlanıyor", "Preparing skins"),
        Msg::StageStarting => ("Oyun açılıyor", "Starting the game"),
        Msg::BootUsual => ("{b} · {s} sn / genelde {u} sn", "{b} · {s} s / usually {u} s"),
        Msg::BootFor => ("{b} · {s} sn", "{b} · {s} s"),
        Msg::ChangeAdded => ("{} yeni", "{} new"),
        Msg::ChangeUpdated => ("{} güncellendi", "{} updated"),
        Msg::ChangeRemoved => ("{} kaldırıldı", "{} removed"),
        Msg::ChangeLoader => ("Mod yükleyici", "Mod loader"),
        Msg::ChangeGameOnly => ("Modlar aynı, oyun ya da yükleyici sürümü değişti.", "Same mods; the game or loader version changed."),
        Msg::ChangeFilesOnly => ("Modlar aynı, paketin ayarları ve dosyaları yenilendi.", "Same mods; the pack's settings and files were refreshed."),
        Msg::InGame => ("Oyunda", "In game"),
        Msg::Retry => ("Tekrar dene", "Try again"),
        Msg::OfflineBlocked => (
            "Çevrimdışı oynamak için Minecraft sahipliği doğrulanmış olmalı. İnternete bağlanınca tekrar dene.",
            "Playing offline needs a verified Minecraft purchase. Try again when you are online.",
        ),
        Msg::PasswordEmpty => ("Şifre alanları boş olamaz", "Password fields cannot be empty"),
        Msg::PasswordMismatch => ("Yeni şifreler aynı değil", "The new passwords do not match"),
        Msg::PasswordChanged => (
            "Şifre değişti. Diğer cihazlardaki oturumlar kapatıldı.",
            "Password changed. You were signed out on other devices.",
        ),
        Msg::SkinUploaded => ("Skin yüklendi", "Skin uploaded"),
        Msg::SkinReset => ("Varsayılan skine dönüldü", "Back to the default skin"),
        Msg::PickSkin => ("Skin seç", "Choose a skin"),
        Msg::PickJava => ("Java seç", "Choose Java"),
        Msg::FileUnreadable => ("dosya okunamadı", "could not read the file"),
        Msg::PacksFailed => ("paketler alınamadı", "could not load packs"),
        Msg::UpdateFailed => ("güncellenemedi", "update failed"),
        Msg::ContentCount => ("içerik", "items"),
        Msg::SessionExpired => ("Oturumun süresi doldu, yeniden giriş yap.", "Your session expired, please sign in again."),
        Msg::NoNetwork => ("Sunucuya bağlanılamadı. İnternet bağlantını denetle.", "Could not reach the server. Check your internet connection."),
        Msg::Ownership => (
            vulu_play::OWNERSHIP_TEXT,
            "To play on this server, your Minecraft account must be linked to your vulu account.",
        ),
        Msg::TrayShow => ("Göster", "Show"),
        Msg::TrayQuit => ("Çık", "Quit"),
        Msg::PickInstallDir => ("Kurulum klasörünü seç", "Choose the install folder"),
        Msg::IssueNotWritable => ("Bu klasöre yazılamıyor.", "This folder is not writable."),
        Msg::IssueNeedsAdmin => (
            "Bu klasör yönetici izni ister; kendi kullanıcı klasörünü seç.",
            "This folder needs administrator rights; pick a folder in your user profile.",
        ),
        Msg::IssueLowSpace => ("Boş alan yetersiz (en az 1 GB gerekir).", "Not enough free space (at least 1 GB needed)."),
        Msg::IssueNotEmpty => (
            "Klasörde başka dosyalar var; boş bir klasör seç.",
            "The folder contains other files; pick an empty folder.",
        ),
        Msg::IssueSynced => (
            "Eşitlenen bir klasör (bulut yedeği): oyun dosyaları büyük, eşitleme takılabilir.",
            "A synced (cloud backup) folder: game files are large and syncing may stall.",
        ),
        Msg::IssueNetwork => ("Ağ sürücüsü: yavaş ve kararsız olabilir.", "Network drive: may be slow and unreliable."),
        Msg::IssueNonAscii => (
            "Yolda Türkçe ya da başka özel karakter var; Java ve bazı modlar sorun çıkarabilir.",
            "The path has non-ASCII characters; Java and some mods may have trouble.",
        ),
        Msg::IssueSpaces => (
            "Yolda boşluk var; bazı modlar sorun çıkarabilir.",
            "The path contains spaces; some mods may have trouble.",
        ),
        Msg::IssueLongPath => ("Yol çok uzun; Windows sınırına yaklaşıyor.", "The path is very long and close to the Windows limit."),
        Msg::InstallFailed => ("Kurulamadı", "Install failed"),
        Msg::UninstallFailed => ("Kaldırılamadı", "Uninstall failed"),
        Msg::DeleteGameRunning => ("Oyun açıkken paket silinemez; önce oyunu kapat.", "A pack cannot be deleted while its game is running; close the game first."),
        Msg::TakeoverDone => (
            "Eski launcher'daki paketlerin, dünyaların ve ayarların buraya taşındı.",
            "Your packs, worlds and settings from the old launcher were moved here.",
        ),
        Msg::TakeoverWaiting => (
            "Eski launcher (ya da onun açtığı oyun) açık. Kapatıp vulu'yu yeniden açınca paketlerin ve dünyaların buraya taşınacak.",
            "The old launcher (or a game it started) is running. Close it and reopen vulu to move your packs and worlds here.",
        ),
        Msg::TakeoverPartial => (
            "Eski launcher'ın verilerinin bir kısmı taşınamadı; vulu'yu yeniden açınca kalanı denenecek.",
            "Some of the old launcher's data could not be moved; the rest will be tried when you reopen vulu.",
        ),
        Msg::GameAlreadyOpen => ("Bu paketin oyunu zaten açık.", "This pack's game is already running."),
        Msg::CopyGameRunning => ("Bu paketin oyunu açık. Kopyalamak için önce oyunu kapat.", "This pack's game is running. Close it before copying."),
        Msg::Copying => ("Kopyalanıyor", "Copying"),
        Msg::CopyFailed => ("Paket kopyalanamadı: {}", "Couldn't copy the pack: {}"),
        Msg::InfoLoader => ("Mod yükleyici", "Mod loader"),
        Msg::InfoNone => ("Yok", "None"),
        Msg::InfoJavaLater => ("İlk açılışta iner", "Downloads on first launch"),
        Msg::InfoJvm => ("Java argümanları", "Java arguments"),
        Msg::InfoSource => ("Kaynak", "Source"),
        Msg::InfoOwnPack => ("Kendi paketin", "Your own pack"),
        Msg::InfoPackVersion => ("Paket sürümü", "Pack version"),
        Msg::InfoMemory => ("Bellek", "Memory"),
        Msg::InfoMemoryGeneral => ("{} GB (genel ayar)", "{} GB (global setting)"),
        Msg::InfoMods => ("Modlar", "Mods"),
        Msg::InfoModsOff => ("{a} ({b} kapalı)", "{a} ({b} off)"),
        Msg::InfoResourcePacks => ("Kaynak paketleri", "Resource packs"),
        Msg::InfoShaders => ("Shader paketleri", "Shader packs"),
        Msg::InfoWorlds => ("Dünyalar", "Worlds"),
        Msg::InfoDisk => ("Diskte", "On disk"),
        Msg::BoxDurSec => ("{} sn", "{} s"),
        Msg::BoxDurMin => ("{} dk", "{} min"),
        Msg::BoxDurHour => ("{h} sa {m} dk", "{h} h {m} min"),
        Msg::BoxNoBackup => ("Yedek yok", "No backup"),
        Msg::BoxLastBackup => ("Son yedek: {}", "Last backup: {}"),
        Msg::BoxRunResult => ("Sonuç", "Result"),
        Msg::BoxRunOk => ("Düzgün kapandı", "Closed normally"),
        Msg::BoxRunBad => ("Hatayla kapandı", "Closed with an error"),
        Msg::BoxRunCode => ("Hatayla kapandı (kod {})", "Closed with an error (code {})"),
        Msg::BoxRunWhen => ("Ne zaman", "When"),
        Msg::BoxRunTook => ("Süre", "Duration"),
        Msg::BoxRunIssues => ("Uyarı / hata", "Warnings / errors"),
        Msg::BoxTimeTotal => ("Toplam", "Total"),
        Msg::BoxTimeSessions => ("Oturum", "Sessions"),
        Msg::BoxTimeLast => ("Son oynama", "Last played"),
        Msg::FactMods => ("{} mod", "{} mods"),
        Msg::FactWorlds => ("{} dünya", "{} worlds"),
        Msg::FactTimeMin => ("{} dk oynadın", "{} min played"),
        Msg::FactTimeHourMin => ("{h} sa {m} dk oynadın", "{h} h {m} min played"),
        Msg::FactTimeHour => ("{} saat oynadın", "{} h played"),
        Msg::FactPlayedToday => ("bugün oynandı", "played today"),
        Msg::FactPlayedYesterday => ("dün oynandı", "played yesterday"),
        Msg::FactPlayedDays => ("{} gün önce oynandı", "played {} days ago"),
        Msg::PackFilesMissingOffline => (
            "Paketin {} dosyası eksik. İnternete bağlanınca kendiliğinden tamamlanır.",
            "{} pack files are missing. They will be restored once you are online.",
        ),
        Msg::CloseLauncherFirst => (
            "vulu şu an açık (tepside olabilir). Önce kapat, sonra yeniden dene.",
            "vulu is running right now (maybe in the tray). Close it first, then try again.",
        ),
        Msg::UpdateAvailable => ("vulu {} sürümü hazır", "vulu {} is ready"),
        Msg::UpdateWaiting => ("Oyun kapanınca güncellenecek", "Will update when the game closes"),
        Msg::UpdateDownloading => ("vulu {} indiriliyor", "Downloading vulu {}"),
        Msg::UpdateFailedBanner => ("Güncellenemedi", "Update failed"),
        Msg::RolledBackNotice => ("{} sürümü sorun çıkardı, geri dönüldü", "Version {} had a problem, rolled back"),
        Msg::UpdatedNotice => ("vulu {} sürümüne güncellendi", "vulu was updated to {}"),
        Msg::UpdateUpToDate => ("vulu güncel", "vulu is up to date"),
        Msg::UpdateChecking => ("Denetleniyor…", "Checking…"),
        Msg::UpdateCheckFailed => ("Güncelleme denetlenemedi", "Could not check for updates"),
        Msg::UpdateSigMissing => (
            "Güncelleme imzası bulunamadı; güvenlik için kurulmadı.",
            "The update signature was not found; not installed for your safety.",
        ),
        Msg::UpdateSigBad => (
            "Güncellemenin imzası geçersiz; dosyalar değiştirilmiş olabilir. Güvenlik için kurulmadı.",
            "The update signature is invalid; the files may have been tampered with. Not installed for your safety.",
        ),
        Msg::UpdateBlocked => (
            "Windows yeni sürümü engelledi (Akıllı Uygulama Denetimi ya da virüs koruması); güncelleme iptal edildi. Yeni sürümü siteden kurabilirsin",
            "Windows blocked the new version (Smart App Control or antivirus); update cancelled. You can install it from the website",
        ),
        Msg::UpdateSelfTestFailed => (
            "Yeni sürüm bu bilgisayarda çalışmadı; güncelleme iptal edildi",
            "The new version did not run on this computer; update cancelled",
        ),
        Msg::BackingUp => ("{} yedekleniyor", "Backing up {}"),
        Msg::BackupFailedUpdate => ("Dünyalar yedeklenemedi, paket güncellenmedi", "Worlds could not be backed up, pack not updated"),
        Msg::Restoring => ("{} geri yükleniyor", "Restoring {}"),
        Msg::BackupDone => ("{} yedeklendi", "{} backed up"),
        Msg::RestoreDone => ("{} geri yüklendi", "{} restored"),
        Msg::BackupGameRunning => (
            "Oyun açıkken dünya yedeklenemez ya da geri yüklenemez; önce oyunu kapat.",
            "Worlds cannot be backed up or restored while the game is running; close it first.",
        ),
        Msg::BackupBusy => ("Başka bir iş sürüyor; bitmesini bekle.", "Another task is running; wait for it to finish."),
        Msg::BackupBadName => ("Geçersiz yedek ya da dünya adı.", "Invalid backup or world name."),
        Msg::BackupBusyPlay => (
            "Bir dünya yedekleniyor ya da geri yükleniyor; bitince tekrar dene.",
            "A world is being backed up or restored; try again when it finishes.",
        ),
        Msg::BackupKindManual => ("Elle", "Manual"),
        Msg::BackupKindAuto => ("Otomatik", "Automatic"),
        Msg::BackupKindPre => ("Geri yükleme öncesi", "Before restore"),
        Msg::CfOffline => ("CurseForge için internet bağlantısı gerekli.", "CurseForge needs an internet connection."),
        Msg::CfGameRunning => (
            "Oyun açıkken modpack sürümü değiştirilemez; önce oyunu kapat.",
            "The modpack version cannot be changed while the game is running; close it first.",
        ),
        Msg::CfSearching => ("Aranıyor…", "Searching…"),
        Msg::CfNoResults => ("Sonuç yok.", "No results."),
        Msg::CfCount => ("{} sonuç · sayfa {}/{}", "{} results · page {}/{}"),
        Msg::CfLoading => ("Yükleniyor…", "Loading…"),
        Msg::CfNoVersions => ("Sürüm bulunamadı.", "No versions found."),
        Msg::CfManualNote => (
            "Yapımcı bu sürümün başka uygulamalardan indirilmesine izin vermiyor; launcher kuramaz. CurseForge uygulamasıyla kurulabilir.",
            "The author does not allow this version to be downloaded by other apps, so the launcher cannot install it. Use the CurseForge app.",
        ),
        Msg::ModsNeed => ("Açık kalan şu modlar buna bağlı, oyun açılmayabilir: {}", "These mods still need it, so the game may not start: {}"),
        Msg::NoteInstalled => ("Kuruldu, oynamaya hazır.", "Installed and ready to play."),
        Msg::NoteNotInstalled => ("Kurulamadı: {}", "Couldn't install: {}"),
        Msg::DropModpack => ("Bırakınca bu modpack kurulur", "Drop to install this modpack"),
        Msg::DropContent => ("Bırakınca “{}” paketine eklenir", "Drop to add it to “{}”"),
        Msg::DropSkin => ("Bırakınca skin'in değişir", "Drop to change your skin"),
        Msg::DropSkinHere => ("Skin'ini değiştirmek için resmi Hesap penceresine bırak.", "To change your skin, drop the picture into the account window."),
        Msg::DropNoPack => ("Önce bir paket ekle; mod seçili pakete eklenir.", "Add a pack first; mods go into the selected pack."),
        Msg::DropSharedPack => ("vulu paketlerine mod eklenemez; kendi paketini seç ya da bu paketin kopyasını çıkar.", "Mods can't be added to vulu packs; pick your own pack or make a copy of this one."),
        Msg::DropZipTab => ("Kaynak paketi ya da shader için önce o sekmeye geç, sonra zip'i bırak.", "For a resource pack or shader, open that tab first, then drop the zip."),
        Msg::DropUnknown => ("Bu dosya eklenemez. Mod (.jar), modpack (.zip) ya da skin (.png) bırakabilirsin.", "This file can't be added. You can drop a mod (.jar), a modpack (.zip) or a skin (.png)."),
        Msg::ContentGameRunning => ("Oyun açıkken içerik değiştirilemez; önce oyunu kapat.", "Content cannot be changed while the game is running; close it first."),
        Msg::CrashHeading => ("Oyun beklenmedik şekilde kapandı. Bulunan nedenler:", "The game closed unexpectedly. What was found:"),
        Msg::MissingHeading => ("Bu paketteki bazı modlar, kurulu olmayan modlara ihtiyaç duyuyor:", "Some mods in this pack need mods that are not installed:"),
        Msg::MissingPlayAnyway => ("Yine de oyna", "Play anyway"),
        Msg::MissingRequiredBy => ("İsteyen: {}", "Needed by: {}"),
        Msg::CareInstalling => ("Kuruluyor…", "Installing…"),
        Msg::CareInstalled => ("{} kuruldu", "{} installed"),
        Msg::CareNotFound => ("CurseForge'da uyumlu karşılığı bulunamadı: {}", "No compatible match found on CurseForge: {}"),
        Msg::CrashOpenConsole => ("Konsolu aç", "Open console"),
        Msg::PickContent => ("Eklenecek mod, kaynak paketi ya da shader", "Choose a mod, resource pack or shader to add"),
        Msg::ContentAdded => ("{} eklendi", "{} added"),
        Msg::ContentInstalled => ("Kuruldu: {}", "Installed: {}"),
        Msg::ContentUpdatesFound => ("{} güncelleme var", "{} updates available"),
        Msg::ContentUpToDate => ("Her şey güncel.", "Everything is up to date."),
        Msg::ContentUpdateManual => ("{} mod elle indirilmeli", "{} mods must be downloaded manually"),
        Msg::ContentUpdated => ("{} güncellendi", "{} updated"),
        Msg::ContentRolledBack => ("{} eski sürüme döndü ({})", "{} rolled back to {}"),
        Msg::VerifyDone => (
            "{} dosya denetlendi · {} onarıldı · {} elle indirilecek · {} onarılamadı",
            "{} files checked · {} repaired · {} to download manually · {} could not be repaired",
        ),
        Msg::ContentNothing => ("Hiçbir şey kurulmadı.", "Nothing was installed."),
        Msg::CreateNameRequired => ("Pakete bir ad ver.", "Give the pack a name."),
        Msg::CreateNeedMc => ("Minecraft sürümü seç.", "Choose a Minecraft version."),
        Msg::CreateNeedLoaderVersion => ("Mod yükleyici sürümü seç.", "Choose a mod loader version."),
        Msg::CreateNoList => ("Sürüm listesi alınamadı.", "The version list could not be loaded."),
        Msg::CreateLoaderMissing => ("Bu yükleyicinin Minecraft {} için sürümü yok.", "This loader has no version for Minecraft {}."),
        Msg::ContentFromPack => ("paketten", "from pack"),
        Msg::PresenceLauncher => ("Launcher'da", "In the launcher"),
        Msg::PresenceOnline => ("Çevrimiçi", "Online"),
        Msg::PresenceOffline => ("Çevrimdışı", "Offline"),
        Msg::CommunityOffline => ("Çevrimdışıyken topluluk görünmez.", "Community is unavailable offline."),
        Msg::ServersOffline => ("Çevrimdışısın. Sunucular internete bağlanınca görünür.", "You are offline. Servers appear once you reconnect."),
        Msg::FriendRequest => ("Arkadaşlık isteği", "Friend request"),
        Msg::FriendRequestFrom => ("{} arkadaşın olmak istiyor.", "{} wants to be your friend."),
        Msg::FriendSelf => ("Kendini arkadaş ekleyemezsin.", "You can't add yourself."),
        Msg::FriendAlready => ("{} zaten arkadaşın.", "{} is already your friend."),
        Msg::FriendPending => ("{} adlı kişiye zaten istek gönderdin.", "You already sent {} a request."),
        Msg::FriendNow => ("{} artık arkadaşın.", "{} is now your friend."),
        Msg::FriendSent => ("{} adlı kişiye istek gönderildi.", "Request sent to {}."),
        Msg::FriendWantsYou => ("Arkadaşın olmak istiyor", "Wants to be your friend"),
        Msg::FriendWaiting => ("İstek gönderildi, cevap bekleniyor", "Request sent, waiting for a reply"),
        Msg::ServerDown => ("Kapalı", "Offline"),
        Msg::JoinNeedPack => ("Bu sunucunun paketi kurulu değil; önce Paket ekle'den kur.", "This server's pack isn't installed; install it from Add pack first."),
        Msg::JoinNoInstance => ("Önce bir paket kur.", "Install a pack first."),
        Msg::JoinBusy => ("Oyun açıkken ya da bir iş sürerken katılınamaz.", "Can't join while the game is running or a job is busy."),
        Msg::ChatTooLong => ("Mesaj en çok 200 karakter olabilir.", "Messages can be at most 200 characters."),
        Msg::DmUnreadable => ("(bu mesaj okunamadı)", "(this message can't be read)"),
        Msg::DmImage => ("[resim: eski launcher'da görünür]", "[image: visible in the old launcher]"),
        Msg::DmCard => ("[davet: {}]", "[invite: {}]"),
        Msg::DmNoKey => ("{} henüz mesajlaşmayı kullanmadı; launcher'a bir kez girince yazabilirsin.", "{} hasn't used messaging yet; you can write once they sign in to the launcher."),
        Msg::DmWrongPassword => ("Şifre yanlış.", "Wrong password."),
        Msg::DmTooLong => ("Mesaj en çok 2000 karakter olabilir.", "Messages can be at most 2000 characters."),
        Msg::DmKeyFailed => ("Mesajlaşma şu an açılamadı: {}", "Messaging couldn't be opened right now: {}"),
        Msg::DmNotReady => ("Mesajlaşma henüz hazır değil.", "Messaging isn't ready yet."),
        Msg::DmKeyChangedNote => (
            "Şifreleme anahtarı değişti (yeni cihaz ya da yeniden kurulum olabilir)",
            "Encryption key changed (maybe a new device or a reinstall)",
        ),
        Msg::ChatJoined => ("{} oyuna girdi", "{} joined the game"),
        Msg::ChatLeft => ("{} oyundan çıktı", "{} left the game"),
        Msg::JoinBadAddress => ("Sunucu adresi geçersiz.", "The server address is invalid."),
        Msg::JoinNoVersion => ("Bu sunucu Minecraft {} istiyor; bu sürümde bir paketin yok.", "This server needs Minecraft {}; you have no pack on that version."),
        Msg::DiscordMenu => ("Paket seçiyor", "Choosing a pack"),
        Msg::DiscordOnServer => ("Bir sunucuda", "On a server"),
        Msg::DiscordDownload => ("vulu Launcher'ı indir", "Download vulu Launcher"),
        Msg::ShortcutMade => ("Kısayol masaüstüne kondu: {}", "Shortcut placed on the desktop: {}"),
        Msg::ShortcutFailed => ("Kısayol oluşturulamadı: {}", "Couldn't create the shortcut: {}"),
        Msg::StorageNothing => ("Temizlenecek bir şey yok", "Nothing to clean up"),
        Msg::StorageUnused => ("Eski sürümler ve radyo önbelleği: {}", "Old versions and radio cache: {}"),
        Msg::StorageMeasuring => ("Hesaplanıyor…", "Measuring…"),
        Msg::StorageUsage => ("Paketler {a}  ·  Oyun dosyaları {b}  ·  Yedekler {c}", "Packs {a}  ·  Game files {b}  ·  Backups {c}"),
        Msg::StorageBusy => ("Oyun ya da kurulum sürerken temizlenemez.", "Cannot clean up while a game or an installation is running."),
        Msg::StorageFreed => ("{} yer açıldı.", "{} freed."),
        Msg::ContentNoMatch => ("Aramaya uyan yok.", "Nothing matches your search."),
        Msg::CrashModOff => ("{} kapatıldı. Oyunu yeniden açabilirsin; modu geri açmak için İçerik sekmesine bak.", "{} is turned off. You can start the game again; turn the mod back on from the Content tab."),
        Msg::SecondGame => ("{} açık. Bu paketi de açabilirsin.", "{} is running. You can open this pack too."),
        Msg::SecondGameTight => ("{} açık. Bu paketi de açarsan bilgisayarın belleği yetmeyebilir.", "{} is running. Opening this pack too may run out of memory."),
        Msg::RamTooMuch => ("Bu bilgisayarda {} GB RAM var, sisteme de yer kalmalı", "This computer has {} GB of RAM; leave some for the system"),
        Msg::EditGameRunning => ("Oyun açıkken paket düzenlenemez; önce oyunu kapat.", "A pack cannot be edited while its game is running; close the game first."),
        Msg::EditSaved => ("Kaydedildi.", "Saved."),
        Msg::PickPicture => ("Resim seç", "Choose a picture"),
        Msg::LookTooSmall => ("Arka plan resmi en az 320×180 olmalı.", "The background must be at least 320×180."),
        Msg::LookTooBig => ("Resim 25 MB'tan büyük olamaz.", "The picture cannot be larger than 25 MB."),
        Msg::LookUnreadable => ("Bu resim okunamadı. PNG, JPG ya da WebP seç.", "This picture could not be read. Choose a PNG, JPG or WebP."),
        Msg::ShortcutNoInstance => ("Kısayoldaki paket bulunamadı: {}", "The shortcut's pack wasn't found: {}"),
        Msg::ManualWaiting => ("İndirilenler klasöründe bekleniyor…", "Waiting in the Downloads folder…"),
        Msg::ManualPlaced => ("Yerine kondu ✓", "Placed ✓"),
        Msg::Radio => ("Radyo", "Radio"),
        Msg::RadioOffline => ("vulu Radyo çevrimdışıyken çalmaz.", "vulu Radio doesn't play while offline."),
        Msg::RadioNoSongs => ("vulu Radyo'da henüz şarkı yok.", "No songs on vulu Radio yet."),
        Msg::RadioNoStations => ("Bu türde istasyon bulunamadı.", "No stations found in this genre."),
        Msg::RadioStreamEnded => ("Yayın kesildi.", "The stream stopped."),
        Msg::RadioConnecting => ("bağlanıyor…", "connecting…"),
        Msg::RadioGenreGame => ("Oyun müzikleri", "Game music"),
        Msg::RadioGenreTurkPop => ("Türkçe pop", "Turkish pop"),
        Msg::RadioGenreElectronic => ("Elektronik", "Electronic"),
        Msg::ShareOffline => ("Çevrimdışıyken günlük paylaşılamaz.", "Logs can't be shared while offline."),
        Msg::PickModpack => ("Paket seç (CurseForge, Prism, MultiMC, Technic)", "Choose a pack (CurseForge, Prism, MultiMC, Technic)"),
        Msg::ImportParts => (
            "Paket alındı ama şu özel parçaları launcher kuramıyor, oyun açılmayabilir: {}",
            "Pack imported, but the launcher cannot install these custom parts and the game may not start: {}",
        ),
        Msg::IssueNotAbsolute => ("Tam bir klasör yolu yaz (ör. /home/ali/vulu)", "Enter a full folder path (e.g. /home/ali/vulu)"),
    };
    match lang {
        Lang::Tr => tr,
        Lang::En => en,
    }
}

/// Geçerli dilde metin.
fn fmt(s: &str, args: &[&str]) -> String {
    let mut out = s.to_string();
    for (i, a) in args.iter().enumerate() {
        out = out.replace(&format!("{{{i}}}"), a);
    }
    out
}

/// Çökme bulgusunun (başlık, ayrıntı, çözüm) metni arayüz dilinde.
pub fn crash_text(f: &vulu_core::crash::Finding) -> (String, String, String) {
    crash_text_in(f, lang())
}

pub fn crash_text_in(f: &vulu_core::crash::Finding, l: Lang) -> (String, String, String) {
    use vulu_core::crash::Kind;
    let p = |tr: &str, en: &str| if l == Lang::En { en.to_string() } else { tr.to_string() };
    let a = |i: usize| f.args.get(i).map(String::as_str).unwrap_or("");
    let ids = f.mod_ids.join(", ");
    match f.kind {
        Kind::Missing => {
            let by = p("{0} (isteyen: {1})", "{0} (needed by: {1})");
            let detail = f.args.chunks(2).map(|c| fmt(&by, &[&c[0], c.get(1).map_or("", String::as_str)])).collect::<Vec<_>>().join("; ");
            (p("Eksik mod", "Missing mod"), detail, p("Eksik modu kurup oyunu yeniden başlat.", "Install the missing mod and start the game again."))
        }
        Kind::Mismatch => (
            p("Bir modun sürümü uymuyor", "A mod version does not match"),
            fmt(&p("{0}, {1} için {2} istiyor; kurulu olan {3}.", "{0} wants {1} {2}; installed is {3}."), &[a(0), a(1), a(2), a(3)]),
            fmt(&p("{1} modunu uygun sürüme güncelle ya da {0} modunun başka bir sürümünü dene.", "Update {1} to a matching version or try another version of {0}."), &[a(0), a(1)]),
        ),
        Kind::Java => (
            fmt(&p("Java {0} gerekiyor", "Java {0} is required"), &[a(0)]),
            fmt(&p("Bir dosya Java {0} ile derlenmiş, ama oyun daha eski bir Java ile açıldı.", "A file was built for Java {0}, but the game started with an older Java."), &[a(0)]),
            p("Ayarlar → Oyun → Java'yı \"Otomatik\" yap.", "Settings → Game → set Java to \"Automatic\"."),
        ),
        Kind::RamStart => (
            p("Bilgisayarda yeterli boş bellek yok", "Not enough free memory on this computer"),
            p("Java, ayrılan RAM'i işletim sisteminden alamadı.", "Java could not get the allocated RAM from the operating system."),
            p("Diğer programları kapat ya da Oyna'daki RAM ayarını düşür.", "Close other programs or lower the RAM setting."),
        ),
        Kind::RamHeap => (
            p("Oyunun belleği doldu", "The game ran out of memory"),
            p("Oyun sırasında ayrılan RAM yetmedi (çok mod ya da yüksek görüş mesafesi).", "The allocated RAM was not enough (many mods or a high render distance)."),
            p("Oyna'daki RAM ayarını artır ya da oyunda görüş mesafesini düşür.", "Raise the RAM setting or lower the render distance in game."),
        ),
        Kind::Mixin => (
            if ids.is_empty() { p("Modlar arasında uyumsuzluk (Mixin hatası)", "Incompatibility between mods (Mixin error)") } else { fmt(&p("{0} bu sürümle uyumsuz", "{0} is not compatible with this version"), &[&ids]) },
            p(
                "Mod, Minecraft'ın ya da yükleyicinin kodunu değiştiremedi. Genelde modun bu Minecraft/yükleyici sürümüne uymadığını gösterir.",
                "The mod could not patch Minecraft or the loader. Usually the mod does not fit this Minecraft/loader version.",
            ),
            p("Modun daha yeni (gerekirse beta) bir sürümünü kur ya da modu geçici olarak kapat.", "Install a newer (or beta) version of the mod, or disable it for now."),
        ),
        Kind::ModError => (
            fmt(&p("{0} modu çöktü", "The {0} mod crashed"), &[&ids]),
            p(
                "Çökme bu modun kodunda başladı. Genelde modun bir hatasıdır ya da başka bir modla/sürümle uyuşmazlıktır.",
                "The crash started in this mod's code. Usually a bug in the mod or a conflict with another mod/version.",
            ),
            p("Modu güncelle; düzelmezse geçici olarak kapatıp dene.", "Update the mod; if that does not help, disable it and try again."),
        ),
        Kind::Duplicate => (
            p("Aynı mod iki kez kurulu", "The same mod is installed twice"),
            if ids.is_empty() { p("mods klasöründe aynı modun iki dosyası var.", "The mods folder has two files of the same mod.") } else { fmt(&p("Mod: {0}", "Mod: {0}"), &[&ids]) },
            p("İçerik'ten eski sürümü sil.", "Delete the older version in Content."),
        ),
        Kind::Driver => (
            p("Ekran kartı sürücüsü sorunu", "Graphics driver problem"),
            p("Çökme ekran kartı sürücüsünün içinde oldu ya da sürücü OpenGL'i desteklemiyor.", "The crash happened inside the graphics driver, or the driver does not support OpenGL."),
            p(
                "Ekran kartı sürücünü (NVIDIA, AMD ya da Intel) güncelle. Shader kullanıyorsan geçici olarak kapat.",
                "Update your graphics driver (NVIDIA, AMD or Intel). If you use shaders, turn them off for now.",
            ),
        ),
        Kind::Blocked => (
            p("Windows bir oyun dosyasını engelledi", "Windows blocked a game file"),
            p(
                "Akıllı Uygulama Denetimi ya da virüs koruması, oyunun açılması için gereken bir dosyayı (ör. LWJGL'in .dll'i) çalıştırmadı.",
                "Smart App Control or antivirus did not let a file the game needs (e.g. an LWJGL .dll) run.",
            ),
            p(
                "Windows Güvenliği → Uygulama ve tarayıcı denetimi'nden engeli gör; virüs programın varsa vulu klasörünü istisnalara ekle. Sonra Oyna'ya yeniden bas.",
                "Check the block in Windows Security → App & browser control; if you use an antivirus, add the vulu folder to its exclusions. Then press Play again.",
            ),
        ),
        Kind::Unknown => (
            p("Oyun beklenmedik şekilde kapandı", "The game closed unexpectedly"),
            if !a(0).is_empty() {
                fmt(&p("Çökme raporu: \"{0}\".", "Crash report: \"{0}\"."), &[a(0)])
            } else if !a(1).is_empty() {
                fmt(&p("Çıkış kodu {0}; bilinen bir neden bulunamadı.", "Exit code {0}; no known cause was found."), &[a(1)])
            } else {
                p("Bilinen bir neden bulunamadı.", "No known cause was found.")
            },
            p("Çökme raporunu aç; son eklediğin modu kapatıp tekrar dene.", "Open the crash report; disable the mod you added last and try again."),
        ),
    }
}

pub fn t(key: Msg) -> &'static str {
    text(key, lang())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_language_prefers_saved_setting_then_system() {
        assert_eq!(Lang::window_code(None, Some("en-US")), "en");
        assert_eq!(Lang::window_code(None, Some("en")), "en");
        assert_eq!(Lang::window_code(None, Some("tr-TR")), "tr");
        assert_eq!(Lang::window_code(None, Some("de-DE")), "tr", "çevirisi olmayan dil: kaynak dil");
        assert_eq!(Lang::window_code(None, None), "tr");
        assert_eq!(Lang::window_code(Some("tr"), Some("en-US")), "tr", "seçilmiş dil sistemden önce gelir");
        assert_eq!(Lang::window_code(Some("en"), Some("tr-TR")), "en");
    }

    #[test]
    fn crash_text_follows_language_and_keeps_turkish_wording() {
        use vulu_core::crash::{Finding, Kind};
        let java = Finding { kind: Kind::Java, mod_ids: vec![], args: vec!["21".into()] };
        assert_eq!(crash_text_in(&java, Lang::Tr).0, "Java 21 gerekiyor");
        assert_eq!(crash_text_in(&java, Lang::En).0, "Java 21 is required");
        let missing = Finding { kind: Kind::Missing, mod_ids: vec!["yacl".into()], args: vec!["yacl".into(), "zoomify".into()] };
        assert_eq!(crash_text_in(&missing, Lang::Tr).1, "yacl (isteyen: zoomify)");
        assert_eq!(crash_text_in(&missing, Lang::En).1, "yacl (needed by: zoomify)");
        let err = Finding { kind: Kind::ModError, mod_ids: vec!["coolmod".into()], args: vec![] };
        assert_eq!(crash_text_in(&err, Lang::En).0, "The coolmod mod crashed");
    }

    #[test]
    fn every_msg_has_both_languages() {
        for &m in ALL {
            let (tr, en) = (text(m, Lang::Tr), text(m, Lang::En));
            assert!(!tr.is_empty() && !en.is_empty(), "{m:?}");
            if m != Msg::Play {
                assert_ne!(tr, en, "{m:?} çevrilmemiş");
            }
        }
        assert_eq!(text(Msg::Ownership, Lang::Tr), vulu_play::OWNERSHIP_TEXT);
    }

    /// `@tr("...")` metinleri (kaçışlar olduğu gibi).
    fn slint_strings() -> Vec<String> {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
        let mut out = Vec::new();
        for e in std::fs::read_dir(dir).unwrap() {
            let src = std::fs::read_to_string(e.unwrap().path()).unwrap();
            let mut rest = src.as_str();
            while let Some(i) = rest.find("@tr(\"") {
                rest = &rest[i + 5..];
                let mut end = 0;
                let b = rest.as_bytes();
                while b[end] != b'"' {
                    end += if b[end] == b'\\' { 2 } else { 1 };
                }
                // `@tr("bağlam" => "metin")`: metin ikincisi
                if let Some(text) = rest[end + 1..].trim_start().strip_prefix("=>") {
                    rest = text.trim_start().strip_prefix('"').unwrap();
                    end = rest.find('"').unwrap();
                }
                out.push(rest[..end].to_string());
                rest = &rest[end..];
            }
        }
        out.sort();
        out.dedup();
        out
    }

    /// vulu.po: tek satırlık `msgid "..."` / `msgstr "..."` çiftleri.
    fn po() -> std::collections::HashMap<String, String> {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("lang/en/LC_MESSAGES/vulu.po");
        let src = std::fs::read_to_string(p).unwrap_or_default();
        let unq = |l: &str, k: &str| l.strip_prefix(k).map(|v| v.trim().trim_matches('"').to_string());
        let mut map = std::collections::HashMap::new();
        let mut id = None;
        for line in src.lines() {
            if let Some(v) = unq(line, "msgid ") {
                id = Some(v);
            } else if let (Some(v), Some(k)) = (unq(line, "msgstr "), id.take()) {
                map.insert(k, v);
            }
        }
        map
    }

    #[test]
    fn po_covers_all_tr_strings() {
        let strings = slint_strings();
        assert!(strings.len() > 50, "{}", strings.len());
        let po = po();
        let missing: Vec<_> = strings.iter().filter(|s| po.get(*s).is_none_or(|t| t.is_empty())).collect();
        assert!(missing.is_empty(), "çevrilmemiş: {missing:#?}");
    }

    #[test]
    fn lang_codes() {
        assert_eq!(Lang::from_code("en"), Lang::En);
        assert_eq!(Lang::from_code("tr"), Lang::Tr);
        assert_eq!(Lang::from_code(""), Lang::Tr);
    }
}
