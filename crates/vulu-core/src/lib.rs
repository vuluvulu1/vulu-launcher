//! vulu-core — launcher verisi: yollar, ayarlar, instance deposu, vulu Packs istemcisi ve paket uygulama.

pub mod backups;
pub mod cf_modpack;
pub mod content;
pub mod crash;
pub mod curseforge;
pub mod fsutil;
pub mod game_marker;
pub mod instances;
pub mod last_run;
pub mod manual;
pub mod memory;
pub mod migrate;
pub mod modscan;
mod modscan_old;
pub mod pack_apply;
pub mod pack_options;
pub mod playtime;
pub mod prism;
pub mod publish;
pub mod packs;
pub mod paths;
pub mod settings;
pub mod storage;
pub mod trash;
pub mod ui_state;

pub use instances::{InstanceMeta, InstanceStore};
pub use paths::Paths;

/// Uygulama sürümü: derlemede `VULU_VERSION` verilmişse o (yayın aracı `publish-release.sh`), yoksa workspace sürümü.
/// Çalışan sürümün tek kaynağı: kurulum penceresi, güncelleme denetimi ve `install.json` bunu kullanır.
pub const VERSION: &str = match option_env!("VULU_VERSION") {
    Some(v) if !v.is_empty() => v,
    _ => env!("CARGO_PKG_VERSION"),
};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Net(#[from] vulu_net::Error),
    #[error("disk hatası ({path}): {source}")]
    Io { path: String, source: std::io::Error },
    #[error("bozuk JSON ({path}): {source}")]
    Json { path: String, source: serde_json::Error },
    #[error("zip okunamadı: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("{0}")]
    Invalid(String),
}

impl Error {
    pub(crate) fn io(path: &std::path::Path, source: std::io::Error) -> Self {
        Error::Io { path: path.display().to_string(), source }
    }
}

pub type Result<T> = std::result::Result<T, Error>;

pub fn crate_name() -> &'static str {
    env!("CARGO_PKG_NAME")
}

#[cfg(test)]
mod tests {
    #[test]
    fn crate_name_matches() {
        assert_eq!(super::crate_name(), "vulu-core");
    }
}
