//! Topluluk uçları (vulu-api): çevrimiçi durum, arkadaşlar, sunucular ve sunucu sohbeti.
//! Arkadaşlık isteği gönderme, kabul, ret ve arkadaşlıktan çıkarma da burada.

use serde::{Deserialize, Serialize};
use vulu_net::Net;

use crate::{Error, Result};

/// Bu launcher'ın bildirdiği durum (`POST /users/me/presence`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct PresenceBody {
    /// `launcher`, `playing` ya da `online` (ayrıntı gizli).
    pub state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instance: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mc_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub loader: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pack_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server: Option<String>,
}

/// Çevrimiçi biri (`GET /users/presence`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Presence {
    pub username: String,
    pub state: String,
    pub instance: String,
    pub mc_version: String,
    pub loader: String,
    pub pack_id: Option<String>,
    pub server: String,
    pub since: String,
    /// Bakan kişinin arkadaşı mı.
    pub friend: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Default)]
#[serde(default)]
pub struct Friends {
    pub friends: Vec<String>,
    pub incoming: Vec<String>,
    pub outgoing: Vec<String>,
}

/// vulu sunucu listesindeki bir sunucu (`GET /servers`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct ServerInfo {
    pub id: String,
    pub name: String,
    pub address: String,
    pub description: String,
    pub pack_id: Option<String>,
    pub mc_version: String,
    /// Launcher'dan sohbet edilebilir mi.
    pub chat: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Default)]
#[serde(default)]
pub struct ChatLine {
    pub seq: u64,
    pub at: String,
    /// `chat`, `join`, `leave`, `server`, `launcher`.
    pub kind: String,
    pub name: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Default)]
#[serde(default)]
pub struct ChatPage {
    pub messages: Vec<ChatLine>,
    /// Sunucudaki son sıra numarası.
    pub seq: u64,
    /// Daha eski satır var mı (ilk sayfada ve `before` cevabında).
    pub more: bool,
}

/// Sohbet sayfası: en son satırlar, bir sıradan sonrakiler ya da bir sıradan öncekiler.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatFrom {
    Latest,
    After(u64),
    Before(u64),
}

pub async fn post_presence(net: &Net, body: &PresenceBody) -> Result<()> {
    let v = serde_json::to_value(body).map_err(|e| Error::Invalid(e.to_string()))?;
    let _: serde_json::Value = net.api_post("/users/me/presence", &v).await?;
    Ok(())
}

pub async fn clear_presence(net: &Net) -> Result<()> {
    let _: serde_json::Value = net.api_delete("/users/me/presence").await?;
    Ok(())
}

pub async fn presence(net: &Net) -> Result<Vec<Presence>> {
    Ok(net.api_get("/users/presence").await?)
}

pub async fn friends(net: &Net) -> Result<Friends> {
    Ok(net.api_get("/friends").await?)
}

/// Bir kişiyle arkadaşlık işlemi.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FriendAction {
    /// İstek gönder.
    Add,
    /// Gelen isteği kabul et.
    Accept,
    /// Gelen isteği reddet ya da gönderileni geri al.
    Drop,
    /// Arkadaşlıktan çıkar.
    Remove,
}

pub async fn friend_action(net: &Net, action: FriendAction, name: &str) -> Result<()> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 64 || matches!(name, "." | "..") {
        return Err(Error::Invalid("kullanıcı adı geçersiz".into()));
    }
    // ad yola girer: harf, rakam, '-', '_', '.' dışı kaçışlanır
    let user: String = name
        .bytes()
        .map(|b| if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.') { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect();
    let _: serde_json::Value = match action {
        FriendAction::Add => net.api_post("/friends/requests", &serde_json::json!({ "username": name })).await?,
        FriendAction::Accept => net.api_post(&format!("/friends/requests/{user}/accept"), &serde_json::json!({})).await?,
        FriendAction::Drop => net.api_delete(&format!("/friends/requests/{user}")).await?,
        FriendAction::Remove => net.api_delete(&format!("/friends/{user}")).await?,
    };
    Ok(())
}

pub async fn servers(net: &Net) -> Result<Vec<ServerInfo>> {
    Ok(net.api_get("/servers").await?)
}

/// Sunucu kimliği MongoDB ObjectId'si olmalı (yola girer).
fn server_path(id: &str) -> Result<String> {
    if id.len() == 24 && id.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(format!("/servers/{id}/chat"))
    } else {
        Err(Error::Invalid("sunucu kimliği geçersiz".into()))
    }
}

pub async fn chat(net: &Net, id: &str, from: ChatFrom) -> Result<ChatPage> {
    let base = server_path(id)?;
    let path = match from {
        ChatFrom::Latest => base,
        ChatFrom::After(n) => format!("{base}?after={n}"),
        ChatFrom::Before(n) => format!("{base}?before={n}"),
    };
    Ok(net.api_get(&path).await?)
}

