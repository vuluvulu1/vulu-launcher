//! Besleme / paket imza doğrulama: ECDSA P-256 + SHA-256, base64, P1363 (r‖s, 64 bayt).
use base64::{Engine, engine::general_purpose::STANDARD};
use p256::ecdsa::{Signature, VerifyingKey, signature::Verifier};
use p256::pkcs8::DecodePublicKey;

/// Gömülü yayın açık anahtarı (SPKI, base64) — C# `Releases.ReleasePublicKey` ile aynı.
pub const RELEASE_PUBLIC_KEY: &str = "MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAE3TeeU2nXv6fbTkri3BObKy19SbNBbWMMqC+D7e4JSDC8jiGZU62lz7Nvk1tZcKSQAh3Bx08rEv7wBW4XbTrxzQ==";

pub(crate) fn embedded_key() -> Option<VerifyingKey> {
    let der = STANDARD.decode(RELEASE_PUBLIC_KEY).ok()?;
    VerifyingKey::from_public_key_der(&der).ok()
}

/// Gömülü anahtarla doğrular; bozuk girdide panik yok, `false`.
pub fn verify(data: &[u8], sig_b64: &str) -> bool {
    embedded_key().is_some_and(|k| verify_with(&k, data, sig_b64))
}

/// Verilen anahtarla doğrular.
pub fn verify_with(key: &VerifyingKey, data: &[u8], sig_b64: &str) -> bool {
    let Ok(raw) = STANDARD.decode(sig_b64.trim()) else {
        return false;
    };
    let Ok(sig) = Signature::from_slice(&raw) else {
        return false;
    };
    key.verify(data, &sig).is_ok()
}
