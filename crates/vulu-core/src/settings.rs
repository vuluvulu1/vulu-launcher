//! `settings.json` (C# `AppSettings`): kullandığımız alanlar tipli, gerisi olduğu gibi korunur.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::{Error, Result};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    /// 0 = paketin önerdiği.
    #[serde(default)]
    pub default_ram_gb: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jvm_args: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// "auto" (Mojang Java'sı) ya da "custom" (`custom_java_path`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub java_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_java_path: Option<String>,
    /// 0 = oyunun varsayılanı.
    #[serde(default)]
    pub game_width: u32,
    #[serde(default)]
    pub game_height: u32,
    #[serde(default)]
    pub fullscreen: bool,
    /// Kapatınca tepside kalsın (varsayılan kapalı; kullanıcı kararı).
    #[serde(default)]
    pub close_to_tray: bool,
    /// Oyun penceresi açılınca: "minimize" ya da yok/başka değer (launcher olduğu gibi kalır).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_game_start: Option<String>,
    /// Güncelleme kanalı: "beta" ya da yok (kararlı). C# alanı yok; yeni.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update_channel: Option<String>,
    /// Topluluğa ne görünsün: "full" (ne oynadığım, varsayılan), "online" (yalnız çevrimiçi), "hidden" (hiç). C# adı.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub presence_mode: Option<String>,
    /// Discord durumu (varsayılan açık). C# adı.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discord_presence: Option<bool>,
    /// Launcher önde değilken mesaj ve arkadaşlık isteği bildirimi (varsayılan açık). C# adı.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dm_notifications: Option<bool>,
    /// Radyo ses düzeyi 0–100 (varsayılan 40). C# adı.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub music_volume: Option<i64>,
    /// Paket geçiş efekti (varsayılan açık).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pack_fx: Option<bool>,
    /// Görünüm: "kuantum" ya da "vulu"; seçilmediyse yok. Eski launcher'ın `theme` alanı başka adlar taşır, ona dokunulmaz.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ui_theme: Option<String>,
    /// Hata raporları vulu sunucusuna gönderilsin mi; sorulmadıysa yok (o zaman gönderilmez).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_reports: Option<bool>,
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

impl Settings {
    /// Dosya yoksa varsayılan.
    pub fn load(path: &Path) -> Result<Self> {
        match std::fs::read(path) {
            Ok(b) => serde_json::from_slice(&b).map_err(|e| Error::Json { path: path.display().to_string(), source: e }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(Error::io(path, e)),
        }
    }

    /// Arayüz için: dosya yoksa ya da bozuksa varsayılan. Bozuk dosya `<ad>.bak` olarak saklanır (üzerine yazılmadan önce).
    pub fn load_or_default(path: &Path) -> Self {
        load_or_backup(path)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        save_json(path, self)
    }

    /// "online" ya da "hidden" değilse "full".
    pub fn presence_mode(&self) -> &str {
        match self.presence_mode.as_deref() {
            Some("online") => "online",
            Some("hidden") => "hidden",
            _ => "full",
        }
    }

    pub fn discord_enabled(&self) -> bool {
        self.discord_presence.unwrap_or(true)
    }

    pub fn notifications_enabled(&self) -> bool {
        self.dm_notifications.unwrap_or(true)
    }

    pub fn pack_fx_enabled(&self) -> bool {
        self.pack_fx.unwrap_or(true)
    }

    pub fn quantum_theme(&self) -> bool {
        self.ui_theme.as_deref() == Some("kuantum")
    }

    pub fn music_volume(&self) -> u8 {
        self.music_volume.unwrap_or(40).clamp(0, 100) as u8
    }

    /// "custom" değilse "auto".
    pub fn java_mode(&self) -> &str {
        if self.java_mode.as_deref() == Some("custom") { "custom" } else { "auto" }
    }
}

/// JSON dosyasını okur; yoksa varsayılan, bozuksa `.bak`'a kopyalayıp varsayılan.
pub(crate) fn load_or_backup<T: serde::de::DeserializeOwned + Default>(path: &Path) -> T {
    let Ok(bytes) = std::fs::read(path) else { return T::default() };
    match serde_json::from_slice(&bytes) {
        Ok(v) => v,
        Err(_) => {
            let mut bak = path.as_os_str().to_owned();
            bak.push(".bak");
            let _ = std::fs::write(std::path::PathBuf::from(bak), &bytes);
            T::default()
        }
    }
}

pub(crate) fn save_json<T: Serialize>(path: &Path, v: &T) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(v).map_err(|e| Error::Json { path: path.display().to_string(), source: e })?;
    crate::fsutil::write_atomic(path, &bytes)
}

