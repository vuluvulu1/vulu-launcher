//! Uçtan uca şifreli direkt mesajlar (`/messages`). Eski launcher'la (C#) aynı şema, iki taraf birbirini okur:
//!   mesaj anahtarı = HKDF-SHA256(ECDH(benim gizli, onun açık), tuz: mesaj başına 16 bayt,
//!                    bilgi: "vulu-dm-v1|<küçük ad>|<büyük ad>")
//!   içerik        = AES-256-GCM(nonce 12 bayt, ek veri "vulu-dm-v1|gönderen|alıcı|gönderen anahtarı|alıcı anahtarı"),
//!                   base64(şifreli + 16 bayt etiket)
//!   gizli anahtar yedeği = AES-256-GCM(PBKDF2-SHA256(şifre, 16 bayt tuz, tur), PKCS#8), sunucuda durur
//! Sunucu içeriği göremez. Gizli anahtar keyring'de (`dm:<ad>`) tutulur; şifre yazılmaz.

use aes_gcm::aead::rand_core::RngCore;
use aes_gcm::aead::{Aead, KeyInit, OsRng, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use p256::pkcs8::{DecodePrivateKey, DecodePublicKey, EncodePrivateKey, EncodePublicKey};
use p256::{PublicKey, SecretKey};
use serde::{Deserialize, Serialize};
use sha2_10::{Digest, Sha256};
use vulu_net::Net;
use zeroize::Zeroizing;

use crate::{Auth, Error, Result, SecretStore};

const INFO: &str = "vulu-dm-v1";
pub const BACKUP_ITERATIONS: u32 = 310_000;
/// Gönderilebilecek en uzun metin (karakter).
pub const MAX_TEXT: usize = 2000;

fn bad(m: &str) -> Error {
    Error::Invalid(m.into())
}

fn random<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    OsRng.fill_bytes(&mut b);
    b
}

/// Kimlik anahtarı (ECDH P-256).
#[derive(Clone)]
pub struct Identity {
    secret: SecretKey,
    /// Açık anahtar, SubjectPublicKeyInfo base64.
    pub public: String,
    pub key_id: String,
}

impl Identity {
    pub fn generate() -> Self {
        Self::from_secret(SecretKey::random(&mut OsRng))
    }

    fn from_secret(secret: SecretKey) -> Self {
        let public = B64.encode(secret.public_key().to_public_key_der().expect("p256 spki").as_bytes());
        let key_id = key_id(&public).expect("kendi anahtarımız");
        Self { secret, public, key_id }
    }

    /// PKCS#8 base64 (keyring için).
    pub fn to_pkcs8(&self) -> Zeroizing<String> {
        Zeroizing::new(B64.encode(self.secret.to_pkcs8_der().expect("p256 pkcs8").as_bytes()))
    }

    pub fn from_pkcs8(b64: &str) -> Result<Self> {
        let der = Zeroizing::new(B64.decode(b64.trim()).map_err(|_| bad("anahtar bozuk"))?);
        Ok(Self::from_secret(SecretKey::from_pkcs8_der(&der).map_err(|_| bad("anahtar bozuk"))?))
    }

    fn shared(&self, peer_public: &str) -> Result<Zeroizing<Vec<u8>>> {
        let der = B64.decode(peer_public).map_err(|_| bad("karşı anahtar bozuk"))?;
        let peer = PublicKey::from_public_key_der(&der).map_err(|_| bad("karşı anahtar bozuk"))?;
        let s = p256::ecdh::diffie_hellman(self.secret.to_nonzero_scalar(), peer.as_affine());
        Ok(Zeroizing::new(s.raw_secret_bytes().to_vec()))
    }
}

/// Açık anahtarın kısa kimliği: SHA-256'nın ilk 16 onaltılık karakteri (sunucu da böyle hesaplar).
pub fn key_id(public_b64: &str) -> Result<String> {
    let der = B64.decode(public_b64).map_err(|_| bad("anahtar bozuk"))?;
    let h = Sha256::digest(&der);
    Ok(h.iter().take(8).map(|b| format!("{b:02x}")).collect())
}

