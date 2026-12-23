//! authlib-injector: oyunun skin/oturum isteklerini vulu-api'ye yönlendiren Java ajanı. Launcher'la dağıtılmaz;
//! resmi adresinden indirilir, SHA-256 doğrulanır, `<base>/authlib-injector/` altında önbelleklenir (C# ile aynı).

use std::path::{Path, PathBuf};
use std::time::Duration;

use sha2::{Digest, Sha256};
use vulu_net::{Net, Request};

pub const LATEST_URL: &str = "https://authlib-injector.yushi.moe/artifact/latest.json";

#[derive(serde::Deserialize)]
struct Artifact {
    #[serde(default)]
    version: String,
    #[serde(default)]
    download_url: String,
    #[serde(default)]
    checksums: Checksums,
}

#[derive(serde::Deserialize, Default)]
struct Checksums {
    #[serde(default)]
    sha256: String,
}

/// Kullanılabilir ajan dosyası. İndirilemezse önbellekteki en yeni dosya; o da yoksa `None` (skinsiz açılır).
pub async fn ensure(net: &Net, folder: &Path, latest_url: &str, log: impl Fn(&str)) -> Option<PathBuf> {
    match fetch_latest(net, folder, latest_url, &log).await {
        Ok(Some(p)) => return Some(p),
        Ok(None) => {}
        Err(e) => log(&format!("authlib-injector indirilemedi: {e}")),
    }
    newest_cached(folder)
}

async fn fetch_latest(
    net: &Net,
    folder: &Path,
    latest_url: &str,
    log: &impl Fn(&str),
) -> Result<Option<PathBuf>, String> {
    let latest = tokio::time::timeout(Duration::from_secs(8), net.get_json::<Artifact>(latest_url)).await;
    let Ok(Ok(a)) = latest else { return Ok(None) }; // çevrimdışı: önbellek
    let sha = a.checksums.sha256.to_ascii_lowercase();
    let version_ok = !a.version.is_empty() && a.version.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-');
    if !version_ok || a.download_url.is_empty() || sha.len() != 64 {
        return Ok(None);
    }
    let path = folder.join(format!("authlib-injector-{}.jar", a.version));
    if hash_of(&path).as_deref() == Some(sha.as_str()) {
        return Ok(Some(path));
    }
    log(&format!("authlib-injector {} indiriliyor...", a.version));
    let bytes = net.send(Request::get(&a.download_url)).await.map_err(|e| e.to_string())?;
    let bytes = bytes.error_for_status().map_err(|e| e.to_string())?.bytes().await.map_err(|e| e.to_string())?;
    let actual = hex::encode(Sha256::digest(&bytes));
    if actual != sha {
        return Err("doğrulanamadı (hash uyuşmuyor)".into());
    }
    std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("jar.tmp");
    std::fs::write(&tmp, &bytes).map_err(|e| e.to_string())?;
    vulu_net::place::rename(&tmp, &path).map_err(|e| e.to_string())?;
    for old in jars(folder).into_iter().filter(|p| p != &path) {
        let _ = std::fs::remove_file(old);
    }
    Ok(Some(path))
}

fn hash_of(path: &Path) -> Option<String> {
    std::fs::read(path).ok().map(|b| hex::encode(Sha256::digest(&b)))
}

fn jars(folder: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(folder) else { return vec![] };
    rd.flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("authlib-injector-") && n.ends_with(".jar"))
        })
        .collect()
}

fn newest_cached(folder: &Path) -> Option<PathBuf> {
    jars(folder).into_iter().max_by_key(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use vulu_net::testsrv::{Reply, serve};

    fn sha(b: &[u8]) -> String {
        hex::encode(Sha256::digest(b))
    }

    /// Jar sunucusu + onu gösteren latest.json sunucusu. Döner: (jar sunucusu, latest adresi).
    async fn latest_server(jar: &'static [u8], claimed_sha: String) -> (vulu_net::testsrv::Server, String) {
        let jar_srv = serve(move |_, _| Reply { status: 200, content_type: "application/java-archive", body: jar.to_vec() }).await;
        let jar_url = format!("http://127.0.0.1:{}/jar", jar_srv.port);
        let latest = serve(move |_, _| {
            Reply::json(&format!(
                r#"{{"version":"1.2.5","download_url":"{jar_url}","checksums":{{"sha256":"{claimed_sha}"}}}}"#
            ))
        })
        .await;
        let url = format!("http://127.0.0.1:{}/latest.json", latest.port);
        (jar_srv, url)
    }

    #[tokio::test]
    async fn downloads_verifies_and_reuses() {
        let (srv, url) = latest_server(b"ajan", sha(b"ajan")).await;
        let dir = tempfile::tempdir().unwrap();
        let net = Net::new().unwrap();
        let p = ensure(&net, dir.path(), &url, |_| {}).await.unwrap();
        assert_eq!(p, dir.path().join("authlib-injector-1.2.5.jar"));
        assert_eq!(std::fs::read(&p).unwrap(), b"ajan");
        ensure(&net, dir.path(), &url, |_| {}).await.unwrap();
        assert_eq!(srv.hits(), 1, "doğru dosya varken jar yeniden indirilmez");
    }

    #[tokio::test]
    async fn hash_mismatch_falls_back_to_cached_jar() {
        let (_srv, url) = latest_server(b"sahte", sha(b"gercek")).await;
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("authlib-injector-1.2.4.jar");
        std::fs::write(&old, b"eski").unwrap();
        let net = Net::new().unwrap();
        let p = ensure(&net, dir.path(), &url, |_| {}).await;
        assert_eq!(p, Some(old));
        assert!(!dir.path().join("authlib-injector-1.2.5.jar").exists());
    }

    #[tokio::test]
    async fn offline_without_cache_is_none() {
        let dead = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let dir = tempfile::tempdir().unwrap();
        let p = ensure(&Net::new().unwrap(), dir.path(), &format!("http://127.0.0.1:{dead}/latest.json"), |_| {}).await;
        assert_eq!(p, None);
    }
}
