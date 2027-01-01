//! vulu sunucusuna yedekli bağlantı (C# `ServerConnection` karşılığı).
//!
//! Normalde sistem DNS'i. Bağlantı kurulamazsa 10 dakikalık yedek moda geçilir: çözümleyici sırayla son çalışan adresi,
//! DoH sonuçlarını ve sabit IP'leri verir (TLS yine alan adıyla kurulur). Bu da olmazsa ya da ağ `/api/` isteğine HTML
//! engelleme sayfası dönerse istekler 10 dakika Cloudflare Worker'a yönlendirilir.
//!
//! Dış adreslerde (CurseForge, Mojang…) Worker yoktur; bağlantı kurulamazsa adın DoH'taki adresleri denenir.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use reqwest::dns::{Addrs, Name, Resolve, Resolving};

/// Yedek modun ve Worker yönlendirmesinin süresi (C# ile aynı).
pub const FALLBACK_FOR: Duration = Duration::from_secs(10 * 60);

#[derive(Debug, Clone)]
pub struct ServerConfig {
    /// Sunucu kökü, sonda `/` olmadan: `https://vuluvulu.com.tr`.
    pub base: String,
    /// DNS hiç çalışmazsa denenecek sabit adresler.
    pub static_addrs: Vec<IpAddr>,
    /// DoH JSON uç noktaları (`?name=..&type=A` eklenir).
    pub doh: Vec<String>,
    /// Worker kökleri; istek yolu olduğu gibi eklenir.
    pub relays: Vec<String>,
    /// Son çalışan yedek adresin saklandığı dosya (`server-address.txt`).
    pub cache_path: Option<PathBuf>,
}

impl ServerConfig {
    pub fn vulu(cache_path: Option<PathBuf>) -> Self {
        Self {
            base: "https://vuluvulu.com.tr".into(),
            static_addrs: vec![IpAddr::from([185, 157, 46, 169])],
            doh: vec![
                "https://1.1.1.1/dns-query".into(),
                "https://8.8.8.8/resolve".into(),
                "https://9.9.9.9:5053/dns-query".into(),
            ],
            relays: vec!["https://vulu-relay.ardakaradag81.workers.dev".into()],
            cache_path,
        }
    }

    pub fn host(&self) -> &str {
        let rest = self.base.split_once("://").map_or(self.base.as_str(), |(_, r)| r);
        let host = rest.split(['/', '?']).next().unwrap_or(rest);
        // Port varsa at (IPv6 köşeli ayraçlı adresleri sunucu adı olarak kullanmıyoruz)
        host.rsplit_once(':').map_or(host, |(h, _)| h)
    }

    pub fn api_base(&self) -> String {
        format!("{}/api", self.base)
    }
}

/// Bağlantı durumu: çözümleyici ile istek katmanı paylaşır.
pub(crate) struct State {
    pub cfg: ServerConfig,
    fallback_until: Mutex<Option<Instant>>,
    relay_until: Mutex<Option<Instant>>,
    last_good: Mutex<Option<IpAddr>>,
    doh_cache: Mutex<Option<(Instant, Vec<IpAddr>)>>,
    doh_client: reqwest::Client,
    /// Bağlanılamayan dış adresler: ne zaman soruldu, DoH'un verdiği adresler (boş: bulunamadı).
    rescued: Mutex<HashMap<String, (Instant, Vec<IpAddr>)>>,
    /// Testler: sistem DNS'i yerine bu sonuç (None = çözülemedi).
    #[cfg(test)]
    pub direct_override: Mutex<Option<Option<Vec<IpAddr>>>>,
}

