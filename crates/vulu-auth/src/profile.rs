//! Hesap işlemleri: şifre değişimi, profil (Minecraft sahipliği), skin ve duyuru.

use bytes::Bytes;
use serde::Deserialize;
use vulu_net::Net;

use crate::{Auth, Error, Result, SecretStore, user_key};

/// `GET /users/me` içinden arayüzün kullandıkları.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Me {
    pub username: String,
    /// Hesaba Minecraft sahipliği doğrulanmış bir Microsoft hesabı bağlı mı.
    pub owns_minecraft: bool,
    /// Sunucu oynamak için sahiplik istiyor mu.
    pub ownership_required: bool,
    /// Boş = varsayılan skin.
    pub skin_hash: String,
    pub slim: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Announcement {
    pub id: String,
    pub text: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub created_at: String,
}

impl<S: SecretStore> Auth<S> {
    /// Şifreyi değiştirir. Sunucu diğer bütün oturumları kapatır; bu oturum yeni token'larla sürer (yenileme token'ı
    /// keyring'e yazılır, sonraki açılış şifresiz).
    pub async fn change_password(&self, current: &str, new: &str) -> Result<()> {
        let _lock = self.acquire().await?;
        let username = self.store.get(crate::CURRENT)?.ok_or(Error::NotLoggedIn)?;
        let body = serde_json::json!({ "currentPassword": current, "newPassword": new, "refresh": true });
        let v: serde_json::Value = self.net.api_post("/users/me/password", &body).await?;
        let token = v["token"].as_str().ok_or_else(|| Error::Invalid("oturum token'ı gelmedi".into()))?;
        self.net.set_token(Some(token.to_string()));
        match v["refreshToken"].as_str() {
            Some(r) => self.store.set(&user_key(&username), r),
            // Eski sunucu: yenileme token'ı geçersiz kaldı, sonraki açılışta şifre sorulur
            None => self.store.delete(&user_key(&username)),
        }
    }
}

pub async fn me(net: &Net) -> Result<Me> {
    let v: serde_json::Value = net.api_get("/users/me").await?;
    Ok(Me {
        username: v["username"].as_str().unwrap_or_default().to_string(),
        owns_minecraft: v["minecraft"]["uuid"].as_str().is_some_and(|u| !u.is_empty()),
        ownership_required: v["ownershipRequired"].as_bool().unwrap_or(false),
        skin_hash: v["skinHash"].as_str().unwrap_or_default().to_string(),
        slim: v["skinModel"].as_str() == Some("slim"),
    })
}

/// Skin PNG'si sunucunun kabul ettiği biçimde mi: 64×64 ya da 64×32, en çok 64 KB.
pub fn check_skin(png: &[u8]) -> Result<()> {
    const BAD: &str = "Skin 64×64 ya da 64×32 PNG olmalı (en çok 64 KB).";
    let ok = png.len() <= 64 * 1024 && png.len() >= 24 && png.starts_with(b"\x89PNG\r\n\x1a\n") && &png[12..16] == b"IHDR" && {
        let w = u32::from_be_bytes(png[16..20].try_into().unwrap());
        let h = u32::from_be_bytes(png[20..24].try_into().unwrap());
        w == 64 && (h == 64 || h == 32)
    };
    if ok { Ok(()) } else { Err(Error::Invalid(BAD.into())) }
}

pub async fn upload_skin(net: &Net, png: Bytes, slim: bool) -> Result<()> {
    check_skin(&png)?;
    let path = format!("/users/me/skin?model={}", if slim { "slim" } else { "default" });
    let _: serde_json::Value = net.api_put_bytes(&path, png, "image/png").await?;
    Ok(())
}

pub async fn reset_skin(net: &Net) -> Result<()> {
    let _: serde_json::Value = net.api_delete("/users/me/skin").await?;
    Ok(())
}

pub async fn set_skin_model(net: &Net, slim: bool) -> Result<()> {
    let body = serde_json::json!({ "model": if slim { "slim" } else { "default" } });
    let _: serde_json::Value = net.api_put("/users/me/skin/model", &body).await?;
    Ok(())
}

/// Ely.by'ın skin sunucusu.
pub const ELY_URL: &str = "https://skinsystem.ely.by";

