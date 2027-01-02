//! vulu-net — HTTP istemcisi, vulu sunucusuna yedekli bağlantı ve indirme kuyruğu.

mod download;
pub mod ping;
pub mod place;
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
    #[error("{}", http_text(.0))]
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

/// Ağ hatasının kullanıcıya gösterilen hâli (teknik ayrıntı hata zincirinde ve günlükte kalır).
fn http_text(e: &reqwest::Error) -> String {
    let host = e.url().and_then(|u| u.host_str()).unwrap_or("sunucu");
    if let Some(s) = e.status() {
        return format!("ağ hatası: {host} isteği reddetti ({})", s.as_u16());
    }
    if e.is_timeout() {
        return format!("ağ hatası: {host} zamanında yanıt vermedi");
    }
    if e.is_connect() {
        return format!("ağ hatası: {host} adresine bağlanılamadı, internet bağlantını denetle");
    }
    if e.is_body() || e.is_decode() {
        return format!("ağ hatası: {host} ile bağlantı yarıda kesildi");
    }
    format!("ağ hatası: {e}")
}

pub type Result<T> = std::result::Result<T, Error>;

/// Gövdesi yeniden kurulabilen istek (yedek yolda yinelemek için).
#[derive(Debug, Clone)]
pub struct Request {
    pub method: reqwest::Method,
    pub url: String,
    pub json: Option<serde_json::Value>,
    /// Ham gövde ve içerik türü (ör. skin PNG'si).
    pub body: Option<(bytes::Bytes, &'static str)>,
    /// Diskten akıtılan gövde (belleğe alınmaz; her denemede yeniden açılır).
    pub file: Option<(std::path::PathBuf, &'static str)>,
}

impl Request {
    pub fn get(url: &str) -> Self {
        Self { method: reqwest::Method::GET, url: url.into(), json: None, body: None, file: None }
    }
    pub fn post(url: &str, body: &serde_json::Value) -> Self {
        Self { method: reqwest::Method::POST, url: url.into(), json: Some(body.clone()), body: None, file: None }
    }
    pub fn put(url: &str, body: &serde_json::Value) -> Self {
        Self { method: reqwest::Method::PUT, url: url.into(), json: Some(body.clone()), body: None, file: None }
    }
    pub fn put_bytes(url: &str, body: bytes::Bytes, content_type: &'static str) -> Self {
        Self { method: reqwest::Method::PUT, url: url.into(), json: None, body: Some((body, content_type)), file: None }
    }
    pub fn post_bytes(url: &str, body: bytes::Bytes, content_type: &'static str) -> Self {
        Self { method: reqwest::Method::POST, url: url.into(), json: None, body: Some((body, content_type)), file: None }
    }
    pub fn post_file(url: &str, path: &std::path::Path, content_type: &'static str) -> Self {
        Self { method: reqwest::Method::POST, url: url.into(), json: None, body: None, file: Some((path.to_path_buf(), content_type)) }
    }
    pub fn delete(url: &str) -> Self {
        Self { method: reqwest::Method::DELETE, url: url.into(), json: None, body: None, file: None }
    }
}

/// Paylaşılan HTTP istemcisi.
#[derive(Clone)]
pub struct Net {
    client: reqwest::Client,
    /// Büyük indirmeler (vulu sunucusu): yalnız HTTP/1.1. HTTP/2 bütün dosyaları tek bağlantıdan geçirir ve sunucuya giden
    /// yolda bağlantı başına hız sınırlı; ayrı bağlantılar birkaç kat hızlı.
    bulk: reqwest::Client,
    server: Option<Arc<State>>,
    token: Arc<RwLock<Option<String>>>,
    /// `MIRRORS`; testler kendi sunucusunu koyar.
    mirrors: Arc<Vec<(String, String)>>,
}

/// Aynı dosyaları sunan ikinci adresler (asıl → ayna). Forge'un deposu ara sıra var olan dosyaya da 404 der; CreeperHost,
/// Forge kurucusunun kendi ayna listesindeki adrestir (`files.minecraftforge.net/mirror-brand.list`).
const MIRRORS: &[(&str, &str)] = &[("https://maven.minecraftforge.net/", "https://maven.creeperhost.net/")];
/// Asıl adres ve aynası kaç tur denenir; turlar arasında beklenir.
const MIRROR_ROUNDS: u64 = 3;

fn default_mirrors() -> Arc<Vec<(String, String)>> {
    Arc::new(MIRRORS.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect())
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
        let client = builder().build()?;
        Ok(Self { bulk: client.clone(), client, server: None, token: Default::default(), mirrors: default_mirrors() })
    }

    /// vulu sunucusuna yedekli bağlanan istemci.
    pub fn with_server(cfg: ServerConfig) -> Result<Self> {
        let state = Arc::new(State::new(cfg));
        let client = builder().dns_resolver(Arc::new(ServerResolver(state.clone()))).build()?;
        let bulk = builder().dns_resolver(Arc::new(ServerResolver(state.clone()))).http1_only().build()?;
        Ok(Self { client, bulk, server: Some(state), token: Default::default(), mirrors: default_mirrors() })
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

    fn build(&self, client: &reqwest::Client, req: &Request, url: &str, auth: bool) -> reqwest::RequestBuilder {
        let mut b = client.request(req.method.clone(), url);
        if let Some(j) = &req.json {
            b = b.json(j);
        }
        if let Some((bytes, ct)) = &req.body {
            b = b.header(reqwest::header::CONTENT_TYPE, *ct).body(bytes.clone());
        }
        if let Some((path, ct)) = &req.file {
            b = b.header(reqwest::header::CONTENT_TYPE, *ct);
            // Açılamazsa gövde hemen hata verir: istek boş gövdeyle gitmez (yinelemede ya da Worker yolunda)
            match std::fs::File::open(path).and_then(|f| Ok((f.metadata()?.len(), f))) {
                Ok((len, f)) => {
                    let stream = tokio_util::io::ReaderStream::new(tokio::fs::File::from_std(f));
                    b = b.header(reqwest::header::CONTENT_LENGTH, len).body(reqwest::Body::wrap_stream(stream));
                }
                Err(e) => {
                    let failing = futures_util::stream::once(async move { Err::<bytes::Bytes, std::io::Error>(e) });
                    b = b.header(reqwest::header::CONTENT_LENGTH, 1u64).body(reqwest::Body::wrap_stream(failing));
                }
            }
        }
        if auth && let Some(t) = self.token() {
            b = b.bearer_auth(t);
        }
        b
    }

    /// İsteği gönderir. Sunucu adresleri yedek zincirinden geçer; diğerleri doğrudan. Durum kodu denetlenmez.
    pub async fn send(&self, req: Request) -> Result<reqwest::Response> {
        self.send_on(&self.client, req).await
    }

    /// Büyük dosya için `send`: vulu sunucusunda her indirme kendi bağlantısından gider.
    pub async fn send_download(&self, url: &str) -> Result<reqwest::Response> {
        self.send_on(self.download_client(url), Request::get(url)).await
    }

    fn download_client(&self, url: &str) -> &reqwest::Client {
        let own = self.server.as_ref().is_some_and(|s| s.is_server_url(url));
        if own { &self.bulk } else { &self.client }
    }

    /// Yarıda kalan ya da bozuk inen dosyanın öteki yolu: vulu sunucusunda Worker (Worker etkinse sunucunun kendisi),
    /// CurseForge'da asıl dağıtım adresi. Öteki yol yoksa ya da o da olmazsa `send_download`.
    pub(crate) async fn send_download_other_way(&self, url: &str) -> Result<reqwest::Response> {
        let client = self.download_client(url);
        let Some(state) = self.server.clone().filter(|s| s.is_server_url(url)) else {
            // edge yalnız mediafilez'e yönlendirir; aynı yol orada doğrudan iner
            if let Some(path) = url.strip_prefix("https://edge.forgecdn.net/") {
                return self.send_download(&format!("https://mediafilez.forgecdn.net/{path}")).await;
            }
            return self.send_download(url).await;
        };
        let req = Request::get(url);
        if state.relay_active() {
            if let Ok(resp) = self.build(client, &req, url, true).send().await
                && resp.status().is_success()
                && !state.is_blocked(url, &resp)
            {
                return Ok(resp);
            }
        } else if let Some(resp) = self.via_relay(client, &state, &req).await
            && resp.status().is_success()
        {
            return Ok(resp);
        }
        self.send_download(url).await
    }

    async fn send_on(&self, client: &reqwest::Client, req: Request) -> Result<reqwest::Response> {
        let Some(state) = self.server.clone().filter(|s| s.is_server_url(&req.url)) else {
            return self.send_other(client, &req).await;
        };
        if state.relay_active()
            && let Some(resp) = self.via_relay(client, &state, &req).await
        {
            return Ok(resp);
        }
        let mut result = self.build(client, &req, &req.url, true).send().await;
        // Yalnız bağlantı hiç kurulamadıysa yinelenir: istek sunucuya ulaştıysa (okuma zaman aşımı, kopan cevap)
        // yeniden göndermek tek kullanımlık işlemleri (ör. /auth/refresh rotasyonu) bozar.
        if let Err(e) = &result
            && e.is_connect()
            && !state.in_fallback()
        {
            state.enter_fallback();
            result = self.build(client, &req, &req.url, true).send().await;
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
            Ok(resp) => Ok(self.via_relay(client, &state, &req).await.unwrap_or(resp)),
            Err(e) if e.is_connect() => self.via_relay(client, &state, &req).await.ok_or(Error::Http(e)),
            Err(e) => Err(Error::Http(e)),
        }
    }

    /// Dış adres. Aynası olan adreste 404 dosyanın olmadığını göstermez: aynaya sorulur, o da veremezse kısa aralarla
    /// ikisi yeniden denenir. Hiçbiri vermezse asıl adresin yanıtı döner.
    async fn send_other(&self, client: &reqwest::Client, req: &Request) -> Result<reqwest::Response> {
        let mirror = self.mirrors.iter().find_map(|(from, to)| Some(format!("{to}{}", req.url.strip_prefix(from.as_str())?)));
        let Some(mirror) = mirror.filter(|_| req.method == reqwest::Method::GET) else { return self.send_direct(client, req).await };
        let mirror = Request::get(&mirror);
        let status = |r: &Result<reqwest::Response>| r.as_ref().ok().map(reqwest::Response::status);
        let mut round = 1;
        loop {
            let own = self.send_direct(client, req).await;
            if status(&own).is_some_and(|s| s.is_success()) {
                return own;
            }
            let other = self.send_direct(client, &mirror).await;
            if status(&other).is_some_and(|s| s.is_success()) {
                return other;
            }
            let missing = |r| status(r) == Some(reqwest::StatusCode::NOT_FOUND);
            // 404 dışındaki hataları indirme katmanı yineler; iki turda da ikisi "yok" dediyse dosya gerçekten yoktur
            if !missing(&own) || round == MIRROR_ROUNDS || (round > 1 && missing(&other)) {
                return own;
            }
            tokio::time::sleep(std::time::Duration::from_secs(round)).await;
            round += 1;
        }
    }

    /// Bağlantı kurulamazsa (ağın DNS'i adı çözmüyor ya da yanlış yere gönderiyor) DoH adresleriyle bir kez daha.
    async fn send_direct(&self, client: &reqwest::Client, req: &Request) -> Result<reqwest::Response> {
        let since = std::time::Instant::now();
        let result = self.build(client, req, &req.url, false).send().await;
        if let Err(e) = &result
            && e.is_connect()
            && let Some(state) = &self.server
            // yönlendirme izlendiyse bağlanılamayan adres isteğinkinden farklıdır
            && let Some(host) = e.url().and_then(|u| u.host_str())
            && state.rescue(host, since).await
        {
            return Ok(self.build(client, req, &req.url, false).send().await?);
        }
        Ok(result?)
    }

    async fn via_relay(&self, client: &reqwest::Client, state: &State, req: &Request) -> Option<reqwest::Response> {
        for url in state.relay_urls(&req.url) {
            if let Ok(resp) = self.build(client, req, &url, true).send().await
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

    /// `{api_base}{path}` (kimlikli istekler için; `send` sunucu adresine token ekler).
    pub fn api_url(&self, path: &str) -> String {
        let base = self.server().map(ServerConfig::api_base).unwrap_or_default();
        format!("{base}{path}")
    }

    pub async fn api_get<T: serde::de::DeserializeOwned>(&self, path: &str) -> Result<T> {
        self.api(Request::get(&self.api_url(path))).await
    }

    pub async fn api_post<T: serde::de::DeserializeOwned>(&self, path: &str, body: &serde_json::Value) -> Result<T> {
        self.api(Request::post(&self.api_url(path), body)).await
    }

    pub async fn api_put<T: serde::de::DeserializeOwned>(&self, path: &str, body: &serde_json::Value) -> Result<T> {
        self.api(Request::put(&self.api_url(path), body)).await
    }

    pub async fn api_put_bytes<T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
        body: bytes::Bytes,
        content_type: &'static str,
    ) -> Result<T> {
        self.api(Request::put_bytes(&self.api_url(path), body, content_type)).await
    }

    /// Dosyayı gövde olarak akıtır (ör. paket zip'i). Dosya açılamıyorsa istek gönderilmez.
    pub async fn api_post_file<T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
        file: &std::path::Path,
        content_type: &'static str,
    ) -> Result<T> {
        std::fs::File::open(file).map_err(|source| Error::Io { path: file.display().to_string(), source })?;
        self.api(Request::post_file(&self.api_url(path), file, content_type)).await
    }

    pub async fn api_delete<T: serde::de::DeserializeOwned>(&self, path: &str) -> Result<T> {
        self.api(Request::delete(&self.api_url(path))).await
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
    use super::*;
    use crate::testsrv::{Reply, serve};

    fn local(port: u16) -> Net {
        Net::with_server(ServerConfig {
            base: format!("http://127.0.0.1:{port}"),
            static_addrs: vec![],
            doh: vec![],
            relays: vec![],
            cache_path: None,
        })
        .unwrap()
    }

    #[test]
    fn crate_name_matches() {
        assert_eq!(super::crate_name(), "vulu-net");
    }

    #[tokio::test]
    async fn put_bytes_sends_raw_body_with_content_type() {
        let srv = serve(|_, _| Reply::json(r#"{"ok":true}"#)).await;
        let net = local(srv.port);
        net.set_token(Some("jwt".into()));
        let png = bytes::Bytes::from_static(b"\x89PNG\r\n\x1a\nveri");
        let v: serde_json::Value = net.api_put_bytes("/users/me/skin?model=slim", png.clone(), "image/png").await.unwrap();
        assert_eq!(v["ok"], true);
        let seen = srv.seen.lock().unwrap()[0].clone();
        assert_eq!(seen.method, "PUT");
        assert_eq!(seen.path, "/api/users/me/skin?model=slim");
        assert_eq!(seen.content_type.as_deref(), Some("image/png"));
        assert_eq!(seen.raw, png.to_vec());
        assert_eq!(seen.auth.as_deref(), Some("Bearer jwt"));
    }

    #[tokio::test]
    async fn post_file_streams_body_with_length() {
        let srv = serve(|_, _| Reply::json(r#"{"fileId":"f1","size":5}"#)).await;
        let net = local(srv.port);
        net.set_token(Some("jwt".into()));
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("a.zip");
        std::fs::write(&f, b"PK\x03\x04z").unwrap();
        let v: serde_json::Value = net.api_post_file("/packs/files?kind=overrides", &f, "application/octet-stream").await.unwrap();
        assert_eq!(v["fileId"], "f1");
        let seen = srv.seen.lock().unwrap()[0].clone();
        assert_eq!((seen.method.as_str(), seen.path.as_str()), ("POST", "/api/packs/files?kind=overrides"));
        assert_eq!(seen.raw, b"PK\x03\x04z");
        assert_eq!(seen.auth.as_deref(), Some("Bearer jwt"));
        let missing = net.api_post_file::<serde_json::Value>("/x", &dir.path().join("yok"), "a/b").await.unwrap_err();
        assert!(matches!(missing, Error::Io { .. }), "{missing:?}");
        // Ön denetimden sonra kaybolan dosya (yineleme, Worker yolu): boş gövdeyle istek gitmez, hata döner
        let gone = net.send(Request::post_file(&net.api_url("/x"), &dir.path().join("yok"), "a/b")).await;
        assert!(gone.is_err());
    }

    #[tokio::test]
    async fn api_put_json_and_delete_methods() {
        let srv = serve(|i, _| if i == 0 { Reply::json("{}") } else { Reply::status(404, r#"{"error":"yok","code":"nope"}"#) }).await;
        let net = local(srv.port);
        let _: serde_json::Value = net.api_put("/users/me/skin/model", &serde_json::json!({"model":"slim"})).await.unwrap();
        let err = net.api_delete::<serde_json::Value>("/users/me/skin").await.unwrap_err();
        assert!(matches!(err, Error::Api { status: 404, ref message, .. } if message == "yok"), "{err:?}");
        let seen = srv.seen.lock().unwrap().clone();
        assert_eq!((seen[0].method.as_str(), seen[0].body.as_str()), ("PUT", r#"{"model":"slim"}"#));
        assert_eq!(seen[1].method, "DELETE");
    }

    /// Forge'un deposu var olan dosyaya ara sıra 404 der: aynası, o da veremezse sonraki tur verir.
    #[tokio::test]
    async fn false_404_falls_back_to_mirror_then_retries() {
        let own = serve(|i, p| if i == 0 || p.contains("yok") { Reply::status(404, "") } else { Reply::json("asil") }).await;
        let mirror = serve(|_, p| if p == "/m/a.jar" { Reply::json("ayna") } else { Reply::status(404, "") }).await;
        let mut net = Net::new().unwrap();
        net.mirrors = Arc::new(vec![(format!("http://127.0.0.1:{}/", own.port), format!("http://127.0.0.1:{}/m/", mirror.port))]);
        let url = |p: &str| format!("http://127.0.0.1:{}/{p}", own.port);
        assert_eq!(net.get_bytes(&url("a.jar")).await.unwrap(), "ayna");
        assert_eq!(net.get_bytes(&url("b.jar")).await.unwrap(), "asil");
        assert_eq!(mirror.hits(), 1, "asıl adres verince aynaya gidilmez");

        let dir = tempfile::tempdir().unwrap();
        let item = |p: &str| DownloadItem { sha512: None, url: url(p), path: dir.path().join("x"), sha1: None, size: None };
        let err = net.download_all(vec![item("yok.jar")], 1, |_, _| {}).await.unwrap_err();
        assert!(err.to_string().contains("404"), "{err}");
        assert_eq!(mirror.hits(), 3, "gerçekten olmayan dosya iki turda bırakılır");
    }
}
