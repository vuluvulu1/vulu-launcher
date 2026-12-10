//! Sürüm beslemesi modeli.
use serde::{Deserialize, Serialize};

/// Besleme (`vulu-<os>[-beta].json`) içeriği.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Feed {
    pub version: String,
    pub notes: String,
    pub published_at: String,
    pub asset: String,
    pub sha256: String,
    pub size: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    Stable,
    Beta,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    Windows,
    Linux,
}

impl Os {
    /// Çalışan işletim sistemi.
    pub fn current() -> Os {
        if cfg!(windows) {
            Os::Windows
        } else {
            Os::Linux
        }
    }
}

/// Besleme dosyasının adı.
pub fn feed_name(os: Os, ch: Channel) -> &'static str {
    match (os, ch) {
        (Os::Windows, Channel::Stable) => "vulu-windows.json",
        (Os::Windows, Channel::Beta) => "vulu-windows-beta.json",
        (Os::Linux, Channel::Stable) => "vulu-linux.json",
        (Os::Linux, Channel::Beta) => "vulu-linux-beta.json",
    }
}