/// Oyuncunun Ely.by'daki skini: PNG ve ince kol modeli mi.
pub async fn ely_skin(net: &Net, base: &str, nick: &str) -> Result<(Bytes, bool)> {
    let nick = nick.trim();
    if nick.is_empty() {
        return Err(Error::Invalid("Ely.by kullanıcı adını yaz.".into()));
    }
    let encoded: String = nick.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    let resp = net.send(vulu_net::Request::get(&format!("{base}/textures/{encoded}"))).await?.error_for_status().map_err(vulu_net::Error::from)?;
    // Skini olmayan ya da bilinmeyen ad: 204, boş gövde
    let body = resp.bytes().await.map_err(vulu_net::Error::from)?;
    let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
    let Some(url) = v["SKIN"]["url"].as_str() else {
        return Err(Error::Invalid(format!("Ely.by'da {nick} adına bir skin yok.")));
    };
    // Cevaptaki adres http; aynı dosya https'te de var
    let url = match url.strip_prefix("http://ely.by/") {
        Some(path) => format!("https://ely.by/{path}"),
        None => url.to_string(),
    };
    if !url.starts_with("https://ely.by/") && !url.starts_with(&format!("{base}/")) {
        return Err(Error::Invalid("Ely.by beklenmeyen bir skin adresi verdi.".into()));
    }
    let png = net.get_bytes(&url).await?;
    check_skin(&png)?;
    Ok((png, v["SKIN"]["metadata"]["model"].as_str() == Some("slim")))
}

/// Skin resmi (herkese açık, içerik değişmez).
pub async fn skin_png(net: &Net, hash: &str) -> Result<Bytes> {
    let base = net.server().map(vulu_net::ServerConfig::api_base).unwrap_or_default();
    Ok(net.get_bytes(&format!("{base}/yggdrasil/textures/{hash}")).await?)
}

