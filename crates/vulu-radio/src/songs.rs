//! vulu Radyo şarkılarının önbelleği (`cache/radio`): şarkı bir kez indirilir, sonra dosyadan çalınır (tekrar dinlemede veri
//! harcanmaz, oturum anahtarı ses adresine girmez). 500 MB'ı geçince en uzun süredir çalınmayanlar silinir.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use futures_util::StreamExt;
use tokio::io::AsyncWriteExt;
use vulu_net::{Net, Request};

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

pub struct SongCache {
    dir: PathBuf,
    cap: u64,
    /// Aynı anda tek indirme.
    gate: tokio::sync::Mutex<()>,
}

impl SongCache {
    pub fn new(dir: PathBuf) -> Self {
        Self::with_cap(dir, CACHE_CAP)
    }

    pub fn with_cap(dir: PathBuf, cap: u64) -> Self {
        Self { dir, cap, gate: tokio::sync::Mutex::new(()) }
    }

    /// Şarkının önbellekteki dosyası; yoksa indirilir.
    pub async fn file(&self, net: &Net, id: &str, content_type: &str) -> Result<PathBuf, String> {
        if !valid_id(id) {
            return Err("Geçersiz şarkı.".into());
        }
        let _g = self.gate.lock().await;
        let path = self.dir.join(format!("{id}.{}", ext(content_type)));
        if path.is_file() {
            touch(&path);
            return Ok(path);
        }
        tokio::fs::create_dir_all(&self.dir).await.map_err(|e| e.to_string())?;
        let part = self.dir.join(format!("{id}.part"));
        let r = download(net, &net.api_url(&format!("/radio/songs/{id}/file")), &part).await;
        if let Err(e) = r {
            let _ = tokio::fs::remove_file(&part).await;
            return Err(e);
        }
        tokio::fs::rename(&part, &path).await.map_err(|e| e.to_string())?;
        self.prune(&path);
        Ok(path)
    }

    /// Önbellek sınırı aşıldıysa en eski çalınanlar silinir (`keep` hariç).
    fn prune(&self, keep: &Path) {
        let Ok(rd) = std::fs::read_dir(&self.dir) else { return };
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
                if modified.elapsed().is_ok_and(|d| d > std::time::Duration::from_secs(3600)) {
                    let _ = std::fs::remove_file(&p);
                }
                continue;
            }
            files.push((modified, m.len(), p));
        }
        files.sort_by_key(|f| f.0);
        let mut total: u64 = files.iter().map(|f| f.1).sum();
        for (_, len, p) in files {
            if total <= self.cap {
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
}

/// Çalınınca "son kullanım" güncellenir (silme sırası buna göre).
fn touch(path: &Path) {
    if let Ok(f) = std::fs::File::options().append(true).open(path) {
        let _ = f.set_modified(SystemTime::now());
    }
}

async fn download(net: &Net, url: &str, part: &Path) -> Result<(), String> {
    let resp = net.send(Request::get(url)).await.map_err(|e| format!("Şarkı indirilemedi: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("Şarkı indirilemedi ({}).", resp.status().as_u16()));
    }
    let mut out = tokio::fs::File::create(part).await.map_err(|e| e.to_string())?;
    let mut n: u64 = 0;
    let mut body = resp.bytes_stream();
    while let Some(chunk) = body.next().await {
        let chunk = chunk.map_err(|e| format!("Şarkı indirilemedi: {e}"))?;
        n += chunk.len() as u64;
        if n > MAX_SONG {
            return Err("Şarkı dosyası çok büyük.".into());
        }
        out.write_all(&chunk).await.map_err(|e| e.to_string())?;
    }
    out.flush().await.map_err(|e| e.to_string())?;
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
        let c = SongCache::with_cap(dir.path().to_path_buf(), 12);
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
        c.prune(&old);
        assert!(!stale.exists() && fresh.exists(), "yalnız eski yarım indirme silinir");
        assert!(old.exists(), "çalınan silinmez");
        assert!(!mid.exists() && new.exists());
    }
}
