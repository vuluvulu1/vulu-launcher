//! Launcher klasörleri. Linux'ta veri ve oyun dosyaları aynı kökte; Windows'ta oyun dosyaları exe yanında (F4).

use std::path::{Path, PathBuf};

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
    pub fn settings(&self) -> PathBuf {
        self.data.join("settings.json")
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