impl State {
    pub fn new(cfg: ServerConfig) -> Self {
        let last_good = cfg
            .cache_path
            .as_ref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| s.trim().parse().ok());
        crate::ensure_tls();
        let doh_client = reqwest::Client::builder()
            .user_agent(concat!("vulu/", env!("CARGO_PKG_VERSION")))
            .timeout(Duration::from_secs(4))
            .build()
            .expect("DoH istemcisi");
        Self {
            cfg,
            fallback_until: Mutex::new(None),
            relay_until: Mutex::new(None),
            last_good: Mutex::new(last_good),
            doh_cache: Mutex::new(None),
            doh_client,
            rescued: Mutex::default(),
            #[cfg(test)]
            direct_override: Mutex::new(None),
        }
    }

    fn active(slot: &Mutex<Option<Instant>>) -> bool {
        slot.lock().unwrap().is_some_and(|t| Instant::now() < t)
    }

    pub fn in_fallback(&self) -> bool {
        Self::active(&self.fallback_until)
    }

    pub fn enter_fallback(&self) {
        *self.fallback_until.lock().unwrap() = Some(Instant::now() + FALLBACK_FOR);
    }

    pub fn relay_active(&self) -> bool {
        !self.cfg.relays.is_empty() && Self::active(&self.relay_until)
    }

    pub fn enter_relay(&self) {
        *self.relay_until.lock().unwrap() = Some(Instant::now() + FALLBACK_FOR);
    }

    /// Yedek yoldan çalışan adres: hem bellekte hem diskte tutulur.
    pub fn remember(&self, ip: IpAddr) {
        let mut g = self.last_good.lock().unwrap();
        if *g == Some(ip) {
            return;
        }
        *g = Some(ip);
        if let Some(p) = &self.cfg.cache_path {
            if let Some(dir) = p.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let _ = std::fs::write(p, ip.to_string());
        }
    }

    /// Doğrudan yol çalışıyor: saklanan yedek adres unutulur.
    pub fn forget(&self) {
        if self.last_good.lock().unwrap().take().is_some()
            && let Some(p) = &self.cfg.cache_path
        {
            let _ = std::fs::remove_file(p);
        }
    }

    pub fn is_server_url(&self, url: &str) -> bool {
        url.strip_prefix(&self.cfg.base).is_some_and(|r| r.is_empty() || r.starts_with(['/', '?']))
    }

    /// Engelleme sayfası mı: API ya da sürüm adresine HTML geldiyse ağ araya giriyor.
    pub fn is_blocked(&self, url: &str, resp: &reqwest::Response) -> bool {
        let Some(path) = url.strip_prefix(&self.cfg.base) else { return false };
        if !(path.starts_with("/api/") || path.starts_with("/releases/")) {
            return false;
        }
        resp.headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.to_ascii_lowercase().starts_with("text/html"))
    }

    pub fn relay_urls(&self, url: &str) -> Vec<String> {
        let Some(path) = url.strip_prefix(&self.cfg.base) else { return vec![] };
        self.cfg.relays.iter().map(|r| format!("{}{path}", r.trim_end_matches('/'))).collect()
    }

    async fn direct(&self, host: &str) -> Option<Vec<IpAddr>> {
        #[cfg(test)]
        if let Some(o) = self.direct_override.lock().unwrap().clone() {
            return o;
        }
        let addrs: Vec<IpAddr> = tokio::net::lookup_host((host, 0)).await.ok()?.map(|a| a.ip()).collect();
        (!addrs.is_empty()).then_some(addrs)
    }

    async fn doh(&self, host: &str) -> Vec<IpAddr> {
        if let Some((at, ips)) = self.doh_cache.lock().unwrap().clone()
            && at.elapsed() < FALLBACK_FOR
        {
            return ips;
        }
        let ips = self.ask_doh(host).await;
        if !ips.is_empty() {
            *self.doh_cache.lock().unwrap() = Some((Instant::now(), ips.clone()));
        }
        ips
    }

    async fn ask_doh(&self, host: &str) -> Vec<IpAddr> {
        for endpoint in &self.cfg.doh {
            let req = self
                .doh_client
                .get(format!("{endpoint}?name={host}&type=A"))
                .header(reqwest::header::ACCEPT, "application/dns-json");
            let Ok(resp) = req.send().await else { continue };
            let Ok(v) = resp.json::<serde_json::Value>().await else { continue };
            let ips: Vec<IpAddr> = v["Answer"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|a| a["type"].as_u64() == Some(1))
                .filter_map(|a| a["data"].as_str()?.parse().ok())
                .collect();
            if !ips.is_empty() {
                return ips;
            }
        }
        Vec::new()
    }

    /// Dış adrese bağlanılamadı: adresleri DoH'tan alınır. `since`te başlayan istek yinelenmeli mi? DoH adresleri o istekten
    /// önce de biliniyorsa zaten onlar denenmiştir.
    pub async fn rescue(&self, host: &str, since: Instant) -> bool {
        // Bulunamayan ad kısa süre yeniden sorulmaz (internet yokken her dosya için beklenmesin)
        const MISS: Duration = Duration::from_secs(60);
        if host.parse::<IpAddr>().is_ok() || self.cfg.doh.is_empty() {
            return false;
        }
        if let Some((at, ips)) = self.rescued.lock().unwrap().get(host)
            && at.elapsed() < if ips.is_empty() { MISS } else { FALLBACK_FOR }
        {
            return !ips.is_empty() && *at > since;
        }
        let ips = self.ask_doh(host).await;
        let found = !ips.is_empty();
        self.rescued.lock().unwrap().insert(host.to_string(), (Instant::now(), ips));
        found
    }

    /// Dış adın adresleri: kurtarılmışsa önce DoH'unkiler, sonra sistemin verdiği.
    async fn resolve_other(&self, host: &str) -> std::io::Result<Vec<IpAddr>> {
        let mut out = match self.rescued.lock().unwrap().get(host) {
            Some((at, ips)) if at.elapsed() < FALLBACK_FOR => ips.clone(),
            _ => Vec::new(),
        };
        match tokio::net::lookup_host((host, 0)).await {
            Ok(system) => {
                for ip in system.map(|a| a.ip()) {
                    if !out.contains(&ip) {
                        out.push(ip);
                    }
                }
            }
            Err(e) if out.is_empty() => return Err(e),
            Err(_) => {}
        }
        Ok(out)
    }

    /// Sunucu adının adresleri. Port 0: bağlayıcı adresteki portu (yoksa 443) koyar.
    async fn resolve_server(&self, host: &str) -> Vec<IpAddr> {
        if !self.in_fallback() {
            return self.direct(host).await.unwrap_or_default();
        }
        let mut out: Vec<IpAddr> = Vec::new();
        let last = *self.last_good.lock().unwrap();
        out.extend(last);
        out.extend(self.doh(host).await);
        out.extend(self.cfg.static_addrs.iter().copied());
        let mut seen = std::collections::HashSet::new();
        out.retain(|ip| seen.insert(*ip));
        out
    }
}

