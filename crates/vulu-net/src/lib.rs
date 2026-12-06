//! vulu-net — HTTP istemcisi, vulu sunucusuna yedekli bağlantı ve indirme kuyruğu.

mod download;
mod server;
/// Testler için yerel HTTP sunucusu (diğer crate'lerin testleri `test-server` özelliğiyle kullanır).
#[cfg(any(test, feature = "test-server"))]
pub mod testsrv;

pub use download::{DownloadItem, Existing};
pub use server::{FALLBACK_FOR, ServerConfig};
pub use tokio_util::sync::CancellationToken;

use std::sync::{Arc, Once, RwLock};

use server::{ServerResolver, State};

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
    /// Sunucunun `{error, code}` cevabı.
    #[error("{message}")]
    Api { status: u16, message: String, code: Option<String> },
    #[error("iptal edildi")]
    Cancelled,
}

impl Error {
    /// Yinelemeye değer geçici hata mı (bağlantı, zaman aşımı, kopan gövde, 5xx, 429).
    pub fn is_transient(&self) -> bool {
        match self {
            Error::Http(e) => {
                e.is_connect()
                    || e.is_timeout()
                    || e.is_body()
                    || e.is_request()
                    || e.status().is_some_and(|s| s.is_server_error() || s.as_u16() == 429)
            }
            Error::Api { status, .. } => *status >= 500 || *status == 429,
            _ => false,
        }
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// Gövdesi yeniden kurulabilen istek (yedek yolda yinelemek için).
#[derive(Debug, Clone)]
pub struct Request {
    pub method: reqwest::Method,
    pub url: String,
    pub json: Option<serde_json::Value>,
}

impl Request {
    pub fn get(url: &str) -> Self {
        Self { method: reqwest::Method::GET, url: url.into(), json: None }
    }
    pub fn post(url: &str, body: &serde_json::Value) -> Self {
        Self { method: reqwest::Method::POST, url: url.into(), json: Some(body.clone()) }
    }
}

/// Paylaşılan HTTP istemcisi.
#[derive(Clone)]
pub struct Net {
    client: reqwest::Client,
    server: Option<Arc<State>>,
    token: Arc<RwLock<Option<String>>>,
}

static TLS: Once = Once::new();

pub(crate) fn ensure_tls() {
    TLS.call_once(|| {
        // ring sağlayıcısı: aws-lc-rs Windows çapraz derlemesinde cmake/nasm istiyor. Kuantum sonrası anahtar
        // değişimi yok (uyarının nedeni); F4'te aws-lc-rs yeniden denenecek.
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

fn builder() -> reqwest::ClientBuilder {
    ensure_tls();
    reqwest::Client::builder()
        .user_agent(concat!("vulu/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(std::time::Duration::from_secs(15))
        .read_timeout(std::time::Duration::from_secs(60))
}

impl Net {
    /// Yedeksiz istemci (yalnız dış kaynaklar).
    pub fn new() -> Result<Self> {
        Ok(Self { client: builder().build()?, server: None, token: Default::default() })
    }

    /// vulu sunucusuna yedekli bağlanan istemci.
    pub fn with_server(cfg: ServerConfig) -> Result<Self> {
        let state = Arc::new(State::new(cfg));
        let client = builder().dns_resolver(Arc::new(ServerResolver(state.clone()))).build()?;
        Ok(Self { client, server: Some(state), token: Default::default() })
    }

    /// Sunucu isteklerine eklenecek Bearer token (JWT).
    pub fn set_token(&self, token: Option<String>) {
        *self.token.write().unwrap() = token;
    }

    pub fn token(&self) -> Option<String> {
        self.token.read().unwrap().clone()
    }

    pub fn server(&self) -> Option<&ServerConfig> {
        self.server.as_ref().map(|s| &s.cfg)
    }

    /// Şu an kullanılması gereken kök: Worker etkinse onun adresi (authlib apiRoot için).
    pub fn effective_base(&self) -> Option<String> {
        let s = self.server.as_ref()?;
        if s.relay_active() {
            return s.cfg.relays.first().map(|r| r.trim_end_matches('/').to_string());
        }
        Some(s.cfg.base.clone())
    }

    #[cfg(test)]
    pub(crate) fn state(&self) -> &State {
        self.server.as_deref().expect("sunucu yapılandırması")
    }

    fn build(&self, req: &Request, url: &str, auth: bool) -> reqwest::RequestBuilder {
        let mut b = self.client.request(req.method.clone(), url);
        if let Some(j) = &req.json {
            b = b.json(j);
        }
        if auth && let Some(t) = self.token() {
            b = b.bearer_auth(t);
        }
        b
    }

    /// İsteği gönderir. Sunucu adresleri yedek zincirinden geçer; diğerleri doğrudan. Durum kodu denetlenmez.
    pub async fn send(&self, req: Request) -> Result<reqwest::Response> {
        let Some(state) = self.server.clone().filter(|s| s.is_server_url(&req.url)) else {
            return Ok(self.build(&req, &req.url, false).send().await?);
        };
        if state.relay_active()
            && let Some(resp) = self.via_relay(&state, &req).await
        {
            return Ok(resp);
        }
        let mut result = self.build(&req, &req.url, true).send().await;
        // Yalnız bağlantı hiç kurulamadıysa yinelenir: istek sunucuya ulaştıysa (okuma zaman aşımı, kopan cevap)
        // yeniden göndermek tek kullanımlık işlemleri (ör. /auth/refresh rotasyonu) bozar.
        if let Err(e) = &result
            && e.is_connect()
            && !state.in_fallback()
        {
            state.enter_fallback();
            result = self.build(&req, &req.url, true).send().await;
        }
        match result {
            Ok(resp) if !state.is_blocked(&req.url, &resp) => {
                if state.in_fallback() {
                    if let Some(addr) = resp.remote_addr() {
                        state.remember(addr.ip());
                    }
                } else {
                    state.forget();
                }
                Ok(resp)
            }
            Ok(resp) => Ok(self.via_relay(&state, &req).await.unwrap_or(resp)),
            Err(e) if e.is_connect() => self.via_relay(&state, &req).await.ok_or(Error::Http(e)),
            Err(e) => Err(Error::Http(e)),
        }
    }

    async fn via_relay(&self, state: &State, req: &Request) -> Option<reqwest::Response> {
        for url in state.relay_urls(&req.url) {
            if let Ok(resp) = self.build(req, &url, true).send().await
                && !state.is_blocked(&req.url, &resp)
            {
                state.enter_relay();
                return Some(resp);
            }
        }
        None
    }

    /// `{api_base}{path}` adresine istek; 2xx değilse `Error::Api`.
    async fn api<T: serde::de::DeserializeOwned>(&self, req: Request) -> Result<T> {
        let resp = self.send(req).await?;
        let status = resp.status();
        if status.is_success() {
            return Ok(resp.json().await?);
        }
        let body: serde_json::Value = resp.json().await.unwrap_or_default();
        let message = body["error"]
            .as_str()
            .or(body["message"].as_str())
            .map(str::to_string)
            .unwrap_or_else(|| format!("sunucu hatası ({})", status.as_u16()));
        Err(Error::Api { status: status.as_u16(), message, code: body["code"].as_str().map(str::to_string) })
    }

    fn api_url(&self, path: &str) -> String {
        let base = self.server().map(ServerConfig::api_base).unwrap_or_default();
        format!("{base}{path}")
    }

    pub async fn api_get<T: serde::de::DeserializeOwned>(&self, path: &str) -> Result<T> {
        self.api(Request::get(&self.api_url(path))).await
    }

    pub async fn api_post<T: serde::de::DeserializeOwned>(&self, path: &str, body: &serde_json::Value) -> Result<T> {
        self.api(Request::post(&self.api_url(path), body)).await
    }

    /// Adres cevap veriyor mu (yedek zinciri dahil).
    pub async fn reachable(&self, url: &str) -> bool {
        self.send(Request::get(url)).await.is_ok_and(|r| r.status().is_success())
    }

    pub async fn get_json<T: serde::de::DeserializeOwned>(&self, url: &str) -> Result<T> {
        Ok(self.send(Request::get(url)).await?.error_for_status()?.json().await?)
    }

    pub async fn get_bytes(&self, url: &str) -> Result<bytes::Bytes> {
        Ok(self.send(Request::get(url)).await?.error_for_status()?.bytes().await?)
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
