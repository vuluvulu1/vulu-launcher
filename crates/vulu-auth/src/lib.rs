//! vulu-auth — vulu hesabıyla giriş (yenileme token'ı keyring'de), oyun oturumu ve authlib-injector.
//!
//! Şifre hiçbir yere yazılmaz. JWT yalnız bellekte (`Net` içinde) durur; yenileme token'ı işletim sisteminin gizli
//! deposundadır. Microsoft girişi yok (kullanıcı kararı, 2026-12-06).

pub mod authlib;
mod profile;
mod session;
mod store;
pub mod community;
pub mod dm;

pub use profile::{Announcement, ELY_URL, Me, announcement, check_skin, ely_skin, me, reset_skin, set_skin_model, skin_png, upload_skin};
pub use session::{GameSession, SkinState, agent_args, game_session};
pub use store::{KeyringStore, MemoryStore, SecretStore};

use serde::Deserialize;
use vulu_net::Net;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Net(#[from] vulu_net::Error),
    #[error("gizli depo kullanılamıyor: {0}")]
    Keyring(String),
    #[error("giriş yapılmamış")]
    NotLoggedIn,
    #[error("oturumun süresi dolmuş, yeniden giriş yap")]
    SessionExpired,
    #[error("hesap devre dışı")]
    Disabled,
    /// Sunucu bu hesabın oynamasına izin vermiyor (ör. Minecraft sahipliği gerekli).
    #[error("{message}")]
    Forbidden { message: String, code: Option<String> },
    #[error("sunucu geçersiz cevap verdi: {0}")]
    Invalid(String),
}

pub type Result<T> = std::result::Result<T, Error>;

/// Girişli hesap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub username: String,
    pub is_admin: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Tokens {
    token: String,
    #[serde(default)]
    is_admin: bool,
    refresh_token: Option<String>,
}

/// Keyring'de hangi hesabın girişli olduğunu tutan kayıt adı.
const CURRENT: &str = "_current";

/// Hesabın yenileme token'ı kaydı (kayıt adlarıyla çakışmasın diye ad alanlı).
fn user_key(username: &str) -> String {
    format!("user:{username}")
}

pub struct Auth<S: SecretStore> {
    net: Net,
    store: S,
    lock: Option<std::path::PathBuf>,
}

impl<S: SecretStore> Auth<S> {
    pub fn new(net: Net, store: S) -> Self {
        Self { net, store, lock: None }
    }

    /// Süreçler arası kilit dosyası: aynı anda iki yenileme aynı token'ı gönderip aileyi iptal ettirmesin.
    pub fn with_lock(mut self, path: &std::path::Path) -> Self {
        self.lock = Some(path.to_path_buf());
        self
    }

    pub fn net(&self) -> &Net {
        &self.net
    }

    /// Kullanıcı adı + şifre → JWT (bellekte) + yenileme token'ı (keyring).
    /// Başka hesap girişliyse onun token'ı sunucuda iptal edilip silinir.
    pub async fn login(&self, username: &str, password: &str) -> Result<Account> {
        self.login_admin_only(username, password, false).await
    }

