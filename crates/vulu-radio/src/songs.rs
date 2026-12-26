//! vulu Radyo şarkılarının önbelleği (`cache/radio`): şarkı bir kez indirilir, sonra dosyadan çalınır (tekrar dinlemede veri
//! harcanmaz, oturum anahtarı ses adresine girmez). İlk dinlemede inmesi beklenmez, indikçe çalınır.
//! 500 MB'ı geçince en uzun süredir çalınmayanlar silinir.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use futures_util::StreamExt;
use tokio::io::AsyncWriteExt;
use tokio::sync::watch;
use vulu_net::{CancellationToken, Net};

use crate::player::Source;

pub const CACHE_CAP: u64 = 500 * 1024 * 1024;
/// Sunucunun izin verdiği en büyük şarkı.
const MAX_SONG: u64 = 30 * 1024 * 1024;

/// Şarkı kimliği MongoDB ObjectId'si (dosya adına ve yola girer).
pub fn valid_id(id: &str) -> bool {
    id.len() == 24 && id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn ext(content_type: &str) -> &'static str {
    match content_type {
        "audio/ogg" => "ogg",
        "audio/mp4" => "m4a",
        _ => "mp3",
    }
}

/// İnmekte olan şarkının hâli: inen bayt ve bittiyse sonucu (kalıcı dosya ya da hata).
#[derive(Debug, Clone, Default)]
struct State {
    len: u64,
    end: Option<Result<PathBuf, String>>,
}

/// İnmekte olan şarkı: dosyanın inen kısmı okunabilir, gerisi beklenir.
#[derive(Debug, Clone)]
pub struct Growing {
    id: String,
    part: PathBuf,
    state: watch::Receiver<State>,
}

/// Şarkıdan bu kadar süre veri gelmezse kesilmiş sayılır.
const STALL: Duration = Duration::from_secs(20);

impl Growing {
    /// İnmesi bitene kadar bekler.
    async fn finished(mut self) -> Result<PathBuf, String> {
        match self.state.wait_for(|s| s.end.is_some()).await {
            Ok(s) => s.end.clone().expect("bitti"),
            Err(_) => Err("Şarkı indirilemedi.".into()),
        }
    }

    /// Çözücü iş parçacığında okunan kaynak.
    pub(crate) fn reader(self, rt: tokio::runtime::Handle) -> Result<GrowingReader, String> {
        // dosya bu arada tamamlanıp yeni adına taşınmış olabilir
        let end = self.state.borrow().end.clone();
        let path = match end {
            Some(Ok(p)) => p,
            Some(Err(e)) => return Err(e),
            None => self.part.clone(),
        };
        let file = std::fs::File::open(&path)
            .or_else(|e| match &self.state.borrow().end {
                Some(Ok(p)) => std::fs::File::open(p),
                _ => Err(e),
            })
            .map_err(|e| format!("Şarkı açılamadı: {e}"))?;
        Ok(GrowingReader { file, pos: 0, state: self.state, rt })
    }
}

pub(crate) struct GrowingReader {
    file: std::fs::File,
    pos: u64,
    state: watch::Receiver<State>,
    rt: tokio::runtime::Handle,
}

impl std::io::Read for GrowingReader {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        loop {
            let s = self.state.borrow_and_update().clone();
            if self.pos < s.len {
                let max = out.len().min((s.len - self.pos) as usize);
                let n = self.file.read(&mut out[..max])?;
                self.pos += n as u64;
                return Ok(n);
            }
            match s.end {
                Some(Ok(_)) => return Ok(0),
                Some(Err(e)) => return Err(std::io::Error::other(e)),
                None => {}
            }
            let state = &mut self.state;
            match self.rt.block_on(async { tokio::time::timeout(STALL, state.changed()).await }) {
                Ok(Ok(())) => {}
                _ => return Err(std::io::Error::other("veri gelmiyor")),
            }
        }
    }
}

pub struct SongCache {
    dir: PathBuf,
    /// Süren indirme; başka şarkı açılınca bırakılır (hızlı geçişte indirmeler birikmesin).
    active: tokio::sync::Mutex<Option<(Growing, CancellationToken)>>,
}

