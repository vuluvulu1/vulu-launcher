//! vulu-net — HTTP istemcisi ve indirme kuyruğu. DoH / sabit IP / Worker yedeği F2'de eklenecek.

mod download;

pub use download::{DownloadItem, Existing};

use std::sync::Once;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("ağ hatası: {0}")]
    Http(#[from] reqwest::Error),
    #[error("disk hatası ({path}): {source}")]
    Io { path: String, source: std::io::Error },
    #[error("doğrulama başarısız: {path} (beklenen {expected}, gelen {actual})")]
    Hash { path: String, expected: String, actual: String },
    #[error("boyut tutmuyor: {path} (beklenen {expected}, gelen {actual})")]
    Size { path: String, expected: u64, actual: u64 },
}

pub type Result<T> = std::result::Result<T, Error>;

/// Paylaşılan HTTP istemcisi.
#[derive(Clone)]
pub struct Net {
    client: reqwest::Client,
}

static TLS: Once = Once::new();

impl Net {
    pub fn new() -> Result<Self> {
        TLS.call_once(|| {
            // ring sağlayıcısı: aws-lc-rs Windows çapraz derlemesinde cmake/nasm istiyor. Kuantum sonrası anahtar
            // değişimi yok (uyarının nedeni); F4'te aws-lc-rs yeniden denenecek.
            #[allow(deprecated)]
            let _ = rustls::crypto::ring::default_provider().install_default();
        });
        let client = reqwest::Client::builder()
            .user_agent(concat!("vulu/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(std::time::Duration::from_secs(15))
            .read_timeout(std::time::Duration::from_secs(60))
            .build()?;
        Ok(Self { client })
    }

    pub async fn get_json<T: serde::de::DeserializeOwned>(&self, url: &str) -> Result<T> {
        Ok(self.client.get(url).send().await?.error_for_status()?.json().await?)
    }

    pub async fn get_bytes(&self, url: &str) -> Result<bytes::Bytes> {
        Ok(self.client.get(url).send().await?.error_for_status()?.bytes().await?)
    }

    pub(crate) fn client(&self) -> &reqwest::Client {
        &self.client
    }
}

pub fn crate_name() -> &'static str {
    env!("CARGO_PKG_NAME")
}

#[cfg(test)]
mod tests {
    #[test]
    fn crate_name_matches() {
        assert_eq!(super::crate_name(), "vulu-net");
    }
}