    /// `admin_only` ise admin olmayan hesap kaydedilmez: yeni token sunucuda iptal edilir, girişli hesap (ör.
    /// launcher'daki oyuncu) yerinde kalır; dönen hesabın `is_admin`'i false olur. vulu Admin için.
    pub async fn login_admin_only(&self, username: &str, password: &str, admin_only: bool) -> Result<Account> {
        let _lock = self.acquire().await?;
        let body = serde_json::json!({ "username": username, "password": password, "refresh": true });
        let t: Tokens = self.net.api_post("/auth/login", &body).await?;
        let refresh = t.refresh_token.ok_or_else(|| Error::Invalid("yenileme token'ı gelmedi".into()))?;
        if admin_only && !t.is_admin {
            self.revoke(&refresh).await;
            return Ok(Account { username: username.to_string(), is_admin: false });
        }
        let previous = self.store.get(CURRENT).ok().flatten().filter(|p| p != username);

        // Keyring yazılamıyorsa giriş tamamlanmış sayılmaz: yarım kayıt silinir, yeni token sunucuda iptal edilir
        if let Err(e) = self.store.set(&user_key(username), &refresh).and_then(|()| self.store.set(CURRENT, username)) {
            let _ = self.store.delete(&user_key(username));
            self.revoke(&refresh).await;
            return Err(e);
        }
        if let Some(prev) = previous {
            if let Ok((Some(old), _)) = self.stored_token(&prev) {
                self.revoke(&old).await;
            }
            let _ = self.store.delete(&user_key(&prev));
            let _ = self.store.delete(&prev);
        }
        self.net.set_token(Some(t.token));
        Ok(Account { username: username.to_string(), is_admin: t.is_admin })
    }

    /// Sunucuda token ailesini siler; ağ hatası yok sayılır.
    async fn revoke(&self, refresh: &str) {
        let body = serde_json::json!({ "refreshToken": refresh });
        let _ = self.net.api_post::<serde_json::Value>("/auth/logout", &body).await;
    }

    /// Hesabın token'ı ve eski (ad alanısız) kayıttan mı geldiği.
    fn stored_token(&self, username: &str) -> Result<(Option<String>, bool)> {
        if let Some(t) = self.store.get(&user_key(username))? {
            return Ok((Some(t), false));
        }
        // `_current` kayıt adıyla çakışan eski adlandırmada kullanıcı adı token sanılmasın
        if username == CURRENT {
            return Ok((None, false));
        }
        Ok((self.store.get(username)?, true))
    }

    /// Kilit dosyasını alır (verilmişse); dönen dosya kapanınca kilit bırakılır.
    async fn acquire(&self) -> Result<Option<std::fs::File>> {
        let Some(path) = self.lock.clone() else { return Ok(None) };
        let f = tokio::task::spawn_blocking(move || -> std::io::Result<std::fs::File> {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let f = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(&path)?;
            f.lock()?;
            Ok(f)
        })
        .await
        .map_err(|e| Error::Invalid(e.to_string()))?
        .map_err(|e| Error::Invalid(format!("oturum kilidi alınamadı: {e}")))?;
        Ok(Some(f))
    }

    /// Kayıtlı yenileme token'ıyla şifresiz giriş. Token döner (rotasyon) ve yenisi saklanır.
    /// Kilit alındıktan sonra keyring okunur: başka süreç az önce döndürdüyse onun yenisi kullanılır.
    pub async fn resume(&self) -> Result<Account> {
        let _lock = self.acquire().await?;
        let username = self.store.get(CURRENT)?.ok_or(Error::NotLoggedIn)?;
        let (refresh, legacy) = self.stored_token(&username)?;
        let refresh = refresh.ok_or(Error::NotLoggedIn)?;
        let body = serde_json::json!({ "refreshToken": refresh });
        let t: Tokens = match self.net.api_post("/auth/refresh", &body).await {
            Ok(t) => t,
            Err(vulu_net::Error::Api { status: 401, .. }) => {
                self.forget(&username)?;
                return Err(Error::SessionExpired);
            }
            Err(vulu_net::Error::Api { status: 403, .. }) => {
                self.forget(&username)?;
                return Err(Error::Disabled);
            }
            Err(e) => return Err(e.into()),
        };
        let next = t.refresh_token.ok_or_else(|| Error::Invalid("yenileme token'ı gelmedi".into()))?;
        self.store.set(&user_key(&username), &next)?;
        if legacy {
            let _ = self.store.delete(&username);
        }
        self.net.set_token(Some(t.token));
        Ok(Account { username, is_admin: t.is_admin })
    }