/// Sunucudaki tek duyuru (yoksa `None`).
pub async fn announcement(net: &Net) -> Result<Option<Announcement>> {
    #[derive(Deserialize)]
    struct R {
        announcement: Option<Announcement>,
    }
    let r: R = net.api_get("/announcements").await?;
    Ok(r.announcement)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::local_net;
    use crate::{Auth, MemoryStore, SecretStore};
    use vulu_net::testsrv::{Reply, serve, serve_body};

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut v = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        v.extend_from_slice(&w.to_be_bytes());
        v.extend_from_slice(&h.to_be_bytes());
        v.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
        v
    }

    fn logged_in(port: u16) -> Auth<MemoryStore> {
        let store = MemoryStore::default();
        store.set("_current", "ali").unwrap();
        store.set("user:ali", "r-eski").unwrap();
        Auth::new(local_net(port), store)
    }

    #[tokio::test]
    async fn change_password_stores_new_refresh_token() {
        let srv = serve(|_, _| Reply::json(r#"{"success":true,"token":"jwt-yeni","refreshToken":"r-yeni"}"#)).await;
        let auth = logged_in(srv.port);
        auth.change_password("eski1", "yeni123").await.unwrap();
        assert_eq!(auth.store.get("user:ali").unwrap().as_deref(), Some("r-yeni"));
        assert_eq!(auth.net().token().as_deref(), Some("jwt-yeni"));
        let seen = srv.seen.lock().unwrap()[0].clone();
        assert_eq!(seen.path, "/api/users/me/password");
        let body: serde_json::Value = serde_json::from_str(&seen.body).unwrap();
        assert_eq!((body["currentPassword"].as_str(), body["newPassword"].as_str(), body["refresh"].as_bool()), (Some("eski1"), Some("yeni123"), Some(true)));
        assert!(!auth.store.dump().contains("yeni123"));
    }

    #[tokio::test]
    async fn change_password_wrong_current_keeps_old_token() {
        let srv = serve(|_, _| Reply::status(400, r#"{"error":"Mevcut şifre yanlış."}"#)).await;
        let auth = logged_in(srv.port);
        let err = auth.change_password("yanlis", "yeni123").await.unwrap_err();
        assert_eq!(err.to_string(), "Mevcut şifre yanlış.");
        assert_eq!(auth.store.get("user:ali").unwrap().as_deref(), Some("r-eski"));
    }

    #[tokio::test]
    async fn upload_skin_rejects_wrong_size_without_request() {
        let srv = serve(|_, _| Reply::json("{}")).await;
        let net = local_net(srv.port);
        let err = upload_skin(&net, png(128, 128).into(), false).await.unwrap_err();
        assert!(err.to_string().contains("64×64"), "{err}");
        assert!(upload_skin(&net, b"degil-png".to_vec().into(), false).await.is_err());
        assert_eq!(srv.hits(), 0);
        upload_skin(&net, png(64, 32).into(), true).await.unwrap();
        let seen = srv.seen.lock().unwrap()[0].clone();
        assert_eq!((seen.method.as_str(), seen.path.as_str()), ("PUT", "/api/users/me/skin?model=slim"));
        assert_eq!(seen.content_type.as_deref(), Some("image/png"));
    }

    #[tokio::test]
    async fn ely_skin_is_fetched_with_its_model() {
        let port = std::sync::Arc::new(std::sync::atomic::AtomicU16::new(0));
        let p = port.clone();
        let srv = serve(move |_, path| {
            let at = format!("http://127.0.0.1:{}", p.load(std::sync::atomic::Ordering::SeqCst));
            match path {
                "/textures/ali%5F1" => Reply::json(&format!(r#"{{"SKIN":{{"url":"{at}/s.png","metadata":{{"model":"slim"}}}}}}"#)),
                "/textures/klasik" => Reply::json(&format!(r#"{{"SKIN":{{"url":"{at}/s.png"}}}}"#)),
                "/textures/hd" => Reply::json(&format!(r#"{{"SKIN":{{"url":"{at}/hd.png"}}}}"#)),
                "/textures/baska" => Reply::json(r#"{"SKIN":{"url":"https://evil.example/s.png"}}"#),
                "/s.png" => Reply { status: 200, content_type: "image/png", body: png(64, 64) },
                "/hd.png" => Reply { status: 200, content_type: "image/png", body: png(512, 512) },
                _ => Reply::status(204, ""),
            }
        })
        .await;
        port.store(srv.port, std::sync::atomic::Ordering::SeqCst);
        let (net, base) = (local_net(1), format!("http://127.0.0.1:{}", srv.port));
        assert_eq!(ely_skin(&net, &base, " ali_1 ").await.unwrap(), (png(64, 64).into(), true));
        assert!(!ely_skin(&net, &base, "klasik").await.unwrap().1);
        let text = async |n: &str| ely_skin(&net, &base, n).await.unwrap_err().to_string();
        assert!(text("hd").await.contains("64×64"));
        assert!(text("yok").await.contains("yok adına bir skin yok"));
        assert!(text("baska").await.contains("beklenmeyen"));
        assert!(text("  ").await.contains("adını yaz"));
    }

    #[tokio::test]
    async fn me_reads_ownership() {
        let srv = serve_body(|i, _, _| {
            if i == 0 {
                Reply::json(r#"{"username":"ali","minecraft":{"uuid":"abc","name":"Ali"},"ownershipRequired":true,"skin":{"model":"slim"}}"#)
            } else {
                Reply::json(r#"{"username":"ali","minecraft":null,"ownershipRequired":false}"#)
            }
        })
        .await;
        let net = local_net(srv.port);
        let a = me(&net).await.unwrap();
        assert!(a.owns_minecraft && a.ownership_required);
        let b = me(&net).await.unwrap();
        assert!(!b.owns_minecraft && !b.ownership_required);
    }

    #[tokio::test]
    async fn announcement_null_is_none() {
        let srv = serve(|i, _| {
            if i == 0 {
                Reply::json(r#"{"announcement":null}"#)
            } else {
                Reply::json(r#"{"announcement":{"id":"a1","text":"Sunucu bakımda","author":"vuluvulu","createdAt":"2026-12-06T10:00:00Z","expiresAt":null}}"#)
            }
        })
        .await;
        let net = local_net(srv.port);
        assert_eq!(announcement(&net).await.unwrap(), None);
        let a = announcement(&net).await.unwrap().unwrap();
        assert_eq!((a.id.as_str(), a.text.as_str(), a.author.as_str()), ("a1", "Sunucu bakımda", "vuluvulu"));
    }
}
