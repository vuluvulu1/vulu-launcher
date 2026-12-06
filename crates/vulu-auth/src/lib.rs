//! vulu-auth — vulu hesabıyla giriş (yenileme token'ı keyring'de), oyun oturumu ve authlib-injector.
//!
//! Şifre hiçbir yere yazılmaz. JWT yalnız bellekte (`Net` içinde) durur; yenileme token'ı işletim sisteminin gizli
//! deposundadır. Microsoft girişi yok (kullanıcı kararı, 2026-12-06).

pub mod authlib;
mod session;
mod store;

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
    #[error("{0}")]
    Forbidden(String),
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

pub struct Auth<S: SecretStore> {
    net: Net,
    store: S,
}

impl<S: SecretStore> Auth<S> {
    pub fn new(net: Net, store: S) -> Self {
        Self { net, store }
    }

    pub fn net(&self) -> &Net {
        &self.net
    }

    /// Kullanıcı adı + şifre → JWT (bellekte) + yenileme token'ı (keyring).
    pub async fn login(&self, username: &str, password: &str) -> Result<Account> {
        let body = serde_json::json!({ "username": username, "password": password, "refresh": true });
        let t: Tokens = self.net.api_post("/auth/login", &body).await?;
        let refresh = t.refresh_token.ok_or_else(|| Error::Invalid("yenileme token'ı gelmedi".into()))?;
        // Keyring yazılamıyorsa giriş tamamlanmış sayılmaz (bir sonraki açılışta şifre yine sorulacağı için açık hata)
        self.store.set(username, &refresh)?;
        self.store.set(CURRENT, username)?;
        self.net.set_token(Some(t.token));
        Ok(Account { username: username.to_string(), is_admin: t.is_admin })
    }

    /// Kayıtlı yenileme token'ıyla şifresiz giriş. Token döner (rotasyon) ve yenisi saklanır.
    pub async fn resume(&self) -> Result<Account> {
        let username = self.store.get(CURRENT)?.ok_or(Error::NotLoggedIn)?;
        let refresh = self.store.get(&username)?.ok_or(Error::NotLoggedIn)?;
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
        self.store.set(&username, &next)?;
        self.net.set_token(Some(t.token));
        Ok(Account { username, is_admin: t.is_admin })
    }

    /// Sunucudaki token ailesini siler (ağ yoksa yine de yerelde unutur).
    pub async fn logout(&self) -> Result<()> {
        let Some(username) = self.store.get(CURRENT)? else { return Ok(()) };
        if let Some(refresh) = self.store.get(&username)? {
            let body = serde_json::json!({ "refreshToken": refresh });
            let _ = self.net.api_post::<serde_json::Value>("/auth/logout", &body).await;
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
        self.store.delete(username)?;
        self.store.delete(CURRENT)
    }
}

#[cfg(test)]
mod tests {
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
        assert_eq!(auth.store.get("ali").unwrap().as_deref(), Some("r1"));
        let login_body: serde_json::Value = serde_json::from_str(&srv.seen.lock().unwrap()[0].body).unwrap();
        assert_eq!(login_body["refresh"], true);
        // Şifre depoya hiç girmez
        assert!(!auth.store.dump().contains("sifre123"));

        let acc = auth.resume().await.unwrap();
        assert_eq!(acc.username, "ali");
        assert_eq!(auth.net().token().as_deref(), Some("jwt-b"));
        assert_eq!(auth.store.get("ali").unwrap().as_deref(), Some("r2"));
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
