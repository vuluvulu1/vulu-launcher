use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::{CancellationToken, Net, Result};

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
        self.download_all_cancel(items, concurrency, existing, &CancellationToken::new(), progress).await
    }

    /// İptal edilebilir kuyruk. İptalde süren indirmeler durur, `.part` dosyaları silinir, `Error::Cancelled` döner.
    /// `progress(inen, toplam)` her dosya bitince ve inerken her yüzde ilerledikçe çağrılır.
    pub async fn download_all_cancel(
        &self,
        items: Vec<DownloadItem>,
        concurrency: usize,
        existing: Existing,
        cancel: &CancellationToken,
        progress: impl Fn(u64, u64) + Send + Sync,
    ) -> Result<()> {
        use futures_util::TryStreamExt;

        let total = items.iter().map(|i| i.size.unwrap_or(0)).sum();
        let done = AtomicU64::new(0);
        let shown = AtomicU64::new(0);
        let (progress, done, shown) = (&progress, &done, &shown);
        futures_util::stream::iter(items.into_iter().map(Ok))
            .try_for_each_concurrent(concurrency.max(1), |item| async move {
                // Dosyanın toplama katılan kısmı; yeniden denemede başa döner (taşan fark toplamda düzelir)
                let mine = AtomicU64::new(0);
                let count = |n: u64| {
                    let d = n.wrapping_sub(mine.swap(n, Ordering::Relaxed));
                    done.fetch_add(d, Ordering::Relaxed).wrapping_add(d)
                };
                let part = |n: u64| {
                    let sum = count(n.min(item.size.unwrap_or(0)));
                    if total > 0 && shown.swap(sum * 100 / total, Ordering::Relaxed) != sum * 100 / total {
                        progress(sum, total);
                    }
                };
                let n = self.download_retrying(&item, existing, cancel, &part).await?;
                progress(count(n), total);
                Ok(())
            })
            .await
    }

    /// Geçici hatalarda 3 deneme (0.5 s, 1 s, 2 s bekleyerek); tek sıralı yinelemeler öteki yoldan gider.
    async fn download_retrying(
        &self,
        item: &DownloadItem,
        existing: Existing,
        cancel: &CancellationToken,
        part: &(dyn Fn(u64) + Send + Sync),
    ) -> Result<u64> {
        let mut attempt = 0;
        loop {
            if cancel.is_cancelled() {
                return Err(crate::Error::Cancelled);
            }
            match self.download_one(item, existing, cancel, attempt % 2 == 1, part).await {
                Err(e) if (worth_retry(&e) && attempt < RETRIES) || (damaged(&e) && attempt == 0) => {
                    let wait = std::time::Duration::from_millis(500 << attempt);
                    attempt += 1;
                    tokio::select! {
                        _ = cancel.cancelled() => return Err(crate::Error::Cancelled),
                        _ = tokio::time::sleep(wait) => {}
                    }
                }
                r => return r,
            }
        }
    }

    /// Tek dosya: geçerliyse atlanır; değilse işe özel `.part`'a indirilir, doğrulanır, yerine taşınır.
    async fn download_one(
        &self,
        item: &DownloadItem,
        existing: Existing,
        cancel: &CancellationToken,
        other_way: bool,
        got: &(dyn Fn(u64) + Send + Sync),
    ) -> Result<u64> {
        if is_valid(item, existing).await? {
            return Ok(item.size.unwrap_or(0));
        }
        if let Some(dir) = item.path.parent() {
            tokio::fs::create_dir_all(dir).await.map_err(|e| io_err(&item.path, e))?;
        }
        // İş hata, iptal ya da kuyruğun bırakmasıyla (başka dosya hata verdi) yarıda kalırsa `.part` silinir
        let part = PartGuard(part_path(&item.path));
        let result = tokio::select! {
            _ = cancel.cancelled() => Err(crate::Error::Cancelled),
            r = self.fetch_to(item, &part.0, other_way, got) => r,
        };
        result.map(|()| item.size.unwrap_or(0))
    }

    async fn fetch_to(
        &self,
        item: &DownloadItem,
        part: &std::path::Path,
        other_way: bool,
        got: &(dyn Fn(u64) + Send + Sync),
    ) -> Result<()> {
        use futures_util::StreamExt;
        use tokio::io::AsyncWriteExt;

        let resp = if other_way { self.send_download_other_way(&item.url).await? } else { self.send_download(&item.url).await? };
        let resp = resp.error_for_status()?;
        let mut file = tokio::fs::File::create(part).await.map_err(|e| io_err(part, e))?;
        let mut hasher = Hasher::new(item);
        let mut len = 0u64;
        let mut body = resp.bytes_stream();
        while let Some(chunk) = body.next().await {
            let chunk = chunk?;
            hasher.update(&chunk);
            len += chunk.len() as u64;
            file.write_all(&chunk).await.map_err(|e| io_err(part, e))?;
            got(len);
        }
        file.flush().await.map_err(|e| io_err(part, e))?;
        drop(file);
        check(item, len, &hasher)?;
        let (from, to) = (part.to_path_buf(), item.path.clone());
        match tokio::task::spawn_blocking(move || crate::place::rename(&from, &to)).await.expect("taşıma görevi") {
            // aynı dosyayı indiren başka bir paket önce koyup açmış: yerindeki dosya doğruysa iş bitmiştir
            Err(e) if !is_valid(&DownloadItem { size: Some(len), ..item.clone() }, Existing::Hash).await.unwrap_or(false) => Err(io_err(&item.path, e)),
            _ => Ok(()),
        }
    }
}

