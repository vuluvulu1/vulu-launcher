//! En son imzalı sürümü yedekli getirme ve doğrulanmış paket indirme.
use std::path::{Path, PathBuf};

use p256::ecdsa::VerifyingKey;
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;
use vulu_net::{Net, Request};

use crate::feed::{Channel, Feed, Os, feed_name};
use crate::version::is_newer;
use crate::{Error, Result as UResult};

/// Doğrulanmış en son sürüm.
#[derive(Debug, Clone)]
pub struct Latest {
    pub feed: Feed,
    /// Paket adresleri, denenme sırasıyla.
    pub asset_urls: Vec<String>,
    /// Besleme ilk adresten değil, yedekten geldi.
    pub from_mirror: bool,
}

const SITE: &str = "https://vuluvulu.com.tr/releases/rs";
const GITHUB: &str = "https://github.com/vuluvulu1/vulu-launcher";

/// Ortam değişkeninden (`VULU_UPDATE_FEED`) besleme adresleri.
pub fn feed_urls(ch: Channel) -> Vec<String> {
    let env = std::env::var("VULU_UPDATE_FEED").ok();
    feed_urls_from(env.as_deref(), ch)
}

/// `feed_urls`'in ortamı dışarıdan alan hali (testler ortamı değiştirmez).
pub fn feed_urls_from(env: Option<&str>, ch: Channel) -> Vec<String> {
    if let Some(e) = env.map(str::trim).filter(|e| !e.is_empty()) {
        return match (ch, e.strip_suffix(".json")) {
            (Channel::Beta, Some(stem)) => vec![format!("{stem}-beta.json")],
            _ => vec![e.to_string()],
        };
    }
    let name = feed_name(Os::current(), ch);
    vec![
        format!("{SITE}/{name}"),
        format!("{GITHUB}/releases/latest/download/{name}"),
    ]
}

/// Besleme adresine göre paket adresi: mutlak ise olduğu gibi, değilse beslemenin klasörüne göre.
fn resolve(feed_url: &str, asset: &str) -> String {
    if asset.starts_with("http://") || asset.starts_with("https://") {
        return asset.to_string();
    }
    let base = feed_url.split(['?', '#']).next().unwrap_or(feed_url);
    if let Some(rest) = asset.strip_prefix('/') {
        let scheme_end = base.find("://").map_or(0, |i| i + 3);
        let host_end = base[scheme_end..]
            .find('/')
            .map_or(base.len(), |i| i + scheme_end);
        return format!("{}/{rest}", &base[..host_end]);
    }
    let dir_end = base.rfind('/').map_or(base.len(), |i| i + 1);
    format!("{}{asset}", &base[..dir_end])
}

/// Tek kaynağın sonucu.
enum Source {
    Found(Latest),
    /// Kaynakta besleme yayınlanmamış (404).
    Absent,
}

fn http_err(status: u16, url: &str) -> Error {
    Error::Net(vulu_net::Error::Api {
        status,
        message: format!("sunucu hatası ({status}): {url}"),
        code: None,
    })
}

/// Beslemeyi ham bayt olarak indirir, imzasını doğrular, ancak sonra ayrıştırır.
async fn fetch_one(net: &Net, url: &str, key: &VerifyingKey) -> UResult<Source> {
    let resp = net.send(Request::get(url)).await?;
    let status = resp.status();
    if status.as_u16() == 404 {
        return Ok(Source::Absent);
    }
    if !status.is_success() {
        return Err(http_err(status.as_u16(), url));
    }
    let data = resp.bytes().await.map_err(vulu_net::Error::from)?;

    let sig_url = format!("{url}.sig");
    let resp = net.send(Request::get(&sig_url)).await?;
    let status = resp.status();
    if status.as_u16() == 404 {
        return Err(Error::Signature(
            "güncelleme imzası bulunamadı; güvenlik için kurulmadı".into(),
        ));
    }
    if !status.is_success() {
        return Err(http_err(status.as_u16(), &sig_url));
    }
    let sig = resp.text().await.map_err(vulu_net::Error::from)?;
    if !crate::verify::verify_with(key, &data, &sig) {
        return Err(Error::Signature(
            "güncellemenin imzası geçersiz; dosyalar değiştirilmiş olabilir".into(),
        ));
    }

    let feed: Feed = serde_json::from_slice(&data)
        .map_err(|e| Error::Missing(format!("besleme okunamadı: {e}")))?;
    if feed.version.trim().is_empty()
        || feed.sha256.trim().is_empty()
        || feed.asset.trim().is_empty()
    {
        return Err(Error::Missing("besleme eksik bilgi içeriyor".into()));
    }
    Ok(Source::Found(Latest {
        feed,
        asset_urls: Vec::new(),
        from_mirror: false,
    }))
}

