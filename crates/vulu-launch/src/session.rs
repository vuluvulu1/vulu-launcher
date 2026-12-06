//! Oyun oturumu. F1'de yalnız çevrimdışı; vulu/Microsoft oturumu F2'de.

use md5::{Digest, Md5};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    pub name: String,
    /// Tiresiz UUID.
    pub uuid: String,
    pub access_token: String,
    /// `mojang` (vulu oturumu) ya da `msa` (Microsoft).
    pub user_type: String,
    pub xuid: Option<String>,
    pub client_id: Option<String>,
}

impl Session {
    /// Minecraft'ın "OfflinePlayer:<ad>" UUID'si (MD5, sürüm 3) — vulu-api `lib/yggdrasil.js` ile aynı.
    pub fn offline(name: &str) -> Self {
        Self {
            name: name.to_string(),
            uuid: offline_uuid(name),
            access_token: "access_token".into(),
            user_type: "msa".into(),
            xuid: None,
            client_id: None,
        }
    }
}

pub fn offline_uuid(name: &str) -> String {
    let mut h: [u8; 16] = Md5::digest(format!("OfflinePlayer:{name}").as_bytes()).into();
    h[6] = (h[6] & 0x0f) | 0x30;
    h[8] = (h[8] & 0x3f) | 0x80;
    hex::encode(h)
}

#[cfg(test)]
mod tests {
    #[test]
    fn offline_uuid_matches_minecraft() {
        // Bilinen değer: "Notch" → b50ad385-829d-3141-a216-7e7d7539ba7f
        assert_eq!(super::offline_uuid("Notch"), "b50ad385829d3141a2167e7d7539ba7f");
    }
}
