use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::{Net, Result};

/// İndirilecek tek dosya. `sha1` verilirse doğrulanır; dosya zaten doğruysa atlanır.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadItem {
    pub url: String,
    pub path: PathBuf,
    pub sha1: Option<String>,
    pub size: Option<u64>,
    /// Paket dosyaları için (sha1 yoksa doğrulanır).
    pub sha512: Option<String>,
}

/// Var olan dosya nasıl denetlensin. İndirilen dosya her durumda tam doğrulanır.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Existing {
    /// Boyut + sha1 ("Dosyaları doğrula").
    Hash,
    /// Yalnız varlık ve boyut (oyun açılışı; C# launcher'ın `CheckFileChecksum = false` davranışı).
    Size,
}

impl Net {
    pub async fn download_all(
        &self,
        items: Vec<DownloadItem>,
        concurrency: usize,
        progress: impl Fn(u64, u64) + Send + Sync,
    ) -> Result<()> {
        self.download_all_with(items, concurrency, Existing::Hash, progress).await
    }

    pub async fn download_all_with(
        &self,
        items: Vec<DownloadItem>,
        concurrency: usize,
        existing: Existing,
        progress: impl Fn(u64, u64) + Send + Sync,
    ) -> Result<()> {
        use futures_util::TryStreamExt;

        let total = items.iter().map(|i| i.size.unwrap_or(0)).sum();
        let done = AtomicU64::new(0);
        let progress = &progress;
        let done = &done;
        futures_util::stream::iter(items.into_iter().map(Ok))
            .try_for_each_concurrent(concurrency.max(1), |item| async move {
                let n = self.download_one(&item, existing).await?;
                progress(done.fetch_add(n, Ordering::Relaxed) + n, total);
                Ok(())
            })
            .await
    }

    /// Tek dosya: geçerliyse atlanır; değilse `.part`'a indirilir, doğrulanır, yerine taşınır. Döner: sayılan bayt.
    async fn download_one(&self, item: &DownloadItem, existing: Existing) -> Result<u64> {
        use futures_util::StreamExt;
        use sha1::{Digest, Sha1};
        use tokio::io::AsyncWriteExt;

        if is_valid(item, existing).await? {
            return Ok(item.size.unwrap_or(0));
        }
        let io = |e| io_err(&item.path, e);
        if let Some(dir) = item.path.parent() {
            tokio::fs::create_dir_all(dir).await.map_err(io)?;
        }
        let part = part_path(&item.path);
        let result: Result<()> = async {
            let resp = self.send(crate::Request::get(&item.url)).await?.error_for_status()?;
            let mut file = tokio::fs::File::create(&part).await.map_err(|e| io_err(&part, e))?;
            let mut hasher = Sha1::new();
            let mut len = 0u64;
            let mut body = resp.bytes_stream();
            while let Some(chunk) = body.next().await {
                let chunk = chunk?;
                hasher.update(&chunk);
                len += chunk.len() as u64;
                file.write_all(&chunk).await.map_err(|e| io_err(&part, e))?;
            }
            file.flush().await.map_err(|e| io_err(&part, e))?;
            drop(file);
            check(item, len, &hex::encode(hasher.finalize()))?;
            tokio::fs::rename(&part, &item.path).await.map_err(|e| io_err(&item.path, e))
        }
        .await;
        if result.is_err() {
            let _ = tokio::fs::remove_file(&part).await;
        }
        result.map(|()| item.size.unwrap_or(0))
    }
}

fn part_path(path: &std::path::Path) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(".part");
    PathBuf::from(s)
}

fn io_err(path: &std::path::Path, source: std::io::Error) -> crate::Error {
    crate::Error::Io { path: path.display().to_string(), source }
}

fn check(item: &DownloadItem, len: u64, sha1: &str) -> Result<()> {
    let path = item.path.display().to_string();
    if let Some(expected) = item.size
        && expected != len
    {
        return Err(crate::Error::Size { path, expected, actual: len });
    }
    if let Some(expected) = &item.sha1
        && !expected.eq_ignore_ascii_case(sha1)
    {
        return Err(crate::Error::Hash { path, expected: expected.clone(), actual: sha1.to_string() });
    }
    Ok(())
}