    /// Sunucudaki token ailesini siler (ağ yoksa yine de yerelde unutur).
    pub async fn logout(&self) -> Result<()> {
        let _lock = self.acquire().await?;
        let Some(username) = self.store.get(CURRENT)? else { return Ok(()) };
        if let (Some(refresh), _) = self.stored_token(&username)? {
            self.revoke(&refresh).await;
        }
        self.forget(&username)?;
        self.net.set_token(None);
        Ok(())
    }

    /// Girişli hesabın adı (ağ yok).
    pub fn current(&self) -> Result<Option<String>> {
        self.store.get(CURRENT)
    }

    fn forget(&self, username: &str) -> Result<()> {
        // mesaj anahtarı da gider (bir sonraki girişte yedeği şifreyle açılır)
        self.store.delete(&dm::store_key(username))?;
        self.store.delete(&user_key(username))?;
        if username != CURRENT {
            self.store.delete(username)?;
        }
        self.store.delete(CURRENT)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use vulu_net::ServerConfig;
    use vulu_net::testsrv::{Reply, serve};

    pub(crate) fn local_net(port: u16) -> Net {
        Net::with_server(ServerConfig {
            base: format!("http://127.0.0.1:{port}"),
            static_addrs: vec![],
            doh: vec![],
            relays: vec![],
            cache_path: None,
        })
        .unwrap()
    }

    #[tokio::test]
    async fn login_stores_refresh_token_and_resume_rotates_it() {
        let srv = serve(|i, path| match (i, path) {
            (0, "/api/auth/login") => Reply::json(r#"{"token":"jwt-a","isAdmin":true,"refreshToken":"r1"}"#),
            (1, "/api/auth/refresh") => Reply::json(r#"{"token":"jwt-b","isAdmin":true,"refreshToken":"r2"}"#),
            _ => Reply::status(500, "{}"),
        })
        .await;
        let auth = Auth::new(local_net(srv.port), MemoryStore::default());
        let acc = auth.login("ali", "sifre123").await.unwrap();
        assert_eq!(acc, Account { username: "ali".into(), is_admin: true });
        assert_eq!(auth.net().token().as_deref(), Some("jwt-a"));
        assert_eq!(auth.store.get("user:ali").unwrap().as_deref(), Some("r1"));
        let login_body: serde_json::Value = serde_json::from_str(&srv.seen.lock().unwrap()[0].body).unwrap();
        assert_eq!(login_body["refresh"], true);
        // Şifre depoya hiç girmez
        assert!(!auth.store.dump().contains("sifre123"));

        let acc = auth.resume().await.unwrap();
        assert_eq!(acc.username, "ali");
        assert_eq!(auth.net().token().as_deref(), Some("jwt-b"));
        assert_eq!(auth.store.get("user:ali").unwrap().as_deref(), Some("r2"));
        let refresh_body: serde_json::Value = serde_json::from_str(&srv.seen.lock().unwrap()[1].body).unwrap();
        assert_eq!(refresh_body["refreshToken"], "r1");
    }

    #[tokio::test]
    async fn wrong_password_shows_server_message() {
        let srv = serve(|_, _| Reply::status(401, r#"{"error":"Geçersiz kullanıcı adı veya şifre"}"#)).await;
        let auth = Auth::new(local_net(srv.port), MemoryStore::default());
        let err = auth.login("ali", "yanlis").await.unwrap_err();
        assert_eq!(err.to_string(), "Geçersiz kullanıcı adı veya şifre");
        assert_eq!(auth.current().unwrap(), None);
    }

    #[tokio::test]
    async fn rejected_refresh_forgets_account() {
        let srv = serve(|_, _| Reply::status(401, r#"{"error":"x","code":"reused"}"#)).await;
        let store = MemoryStore::default();
        store.set(CURRENT, "ali").unwrap();
        store.set("ali", "eski").unwrap();
        let auth = Auth::new(local_net(srv.port), store);
        assert!(matches!(auth.resume().await.unwrap_err(), Error::SessionExpired));
        assert_eq!(auth.current().unwrap(), None);
        assert_eq!(auth.store.get("ali").unwrap(), None);
        assert_eq!(auth.store.get("user:ali").unwrap(), None);
    }

    #[tokio::test]
    async fn network_error_on_resume_keeps_account() {
        let dead = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let store = MemoryStore::default();
        store.set(CURRENT, "ali").unwrap();
        store.set("ali", "r").unwrap();
        let auth = Auth::new(local_net(dead), store);
        assert!(matches!(auth.resume().await.unwrap_err(), Error::Net(_)));
        assert_eq!(auth.current().unwrap().as_deref(), Some("ali"));
    }

    #[tokio::test]
    async fn logout_revokes_on_server_and_clears_store() {
        let srv = serve(|_, _| Reply::json(r#"{"ok":true}"#)).await;
        let store = MemoryStore::default();
        store.set(CURRENT, "ali").unwrap();
        store.set("ali", "r9").unwrap();
        let auth = Auth::new(local_net(srv.port), store);
        auth.logout().await.unwrap();
        let seen = srv.seen.lock().unwrap().clone();
        assert_eq!(seen[0].path, "/api/auth/logout");
        assert!(seen[0].body.contains("r9"));
        assert_eq!(auth.current().unwrap(), None);
        assert_eq!(auth.store.get("ali").unwrap(), None);
        assert_eq!(auth.store.get("user:ali").unwrap(), None);
    }

    /// Gerçek rotasyon yapan sahte sunucu: yalnız güncel token geçer, eskisi gelirse aile iptal (vulu-api gibi).
    fn rotating_server() -> impl Fn(usize, &str, &str) -> Reply + Send + Sync + 'static {
        let state = std::sync::Mutex::new((1u32, false)); // (güncel sıra, aile iptal mi)
        move |_, _, body| {
            let v: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
            let token = v["refreshToken"].as_str().unwrap_or_default().to_string();
            let mut st = state.lock().unwrap();
            if !st.1 && token == format!("r{}", st.0) {
                st.0 += 1;
                return Reply::json(&format!(r#"{{"token":"jwt","refreshToken":"r{}"}}"#, st.0));
            }
            st.1 = true;
            Reply::status(401, r#"{"error":"x","code":"reused"}"#)
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn concurrent_resumes_do_not_log_the_user_out() {
        let srv = vulu_net::testsrv::serve_body(rotating_server()).await;
        let dir = tempfile::tempdir().unwrap();
        let lock = dir.path().join("auth.lock");
        let store = std::sync::Arc::new(MemoryStore::default());
        store.set(CURRENT, "ali").unwrap();
        store.set("ali", "r1").unwrap();
        // İki ayrı "süreç": ayrı Net, ayrı Auth, aynı keyring ve aynı kilit dosyası
        let a = Auth::new(local_net(srv.port), store.clone()).with_lock(&lock);
        let b = Auth::new(local_net(srv.port), store.clone()).with_lock(&lock);
        let (ra, rb) = tokio::join!(a.resume(), b.resume());
        assert!(ra.is_ok() && rb.is_ok(), "{ra:?} {rb:?}");
        assert_eq!(store.get("user:ali").unwrap().as_deref(), Some("r3"));
        assert_eq!(store.get("ali").unwrap(), None, "eski adlı kayıt taşınır");
    }

    #[tokio::test]
    async fn admin_only_login_keeps_current_account_for_non_admin() {
        let srv = vulu_net::testsrv::serve_body(|_, path, _| match path {
            "/api/auth/login" => Reply::json(r#"{"token":"j","isAdmin":false,"refreshToken":"r-bob"}"#),
            _ => Reply::json(r#"{"ok":true}"#),
        })
        .await;
        let store = std::sync::Arc::new(MemoryStore::default());
        store.set(CURRENT, "ali").unwrap();
        store.set("user:ali", "r-ali").unwrap();
        let auth = Auth::new(local_net(srv.port), store.clone());
        let acc = auth.login_admin_only("bob", "p", true).await.unwrap();
        assert!(!acc.is_admin);
        let seen = srv.seen.lock().unwrap().clone();
        assert!(seen.iter().any(|s| s.path == "/api/auth/logout" && s.body.contains("r-bob")), "{seen:?}");
        assert!(!seen.iter().any(|s| s.body.contains("r-ali")), "{seen:?}");
        assert_eq!(store.get(CURRENT).unwrap().as_deref(), Some("ali"));
        assert_eq!(store.get("user:ali").unwrap().as_deref(), Some("r-ali"));
        assert_eq!(store.get("user:bob").unwrap(), None);
        assert_eq!(auth.net().token(), None);
    }

    #[tokio::test]
    async fn login_as_another_user_revokes_previous_account() {
        let srv = vulu_net::testsrv::serve_body(|_, path, _| match path {
            "/api/auth/login" => Reply::json(r#"{"token":"j","refreshToken":"r-bob"}"#),
            _ => Reply::json(r#"{"ok":true}"#),
        })
        .await;
        let store = std::sync::Arc::new(MemoryStore::default());
        store.set(CURRENT, "ali").unwrap();
        store.set("user:ali", "r-ali").unwrap();
        let auth = Auth::new(local_net(srv.port), store.clone());
        auth.login("bob", "p").await.unwrap();
        let seen = srv.seen.lock().unwrap().clone();
        assert!(seen.iter().any(|s| s.path == "/api/auth/logout" && s.body.contains("r-ali")), "{seen:?}");
        assert_eq!(store.get("user:ali").unwrap(), None);
        assert_eq!(store.get(CURRENT).unwrap().as_deref(), Some("bob"));
        assert_eq!(store.get("user:bob").unwrap().as_deref(), Some("r-bob"));
    }

    #[tokio::test]
    async fn half_written_login_revokes_new_token() {
        let srv = vulu_net::testsrv::serve_body(|_, path, _| match path {
            "/api/auth/login" => Reply::json(r#"{"token":"j","refreshToken":"r-yeni"}"#),
            _ => Reply::json(r#"{"ok":true}"#),
        })
        .await;
        let store = std::sync::Arc::new(MemoryStore::failing_on(CURRENT));
        let auth = Auth::new(local_net(srv.port), store.clone());
        assert!(matches!(auth.login("ali", "p").await.unwrap_err(), Error::Keyring(_)));
        let seen = srv.seen.lock().unwrap().clone();
        assert!(seen.iter().any(|s| s.path == "/api/auth/logout" && s.body.contains("r-yeni")), "{seen:?}");
        assert_eq!(store.get("user:ali").unwrap(), None, "yarım kayıt kalmaz");
        assert_eq!(auth.net().token(), None);
    }

    #[tokio::test]
    async fn username_that_looks_like_the_current_record_works() {
        let srv = serve(|_, path| match path {
            "/api/auth/login" => Reply::json(r#"{"token":"j","refreshToken":"r1"}"#),
            _ => Reply::json(r#"{"token":"j2","refreshToken":"r2"}"#),
        })
        .await;
        let auth = Auth::new(local_net(srv.port), MemoryStore::default());
        auth.login(CURRENT, "p").await.unwrap();
        assert_eq!(auth.resume().await.unwrap().username, CURRENT);
        assert!(srv.seen.lock().unwrap()[1].body.contains("\"r1\""), "yenilemeye token gitmeli, kullanıcı adı değil");
    }

    #[tokio::test]
    async fn missing_keyring_is_a_clear_error() {
        let srv = serve(|_, _| Reply::json(r#"{"token":"j","refreshToken":"r"}"#)).await;
        let auth = Auth::new(local_net(srv.port), MemoryStore::broken());
        let err = auth.login("ali", "p").await.unwrap_err();
        assert!(matches!(err, Error::Keyring(_)), "{err}");
        assert_eq!(auth.net().token(), None, "keyring'e yazılamayan giriş yarım kalmaz");
    }
}