const RETRIES: u32 = 3;

/// Geçici ağ hatası ya da yarıda kesilen gövde.
fn worth_retry(e: &crate::Error) -> bool {
    e.is_transient() || matches!(e, crate::Error::Http(h) if h.is_decode())
}

/// Bozuk inen dosya (yolda kesilmiş ya da vekilin değiştirdiği gövde) bir kez daha indirilir.
fn damaged(e: &crate::Error) -> bool {
    matches!(e, crate::Error::Hash { .. } | crate::Error::Size { .. })
}

/// Bırakılınca yarım dosyayı siler (başarıda dosya zaten yerine taşınmış olur).
struct PartGuard(PathBuf);

impl Drop for PartGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// sha1 her zaman; sha512 yalnız istenirse hesaplanır.
struct Hasher {
    sha1: sha1::Sha1,
    sha512: Option<sha2::Sha512>,
}

impl Hasher {
    fn new(item: &DownloadItem) -> Self {
        use sha1::Digest;
        Self { sha1: sha1::Sha1::new(), sha512: item.sha512.as_ref().map(|_| sha2::Sha512::new()) }
    }
    fn update(&mut self, b: &[u8]) {
        use sha1::Digest;
        self.sha1.update(b);
        if let Some(h) = &mut self.sha512 {
            h.update(b);
        }
    }
    fn finish(&self) -> (String, Option<String>) {
        use sha1::Digest;
        (hex::encode(self.sha1.clone().finalize()), self.sha512.clone().map(|h| hex::encode(h.finalize())))
    }
}