fn seal(key: &[u8], nonce: &[u8; 12], plain: &[u8], aad: &[u8]) -> String {
    let c = Aes256Gcm::new_from_slice(key).expect("32 bayt anahtar");
    B64.encode(c.encrypt(Nonce::from_slice(nonce), Payload { msg: plain, aad }).expect("aes-gcm"))
}

fn open(key: &[u8], nonce_b64: &str, cipher_b64: &str, aad: &[u8]) -> Option<Vec<u8>> {
    let nonce = B64.decode(nonce_b64).ok().filter(|n| n.len() == 12)?;
    let all = B64.decode(cipher_b64).ok().filter(|a| a.len() >= 16)?;
    let c = Aes256Gcm::new_from_slice(key).ok()?;
    c.decrypt(Nonce::from_slice(&nonce), Payload { msg: &all, aad }).ok()
}

/// Gizli anahtarın şifreyle korunan yedeği.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Backup {
    pub cipher: String,
    pub nonce: String,
    pub salt: String,
    pub iterations: u32,
}

fn wrap_key(password: &str, salt: &[u8], iterations: u32) -> Zeroizing<[u8; 32]> {
    let mut k = Zeroizing::new([0u8; 32]);
    pbkdf2::pbkdf2_hmac::<Sha256>(password.as_bytes(), salt, iterations, &mut *k);
    k
}

/// Yavaş (PBKDF2 310 000 tur): iş parçacığında çağrılmalı.
pub fn backup(id: &Identity, password: &str) -> Backup {
    let (salt, nonce) = (random::<16>(), random::<12>());
    let der = id.secret.to_pkcs8_der().expect("p256 pkcs8");
    let cipher = seal(&*wrap_key(password, &salt, BACKUP_ITERATIONS), &nonce, der.as_bytes(), &[]);
    Backup { cipher, nonce: B64.encode(nonce), salt: B64.encode(salt), iterations: BACKUP_ITERATIONS }
}

/// Yedeği şifreyle açar; şifre tutmuyorsa (ör. admin sıfırladıysa) `None`. Yavaş.
pub fn restore(b: &Backup, password: &str) -> Option<Identity> {
    if !(100_000..=5_000_000).contains(&b.iterations) {
        return None;
    }
    let salt = B64.decode(&b.salt).ok()?;
    let der = Zeroizing::new(open(&*wrap_key(password, &salt, b.iterations), &b.nonce, &b.cipher, &[])?);
    SecretKey::from_pkcs8_der(&der).ok().map(Identity::from_secret)
}

/// Sunucuya giden şifreli mesaj.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sealed {
    pub cipher: String,
    pub nonce: String,
    pub salt: String,
}

fn message_key(me: &Identity, peer_public: &str, salt: &[u8], from: &str, to: &str) -> Result<Zeroizing<[u8; 32]>> {
    let shared = me.shared(peer_public)?;
    // C# `StringComparer.Ordinal` ile aynı sıra (adlar ASCII)
    let (a, b) = if from <= to { (from, to) } else { (to, from) };
    let info = format!("{INFO}|{a}|{b}");
    let mut k = Zeroizing::new([0u8; 32]);
    hkdf::Hkdf::<Sha256>::new(Some(salt), &shared).expand(info.as_bytes(), &mut *k).map_err(|_| bad("hkdf"))?;
    Ok(k)
}

fn aad(from: &str, to: &str, sender_key: &str, recipient_key: &str) -> Vec<u8> {
    format!("{INFO}|{from}|{to}|{sender_key}|{recipient_key}").into_bytes()
}

