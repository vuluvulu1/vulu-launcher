//! Launcher klasörleri. Linux'ta veri ve oyun dosyaları aynı kökte; Windows'ta oyun dosyaları exe yanında (F4).

use std::path::{Path, PathBuf};

#[cfg(test)]
mod tests {
    #[test]
    fn ui_state_and_logs_live_in_data() {
        let p = super::Paths::under(std::path::Path::new("/k"));
        assert_eq!(p.ui_state(), std::path::Path::new("/k/ui-state.json"));
        assert_eq!(p.logs(), std::path::Path::new("/k/logs"));
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    /// Kullanıcı verisi: settings.json, server-address.txt, logolar.
    pub data: PathBuf,
    /// Oyun dosyalarının kökü (instances, minecraft_core, java, authlib-injector).
    pub base: PathBuf,
}

impl Paths {
    /// Veri ve oyun dosyaları tek kökte (Linux düzeni, test kökü).
    pub fn under(root: &Path) -> Self {
        Self { data: root.to_path_buf(), base: root.to_path_buf() }
    }

    /// Gerçek launcher verisi (`~/.local/share/vuluLauncher`). F2'de yalnız okunur.
    pub fn legacy() -> Option<Self> {
        Some(Self::under(&data_home()?.join("vuluLauncher")))
    }

    /// Yayın kökü: Linux `~/.local/share/vulu-data`, Windows `%LOCALAPPDATA%\vulu-data` (kurulum klasörü `vulu` ve eski
    /// launcher'ın `vuluLauncher` klasöründen ayrı).
    pub fn release() -> Option<Self> {
        Some(Self::under(&data_home()?.join("vulu-data")))
    }

    /// Uygulamanın kökü: `VULU_DATA_ROOT` (mutlak) verilmişse o; geliştirme derlemesinde (`dev`) geliştirme kökü, değilse
    /// yayın kökü. Geliştirme yapısı gerçek veriye hiç dokunmaz.
    pub fn app(dev: bool) -> Option<Self> {
        if let Some(r) = std::env::var_os("VULU_DATA_ROOT").map(PathBuf::from).filter(|p| p.is_absolute()) {
            return Some(Self::under(&r));
        }
        if dev { Self::dev() } else { Self::release() }
    }

    /// Rust launcher'ın geliştirme kökü (`~/.local/share/vulu-rs-dev`).
    pub fn dev() -> Option<Self> {
        Some(Self::under(&data_home()?.join("vulu-rs-dev")))
    }

    pub fn instances(&self) -> PathBuf {
        self.base.join("instances")
    }
    pub fn core(&self) -> PathBuf {
        self.base.join("minecraft_core")
    }
    pub fn java(&self) -> PathBuf {
        self.base.join("java")
    }
    pub fn authlib(&self) -> PathBuf {
        self.base.join("authlib-injector")
    }
    /// Dünya yedekleri: `backups/<instance klasörü>/<dünya>/`.
    pub fn backups(&self) -> PathBuf {
        self.data.join("backups")
    }
    pub fn settings(&self) -> PathBuf {
        self.data.join("settings.json")
    }
    pub fn ui_state(&self) -> PathBuf {
        self.data.join("ui-state.json")
    }
    pub fn playtime(&self) -> PathBuf {
        self.data.join("playtime.json")
    }
    pub fn last_run(&self) -> PathBuf {
        self.data.join("last-run.json")
    }
    pub fn logs(&self) -> PathBuf {
        self.data.join("logs")
    }
    pub fn server_address(&self) -> PathBuf {
        self.data.join("server-address.txt")
    }
}

fn data_home() -> Option<PathBuf> {
    if cfg!(windows) {
        return std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    }
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
}
