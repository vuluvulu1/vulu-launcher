//! vulu-update — sürüm beslemesi, sürüm karşılaştırma ve imza doğrulama.
pub mod feed;
pub mod fetch;
pub mod install;
#[cfg(unix)]
pub mod integ_linux;
// Saf yardımcılar her platformda derlenir; kayıt/kısayol işleri yalnız Windows'ta.
pub mod integ_windows;
pub mod place;
pub mod selftest;
pub mod shortcut;
pub mod swap;
pub mod verify;
pub mod version;

/// Güncelleme hataları.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("imza geçersiz: {0}")]
    Signature(String),
    #[error("eksik: {0}")]
    Missing(String),
    #[error("özet (sha256) tutmuyor")]
    Hash,
    #[error(transparent)]
    Net(#[from] vulu_net::Error),
    #[error("disk hatası: {0}")]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, Error>;