/// Mesajı şifreler. `peer_public` alıcının açık anahtarı (kendi mesajımızı çözerken de aynı sır çıkar).
pub fn encrypt(me: &Identity, peer_public: &str, from: &str, to: &str, recipient_key: &str, plain: &str) -> Result<Sealed> {
    let (salt, nonce) = (random::<16>(), random::<12>());
    let key = message_key(me, peer_public, &salt, from, to)?;
    let cipher = seal(&*key, &nonce, plain.as_bytes(), &aad(from, to, &me.key_id, recipient_key));
    Ok(Sealed { cipher, nonce: B64.encode(nonce), salt: B64.encode(salt) })
}

/// Çözülemezse (başka anahtar, değiştirilmiş içerik) `None`. `peer_public`: konuşmanın öbür tarafının açık anahtarı.
pub fn decrypt(me: &Identity, peer_public: &str, m: &WireMessage) -> Option<String> {
    let salt = B64.decode(&m.salt).ok()?;
    let key = message_key(me, peer_public, &salt, &m.from, &m.to).ok()?;
    let plain = open(&*key, &m.nonce, &m.cipher, &aad(&m.from, &m.to, &m.sender_key_id, &m.recipient_key_id))?;
    String::from_utf8(plain).ok()
}

/// Çözülmüş içerik. Eski launcher bazen zarf gönderir: `{"v":1,"text":…,"card":…,"media":…}`; biz yalnız metni
/// gösteririz, resim ve davet kartı için kısa bir not.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Body {
    pub text: String,
    pub image: bool,
    /// Davet kartındaki ad (paket ya da sunucu).
    pub card: Option<String>,
}

pub fn parse_body(plain: &str) -> Body {
    if plain.starts_with("{\"v\":")
        && let Ok(v) = serde_json::from_str::<serde_json::Value>(plain)
    {
        let text: String = v["text"].as_str().unwrap_or("").chars().take(MAX_TEXT).collect();
        let card = v["card"]["name"].as_str().map(|s| s.chars().take(80).collect());
        return Body { text, image: v["media"].is_object(), card };
    }
    Body { text: plain.to_string(), ..Default::default() }
}

/// Gönderilecek düz metin: zarf gibi başlayan metin zarfa konur (alıcı yanlışlıkla zarf sanmasın).
pub fn wrap_text(text: &str) -> String {
    if text.starts_with("{\"v\":") {
        // elle yazılır: "v" alanı başta olmalı (alıcı zarfı böyle tanır), JSON nesnesinin alan sırasına güvenilmez
        format!("{{\"v\":1,\"text\":{}}}", serde_json::Value::from(text))
    } else {
        text.to_string()
    }
}