impl SongCache {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir, active: tokio::sync::Mutex::new(None) }
    }

    /// Çalınacak kaynak: önbellekteyse dosyası, değilse indirmesi başlar ve indikçe çalınır.
    pub async fn open(&self, net: &Net, id: &str, content_type: &str) -> Result<Source, String> {
        if !valid_id(id) {
            return Err("Geçersiz şarkı.".into());
        }
        let ext = ext(content_type);
        let song = {
            let mut active = self.active.lock().await;
            let path = self.dir.join(format!("{id}.{ext}"));
            if path.is_file() {
                touch(&path);
                return Ok(Source::File(path));
            }
            match active.as_ref().filter(|(g, _)| g.id == id && g.state.borrow().end.is_none()) {
                Some((g, _)) => g.clone(),
                None => {
                    if let Some((_, cancel)) = active.take() {
                        cancel.cancel();
                    }
                    let cancel = CancellationToken::new();
                    let g = self.start(net, id, path, cancel.clone()).await?;
                    *active = Some((g.clone(), cancel));
                    g
                }
            }
        };
        // m4a'nın dizini dosyanın sonunda olabilir: inerken çözülemez
        if ext == "m4a" { song.finished().await.map(Source::File) } else { Ok(Source::Growing(song)) }
    }

    async fn start(&self, net: &Net, id: &str, path: PathBuf, cancel: CancellationToken) -> Result<Growing, String> {
        static N: AtomicU64 = AtomicU64::new(0);
        let resp = net.send_download(&net.api_url(&format!("/radio/songs/{id}/file"))).await.map_err(|e| format!("Şarkı indirilemedi: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("Şarkı indirilemedi ({}).", resp.status().as_u16()));
        }
        tokio::fs::create_dir_all(&self.dir).await.map_err(|e| e.to_string())?;
        let part = self.dir.join(format!("{id}-{}-{}.part", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        let out = tokio::fs::File::create(&part).await.map_err(|e| e.to_string())?;
        let (tx, state) = watch::channel(State::default());
        let g = Growing { id: id.into(), part: part.clone(), state };
        let dir = self.dir.clone();
        tokio::spawn(async move {
            let r = tokio::select! {
                _ = cancel.cancelled() => Err("Şarkı indirilemedi.".into()),
                r = download(resp.bytes_stream(), out, &tx) => r,
            };
            let r = match r {
                Ok(()) => tokio::fs::rename(&part, &path).await.map(|()| path).map_err(|e| e.to_string()),
                Err(e) => Err(e),
            };
            match &r {
                Ok(p) => prune(&dir, CACHE_CAP, p),
                Err(_) => {
                    let _ = tokio::fs::remove_file(&part).await;
                }
            }
            tx.send_modify(|s| s.end = Some(r));
        });
        Ok(g)
    }
}

/// Önbellek sınırı aşıldıysa en eski çalınanlar silinir (`keep` hariç).
fn prune(dir: &Path, cap: u64, keep: &Path) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut files: Vec<(SystemTime, u64, PathBuf)> = Vec::new();
    for e in rd.flatten() {
        let p = e.path();
        let Ok(m) = e.metadata() else { continue };
        let modified = m.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        if !m.is_file() {
            continue;
        }
        if p.extension().is_some_and(|x| x == "part") {
            // çökmeden kalan yarım indirme (bir saatten eski) silinir
            if modified.elapsed().is_ok_and(|d| d > Duration::from_secs(3600)) {
                let _ = std::fs::remove_file(&p);
            }
            continue;
        }
        files.push((modified, m.len(), p));
    }
    files.sort_by_key(|f| f.0);
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    for (_, len, p) in files {
        if total <= cap {
            break;
        }
        if p == keep {
            continue;
        }
        if std::fs::remove_file(&p).is_ok() {
            total -= len;
        }
    }
}

/// Çalınınca "son kullanım" güncellenir (silme sırası buna göre).
fn touch(path: &Path) {
    if let Ok(f) = std::fs::File::options().append(true).open(path) {
        let _ = f.set_modified(SystemTime::now());
    }
}

async fn download<E: std::fmt::Display>(
    mut body: impl futures_util::Stream<Item = Result<bytes::Bytes, E>> + Unpin,
    mut out: tokio::fs::File,
    tx: &watch::Sender<State>,
) -> Result<(), String> {
    let mut n: u64 = 0;
    while let Some(chunk) = body.next().await {
        let chunk = chunk.map_err(|e| format!("Şarkı indirilemedi: {e}"))?;
        n += chunk.len() as u64;
        if n > MAX_SONG {
            return Err("Şarkı dosyası çok büyük.".into());
        }
        out.write_all(&chunk).await.map_err(|e| e.to_string())?;
        // tokio yazmayı arka planda bitirir: okuyucu yalnız diske geçen kısmı görsün
        out.flush().await.map_err(|e| e.to_string())?;
        tx.send_modify(|s| s.len = n);
    }
    if n == 0 {
        return Err("Şarkı dosyası boş.".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use vulu_net::testsrv::{Reply, serve};

    const ID: &str = "65a1b2c3d4e5f60718293a4b";

    fn net(port: u16) -> Net {
        Net::with_server(vulu_net::ServerConfig {
            base: format!("http://127.0.0.1:{port}"),
            static_addrs: vec![],
            doh: vec![],
            relays: vec![],
            cache_path: None,
        })
        .unwrap()
    }

    impl SongCache {
        /// Şarkı bütünüyle inince dosyası.
        async fn file(&self, net: &Net, id: &str, content_type: &str) -> Result<PathBuf, String> {
            match self.open(net, id, content_type).await? {
                Source::File(p) => Ok(p),
                Source::Growing(g) => g.finished().await,
                Source::Url(_) => unreachable!(),
            }
        }
    }

    /// Gövdeyi iki parçada yollayan sunucu: ikinci parça `go` gelince gider.
    async fn slow(first: &'static [u8], rest: &'static [u8]) -> (u16, tokio::sync::mpsc::Sender<()>) {
        use tokio::io::AsyncReadExt;
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        let (go, mut wait) = tokio::sync::mpsc::channel::<()>(1);
        tokio::spawn(async move {
            let (mut s, _) = l.accept().await.unwrap();
            let _ = s.read(&mut [0u8; 4096]).await;
            let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", first.len() + rest.len());
            s.write_all(head.as_bytes()).await.unwrap();
            s.write_all(first).await.unwrap();
            if wait.recv().await.is_some() {
                s.write_all(rest).await.unwrap();
            }
        });
        (port, go)
    }

    #[tokio::test]
    async fn song_is_readable_before_the_download_ends() {
        let (port, go) = slow(b"ilk", b"son").await;
        let dir = tempfile::tempdir().unwrap();
        let c = SongCache::new(dir.path().to_path_buf());
        let Source::Growing(g) = c.open(&net(port), ID, "audio/mpeg").await.unwrap() else { panic!("inerken çalınmalı") };
        let (rt, g2) = (tokio::runtime::Handle::current(), g.clone());
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let h = std::thread::spawn(move || {
            use std::io::Read;
            let mut r = g2.reader(rt).unwrap();
            let mut b = [0u8; 3];
            r.read_exact(&mut b).unwrap();
            tx.send(b).unwrap();
            let mut rest = Vec::new();
            r.read_to_end(&mut rest).unwrap();
            rest
        });
        assert_eq!(&rx.recv().await.unwrap(), b"ilk", "gerisi inmeden okunur");
        go.send(()).await.unwrap();
        // okuyucu dosyayı tutarken de kalıcı adına taşınır
        let p = g.finished().await.unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"ilkson");
        assert_eq!(tokio::task::spawn_blocking(move || h.join().unwrap()).await.unwrap(), b"son");
    }

    #[tokio::test]
    async fn another_song_stops_the_previous_download() {
        let (port, _go) = slow(b"ilk", b"son").await;
        let dir = tempfile::tempdir().unwrap();
        let c = SongCache::new(dir.path().to_path_buf());
        let Source::Growing(g) = c.open(&net(port), ID, "audio/mpeg").await.unwrap() else { panic!() };
        let srv = serve(|_, _| Reply { status: 200, content_type: "audio/mpeg", body: b"ikinci".to_vec() }).await;
        c.file(&net(srv.port), "75a1b2c3d4e5f60718293a4b", "audio/mpeg").await.unwrap();
        assert!(g.finished().await.is_err());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1, "yarım dosya kalmaz");
    }

    #[tokio::test]
    async fn downloads_once_then_serves_from_cache() {
        let srv = serve(|_, _| Reply { status: 200, content_type: "audio/mpeg", body: b"ID3 sahte mp3".to_vec() }).await;
        let dir = tempfile::tempdir().unwrap();
        let c = SongCache::new(dir.path().join("radio"));
        let n = net(srv.port);
        let p = c.file(&n, ID, "audio/mpeg").await.unwrap();
        assert_eq!(p.file_name().unwrap(), format!("{ID}.mp3").as_str());
        assert_eq!(std::fs::read(&p).unwrap(), b"ID3 sahte mp3");
        c.file(&n, ID, "audio/mpeg").await.unwrap();
        let seen = srv.seen.lock().unwrap().clone();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].path, format!("/api/radio/songs/{ID}/file"));
        assert!(c.file(&n, "../x", "audio/mpeg").await.is_err());
    }

    #[tokio::test]
    async fn failed_download_leaves_nothing() {
        let srv = serve(|_, _| Reply::status(404, r#"{"error":"Şarkı bulunamadı."}"#)).await;
        let dir = tempfile::tempdir().unwrap();
        let c = SongCache::new(dir.path().to_path_buf());
        assert!(c.file(&net(srv.port), ID, "audio/ogg").await.is_err());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn prune_removes_oldest_but_keeps_current() {
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("a.mp3");
        let mid = dir.path().join("b.mp3");
        let new = dir.path().join("c.mp3");
        for (p, age) in [(&old, 300), (&mid, 200), (&new, 0)] {
            std::fs::write(p, [0u8; 6]).unwrap();
            let f = std::fs::File::options().append(true).open(p).unwrap();
            f.set_modified(SystemTime::now() - std::time::Duration::from_secs(age)).unwrap();
        }
        let stale = dir.path().join("d.part");
        std::fs::write(&stale, [0u8; 1]).unwrap();
        std::fs::File::options().append(true).open(&stale).unwrap().set_modified(SystemTime::now() - std::time::Duration::from_secs(7200)).unwrap();
        let fresh = dir.path().join("e.part");
        std::fs::write(&fresh, [0u8; 1]).unwrap();
        prune(dir.path(), 12, &old);
        assert!(!stale.exists() && fresh.exists(), "yalnız eski yarım indirme silinir");
        assert!(old.exists(), "çalınan silinmez");
        assert!(!mid.exists() && new.exists());
    }
}