/// Bir kanalın adreslerini sırayla dener; ilk doğrulanan kazanır.
async fn channel_latest(
    net: &Net,
    ch: Channel,
    env: Option<&str>,
    key: &VerifyingKey,
) -> UResult<Option<Latest>> {
    let production = env.map(str::trim).is_none_or(str::is_empty);
    latest_from_urls(net, &feed_urls_from(env, ch), production, key).await
}

/// Verilen adresleri sırayla dener (`production`: GitHub paket yedeği eklenir).
async fn latest_from_urls(
    net: &Net,
    urls: &[String],
    production: bool,
    key: &VerifyingKey,
) -> UResult<Option<Latest>> {
    // İmza hatası ağ hatasından önemlidir: kullanıcıya o söylenir.
    let mut sig_err = None;
    let mut net_err = None;
    for (i, url) in urls.iter().enumerate() {
        match fetch_one(net, url, key).await {
            Ok(Source::Found(mut l)) => {
                let mut assets = vec![resolve(url, &l.feed.asset)];
                if production {
                    assets.push(format!(
                        "{GITHUB}/releases/download/v{}/{}",
                        l.feed.version, l.feed.asset
                    ));
                }
                assets.dedup();
                l.asset_urls = assets;
                l.from_mirror = i > 0;
                return Ok(Some(l));
            }
            Ok(Source::Absent) => {}
            Err(e @ Error::Signature(_)) => sig_err = sig_err.or(Some(e)),
            Err(e) => net_err = Some(e),
        }
    }
    match sig_err.or(net_err) {
        Some(e) => Err(e),
        None => Ok(None),
    }
}

/// Kanalın en yeni doğrulanmış beslemesi; hiçbir kaynakta yayınlanmamışsa `None`.
pub async fn latest(net: &Net, ch: Channel) -> UResult<Option<Latest>> {
    let key = crate::verify::embedded_key()
        .ok_or_else(|| Error::Signature("gömülü anahtar okunamadı".into()))?;
    latest_with(net, ch, &key).await
}

/// `latest`, doğrulama anahtarı verilerek.
pub async fn latest_with(net: &Net, ch: Channel, key: &VerifyingKey) -> UResult<Option<Latest>> {
    let env = std::env::var("VULU_UPDATE_FEED").ok();
    latest_in(net, ch, env.as_deref(), key).await
}

/// `latest_with`, ortam değeri de verilerek. Beta kanalında kararlı ve beta beslemesinden yenisi döner.
pub async fn latest_in(
    net: &Net,
    ch: Channel,
    env: Option<&str>,
    key: &VerifyingKey,
) -> UResult<Option<Latest>> {
    let stable = channel_latest(net, Channel::Stable, env, key).await;
    if ch == Channel::Stable {
        return stable;
    }
    let beta = channel_latest(net, Channel::Beta, env, key).await;
    match (stable, beta) {
        (Ok(Some(s)), Ok(Some(b))) => Ok(Some(if is_newer(&b.feed.version, &s.feed.version) {
            b
        } else {
            s
        })),
        (Ok(Some(l)), _) | (_, Ok(Some(l))) => Ok(Some(l)),
        (Ok(None), Ok(None)) => Ok(None),
        (Err(e @ Error::Signature(_)), _) | (_, Err(e @ Error::Signature(_))) => Err(e),
        (Err(e), _) | (_, Err(e)) => Err(e),
    }
}

/// Tek adresten `.part` dosyasına indirir ve doğrular.
async fn download_one(
    net: &Net,
    url: &str,
    feed: &Feed,
    part: &Path,
    progress: &(dyn Fn(u64, u64) + Send + Sync),
) -> UResult<()> {
    let mut resp = net.send(Request::get(url)).await?;
    if !resp.status().is_success() {
        return Err(http_err(resp.status().as_u16(), url));
    }
    let mut file = tokio::fs::File::create(part).await?;
    let mut hasher = Sha256::new();
    let mut done = 0u64;
    while let Some(chunk) = resp.chunk().await.map_err(vulu_net::Error::from)? {
        done += chunk.len() as u64;
        // Beklenenden fazla veri akıtan kaynak diske sınırsız yazamaz
        if done > feed.size {
            return Err(Error::Hash);
        }
        hasher.update(&chunk);
        file.write_all(&chunk).await?;
        progress(done, feed.size);
    }
    file.flush().await?;
    drop(file);
    if done != feed.size || !hex::encode(hasher.finalize()).eq_ignore_ascii_case(feed.sha256.trim())
    {
        return Err(Error::Hash);
    }
    Ok(())
}