/// Oyundakilere "[Launcher] ad: mesaj" gönderir (1–200 karakter; sunucu hız sınırı uygular).
pub async fn send_chat(net: &Net, id: &str, text: &str) -> Result<()> {
    let text = text.trim();
    if text.is_empty() || text.chars().count() > 200 {
        return Err(Error::Invalid("mesaj 1-200 karakter olmalı".into()));
    }
    let _: serde_json::Value = net.api_post(&server_path(id)?, &serde_json::json!({ "text": text })).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::local_net;
    use vulu_net::testsrv::{Reply, serve, serve_body};

    const ID: &str = "65a1b2c3d4e5f60718293a4b";

    #[tokio::test]
    async fn presence_roundtrip_and_body_shape() {
        let srv = serve_body(|_, path, _| match path {
            "/api/users/presence" => Reply::json(
                r#"[{"username":"ayse","state":"playing","instance":"vulu SMP","mcVersion":"1.21.1","loader":"fabric",
                    "packId":null,"server":"oyun.vulu","since":"2026-12-12T10:00:00.000Z","friend":true}]"#,
            ),
            _ => Reply::json(r#"{"ok":true}"#),
        })
        .await;
        let net = local_net(srv.port);
        let body = PresenceBody { state: "playing".into(), instance: Some("vulu SMP".into()), mc_version: Some("1.21.1".into()), ..Default::default() };
        post_presence(&net, &body).await.unwrap();
        clear_presence(&net).await.unwrap();
        let list = presence(&net).await.unwrap();
        assert_eq!((list[0].username.as_str(), list[0].friend, list[0].server.as_str()), ("ayse", true, "oyun.vulu"));
        let seen = srv.seen.lock().unwrap().clone();
        assert_eq!((seen[0].method.as_str(), seen[0].path.as_str()), ("POST", "/api/users/me/presence"));
        let sent: serde_json::Value = serde_json::from_str(&seen[0].body).unwrap();
        assert_eq!(sent, serde_json::json!({"state":"playing","instance":"vulu SMP","mcVersion":"1.21.1"}));
        assert_eq!(seen[1].method, "DELETE");
    }

    #[tokio::test]
    async fn friends_and_servers_parse() {
        let srv = serve(|_, path| match path {
            "/api/friends" => Reply::json(r#"{"friends":["ali"],"incoming":["veli"],"outgoing":[]}"#),
            _ => Reply::json(&format!(
                r#"[{{"id":"{ID}","name":"vulu SMP","address":"oyun.vulu","description":"","packId":null,"mcVersion":"1.21.1","order":0,"chat":true}}]"#
            )),
        })
        .await;
        let net = local_net(srv.port);
        let f = friends(&net).await.unwrap();
        assert_eq!((f.friends, f.incoming), (vec!["ali".to_string()], vec!["veli".to_string()]));
        let s = servers(&net).await.unwrap();
        assert_eq!((s[0].name.as_str(), s[0].chat, s[0].pack_id.is_none()), ("vulu SMP", true, true));
    }

    #[tokio::test]
    async fn friend_actions_hit_the_right_paths() {
        let srv = serve_body(|_, _, _| Reply::json(r#"{"ok":true}"#)).await;
        let net = local_net(srv.port);
        for (a, n) in [(FriendAction::Add, " ali "), (FriendAction::Accept, "veli"), (FriendAction::Drop, "a/b ş"), (FriendAction::Remove, "can_1")] {
            friend_action(&net, a, n).await.unwrap();
        }
        assert!(friend_action(&net, FriendAction::Remove, "..").await.is_err());
        assert!(friend_action(&net, FriendAction::Add, "  ").await.is_err());
        let seen = srv.seen.lock().unwrap().clone();
        let got: Vec<_> = seen.iter().map(|r| (r.method.as_str(), r.path.as_str())).collect();
        assert_eq!(
            got,
            [
                ("POST", "/api/friends/requests"),
                ("POST", "/api/friends/requests/veli/accept"),
                ("DELETE", "/api/friends/requests/a%2Fb%20%C5%9F"),
                ("DELETE", "/api/friends/can_1"),
            ]
        );
        assert_eq!(seen[0].body, r#"{"username":"ali"}"#);
    }

    #[tokio::test]
    async fn chat_paths_and_send_validation() {
        let srv = serve_body(|_, _, _| Reply::json(r#"{"messages":[{"seq":7,"at":"x","kind":"chat","name":"ali","text":"selam"}],"seq":7,"more":true}"#)).await;
        let net = local_net(srv.port);
        let p = chat(&net, ID, ChatFrom::Latest).await.unwrap();
        assert_eq!((p.seq, p.more, p.messages[0].text.as_str()), (7, true, "selam"));
        chat(&net, ID, ChatFrom::After(7)).await.unwrap();
        chat(&net, ID, ChatFrom::Before(3)).await.unwrap();
        send_chat(&net, ID, "  merhaba ").await.unwrap();
        assert!(send_chat(&net, ID, "   ").await.is_err());
        assert!(send_chat(&net, ID, &"x".repeat(201)).await.is_err());
        assert!(chat(&net, "../users", ChatFrom::Latest).await.is_err());
        let seen = srv.seen.lock().unwrap().clone();
        let paths: Vec<&str> = seen.iter().map(|s| s.path.as_str()).collect();
        let base = format!("/api/servers/{ID}/chat");
        assert_eq!(paths, [base.clone(), format!("{base}?after=7"), format!("{base}?before=3"), base]);
        assert_eq!(seen[3].body, r#"{"text":"merhaba"}"#);
    }

    #[tokio::test]
    async fn rate_limit_message_reaches_caller() {
        let srv = serve(|_, _| Reply::status(429, r#"{"error":"Çok hızlı yazıyorsun, biraz bekle."}"#)).await;
        let e = send_chat(&local_net(srv.port), ID, "a").await.unwrap_err();
        assert_eq!(e.to_string(), "Çok hızlı yazıyorsun, biraz bekle.");
    }
}
