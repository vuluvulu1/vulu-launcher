//! Paket başına oynama süresi (`playtime.json`). Eski launcher'ın dosyasıyla aynı biçim: taşınan süreler sürer.

use std::collections::BTreeMap;
use std::future::Future;
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::settings::{load_or_backup, save_json};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Entry {
    pub seconds: u64,
    pub sessions: u32,
    pub last_played: Option<String>,
}

/// "instance:<klasör>" → süre
type All = BTreeMap<String, Entry>;

/// Aynı anda iki oyun açıksa biri ötekinin süresini ezmesin.
static GATE: Mutex<()> = Mutex::new(());

/// Süre bu aralıkla yazılır: launcher beklenmedik kapanırsa en çok bu kadarı kaybolur.
pub const EVERY: Duration = Duration::from_secs(60);

fn key(folder: &str) -> String {
    format!("instance:{folder}")
}

fn change(path: &Path, f: impl FnOnce(&mut All)) {
    let _gate = GATE.lock().unwrap_or_else(|e| e.into_inner());
    let mut all: All = load_or_backup(path);
    f(&mut all);
    // en iyi çaba: yazılamazsa oyun etkilenmez, süre eksik kalır
    let _ = save_json(path, &all);
}

/// Paketin kaydı: toplam süre ve oturum sayısı.
pub fn entry(path: &Path, folder: &str) -> Entry {
    load_or_backup::<All>(path).remove(&key(folder)).unwrap_or_default()
}

/// Paket klasörü → toplam saniye.
pub fn load(path: &Path) -> BTreeMap<String, u64> {
    let all: All = load_or_backup(path);
    all.into_iter().filter_map(|(k, e)| Some((k.strip_prefix("instance:")?.to_string(), e.seconds))).collect()
}

pub fn add(path: &Path, folder: &str, secs: u64, new_session: bool) {
    change(path, |all| {
        let e = all.entry(key(folder)).or_default();
        e.seconds = e.seconds.saturating_add(secs);
        e.sessions += u32::from(new_session);
        e.last_played = Some(crate::instances::now_iso());
    });
}

/// Paket silindi: aynı klasör adıyla kurulan yenisi eskinin süresini taşımaz.
pub fn remove(path: &Path, folder: &str) {
    if path.exists() {
        change(path, |all| {
            all.remove(&key(folder));
        });
    }
}

/// `game` bitene kadar geçen süreyi pakete yazar. Bilgisayarın uykuda geçirdiği süre sayılmaz.
pub async fn track<F: Future>(path: &Path, folder: &str, every: Duration, game: F) -> F::Output {
    tokio::pin!(game);
    add(path, folder, 0, true);
    let mut mark = Instant::now();
    loop {
        let done = tokio::select! {
            r = &mut game => Some(r),
            _ = tokio::time::sleep(every) => None,
        };
        let gone = mark.elapsed();
        // tam saniyeler yazılır, artanı sonraki tura kalır
        mark += Duration::from_secs(gone.as_secs());
        add(path, folder, gone.min(every * 2).as_secs(), false);
        if let Some(r) = done {
            return r;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_old_launchers_file_and_keeps_its_other_entries() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("playtime.json");
        std::fs::write(&p, r#"{"pack:vanilla":{"Seconds":9,"Sessions":1,"LastPlayed":null},"instance:a":{"Seconds":100,"Sessions":2,"LastPlayed":"2026-12-01T10:00:00Z"}}"#).unwrap();
        add(&p, "a", 20, true);
        add(&p, "b", 5, false);
        assert_eq!((entry(&p, "a").sessions, entry(&p, "yok")), (3, Entry::default()));
        assert_eq!(load(&p), BTreeMap::from([("a".to_string(), 120), ("b".to_string(), 5)]));
        remove(&p, "a");
        let text = std::fs::read_to_string(&p).unwrap();
        assert!(!text.contains("instance:a") && text.contains("pack:vanilla") && text.contains("\"Seconds\": 9"), "{text}");
        // dosya yokken silmek dosya oluşturmaz
        let none = d.path().join("yok.json");
        remove(&none, "a");
        assert!(!none.exists() && load(&none).is_empty());
    }

    #[tokio::test]
    async fn track_writes_while_running_and_loses_no_seconds() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("playtime.json");
        let (p2, tick) = (p.clone(), Duration::from_millis(700));
        let r = track(&p, "a", tick, async move {
            tokio::time::sleep(Duration::from_millis(1600)).await;
            let mid = load(&p2)["a"];
            tokio::time::sleep(Duration::from_millis(600)).await;
            mid
        })
        .await;
        assert_eq!(r, 1, "oyun sürerken de yazılır");
        assert!((2..=3).contains(&load(&p)["a"]), "{:?}", load(&p));
        let all: All = load_or_backup(&p);
        assert_eq!(all["instance:a"].sessions, 1);
    }
}