// ── Sunucu ─────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct WireMessage {
    pub id: String,
    pub from: String,
    pub to: String,
    pub cipher: String,
    pub nonce: String,
    pub salt: String,
    pub sender_key_id: String,
    pub recipient_key_id: String,
    pub created_at: String,
    pub read_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct MyKey {
    #[serde(rename = "publicKey")]
    pub public_key: String,
    pub backup: Backup,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Conversation {
    pub username: String,
    pub last_at: String,
    pub unread: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct ReadUpTo {
    pub peer: String,
    pub up_to: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Default)]
#[serde(default)]
pub struct Updates {
    pub messages: Vec<WireMessage>,
    pub unread: u32,
    pub now: String,
    pub reads: Vec<ReadUpTo>,
}

/// Kullanıcı adı yola girer: sunucunun kuralı (3–16, harf/rakam/_).
pub fn valid_name(n: &str) -> bool {
    (3..=16).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn name(n: &str) -> Result<&str> {
    if valid_name(n) { Ok(n) } else { Err(bad("kullanıcı adı geçersiz")) }
}

fn not_found(e: &vulu_net::Error) -> bool {
    matches!(e, vulu_net::Error::Api { status: 404, .. })
}

/// Kendi açık anahtarım ve yedeğim; hiç kurulmamışsa `None`.
pub async fn my_key(net: &Net) -> Result<Option<MyKey>> {
    match net.api_get("/messages/keys/me").await {
        Ok(k) => Ok(Some(k)),
        Err(e) if not_found(&e) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

pub async fn put_key(net: &Net, id: &Identity, backup: &Backup) -> Result<()> {
    let body = serde_json::json!({ "publicKey": id.public, "backup": backup });
    let _: serde_json::Value = net.api_put("/messages/keys/me", &body).await?;
    Ok(())
}

/// Kişinin açık anahtarı; mesajlaşmayı hiç kullanmadıysa `None`.
pub async fn peer_key(net: &Net, user: &str) -> Result<Option<String>> {
    let path = format!("/messages/keys/{}", name(user)?);
    match net.api_get::<serde_json::Value>(&path).await {
        Ok(v) => Ok(v["publicKey"].as_str().map(str::to_string)),
        Err(e) if not_found(&e) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// Gönderir. Anahtarlardan biri değiştiyse sunucu 409 `KEY_CHANGED` döner: çağıran anahtarı tazeleyip yeniden dener.
pub async fn send(net: &Net, to: &str, sender_key: &str, recipient_key: &str, s: &Sealed) -> Result<WireMessage> {
    let body = serde_json::json!({
        "to": name(to)?, "cipher": s.cipher, "nonce": s.nonce, "salt": s.salt,
        "senderKeyId": sender_key, "recipientKeyId": recipient_key,
    });
    Ok(net.api_post("/messages", &body).await?)
}

pub fn key_changed(e: &Error) -> bool {
    matches!(e, Error::Net(vulu_net::Error::Api { status: 409, .. }))
}

pub async fn conversations(net: &Net) -> Result<Vec<Conversation>> {
    Ok(net.api_get("/messages/conversations").await?)
}

/// Bir kişiyle son mesajlar (yeniden eskiye).
pub async fn with(net: &Net, user: &str) -> Result<Vec<WireMessage>> {
    Ok(net.api_get(&format!("/messages/with/{}?limit=60", name(user)?)).await?)
}

/// `since`: önceki cevabın `now`'ı (boşsa son bir dakika).
pub async fn updates(net: &Net, since: &str) -> Result<Updates> {
    let path = if since.is_empty() {
        "/messages/updates".to_string()
    } else {
        // ISO zaman: yalnız rakam, harf, :, ., -, + olabilir; + kodlanır
        let safe: String = since.chars().filter(|c| c.is_ascii_alphanumeric() || ":.-+".contains(*c)).collect();
        format!("/messages/updates?since={}", safe.replace('+', "%2B"))
    };
    Ok(net.api_get(&path).await?)
}

pub async fn mark_read(net: &Net, user: &str) -> Result<()> {
    let _: serde_json::Value = net.api_post(&format!("/messages/with/{}/read", name(user)?), &serde_json::json!({})).await?;
    Ok(())
}

// ── Anahtar yönetimi ───────────────────────────────────────────────────

/// Keyring'deki gizli anahtar kaydı.
pub fn store_key(username: &str) -> String {
    format!("dm:{username}")
}

/// Anahtarın durumu.
pub enum KeyState {
    Ready(Identity),
    /// Bu cihazda anahtar yok (ya da sunucudakiyle tutmuyor): şifre gerekir.
    NeedPassword,
}

async fn slow<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(f).await.map_err(|_| bad("iş parçacığı çöktü"))
}

impl<S: SecretStore> Auth<S> {
    fn dm_local(&self, user: &str) -> Option<Identity> {
        self.store.get(&store_key(user)).ok().flatten().and_then(|k| Identity::from_pkcs8(&k).ok())
    }

    /// Açılışta: keyring'deki anahtar sunucudakiyle aynıysa hazır; değilse (ör. başka cihazda yeni anahtar üretildi)
    /// yerel kayıt silinir, şifre istenir.
    pub async fn dm_load(&self, user: &str) -> Result<KeyState> {
        let server = my_key(&self.net).await?;
        match (self.dm_local(user), server) {
            (Some(id), Some(k)) if k.public_key == id.public => Ok(KeyState::Ready(id)),
            (local, _) => {
                if local.is_some() {
                    let _ = self.store.delete(&store_key(user));
                }
                Ok(KeyState::NeedPassword)
            }
        }
    }

    /// Şifreyle kurulum. Sunucuda yedek varsa şifreyle açılır. Açılmazsa `regenerate` ise (girişte: şifre sunucuca
    /// doğrulanmıştır, yedek eski bir şifreyle kalmış demektir) yeni anahtar üretilir, eski mesajlar okunamaz olur;
    /// değilse `None` (yanlış şifre). Yedek hiç yoksa yeni anahtar üretilir.
    pub async fn dm_setup(&self, user: &str, password: &str, regenerate: bool, keep: &(dyn Fn() -> bool + Sync)) -> Result<Option<Identity>> {
        let server = my_key(&self.net).await?;
        let restored = match &server {
            Some(k) => {
                let (b, pw, public) = (k.backup.clone(), Zeroizing::new(password.to_string()), k.public_key.clone());
                slow(move || restore(&b, &pw).filter(|id| id.public == public)).await?
            }
            None => None,
        };
        let id = match restored {
            Some(id) => id,
            None if server.is_some() && !regenerate => return Ok(None),
            None => {
                // Girişte şifre zaten doğrulanmıştır; değilse (bu cihazda kilit açma) önce sunucuya sorulur: yanlış
                // yazılan şifreyle yedek kilitlenirse sonraki girişte anahtar yenilenir, geçmiş kaybolur.
                if !regenerate && !self.verify_password(user, password).await? {
                    return Ok(None);
                }
                let id = Identity::generate();
                let (i2, pw) = (id.clone(), Zeroizing::new(password.to_string()));
                let b = slow(move || backup(&i2, &pw)).await?;
                // bu arada çıkış yapıldıysa ya da hesap değiştiyse hiçbir şey yazılmaz
                if !keep() {
                    return Ok(None);
                }
                put_key(&self.net, &id, &b).await?;
                id
            }
        };
        if !keep() {
            return Ok(None);
        }
        self.store.set(&store_key(user), &id.to_pkcs8())?;
        Ok(Some(id))
    }

    /// Şifre doğru mu: yenileme token'ı istemeden giriş denenir (oturum açılmaz, token saklanmaz).
    async fn verify_password(&self, user: &str, password: &str) -> Result<bool> {
        let body = serde_json::json!({ "username": user, "password": password });
        match self.net.api_post::<serde_json::Value>("/auth/login", &body).await {
            Ok(_) => Ok(true),
            Err(vulu_net::Error::Api { status: 400 | 401 | 403, .. }) => Ok(false),
            Err(e) => Err(e.into()),
        }
    }

    /// Şifre değişince yedek yeni şifreyle yeniden kilitlenir (eski mesajlar okunur kalır).
    pub async fn dm_rewrap(&self, user: &str, old: &str, new: &str) -> Result<()> {
        let id = match self.dm_load(user).await? {
            KeyState::Ready(id) => Some(id),
            KeyState::NeedPassword => match my_key(&self.net).await? {
                Some(k) => {
                    let (b, pw) = (k.backup, Zeroizing::new(old.to_string()));
                    slow(move || restore(&b, &pw)).await?.filter(|id| id.public == k.public_key)
                }
                None => None,
            },
        };
        let Some(id) = id else { return Ok(()) };
        let (i2, pw) = (id.clone(), Zeroizing::new(new.to_string()));
        let b = slow(move || backup(&i2, &pw)).await?;
        put_key(&self.net, &id, &b).await?;
        self.store.set(&store_key(user), &id.to_pkcs8())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wire(from: &str, to: &str, s: &Sealed, sk: &str, rk: &str) -> WireMessage {
        WireMessage {
            from: from.into(),
            to: to.into(),
            cipher: s.cipher.clone(),
            nonce: s.nonce.clone(),
            salt: s.salt.clone(),
            sender_key_id: sk.into(),
            recipient_key_id: rk.into(),
            ..Default::default()
        }
    }

    #[test]
    fn both_sides_read_and_tampering_fails() {
        let (a, b) = (Identity::generate(), Identity::generate());
        let s = encrypt(&a, &b.public, "ali", "veli", &b.key_id, "selam 👋").unwrap();
        let m = wire("ali", "veli", &s, &a.key_id, &b.key_id);
        assert_eq!(decrypt(&b, &a.public, &m).as_deref(), Some("selam 👋"), "alıcı okur");
        assert_eq!(decrypt(&a, &b.public, &m).as_deref(), Some("selam 👋"), "gönderen de okur");
        // sunucu mesajı başkasına taşıyamaz
        let mut moved = m.clone();
        moved.to = "ayse".into();
        assert_eq!(decrypt(&b, &a.public, &moved), None);
        let c = Identity::generate();
        assert_eq!(decrypt(&c, &a.public, &m), None, "üçüncü kişi okuyamaz");
    }

    /// Eski launcher'ın (C# `MessageCrypto`) ürettiği anahtar, mesaj ve yedek: aynı şemayı konuştuğumuzun kanıtı.
    #[test]
    fn reads_what_the_old_launcher_wrote() {
        let v: serde_json::Value = serde_json::from_str(include_str!("../testdata/dm_csharp.json")).unwrap();
        let s = |k: &str| v[k].as_str().unwrap().to_string();
        let a = Identity::from_pkcs8(&s("aPkcs8")).unwrap();
        assert_eq!((a.public.clone(), a.key_id.clone()), (s("aPub"), s("aId")));
        assert_eq!(key_id(&s("bPub")).unwrap(), s("bId"));
        let m = WireMessage {
            from: "veli".into(), to: "ali".into(), cipher: s("cipher"), nonce: s("nonce"), salt: s("salt"),
            sender_key_id: s("bId"), recipient_key_id: s("aId"), ..Default::default()
        };
        assert_eq!(decrypt(&a, &s("bPub"), &m).as_deref(), Some("selam ali, çay?"));
        let b = Backup { cipher: s("bkCipher"), nonce: s("bkNonce"), salt: s("bkSalt"), iterations: v["bkIter"].as_u64().unwrap() as u32 };
        assert_eq!(restore(&b, "Gizli.123").map(|i| i.key_id), Some(s("aId")));
        assert!(restore(&b, "yanlis").is_none());
    }

    /// Elle: C# tarafının çözmesi için örnek üretir (`cargo test -p vulu-auth print_for_csharp -- --ignored --nocapture`).
    #[test]
    #[ignore]
    fn print_for_csharp() {
        let (a, b) = (Identity::generate(), Identity::generate());
        let s = encrypt(&a, &b.public, "ali", "veli", &b.key_id, "rust'tan selam ğüşiöç").unwrap();
        let bk = backup(&b, "Gizli.123");
        println!("{}", serde_json::json!({ "aPub": a.public, "aId": a.key_id, "bPkcs8": *b.to_pkcs8(), "bId": b.key_id,
            "cipher": s.cipher, "nonce": s.nonce, "salt": s.salt, "bk": bk }));
    }

    #[test]
    fn pkcs8_round_trip_keeps_identity() {
        let a = Identity::generate();
        let back = Identity::from_pkcs8(&a.to_pkcs8()).unwrap();
        assert_eq!((back.public, back.key_id), (a.public.clone(), a.key_id.clone()));
        assert_eq!(a.key_id.len(), 16);
    }

    #[test]
    fn envelope_from_old_launcher_shows_text() {
        assert_eq!(parse_body("düz"), Body { text: "düz".into(), ..Default::default() });
        let b = parse_body(r#"{"v":1,"text":"bak","media":{"id":"x"},"card":{"type":"server","id":"1","name":"vulu resmi"}}"#);
        assert_eq!(b, Body { text: "bak".into(), image: true, card: Some("vulu resmi".into()) });
        assert_eq!(parse_body(&wrap_text("{\"v\":2}")).text, "{\"v\":2}", "zarf gibi metin zarfla gider");
        assert!(wrap_text("{\"v\":2}").starts_with("{\"v\":1,"), "alıcı zarfı baştaki v alanından tanır");
    }

    #[test]
    fn names_are_checked_before_paths() {
        assert!(valid_name("davarcan_") && !valid_name("../x") && !valid_name("ab"));
    }

    mod keys {
        use super::*;
        use crate::MemoryStore;
        use crate::tests::local_net;
        use std::sync::{Arc, Mutex};
        use vulu_net::testsrv::{Reply, serve_body};

        /// Sunucudaki anahtar kaydı (PUT ile değişir).
        async fn server(start: Option<serde_json::Value>) -> (vulu_net::testsrv::Server, Arc<Mutex<Option<serde_json::Value>>>) {
            let key = Arc::new(Mutex::new(start));
            let k = key.clone();
            let srv = serve_body(move |_, path, body| {
                // şifre denetimi: yalnız "s1" doğru
                if path == "/api/auth/login" {
                    return if body.contains(r#""password":"s1""#) { Reply::json(r#"{"token":"t"}"#) } else { Reply::status(401, r#"{"error":"Şifre yanlış"}"#) };
                }
                if path == "/api/messages/keys/me" && !body.is_empty() {
                    *k.lock().unwrap() = Some(serde_json::from_str(body).unwrap());
                    return Reply::json(r#"{"keyId":"x"}"#);
                }
                match &*k.lock().unwrap() {
                    Some(v) => Reply::json(&v.to_string()),
                    None => Reply::status(404, r#"{"error":"Anahtar yok."}"#),
                }
            })
            .await;
            (srv, key)
        }

        #[tokio::test]
        async fn setup_creates_then_restores_and_wrong_password_keeps_the_key() {
            let (srv, key) = server(None).await;
            let auth = Auth::new(local_net(srv.port), MemoryStore::default());
            // bu cihazda kilit açma, sunucuda anahtar yok: yanlış şifreyle yedek kurulmaz
            assert!(auth.dm_setup("ali", "s9", false, &|| true).await.unwrap().is_none());
            assert!(key.lock().unwrap().is_none());
            // çıkış yapıldıysa (keep false) hiçbir şey yazılmaz
            assert!(auth.dm_setup("ali", "s1", false, &|| false).await.unwrap().is_none());
            assert!(key.lock().unwrap().is_none() && auth.dm_local("ali").is_none());
            let a = auth.dm_setup("ali", "s1", false, &|| true).await.unwrap().unwrap();
            assert_eq!(key.lock().unwrap().as_ref().unwrap()["publicKey"], a.public, "yeni anahtar yüklendi");
            assert!(matches!(auth.dm_load("ali").await.unwrap(), KeyState::Ready(i) if i.public == a.public));
            // başka cihaz: keyring boş, yedek şifreyle açılır
            let other = Auth::new(local_net(srv.port), MemoryStore::default());
            assert!(matches!(other.dm_load("ali").await.unwrap(), KeyState::NeedPassword));
            assert!(other.dm_setup("ali", "yanlis", false, &|| true).await.unwrap().is_none(), "yanlış şifre anahtarı değiştirmez");
            assert_eq!(key.lock().unwrap().as_ref().unwrap()["publicKey"], a.public);
            assert_eq!(other.dm_setup("ali", "s1", false, &|| true).await.unwrap().unwrap().public, a.public);
            // şifre değişti: yedek yeni şifreyle
            other.dm_rewrap("ali", "s1", "s2").await.unwrap();
            let third = Auth::new(local_net(srv.port), MemoryStore::default());
            assert_eq!(third.dm_setup("ali", "s2", false, &|| true).await.unwrap().unwrap().public, a.public);
            // admin şifreyi sıfırladı: girişte yeni anahtar
            let fresh = third.dm_setup("ali", "s3", true, &|| true).await.unwrap().unwrap();
            assert_ne!(fresh.public, a.public);
            assert!(matches!(auth.dm_load("ali").await.unwrap(), KeyState::NeedPassword), "eski cihaz eski anahtarı bırakır");
        }
    }
}
