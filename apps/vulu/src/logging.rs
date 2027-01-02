//! Launcher günlüğü: `logs/launcher.log`, 1 MB'ı geçince `launcher.log.1`'e döner (tek yedek).

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub const MAX_BYTES: u64 = 1024 * 1024;

/// Boyut sınırında dönen günlük dosyası.
pub struct Rotating {
    dir: PathBuf,
    max: u64,
    file: Option<File>,
    size: u64,
}

impl Rotating {
    pub fn new(dir: &Path, max: u64) -> Self {
        let _ = std::fs::create_dir_all(dir);
        let path = dir.join("launcher.log");
        let file = OpenOptions::new().create(true).append(true).open(&path).ok();
        let size = file.as_ref().and_then(|f| f.metadata().ok()).map_or(0, |m| m.len());
        Self { dir: dir.to_path_buf(), max, file, size }
    }

    fn rotate(&mut self) {
        self.file = None;
        let cur = self.dir.join("launcher.log");
        let _ = std::fs::rename(&cur, self.dir.join("launcher.log.1"));
        self.file = OpenOptions::new().create(true).truncate(true).write(true).open(&cur).ok();
        self.size = 0;
    }
}

impl Write for Rotating {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.size + buf.len() as u64 > self.max && self.size > 0 {
            self.rotate();
        }
        let Some(f) = self.file.as_mut() else { return Ok(buf.len()) };
        let n = f.write(buf)?;
        self.size += n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.file.as_mut().map_or(Ok(()), Write::flush)
    }
}

#[derive(Clone)]
struct Shared(Arc<Mutex<Rotating>>);

impl Write for Shared {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().write(buf)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.0.lock().unwrap().flush()
    }
}

/// `tracing` çıktısını günlük dosyasına yönlendirir.
pub fn init(dir: &Path) {
    let w = Shared(Arc::new(Mutex::new(Rotating::new(dir, MAX_BYTES))));
    let log = tracing_subscriber::fmt().with_ansi(false).with_writer(move || w.clone()).finish();
    let _ = tracing::subscriber::set_global_default(tracing_subscriber::layer::SubscriberExt::with(log, crate::reports::LogLayer));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn log_rotates_at_1mb() {
        let dir = tempfile::tempdir().unwrap();
        let mut w = Rotating::new(dir.path(), 1024 * 1024);
        let line = vec![b'x'; 1000];
        for _ in 0..1100 {
            w.write_all(&line).unwrap();
            w.write_all(b"\n").unwrap();
        }
        w.flush().unwrap();
        let cur = std::fs::metadata(dir.path().join("launcher.log")).unwrap().len();
        let old = std::fs::metadata(dir.path().join("launcher.log.1")).unwrap().len();
        assert!(cur < 1024 * 1024, "{cur}");
        assert!((1024 * 1024 - 1001..=1024 * 1024).contains(&old), "{old}");
    }
}