/// Paketi `<dest>.part`'a indirir, boyut ve sha256'yı doğrular, `dest`'e taşır.
/// Tutmazsa `.part` silinir ve sonraki adres denenir.
pub async fn download_asset(
    net: &Net,
    latest: &Latest,
    dest: &Path,
    progress: &(dyn Fn(u64, u64) + Send + Sync),
) -> UResult<()> {
    let mut part_name = dest.as_os_str().to_owned();
    part_name.push(".part");
    let part = PathBuf::from(part_name);
    let mut hash_failed = false;
    let mut last = None;
    for url in &latest.asset_urls {
        match download_one(net, url, &latest.feed, &part, progress).await {
            Ok(()) => {
                vulu_net::place::rename(&part, dest)?;
                return Ok(());
            }
            Err(e) => {
                let _ = tokio::fs::remove_file(&part).await;
                if matches!(e, Error::Hash) {
                    hash_failed = true;
                }
                last = Some(e);
            }
        }
    }
    match last {
        Some(_) if hash_failed => Err(Error::Hash),
        Some(e) => Err(e),
        None => Err(Error::Missing("paket adresi yok".into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use p256::ecdsa::{Signature, SigningKey, signature::Signer};
    use sha2::{Digest, Sha256};
    use vulu_net::testsrv::{Reply, serve};

    fn key() -> SigningKey {
        SigningKey::random(&mut rand_core::OsRng)
    }

    fn sign(k: &SigningKey, data: &[u8]) -> String {
        use base64::{Engine, engine::general_purpose::STANDARD};
        let s: Signature = k.sign(data);
        STANDARD.encode(s.to_bytes())
    }

    fn feed_json(version: &str, asset: &[u8]) -> String {
        format!(
            r#"{{"version":"{version}","notes":"n","publishedAt":"2026-12-10","asset":"vulu.bin","sha256":"{}","size":{}}}"#,
            hex::encode(Sha256::digest(asset)),
            asset.len()
        )
    }

    fn reply_bytes(body: Vec<u8>) -> Reply {
        Reply {
            status: 200,
            content_type: "application/octet-stream",
            body,
        }
    }

    #[tokio::test]
    async fn verified_feed_is_returned() {
        let k = key();
        let f = feed_json("1.2.0", b"abc");
        let sig = sign(&k, f.as_bytes());
        let srv = serve(move |_, p| match p {
            "/rs/feed.json" => Reply::json(&f),
            "/rs/feed.json.sig" => Reply::json(&sig),
            _ => Reply::status(404, "{}"),
        })
        .await;
        let net = Net::new().unwrap();
        let url = format!("http://127.0.0.1:{}/rs/feed.json", srv.port);
        let l = latest_in(&net, Channel::Stable, Some(&url), k.verifying_key())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(l.feed.version, "1.2.0");
        assert!(!l.from_mirror);
        assert_eq!(
            l.asset_urls,
            vec![format!("http://127.0.0.1:{}/rs/vulu.bin", srv.port)]
        );
    }

    #[tokio::test]
    async fn single_bad_signature_source_is_signature_error() {
        // Tek adres (env) → imza hatası dönmeli; ağ hatası değil
        let k = key();
        let other = key();
        let f = feed_json("1.2.0", b"abc");
        let sig = sign(&other, f.as_bytes());
        let srv = serve(move |_, p| match p {
            "/rs/feed.json" => Reply::json(&f),
            "/rs/feed.json.sig" => Reply::json(&sig),
            _ => Reply::status(404, "{}"),
        })
        .await;
        let net = Net::new().unwrap();
        let url = format!("http://127.0.0.1:{}/rs/feed.json", srv.port);
        let e = latest_in(&net, Channel::Stable, Some(&url), k.verifying_key())
            .await
            .unwrap_err();
        assert!(matches!(e, Error::Signature(_)), "{e:?}");
    }

    async fn feed_server(signer: &SigningKey, ver: &str) -> vulu_net::testsrv::Server {
        let f = feed_json(ver, b"abc");
        let sig = sign(signer, f.as_bytes());
        serve(move |_, p| match p {
            "/rs/feed.json" => Reply::json(&f),
            "/rs/feed.json.sig" => Reply::json(&sig),
            _ => Reply::status(404, "{}"),
        })
        .await
    }

    fn u(port: u16) -> String {
        format!("http://127.0.0.1:{port}/rs/feed.json")
    }

    #[tokio::test]
    async fn bad_signature_then_good_mirror_is_found_from_mirror() {
        let (k, other) = (key(), key());
        let bad = feed_server(&other, "1.0.0").await;
        let good = feed_server(&k, "1.2.0").await;
        let net = Net::new().unwrap();
        let urls = [u(bad.port), u(good.port)];
        let l = latest_from_urls(&net, &urls, false, k.verifying_key())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(l.feed.version, "1.2.0");
        assert!(l.from_mirror);
    }

    #[tokio::test]
    async fn network_error_then_good_mirror_is_found() {
        let k = key();
        let good = feed_server(&k, "1.2.0").await;
        let net = Net::new().unwrap();
        let urls = ["http://127.0.0.1:1/rs/feed.json".to_string(), u(good.port)];
        let l = latest_from_urls(&net, &urls, false, k.verifying_key())
            .await
            .unwrap()
            .unwrap();
        assert!(l.from_mirror);
    }

    #[tokio::test]
    async fn all_sources_bad_signature_is_signature_error() {
        let (k, other) = (key(), key());
        let a = feed_server(&other, "1.0.0").await;
        let b = feed_server(&other, "1.0.0").await;
        let net = Net::new().unwrap();
        let urls = [u(a.port), u(b.port)];
        let e = latest_from_urls(&net, &urls, false, k.verifying_key())
            .await
            .unwrap_err();
        assert!(matches!(e, Error::Signature(_)), "{e:?}");
    }

    #[tokio::test]
    async fn network_error_plus_bad_signatures_is_signature_error() {
        let (k, other) = (key(), key());
        let a = feed_server(&other, "1.0.0").await;
        let b = feed_server(&other, "1.0.0").await;
        let net = Net::new().unwrap();
        // ilk kaynak ağ hatası olsa da imza hatası öncelikli
        let urls = [
            "http://127.0.0.1:1/rs/feed.json".to_string(),
            u(a.port),
            u(b.port),
        ];
        let e = latest_from_urls(&net, &urls, false, k.verifying_key())
            .await
            .unwrap_err();
        assert!(matches!(e, Error::Signature(_)), "{e:?}");
    }

    #[tokio::test]
    async fn oversized_download_is_aborted_and_part_deleted() {
        let srv = serve(|_, _| reply_bytes(vec![1u8; 5000])).await;
        let net = Net::new().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("vulu.bin");
        let seen = std::sync::atomic::AtomicU64::new(0);
        let e = download_asset(
            &net,
            &latest_for(srv.port, feed_of(&[1u8; 10])),
            &dest,
            &|d, _| {
                seen.fetch_max(d, std::sync::atomic::Ordering::SeqCst);
            },
        )
        .await
        .unwrap_err();
        assert!(matches!(e, Error::Hash), "{e:?}");
        assert!(!dest.exists());
        assert!(!dir.path().join("vulu.bin.part").exists());
        assert!(seen.load(std::sync::atomic::Ordering::SeqCst) <= 10);
    }

    #[tokio::test]
    async fn missing_sig_is_signature_error() {
        let k = key();
        let f = feed_json("1.2.0", b"abc");
        let srv = serve(move |_, p| match p {
            "/rs/feed.json" => Reply::json(&f),
            _ => Reply::status(404, "{}"),
        })
        .await;
        let net = Net::new().unwrap();
        let url = format!("http://127.0.0.1:{}/rs/feed.json", srv.port);
        let e = latest_in(&net, Channel::Stable, Some(&url), k.verifying_key())
            .await
            .unwrap_err();
        assert!(matches!(e, Error::Signature(_)), "{e:?}");
    }

    #[tokio::test]
    async fn unpublished_feed_is_none() {
        let k = key();
        let srv = serve(|_, _| Reply::status(404, "{}")).await;
        let net = Net::new().unwrap();
        let url = format!("http://127.0.0.1:{}/rs/feed.json", srv.port);
        assert!(
            latest_in(&net, Channel::Stable, Some(&url), k.verifying_key())
                .await
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn network_error_is_net_error() {
        let k = key();
        let net = Net::new().unwrap();
        // dinlenmeyen kapı
        let e = latest_in(
            &net,
            Channel::Stable,
            Some("http://127.0.0.1:1/rs/feed.json"),
            k.verifying_key(),
        )
        .await
        .unwrap_err();
        assert!(matches!(e, Error::Net(_)), "{e:?}");
    }

    #[tokio::test]
    async fn beta_channel_takes_newer_of_both() {
        let k = key();
        for (stable, beta, want) in [
            ("1.0.0", "1.1.0-beta.1", "1.1.0-beta.1"),
            ("1.2.0", "1.1.0-beta.1", "1.2.0"),
        ] {
            let (fs, fb) = (feed_json(stable, b"a"), feed_json(beta, b"a"));
            let (ss, sb) = (sign(&k, fs.as_bytes()), sign(&k, fb.as_bytes()));
            let srv = serve(move |_, p| match p {
                "/rs/feed.json" => Reply::json(&fs),
                "/rs/feed.json.sig" => Reply::json(&ss),
                "/rs/feed-beta.json" => Reply::json(&fb),
                "/rs/feed-beta.json.sig" => Reply::json(&sb),
                _ => Reply::status(404, "{}"),
            })
            .await;
            let net = Net::new().unwrap();
            let url = format!("http://127.0.0.1:{}/rs/feed.json", srv.port);
            let l = latest_in(&net, Channel::Beta, Some(&url), k.verifying_key())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(l.feed.version, want);
        }
    }

    #[test]
    fn feed_urls_per_channel() {
        let p = feed_urls_from(None, Channel::Stable);
        assert_eq!(p.len(), 2);
        assert!(p[0].starts_with("https://vuluvulu.com.tr/releases/rs/vulu-"));
        assert!(p[1].starts_with(
            "https://github.com/vuluvulu1/vulu-launcher/releases/latest/download/vulu-"
        ));
        assert!(feed_urls_from(None, Channel::Beta)[0].ends_with("-beta.json"));
        assert_eq!(
            feed_urls_from(Some("http://h/x/f.json"), Channel::Stable),
            vec!["http://h/x/f.json"]
        );
        assert_eq!(
            feed_urls_from(Some("http://h/x/f.json"), Channel::Beta),
            vec!["http://h/x/f-beta.json"]
        );
    }

    fn latest_for(port: u16, f: Feed) -> Latest {
        Latest {
            feed: f,
            asset_urls: vec![format!("http://127.0.0.1:{port}/vulu.bin")],
            from_mirror: false,
        }
    }

    fn feed_of(asset: &[u8]) -> Feed {
        serde_json::from_str(&feed_json("1.0.0", asset)).unwrap()
    }

    #[tokio::test]
    async fn download_verifies_and_renames() {
        let data = vec![7u8; 100_000];
        let d2 = data.clone();
        let srv = serve(move |_, _| reply_bytes(d2.clone())).await;
        let net = Net::new().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("vulu.bin");
        let last = std::sync::atomic::AtomicU64::new(0);
        download_asset(
            &net,
            &latest_for(srv.port, feed_of(&data)),
            &dest,
            &|d, t| {
                assert_eq!(t, 100_000);
                last.store(d, std::sync::atomic::Ordering::SeqCst);
            },
        )
        .await
        .unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), data);
        assert!(!dir.path().join("vulu.bin.part").exists());
        assert_eq!(last.load(std::sync::atomic::Ordering::SeqCst), 100_000);
    }

    #[tokio::test]
    async fn hash_mismatch_deletes_part_file() {
        let srv = serve(|_, _| reply_bytes(vec![1u8; 10])).await;
        let net = Net::new().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("vulu.bin");
        // aynı boyut, farklı içerik
        let e = download_asset(
            &net,
            &latest_for(srv.port, feed_of(&[2u8; 10])),
            &dest,
            &|_, _| {},
        )
        .await
        .unwrap_err();
        assert!(matches!(e, Error::Hash), "{e:?}");
        assert!(!dest.exists());
        assert!(!dir.path().join("vulu.bin.part").exists());
    }

    #[tokio::test]
    async fn download_falls_back_to_next_url() {
        let data = vec![5u8; 50];
        let d2 = data.clone();
        let srv = serve(move |_, p| {
            if p == "/bad" {
                reply_bytes(vec![9u8; 50])
            } else {
                reply_bytes(d2.clone())
            }
        })
        .await;
        let net = Net::new().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("vulu.bin");
        let mut l = latest_for(srv.port, feed_of(&data));
        l.asset_urls = vec![
            format!("http://127.0.0.1:{}/bad", srv.port),
            format!("http://127.0.0.1:{}/good", srv.port),
        ];
        download_asset(&net, &l, &dest, &|_, _| {}).await.unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), data);
    }
}