/// reqwest'e takılan çözümleyici: sunucu adı için yedek zincirini uygular, diğer adlar sistem DNS'i.
pub(crate) struct ServerResolver(pub Arc<State>);

impl Resolve for ServerResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let state = self.0.clone();
        Box::pin(async move {
            let host = name.as_str().to_string();
            let ips = if host.eq_ignore_ascii_case(state.cfg.host()) {
                state.resolve_server(&host).await
            } else {
                state.resolve_other(&host).await?
            };
            if ips.is_empty() {
                return Err(format!("{host} çözülemedi").into());
            }
            let addrs: Addrs = Box::new(ips.into_iter().map(|ip| SocketAddr::new(ip, 0)));
            Ok(addrs)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testsrv::{Reply, serve};
    use crate::{Net, Request};

    const LOCAL: [u8; 4] = [127, 0, 0, 1];

    fn cfg(port: u16, relays: Vec<String>, cache: Option<PathBuf>) -> ServerConfig {
        ServerConfig {
            base: format!("http://vulu.test:{port}"),
            static_addrs: vec![IpAddr::from(LOCAL)],
            doh: vec![],
            relays,
            cache_path: cache,
        }
    }

    #[test]
    fn host_and_api_base() {
        let c = ServerConfig::vulu(None);
        assert_eq!(c.host(), "vuluvulu.com.tr");
        assert_eq!(c.api_base(), "https://vuluvulu.com.tr/api");
        assert_eq!(cfg(81, vec![], None).host(), "vulu.test");
        let s = State::new(cfg(81, vec![], None));
        assert!(s.is_server_url("http://vulu.test:81/api/x"));
        assert!(!s.is_server_url("http://vulu.test:8123/api/x"));
        assert!(!s.is_server_url("https://cdn.modrinth.com/x"));
    }

    #[tokio::test]
    async fn dns_failure_falls_back_to_static_address_and_remembers_it() {
        let srv = serve(|_, _| Reply::json(r#"{"ok":true}"#)).await;
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("server-address.txt");
        let net = Net::with_server(cfg(srv.port, vec![], Some(cache.clone()))).unwrap();
        *net.state().direct_override.lock().unwrap() = Some(None);

        let v: serde_json::Value = net.api_get("/ping").await.unwrap();
        assert_eq!(v["ok"], true);
        assert!(net.state().in_fallback());
        assert_eq!(std::fs::read_to_string(&cache).unwrap(), "127.0.0.1");
        assert_eq!(srv.seen.lock().unwrap()[0].path, "/api/ping");
    }

    #[tokio::test]
    async fn working_direct_path_forgets_saved_address() {
        let srv = serve(|_, _| Reply::json("{}")).await;
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("server-address.txt");
        std::fs::write(&cache, "10.9.9.9").unwrap();
        let net = Net::with_server(cfg(srv.port, vec![], Some(cache.clone()))).unwrap();
        *net.state().direct_override.lock().unwrap() = Some(Some(vec![IpAddr::from(LOCAL)]));

        let _: serde_json::Value = net.api_get("/ping").await.unwrap();
        assert!(!net.state().in_fallback());
        assert!(!cache.exists());
    }

    #[tokio::test]
    async fn doh_answer_is_used_in_fallback() {
        let doh = serve(|_, path| {
            assert!(path.contains("name=vulu.test"), "{path}");
            Reply::json(r#"{"Answer":[{"type":5,"data":"x."},{"type":1,"data":"127.0.0.1"}]}"#)
        })
        .await;
        let srv = serve(|_, _| Reply::json("{}")).await;
        let mut c = cfg(srv.port, vec![], None);
        c.static_addrs = vec![];
        c.doh = vec![format!("http://127.0.0.1:{}/dns-query", doh.port)];
        let net = Net::with_server(c).unwrap();
        *net.state().direct_override.lock().unwrap() = Some(None);

        let _: serde_json::Value = net.api_get("/ping").await.unwrap();
        assert_eq!(doh.hits(), 1);
        assert_eq!(srv.hits(), 1);
    }

    #[tokio::test]
    async fn html_block_page_moves_to_relay_and_stays_there() {
        let blocked = serve(|_, _| Reply::html("<html>erişim engellendi</html>")).await;
        let relay = serve(|_, _| Reply::json(r#"{"via":"relay"}"#)).await;
        let net = Net::with_server(cfg(blocked.port, vec![format!("http://127.0.0.1:{}", relay.port)], None)).unwrap();
        *net.state().direct_override.lock().unwrap() = Some(Some(vec![IpAddr::from(LOCAL)]));
        net.set_token(Some("jwt-1".into()));

        let body = serde_json::json!({"a": 1});
        let v: serde_json::Value = net.api_post("/auth/x", &body).await.unwrap();
        assert_eq!(v["via"], "relay");
        assert!(net.state().relay_active());
        // İkinci istek doğrudan sunucuya hiç uğramaz
        let _: serde_json::Value = net.api_get("/y").await.unwrap();
        assert_eq!(blocked.hits(), 1);
        let seen = relay.seen.lock().unwrap().clone();
        assert_eq!(seen.iter().map(|s| s.path.as_str()).collect::<Vec<_>>(), ["/api/auth/x", "/api/y"]);
        assert!(seen.iter().all(|s| s.auth.as_deref() == Some("Bearer jwt-1")), "{seen:?}");
    }

    #[tokio::test]
    async fn request_that_reached_the_server_is_not_replayed() {
        // Sunucu isteği okur, cevap vermeden bağlantıyı kapatır: istek ulaşmış olabilir (ör. /auth/refresh döndürüldü).
        // Yeniden göndermek token ailesini iptal ettirir; ne doğrudan yinelenir ne Worker'a gider.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let hits = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let h = hits.clone();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                h.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let mut buf = [0u8; 4096];
                let _ = tokio::io::AsyncReadExt::read(&mut s, &mut buf).await;
                drop(s);
            }
        });
        let relay = serve(|_, _| Reply::json("{}")).await;
        let net = Net::with_server(cfg(port, vec![format!("http://127.0.0.1:{}", relay.port)], None)).unwrap();
        *net.state().direct_override.lock().unwrap() = Some(Some(vec![IpAddr::from(LOCAL)]));
        let r = net.api_post::<serde_json::Value>("/auth/refresh", &serde_json::json!({"refreshToken": "r1"})).await;
        assert!(r.is_err());
        assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 1, "yinelenmemeli");
        assert_eq!(relay.hits(), 0, "Worker'a da gitmemeli");
    }

    #[tokio::test]
    async fn unreachable_foreign_host_is_retried_with_doh_addresses() {
        let doh = serve(|_, path| {
            Reply::json(if path.contains("name=cdn.invalid") { r#"{"Answer":[{"type":1,"data":"127.0.0.1"}]}"# } else { "{}" })
        })
        .await;
        let cdn = serve(|_, _| Reply::json(r#"{"ok":true}"#)).await;
        let mut c = cfg(9, vec![], None);
        c.doh = vec![format!("http://127.0.0.1:{}/dns-query", doh.port)];
        let net = Net::with_server(c).unwrap();
        net.set_token(Some("gizli".into()));
        // `.invalid` sistem DNS'inde hiç çözülmez (RFC 6761)
        let url = format!("http://cdn.invalid:{}/a.jar", cdn.port);
        for _ in 0..2 {
            assert!(net.send(Request::get(&url)).await.unwrap().status().is_success());
        }
        assert_eq!((doh.hits(), cdn.hits()), (1, 2), "ikinci istek bilinen adresi kullanır");
        assert_eq!(cdn.seen.lock().unwrap()[0].auth, None);
        // DoH da bilmiyorsa hata döner ve hemen yeniden sorulmaz
        for _ in 0..2 {
            assert!(net.send(Request::get("http://yok.invalid/a")).await.is_err());
        }
        assert_eq!(doh.hits(), 2);
    }

    #[tokio::test]
    async fn broken_download_switches_to_the_relay() {
        use sha1::Digest;
        let body = r#"{"mod":1}"#;
        let item = |port: u16, dir: &std::path::Path| crate::DownloadItem {
            url: format!("http://vulu.test:{port}/api/packs/blob/x"),
            path: dir.join("a.jar"),
            sha1: Some(hex::encode(sha1::Sha1::digest(body))),
            size: Some(body.len() as u64),
            sha512: None,
        };
        let dir = tempfile::tempdir().unwrap();
        // Ağ dosyayı bozuyor ya da kesiyor: doğrudan yol bir kez denenir, yineleme Worker'dan gider
        let broken = serve(|_, _| Reply::json("{")).await;
        let relay = serve(move |_, _| Reply::json(body)).await;
        let net = Net::with_server(cfg(broken.port, vec![format!("http://127.0.0.1:{}", relay.port)], None)).unwrap();
        *net.state().direct_override.lock().unwrap() = Some(Some(vec![IpAddr::from(LOCAL)]));
        net.set_token(Some("jwt".into()));
        net.download_all(vec![item(broken.port, dir.path())], 1, |_, _| {}).await.unwrap();
        assert_eq!((broken.hits(), relay.hits()), (1, 1));
        assert_eq!(relay.seen.lock().unwrap()[0].auth.as_deref(), Some("Bearer jwt"));
        assert!(net.state().relay_active(), "sıradaki dosyalar da Worker'dan iner");

        // Tersi: Worker etkinken bozuk veriyorsa yineleme sunucunun kendisinden
        let good = serve(move |_, _| Reply::json(body)).await;
        let bad_relay = serve(|_, _| Reply::json("{")).await;
        let net = Net::with_server(cfg(good.port, vec![format!("http://127.0.0.1:{}", bad_relay.port)], None)).unwrap();
        *net.state().direct_override.lock().unwrap() = Some(Some(vec![IpAddr::from(LOCAL)]));
        net.state().enter_relay();
        std::fs::remove_file(dir.path().join("a.jar")).unwrap();
        net.download_all(vec![item(good.port, dir.path())], 1, |_, _| {}).await.unwrap();
        assert_eq!((bad_relay.hits(), good.hits()), (1, 1));
    }

    #[tokio::test]
    async fn total_failure_goes_to_relay() {
        let relay = serve(|_, _| Reply::json(r#"{"via":"relay"}"#)).await;
        // Sunucu adresi: dinlemeyen port; sabit IP de aynı yere çıkıyor
        let dead = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let net = Net::with_server(cfg(dead, vec![format!("http://127.0.0.1:{}", relay.port)], None)).unwrap();
        *net.state().direct_override.lock().unwrap() = Some(Some(vec![IpAddr::from(LOCAL)]));

        let v: serde_json::Value = net.api_get("/z").await.unwrap();
        assert_eq!(v["via"], "relay");
        assert!(net.state().in_fallback());
        assert!(net.state().relay_active());
    }

    #[tokio::test]
    async fn api_error_body_becomes_readable_error() {
        let srv = serve(|_, _| Reply::status(401, r#"{"error":"Geçersiz kullanıcı adı veya şifre","code":"invalid"}"#)).await;
        let net = Net::with_server(cfg(srv.port, vec![], None)).unwrap();
        *net.state().direct_override.lock().unwrap() = Some(Some(vec![IpAddr::from(LOCAL)]));
        let err = net.api_get::<serde_json::Value>("/auth/me").await.unwrap_err();
        match err {
            crate::Error::Api { status, message, code } => {
                assert_eq!(status, 401);
                assert_eq!(message, "Geçersiz kullanıcı adı veya şifre");
                assert_eq!(code.as_deref(), Some("invalid"));
            }
            e => panic!("{e:?}"),
        }
        // Token sunucu dışı adrese gitmez
        net.set_token(Some("gizli".into()));
        let other = serve(|_, _| Reply::json("{}")).await;
        let _ = net.send(Request::get(&format!("http://127.0.0.1:{}/x", other.port))).await.unwrap();
        assert_eq!(other.seen.lock().unwrap()[0].auth, None);
    }
}
