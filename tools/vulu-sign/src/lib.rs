//! vulu-sign kütüphanesi: C# uyumlu imzalama ve besleme üretimi.
//! Kural: anahtar asla üretilmez; yalnız mevcut PKCS#8 anahtar okunur.
use anyhow::{Context, Result, bail};
use base64::{Engine, engine::general_purpose::STANDARD};
use p256::ecdsa::{Signature, SigningKey, VerifyingKey, signature::Signer};
use p256::pkcs8::DecodePrivateKey;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Veriyi imzalar; base64 (P1363, 64 bayt r‖s).
pub fn sign_bytes(key: &SigningKey, data: &[u8]) -> String {
    let sig: Signature = key.sign(data);
    STANDARD.encode(sig.to_bytes())
}

/// PKCS#8 PEM anahtarı okur; yoksa hata verir, üretmez.
pub fn load_key(path: &Path) -> Result<SigningKey> {
    if !path.is_file() {
        bail!("imza anahtarı bulunamadı: {}", path.display());
    }
    let pem = std::fs::read_to_string(path)
        .with_context(|| format!("imza anahtarı okunamadı: {}", path.display()))?;
    SigningKey::from_pkcs8_pem(&pem).map_err(|_| anyhow::anyhow!("imza anahtarı geçerli bir PKCS#8 PEM değil"))
}

/// Varsayılan anahtar yolu: ~/.config/vulu-release/release-signing-key.pem
pub fn default_key_path() -> PathBuf {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_default();
    home.join(".config/vulu-release/release-signing-key.pem")
}

/// Dosyayı imzalar, `<dosya>.sig` yazar ve hemen doğrular. `verify_key` yoksa
/// gömülü yayın anahtarı kullanılır. Tutmazsa `.sig` silinir ve hata döner.
pub fn sign_file(file: &Path, key: &SigningKey, verify_key: Option<&VerifyingKey>) -> Result<PathBuf> {
    let data = std::fs::read(file).with_context(|| format!("okunamadı: {}", file.display()))?;
    let sig = sign_bytes(key, &data);
    let ok = match verify_key {
        Some(vk) => vulu_update::verify::verify_with(vk, &data, &sig),
        None => vulu_update::verify::verify(&data, &sig),
    };
    if !ok {
        bail!("imza gömülü açık anahtarla doğrulanamadı; anahtar yanlış olabilir, .sig yazılmadı");
    }
    let mut name = file.as_os_str().to_owned();
    name.push(".sig");
    let out = PathBuf::from(name);
    std::fs::write(&out, &sig).with_context(|| format!("yazılamadı: {}", out.display()))?;
    Ok(out)
}

/// UTC şimdi, `2026-12-10T12:34:56Z` biçiminde.
fn utc_now() -> String {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) as i64;
    let (days, rem) = (secs.div_euclid(86400), secs.rem_euclid(86400));
    // Gün sayısından takvim tarihi (Howard Hinnant algoritması)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, rem % 3600 / 60, rem % 60)
}

/// Besleme JSON'u üretir (imzalamaz): sha256 ve boyut varlıktan hesaplanır.
pub fn build_feed(version: &str, notes: &str, asset: &Path) -> Result<vulu_update::feed::Feed> {
    let data = std::fs::read(asset).with_context(|| format!("okunamadı: {}", asset.display()))?;
    let name = asset
        .file_name()
        .and_then(|n| n.to_str())
        .context("varlık dosya adı geçersiz")?;
    Ok(vulu_update::feed::Feed {
        version: version.to_string(),
        notes: notes.to_string(),
        published_at: utc_now(),
        asset: name.to_string(),
        sha256: hex::encode(Sha256::digest(&data)),
        size: data.len() as u64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use p256::ecdsa::signature::Verifier;
    use p256::ecdsa::{Signature, VerifyingKey};
    use p256::pkcs8::{EncodePrivateKey, LineEnding};

    fn temp_key() -> SigningKey {
        SigningKey::random(&mut rand_core::OsRng)
    }

    #[test]
    fn sign_then_verify_roundtrip() {
        let k = temp_key();
        let sig = sign_bytes(&k, b"merhaba");
        assert!(vulu_update::verify::verify_with(k.verifying_key(), b"merhaba", &sig));
        assert!(!vulu_update::verify::verify_with(k.verifying_key(), b"baska", &sig));
    }

    #[test]
    fn signature_is_p1363_64_bytes() {
        use base64::{Engine, engine::general_purpose::STANDARD};
        let k = temp_key();
        let raw = STANDARD.decode(sign_bytes(&k, b"x")).unwrap();
        assert_eq!(raw.len(), 64);
        let sig = Signature::from_slice(&raw).unwrap();
        let vk: &VerifyingKey = k.verifying_key();
        assert!(vk.verify(b"x", &sig).is_ok());
    }

    #[test]
    fn missing_key_is_error_not_generated() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("yok.pem");
        let e = load_key(&p).unwrap_err().to_string();
        assert!(e.contains("imza anahtarı bulunamadı"), "{e}");
        assert!(!p.exists());
        assert_eq!(std::fs::read_dir(d.path()).unwrap().count(), 0);
    }

    #[test]
    fn load_key_reads_pkcs8_pem() {
        let d = tempfile::tempdir().unwrap();
        let k = temp_key();
        let p = d.path().join("k.pem");
        std::fs::write(&p, k.to_pkcs8_pem(LineEnding::LF).unwrap().as_bytes()).unwrap();
        assert_eq!(load_key(&p).unwrap().to_bytes(), k.to_bytes());
    }

    #[test]
    fn sign_file_writes_sig_and_rejects_mismatched_embedded_key() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("a.bin");
        std::fs::write(&f, b"icerik").unwrap();
        let k = temp_key();
        let sig = sign_file(&f, &k, Some(k.verifying_key())).unwrap();
        assert_eq!(sig, d.path().join("a.bin.sig"));
        assert!(sig.exists());
        // yanlış doğrulama anahtarı: hata, .sig silinir
        let other = temp_key();
        let f2 = d.path().join("b.bin");
        std::fs::write(&f2, b"icerik").unwrap();
        assert!(sign_file(&f2, &k, Some(other.verifying_key())).is_err());
        assert!(!d.path().join("b.bin.sig").exists());
    }

    #[test]
    fn feed_command_hashes_asset() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("vulu.zip");
        std::fs::write(&f, b"abc").unwrap();
        let feed = build_feed("1.2.3", "notlar", &f).unwrap();
        assert_eq!(feed.version, "1.2.3");
        assert_eq!(feed.notes, "notlar");
        assert_eq!(feed.asset, "vulu.zip");
        assert_eq!(feed.size, 3);
        assert_eq!(feed.sha256, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        // 2026-12-10T12:34:56Z biçimi
        assert_eq!(feed.published_at.len(), 20);
        assert!(feed.published_at.ends_with('Z') && &feed.published_at[10..11] == "T");
    }
}
