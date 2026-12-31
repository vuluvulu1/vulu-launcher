//! Paketin son çalıştırması (`last-run.json`): nasıl kapandı, ne kadar sürdü, günlüğünde kaç uyarı ve hata var.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::settings::{load_or_backup, save_json};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LastRun {
    /// Kapandığı an (Unix saniyesi).
    pub ended: u64,
    pub seconds: u64,
    pub crashed: bool,
    pub code: Option<i32>,
    /// (uyarı, hata); bu çalıştırmanın günlüğü yoksa boş.
    pub issues: Option<(u32, u32)>,
}

type All = BTreeMap<String, LastRun>;

/// Aynı anda iki oyun kapanırsa biri ötekinin kaydını ezmesin.
static GATE: Mutex<()> = Mutex::new(());

pub fn load(path: &Path, folder: &str) -> Option<LastRun> {
    let _gate = GATE.lock().unwrap_or_else(|e| e.into_inner());
    load_or_backup::<All>(path).remove(folder)
}

/// Kapanan oyunu yazar; `started`: sürecin başladığı an (eski günlük sayılmasın).
pub fn record(path: &Path, folder: &str, instance_dir: &Path, started: SystemTime, code: Option<i32>, crashed: bool) {
    let now = SystemTime::now();
    let run = LastRun {
        ended: now.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()),
        seconds: now.duration_since(started).map_or(0, |d| d.as_secs()),
        crashed,
        code,
        issues: issues(&instance_dir.join("logs").join("latest.log"), started),
    };
    let _gate = GATE.lock().unwrap_or_else(|e| e.into_inner());
    let mut all: All = load_or_backup(path);
    all.insert(folder.to_string(), run);
    // en iyi çaba: yazılamazsa oyun etkilenmez
    let _ = save_json(path, &all);
}

/// Paket silindi.
pub fn remove(path: &Path, folder: &str) {
    if !path.exists() {
        return;
    }
    let _gate = GATE.lock().unwrap_or_else(|e| e.into_inner());
    let mut all: All = load_or_backup(path);
    if all.remove(folder).is_some() {
        let _ = save_json(path, &all);
    }
}

/// Günlükteki uyarı ve hata satırları: `[12:00:00] [Render thread/WARN]: …`.
fn issues(log: &Path, started: SystemTime) -> Option<(u32, u32)> {
    let written = std::fs::metadata(log).and_then(|m| m.modified()).ok()?;
    if written < started {
        return None;
    }
    let mut r = BufReader::new(std::fs::File::open(log).ok()?);
    let (mut warn, mut error, mut line) = (0, 0, Vec::new());
    loop {
        line.clear();
        if r.read_until(b'\n', &mut line).ok()? == 0 {
            return Some((warn, error));
        }
        // seviye satır başındaki köşeli ayraçlarda; iletinin içinde geçen "/ERROR]" sayılmaz
        let head = &line[..line.len().min(160)];
        let head = &head[..head.windows(2).position(|w| w == b"]:").map_or(head.len(), |i| i + 1)];
        let has = |s: &[u8]| head.starts_with(b"[") && head.windows(s.len()).any(|w| w == s);
        if has(b"/WARN]") {
            warn += 1;
        } else if has(b"/ERROR]") || has(b"/FATAL]") {
            error += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn records_counts_and_forgets() {
        let d = tempfile::tempdir().unwrap();
        let (file, dir) = (d.path().join("last-run.json"), d.path().join("p"));
        std::fs::create_dir_all(dir.join("logs")).unwrap();
        let log = "[12:00:00] [Render thread/WARN]: a\n[12:00:01] [main/ERROR] [FML]: b\n\tat x/ERROR]\n[12:00:02] [main/INFO]: metin [x/ERROR]\n[1] [Server/FATAL]: c\n";
        std::fs::write(dir.join("logs/latest.log"), log).unwrap();
        let started = SystemTime::now() - Duration::from_secs(90);
        record(&file, "p", &dir, started, Some(0), false);
        let r = load(&file, "p").unwrap();
        assert_eq!((r.issues, r.crashed, r.code), (Some((1, 2)), false, Some(0)));
        assert!((90..95).contains(&r.seconds) && r.ended > 1_700_000_000);
        // günlük bu çalıştırmanın değil
        record(&file, "b", &dir, SystemTime::now() + Duration::from_secs(60), Some(1), true);
        assert_eq!(load(&file, "b").unwrap().issues, None);
        remove(&file, "p");
        assert!(load(&file, "p").is_none() && load(&file, "b").is_some());
        remove(&d.path().join("yok.json"), "p");
        assert!(!d.path().join("yok.json").exists());
    }
}