/// Seçilebilir RAM (GB) ve seçenekte olmayan değerin en yakın küçüğe inmesi (C# `PackCatalog.FitRam`).
pub const RAM_OPTIONS_GB: [u32; 5] = [4, 6, 8, 12, 16];

pub fn fit_ram(gb: u32) -> u32 {
    if RAM_OPTIONS_GB.contains(&gb) {
        return gb;
    }
    RAM_OPTIONS_GB.iter().copied().filter(|o| *o <= gb).max().unwrap_or(RAM_OPTIONS_GB[0])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_fields_survive_and_ram_fits() {
        let s: Settings = serde_json::from_str(r#"{"defaultRamGb":8,"theme":"neon","uiScale":1.25}"#).unwrap();
        assert_eq!(s.default_ram_gb, 8);
        let back = serde_json::to_value(&s).unwrap();
        assert_eq!(back["theme"], "neon");
        assert_eq!(back["uiScale"], 1.25);
        assert_eq!((fit_ram(6), fit_ram(7), fit_ram(8), fit_ram(10), fit_ram(2), fit_ram(64)), (6, 6, 8, 8, 4, 16));
    }

    #[test]
    fn settings_roundtrip_keeps_unknown_and_writes_new_fields() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, r#"{"theme":"neon","defaultRamGb":8}"#).unwrap();
        let mut s = Settings::load_or_default(&path);
        assert_eq!(s.java_mode(), "auto");
        s.fullscreen = true;
        s.game_width = 1280;
        s.game_height = 720;
        s.close_to_tray = true;
        s.java_mode = Some("custom".into());
        s.custom_java_path = Some("/opt/java/bin/java".into());
        s.save(&path).unwrap();
        let raw: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(raw["theme"], "neon");
        assert_eq!(raw["fullscreen"], true);
        assert_eq!(raw["gameWidth"], 1280);
        assert_eq!(raw["closeToTray"], true);
        assert_eq!(raw["javaMode"], "custom");
        assert_eq!(raw["customJavaPath"], "/opt/java/bin/java");
        // C# null'ı sevmez: boş seçimli alanlar hiç yazılmaz
        assert!(raw.get("language").is_none() && raw.get("jvmArgs").is_none(), "{raw}");
        let back = Settings::load_or_default(&path);
        assert_eq!(back, s);
    }

    #[test]
    fn community_fields_use_csharp_names_and_defaults() {
        let s: Settings = serde_json::from_str(r#"{"presenceMode":"hidden","discordPresence":false,"dmNotifications":false}"#).unwrap();
        assert_eq!((s.presence_mode(), s.discord_enabled(), s.notifications_enabled()), ("hidden", false, false));
        let d = Settings::default();
        assert_eq!((d.presence_mode(), d.discord_enabled(), d.notifications_enabled()), ("full", true, true));
        let odd: Settings = serde_json::from_str(r#"{"presenceMode":"tuhaf"}"#).unwrap();
        assert_eq!(odd.presence_mode(), "full");
        let v: Settings = serde_json::from_str(r#"{"musicVolume":140}"#).unwrap();
        assert_eq!((v.music_volume(), d.music_volume()), (100, 40));
    }

    #[test]
    fn pack_fx_defaults_on() {
        assert!(Settings::default().pack_fx_enabled());
        let off: Settings = serde_json::from_str(r#"{"packFx":false}"#).unwrap();
        assert!(!off.pack_fx_enabled());
        let raw = serde_json::to_value(Settings::default()).unwrap();
        assert!(raw.get("packFx").is_none() && raw.get("pack_fx").is_none(), "{raw}");
    }

    #[test]
    fn corrupt_settings_kept_as_bak() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, "{").unwrap();
        let s = Settings::load_or_default(&path);
        assert_eq!(s, Settings::default());
        assert_eq!(std::fs::read_to_string(dir.path().join("settings.json.bak")).unwrap(), "{");
        // eksik dosya: varsayılan, yedek yok
        let none = Settings::load_or_default(&dir.path().join("yok.json"));
        assert_eq!(none, Settings::default());
        assert!(!dir.path().join("yok.json.bak").exists());
    }
}