/// Dosya var ve (verilmişse) boyutu + sha1'i tutuyor mu? Hash yoksa yalnız varlık ve boyut bakılır.
async fn is_valid(item: &DownloadItem, existing: Existing) -> Result<bool> {
    let Ok(meta) = tokio::fs::metadata(&item.path).await else { return Ok(false) };
    if item.size.is_some_and(|s| s != meta.len()) {
        return Ok(false);
    }
    if existing == Existing::Size {
        return Ok(true);
    }
    let Some(expected) = item.sha1.clone() else { return Ok(true) };
    let path = item.path.clone();
    let actual = tokio::task::spawn_blocking(move || -> std::io::Result<String> {
        use sha1::{Digest, Sha1};
        let mut f = std::fs::File::open(&path)?;
        let mut h = Sha1::new();
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            let n = std::io::Read::read(&mut f, &mut buf)?;
            if n == 0 {
                break;
            }
            h.update(&buf[..n]);
        }
        Ok(hex::encode(h.finalize()))
    })
    .await
    .expect("hash görevi")
    .map_err(|e| io_err(&item.path, e))?;
    Ok(actual.eq_ignore_ascii_case(&expected))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha1::{Digest, Sha1};
    use std::sync::Arc;
    use std::sync::atomic::AtomicUsize;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// Her isteğe aynı gövdeyi dönen yerel HTTP sunucusu; gelen istek sayısını sayar.
    async fn serve(body: &'static [u8]) -> (String, Arc<AtomicUsize>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let h = hits.clone();
        tokio::spawn(async move {
            loop {
                let (mut s, _) = listener.accept().await.unwrap();
                h.fetch_add(1, Ordering::SeqCst);
                let mut buf = [0u8; 2048];
                let _ = s.read(&mut buf).await;
                let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = s.write_all(head.as_bytes()).await;
                let _ = s.write_all(body).await;
            }
        });
        (format!("http://{addr}/f"), hits)
    }

    fn sha1_hex(b: &[u8]) -> String {
        hex::encode(Sha1::digest(b))
    }

    #[tokio::test]
    async fn download_writes_file_and_verifies_sha1() {
        let (url, _) = serve(b"merhaba vulu").await;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a/b.txt");
        let item = DownloadItem { sha512: None, url, path: path.clone(), sha1: Some(sha1_hex(b"merhaba vulu")), size: Some(12) };
        Net::new().unwrap().download_all(vec![item], 4, |_, _| {}).await.unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"merhaba vulu");
    }

    #[tokio::test]
    async fn download_rejects_sha1_mismatch_and_leaves_no_file() {
        let (url, _) = serve(b"bozuk").await;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.jar");
        let item = DownloadItem { sha512: None, url, path: path.clone(), sha1: Some(sha1_hex(b"beklenen")), size: None };
        let err = Net::new().unwrap().download_all(vec![item], 4, |_, _| {}).await.unwrap_err();
        assert!(matches!(err, crate::Error::Hash { .. }), "{err}");
        assert!(!path.exists());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0, ".part kalmamalı");
    }

    #[tokio::test]
    async fn size_mode_trusts_existing_file_with_right_size() {
        let (url, hits) = serve(b"yeni").await;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("d.bin");
        std::fs::write(&path, b"eski").unwrap();
        let item = DownloadItem { sha512: None, url, path: path.clone(), sha1: Some(sha1_hex(b"yeni")), size: Some(4) };
        Net::new().unwrap().download_all_with(vec![item.clone()], 4, Existing::Size, |_, _| {}).await.unwrap();
        assert_eq!(hits.load(Ordering::SeqCst), 0);
        Net::new().unwrap().download_all(vec![item], 4, |_, _| {}).await.unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"yeni", "Hash kipinde bozuk dosya yeniden inmeli");
    }

    #[tokio::test]
    async fn download_skips_existing_valid_file() {
        let (url, hits) = serve(b"ayni").await;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.bin");
        std::fs::write(&path, b"ayni").unwrap();
        let item = DownloadItem { sha512: None, url, path, sha1: Some(sha1_hex(b"ayni")), size: Some(4) };
        Net::new().unwrap().download_all(vec![item], 4, |_, _| {}).await.unwrap();
        assert_eq!(hits.load(Ordering::SeqCst), 0);
    }
}
