//! Oyun oturumu (C# `PrepareSkinsAsync` karşılığı): vulu-api'den oturum + Yggdrasil metadata'sı.

use std::path::Path;
use std::time::Duration;

use base64::Engine;
use vulu_net::{Net, Request};

use crate::{Error, Result};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameSession {
    pub access_token: String,
    /// Tiresiz 32 hex; çevrimdışı UUID'nin aynısı (eski dünyalar etkilenmez).
    pub profile_id: String,
    pub name: String,
    /// `…/api/yggdrasil`; Worker etkinse onun adresi.
    pub api_root: String,
    /// `api_root` cevabı; oyuna önceden verilir.
    pub metadata: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkinState {
    Skins(GameSession),
    /// Oturum alınamadı: oyun varsayılan skinlerle, çevrimdışı oturumla açılır (C# gibi). Neden günlüğe yazılır.
    Skinless(String),
}

/// Oturumu ister. 403 (ör. `ownership-required`) → `Error::Forbidden`, oyun açılmamalı. Diğer her hata → skinsiz.
pub async fn game_session(net: &Net, fallback_name: &str) -> Result<SkinState> {
    if net.server().is_none() {
        return Ok(SkinState::Skinless("sunucu yapılandırılmamış".into()));
    }
    let v: serde_json::Value = match net.api_post("/users/me/game-session", &serde_json::json!({})).await {
        Ok(v) => v,
        Err(vulu_net::Error::Api { status: 403, message, code }) => return Err(Error::Forbidden { message, code }),
        Err(e) => return Ok(SkinState::Skinless(e.to_string())),
    };
    let access_token = v["accessToken"].as_str().unwrap_or_default().to_string();
    let profile_id = v["profileId"].as_str().unwrap_or_default().to_string();
    if access_token.is_empty() || !is_profile_id(&profile_id) {
        return Ok(SkinState::Skinless("sunucu geçersiz bir oyun oturumu döndürdü".into()));
    }
    let name = v["name"].as_str().unwrap_or(fallback_name).to_string();
    // Kök istekten sonra hesaplanır: engel bu istekte fark edildiyse Worker etkin olur, oyun da oradan bağlanmalı
    let base = net.effective_base().unwrap_or_default();
    let api_root = format!("{base}/api/yggdrasil");
    let fetch = async {
        let r = net.send(Request::get(&api_root)).await?.error_for_status().map_err(vulu_net::Error::from)?;
        r.text().await.map_err(vulu_net::Error::from)
    };
    let metadata = match tokio::time::timeout(Duration::from_secs(15), fetch).await {
        Ok(Ok(m)) => m,
        Ok(Err(e)) => return Ok(SkinState::Skinless(format!("skin sunucusu: {e}"))),
        Err(_) => return Ok(SkinState::Skinless("skin sunucusu yanıt vermedi".into())),
    };
    Ok(SkinState::Skins(GameSession { access_token, profile_id, name, api_root, metadata }))
}

fn is_profile_id(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// JVM argümanlarının başına eklenecek ajan satırları.
pub fn agent_args(agent_jar: &Path, s: &GameSession) -> Vec<String> {
    vec![
        format!("-javaagent:{}={}", agent_jar.display(), s.api_root),
        format!(
            "-Dauthlibinjector.yggdrasil.prefetched={}",
            base64::engine::general_purpose::STANDARD.encode(s.metadata.as_bytes())
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::local_net;
    use vulu_net::testsrv::{Reply, serve};

    const PID: &str = "b50ad385829d3141a2167e7d7539ba7f";

    #[tokio::test]
    async fn session_with_metadata() {
        let srv = serve(|_, path| match path {
            "/api/users/me/game-session" => Reply::json(&format!(
                r#"{{"accessToken":"abc","profileId":"{PID}","name":"Ali","apiRoot":"http://evil/yggdrasil"}}"#
            )),
            "/api/yggdrasil" => Reply::json(r#"{"meta":{"serverName":"vulu"}}"#),
            _ => Reply::status(404, "{}"),
        })
        .await;
        let net = local_net(srv.port);
        net.set_token(Some("jwt".into()));
        let SkinState::Skins(s) = game_session(&net, "ali").await.unwrap() else { panic!() };
        // Adres sunucunun cevabından değil, bildiğimiz kökten kurulur
        assert_eq!(s.api_root, format!("http://127.0.0.1:{}/api/yggdrasil", srv.port));
        assert_eq!(s.profile_id, PID);
        assert_eq!(s.name, "Ali");
        assert!(s.metadata.contains("serverName"));
        assert_eq!(srv.seen.lock().unwrap()[0].auth.as_deref(), Some("Bearer jwt"));
    }

    #[tokio::test]
    async fn api_root_follows_relay_discovered_by_the_session_request() {
        let blocked = serve(|_, _| Reply::html("<html>engel</html>")).await;
        let relay = serve(|_, path| match path {
            "/api/users/me/game-session" => Reply::json(&format!(r#"{{"accessToken":"a","profileId":"{PID}"}}"#)),
            "/api/yggdrasil" => Reply::json("{}"),
            _ => Reply::status(404, "{}"),
        })
        .await;
        let net = vulu_net::Net::with_server(vulu_net::ServerConfig {
            base: format!("http://127.0.0.1:{}", blocked.port),
            static_addrs: vec![],
            doh: vec![],
            relays: vec![format!("http://127.0.0.1:{}", relay.port)],
            cache_path: None,
        })
        .unwrap();
        let SkinState::Skins(s) = game_session(&net, "ali").await.unwrap() else { panic!("skinli olmalı") };
        assert_eq!(s.api_root, format!("http://127.0.0.1:{}/api/yggdrasil", relay.port));
    }

    #[tokio::test]
    async fn ownership_required_stops_launch() {
        let srv = serve(|_, _| {
            Reply::status(403, r#"{"error":"Oynamak için önce Microsoft hesabını bağla","code":"ownership-required"}"#)
        })
        .await;
        let err = game_session(&local_net(srv.port), "ali").await.unwrap_err();
        assert!(
            matches!(&err, Error::Forbidden { message, code } if message.contains("Microsoft") && code.as_deref() == Some("ownership-required")),
            "{err}"
        );
    }

    #[tokio::test]
    async fn other_failures_fall_back_to_skinless() {
        let srv = serve(|_, _| Reply::status(500, r#"{"error":"boom"}"#)).await;
        assert!(matches!(game_session(&local_net(srv.port), "ali").await.unwrap(), SkinState::Skinless(_)));

        let bad = serve(|_, _| Reply::json(r#"{"accessToken":"a","profileId":"../../x"}"#)).await;
        assert!(matches!(game_session(&local_net(bad.port), "ali").await.unwrap(), SkinState::Skinless(_)));

        let no_meta = serve(|_, path| {
            if path.ends_with("game-session") {
                Reply::json(&format!(r#"{{"accessToken":"a","profileId":"{PID}"}}"#))
            } else {
                Reply::status(502, "")
            }
        })
        .await;
        assert!(matches!(game_session(&local_net(no_meta.port), "ali").await.unwrap(), SkinState::Skinless(_)));
    }

    #[test]
    fn agent_args_format() {
        let s = GameSession {
            access_token: "a".into(),
            profile_id: PID.into(),
            name: "ali".into(),
            api_root: "https://vuluvulu.com.tr/api/yggdrasil".into(),
            metadata: "{}".into(),
        };
        let args = agent_args(Path::new("/d/authlib-injector/authlib-injector-1.2.5.jar"), &s);
        assert_eq!(
            args,
            [
                "-javaagent:/d/authlib-injector/authlib-injector-1.2.5.jar=https://vuluvulu.com.tr/api/yggdrasil",
                "-Dauthlibinjector.yggdrasil.prefetched=e30=",
            ]
        );
    }
}