/// Aynı yola eşzamanlı iki iş birbirinin yarım dosyasını bozmasın: süreç + sayaç ile benzersiz ad.
fn part_path(path: &std::path::Path) -> PathBuf {
    static N: AtomicU64 = AtomicU64::new(0);
    let mut s = path.as_os_str().to_owned();
    s.push(format!(".{}-{}.part", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    PathBuf::from(s)
}

fn io_err(path: &std::path::Path, source: std::io::Error) -> crate::Error {
    crate::Error::Io { path: path.display().to_string(), source }
}

fn check(item: &DownloadItem, len: u64, hasher: &Hasher) -> Result<()> {
    let path = item.path.display().to_string();
    if let Some(expected) = item.size
        && expected != len
    {
        return Err(crate::Error::Size { path, expected, actual: len });
    }
    let (sha1, sha512) = hasher.finish();
    if let Some(expected) = &item.sha1
        && !expected.eq_ignore_ascii_case(&sha1)
    {
        return Err(crate::Error::Hash { path, expected: expected.clone(), actual: sha1 });
    }
    if let (Some(expected), Some(actual)) = (&item.sha512, sha512)
        && !expected.eq_ignore_ascii_case(&actual)
    {
        return Err(crate::Error::Hash { path, expected: expected.clone(), actual });
    }
    Ok(())
}

/// Dosya var ve (verilmişse) boyutu + hash'leri tutuyor mu? Hash yoksa yalnız varlık ve boyut bakılır.
async fn is_valid(item: &DownloadItem, existing: Existing) -> Result<bool> {
    let Ok(meta) = tokio::fs::metadata(&item.path).await else { return Ok(false) };
    if item.size.is_some_and(|s| s != meta.len()) {
        return Ok(false);
    }
    if existing == Existing::Size || (item.sha1.is_none() && item.sha512.is_none()) {
        return Ok(true);
    }
    let it = item.clone();
    let hasher = tokio::task::spawn_blocking(move || -> std::io::Result<Hasher> {
        let mut f = std::fs::File::open(&it.path)?;
        let mut h = Hasher::new(&it);
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            let n = std::io::Read::read(&mut f, &mut buf)?;
            if n == 0 {
                break;
            }
            h.update(&buf[..n]);
        }
        Ok(h)
    })
    .await
    .expect("hash görevi")
    .map_err(|e| io_err(&item.path, e))?;
    Ok(check(item, meta.len(), &hasher).is_ok())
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

    /// Aynı dosyayı indiren öteki paket onu koymuş, kurucusu da okuyor: taşınamaz ama doğru dosya yerindedir.
    #[cfg(windows)]
    #[tokio::test]
    async fn file_placed_and_held_by_another_download_is_accepted() {
        use std::os::windows::fs::OpenOptionsExt;
        for (there, ok) in [(&b"govde"[..], true), (b"eskii", false)] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("x.jar");
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}/f", listener.local_addr().unwrap());
            let p = path.clone();
            let other = tokio::spawn(async move {
                let (mut s, _) = listener.accept().await.unwrap();
                let _ = s.read(&mut [0u8; 2048]).await;
                std::fs::write(&p, there).unwrap();
                // okunabilir ama silinemez/değiştirilemez (çalışan Java'nın açtığı jar gibi)
                let held = std::fs::OpenOptions::new().read(true).share_mode(1).open(&p).unwrap();
                let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\ngovde").await;
                held
            });
            let item = DownloadItem { sha512: None, url, path, sha1: Some(sha1_hex(b"govde")), size: None };
            let r = Net::new().unwrap().download_all(vec![item], 1, |_, _| {}).await;
            assert_eq!(r.is_ok(), ok, "{r:?}");
            drop(other.await.unwrap());
        }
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

    #[tokio::test]
    async fn progress_moves_while_a_file_downloads() {
        let body: &'static [u8] = Box::leak(vec![7u8; 4 * 1024 * 1024].into_boxed_slice());
        let (url, _) = serve(body).await;
        let dir = tempfile::tempdir().unwrap();
        let item = |n: &str| DownloadItem { sha512: None, url: url.clone(), path: dir.path().join(n), sha1: None, size: Some(body.len() as u64) };
        let seen = std::sync::Mutex::new(Vec::new());
        Net::new().unwrap().download_all(vec![item("a"), item("b")], 2, |d, t| seen.lock().unwrap().push((d, t))).await.unwrap();
        let seen = seen.into_inner().unwrap();
        let total = 2 * body.len() as u64;
        assert!(seen.len() > 2, "dosya bitmeden de ilerler: {seen:?}");
        assert!(seen.len() <= 202, "yüzde başına bir kereden sık çağrılmaz: {}", seen.len());
        assert!(seen.iter().all(|(d, t)| *t == total && *d <= total), "{seen:?}");
        assert_eq!(seen.iter().map(|s| s.0).max(), Some(total));
    }

    #[tokio::test]
    async fn transient_server_error_is_retried() {
        use crate::testsrv::{Reply, serve as serve_with};
        let srv = serve_with(|i, _| if i < 2 { Reply::status(503, "") } else { Reply::json("veri") }).await;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("r.bin");
        let url = format!("http://127.0.0.1:{}/r", srv.port);
        let item = DownloadItem { url, path: path.clone(), sha1: Some(sha1_hex(b"veri")), size: Some(4), sha512: None };
        Net::new().unwrap().download_all(vec![item], 1, |_, _| {}).await.unwrap();
        assert_eq!(srv.hits(), 3);
        assert_eq!(std::fs::read(&path).unwrap(), b"veri");
    }

    #[tokio::test]
    async fn not_found_is_not_retried() {
        use crate::testsrv::{Reply, serve as serve_with};
        let srv = serve_with(|_, _| Reply::status(404, "")).await;
        let dir = tempfile::tempdir().unwrap();
        let url = format!("http://127.0.0.1:{}/r", srv.port);
        let item = DownloadItem { url, path: dir.path().join("n"), sha1: None, size: None, sha512: None };
        assert!(Net::new().unwrap().download_all(vec![item], 1, |_, _| {}).await.is_err());
        assert_eq!(srv.hits(), 1);
    }

    #[tokio::test]
    async fn cancelled_download_stops_and_leaves_no_part() {
        // Sunucu başlığı gönderip gövdeyi hiç bitirmez
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let mut buf = [0u8; 2048];
                    let _ = s.read(&mut buf).await;
                    let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1000000\r\n\r\nbaslangic").await;
                    tokio::time::sleep(std::time::Duration::from_secs(30)).await;
                });
            }
        });
        let dir = tempfile::tempdir().unwrap();
        let item = DownloadItem {
            url: format!("http://127.0.0.1:{port}/big"),
            path: dir.path().join("big.bin"),
            sha1: None,
            size: Some(1_000_000),
            sha512: None,
        };
        let cancel = crate::CancellationToken::new();
        let c = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            c.cancel();
        });
        let started = std::time::Instant::now();
        let err = Net::new()
            .unwrap()
            .download_all_cancel(vec![item], 1, Existing::Hash, &cancel, |_, _| {})
            .await
            .unwrap_err();
        assert!(matches!(err, crate::Error::Cancelled), "{err}");
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0, ".part kalmamalı");
    }

    #[tokio::test]
    async fn failed_batch_leaves_no_part_files_from_other_jobs() {
        // /yavas: başlık + biraz gövde, sonra bekler; /yok: 404. 404 kuyruğu durdurunca yavaş iş bırakılır.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let mut buf = [0u8; 2048];
                    let n = s.read(&mut buf).await.unwrap_or(0);
                    if String::from_utf8_lossy(&buf[..n]).contains("/yok") {
                        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                        let _ = s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n").await;
                    } else {
                        let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1000000\r\n\r\nbaslangic").await;
                        tokio::time::sleep(std::time::Duration::from_secs(30)).await;
                    }
                });
            }
        });
        let dir = tempfile::tempdir().unwrap();
        let mk = |p: &str| DownloadItem {
            url: format!("http://127.0.0.1:{port}/{p}"),
            path: dir.path().join(p),
            sha1: None,
            size: None,
            sha512: None,
        };
        let err = Net::new().unwrap().download_all(vec![mk("yavas"), mk("yok")], 2, |_, _| {}).await;
        assert!(err.is_err());
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        let left: Vec<_> = std::fs::read_dir(dir.path()).unwrap().flatten().map(|e| e.file_name()).collect();
        assert!(left.is_empty(), "kalan: {left:?}");
    }

    #[tokio::test]
    async fn sha512_is_verified_when_given() {
        use sha2::{Digest as _, Sha512};
        let (url, _) = serve(b"paket").await;
        let dir = tempfile::tempdir().unwrap();
        let good = hex::encode(Sha512::digest(b"paket"));
        let ok = DownloadItem { url: url.clone(), path: dir.path().join("ok"), sha1: None, size: None, sha512: Some(good) };
        let bad = DownloadItem {
            url,
            path: dir.path().join("bad"),
            sha1: None,
            size: None,
            sha512: Some(hex::encode(Sha512::digest(b"baska"))),
        };
        let net = Net::new().unwrap();
        net.download_all(vec![ok.clone()], 1, |_, _| {}).await.unwrap();
        assert!(ok.path.exists());
        let err = net.download_all(vec![bad.clone()], 1, |_, _| {}).await.unwrap_err();
        assert!(matches!(err, crate::Error::Hash { .. }), "{err}");
        assert!(!bad.path.exists());
        // Diskteki dosya sha512 ile denetlenir: bozulursa yeniden iner
        std::fs::write(&ok.path, b"bozuk").unwrap();
        assert!(!is_valid(&ok, Existing::Hash).await.unwrap());
    }

    #[test]
    fn part_names_are_unique_per_job() {
        let p = std::path::Path::new("/x/a.jar");
        let (a, b) = (part_path(p), part_path(p));
        assert_ne!(a, b);
        assert!(a.to_string_lossy().ends_with(".part"));
        assert_eq!(a.parent(), p.parent());
    }
}
