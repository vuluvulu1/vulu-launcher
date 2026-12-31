//! Launcher'ın diskte kapladığı yer ve hiçbir paketin kullanmadığı, gerekince yeniden inen dosyaların temizliği.
//! Paketlere, dünyalara, yedeklere ve ayarlara dokunulmaz.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde_json::Value;

use crate::instances::InstanceMeta;
use crate::paths::Paths;

/// Bayt olarak.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Usage {
    pub instances: u64,
    pub backups: u64,
    /// Minecraft sürümleri, kütüphaneler, sesler ve Java.
    pub game: u64,
    /// Temizlenebilecek olan.
    pub unused: u64,
}

/// Bu kadar yeni önbellek dosyası kullanımda sayılır.
const FRESH: Duration = Duration::from_secs(3600);

/// Klasörün boyutu; bağlantıların içine girilmez.
pub fn size(p: &Path) -> u64 {
    let Ok(md) = std::fs::symlink_metadata(p) else { return 0 };
    if !md.is_dir() {
        return if md.is_file() { md.len() } else { 0 };
    }
    std::fs::read_dir(p).map_or(0, |rd| rd.flatten().map(|e| size(&e.path())).sum())
}

fn json(p: &Path) -> Option<Value> {
    serde_json::from_slice(&std::fs::read(p).ok()?).ok()
}

/// Alt klasörler (bağlantılar hariç): (ad, yol).
fn dirs(p: &Path) -> Vec<(String, PathBuf)> {
    let Ok(rd) = std::fs::read_dir(p) else { return vec![] };
    rd.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).filter_map(|e| Some((e.file_name().into_string().ok()?, e.path()))).collect()
}

/// Hiçbir paketin kullanmadığı Minecraft ve yükleyici sürümleri, yalnız onların kullandığı sesler ve eski radyo şarkıları.
fn unused(paths: &Paths, metas: &[InstanceMeta], now: SystemTime) -> Vec<PathBuf> {
    let core = paths.core();
    let mut out = vec![];
    // `<ad>/<ad>.json` olmayan klasör bizim kurduğumuz sürüm değildir
    let versions: Vec<_> = dirs(&core.join("versions")).into_iter().filter_map(|(n, p)| json(&p.join(format!("{n}.json"))).map(|v| (n, p, v))).collect();
    let used = |name: &str, v: &Value| match v.get("inheritsFrom").and_then(Value::as_str) {
        None => metas.iter().any(|m| m.mc_version == name),
        Some(mc) => metas.iter().any(|m| m.mc_version == mc && m.loader_version.as_deref().is_some_and(|l| name.contains(l))),
    };
    let (keep, drop): (Vec<_>, Vec<_>) = versions.into_iter().partition(|(n, _, v)| used(n, v));
    if !drop.is_empty() {
        let assets = core.join("assets");
        let index = |v: &Value| v.pointer("/assetIndex/id").and_then(Value::as_str).map(str::to_string);
        let kept: HashSet<String> = keep.iter().filter_map(|(_, _, v)| index(v)).collect();
        let gone: HashSet<String> = drop.iter().filter_map(|(_, _, v)| index(v)).filter(|i| !kept.contains(i)).collect();
        let file = |id: &String| assets.join("indexes").join(format!("{id}.json"));
        // kalan bir sürümün listesi okunamıyorsa seslere hiç dokunulmaz
        let lists: Option<Vec<Value>> = kept.iter().filter(|i| file(i).exists()).map(|i| json(&file(i))).collect();
        if let Some(lists) = lists {
            let hashes = |v: &Value| -> Vec<String> {
                let Some(o) = v.get("objects").and_then(Value::as_object) else { return vec![] };
                o.values().filter_map(|x| x.get("hash")?.as_str()).filter(|h| h.len() == 40 && h.bytes().all(|b| b.is_ascii_hexdigit())).map(str::to_string).collect()
            };
            let needed: HashSet<String> = lists.iter().flat_map(hashes).collect();
            for id in &gone {
                let Some(v) = json(&file(id)) else { continue };
                let extra: HashSet<String> = hashes(&v).into_iter().filter(|h| !needed.contains(h)).collect();
                out.extend(extra.iter().map(|h| assets.join("objects").join(&h[..2]).join(h)).filter(|p| p.is_file()));
                out.push(file(id));
            }
        }
        out.extend(drop.into_iter().map(|(_, p, _)| p));
    }
    let old = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).is_ok_and(|t| now.duration_since(t).is_ok_and(|d| d > FRESH));
    if let Ok(rd) = std::fs::read_dir(paths.data.join("cache").join("radio")) {
        out.extend(rd.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_file())).map(|e| e.path()).filter(|p| old(p)));
    }
    out.sort();
    out.dedup();
    out
}

pub fn usage(paths: &Paths, metas: &[InstanceMeta]) -> Usage {
    Usage {
        instances: size(&paths.instances()),
        backups: size(&paths.backups()),
        game: size(&paths.core()) + size(&paths.java()) + size(&paths.authlib()),
        unused: unused(paths, metas, SystemTime::now()).iter().map(|p| size(p)).sum(),
    }
}

/// Kullanılmayanları siler; açılan yer (bayt).
pub fn clean(paths: &Paths, metas: &[InstanceMeta]) -> u64 {
    let mut freed = 0;
    for p in unused(paths, metas, SystemTime::now()) {
        let before = size(&p);
        // silinemeyen (açık) dosya kalır, bir sonraki temizlikte yeniden denenir
        let _ = if p.is_dir() { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) };
        freed += before.saturating_sub(size(&p));
    }
    freed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(p: PathBuf, body: &str) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, body).unwrap();
    }

    #[test]
    fn only_unused_files_are_removed() {
        let d = tempfile::tempdir().unwrap();
        let paths = Paths::under(d.path());
        let core = paths.core();
        let (a, b, c) = ("a".repeat(40), "b".repeat(40), "c".repeat(40));
        for (v, idx) in [("1.21.1", "17"), ("1.20.1", "5")] {
            put(core.join(format!("versions/{v}/{v}.json")), &format!(r#"{{"assetIndex":{{"id":"{idx}"}}}}"#));
            put(core.join(format!("versions/{v}/{v}.jar")), "jar");
        }
        put(core.join("assets/indexes/17.json"), &format!(r#"{{"objects":{{"x":{{"hash":"{a}"}},"y":{{"hash":"{b}"}}}}}}"#));
        put(core.join("assets/indexes/5.json"), &format!(r#"{{"objects":{{"x":{{"hash":"{b}"}},"y":{{"hash":"{c}"}},"z":{{"hash":"../kotu"}}}}}}"#));
        for h in [&a, &b, &c] {
            put(core.join(format!("assets/objects/{}/{h}", &h[..2])), "ses");
        }
        for (n, mc) in [("fabric-loader-0.16.9-1.21.1", "1.21.1"), ("fabric-loader-0.15.0-1.21.1", "1.21.1")] {
            put(core.join(format!("versions/{n}/{n}.json")), &format!(r#"{{"inheritsFrom":"{mc}"}}"#));
        }
        put(core.join("versions/elle-konan/not.txt"), "x");
        put(core.join("libraries/l.jar"), "l");
        put(d.path().join("cache/radio/yeni.mp3"), "s");
        put(d.path().join("backups/a/w/1.zip"), "yedek");
        let metas = [InstanceMeta { mc_version: "1.21.1".into(), loader: "fabric".into(), loader_version: Some("0.16.9".into()), ..Default::default() }];

        let u = usage(&paths, &metas);
        assert!(u.unused > 0 && u.backups == 5 && u.game > u.unused);
        assert_eq!(clean(&paths, &metas), u.unused);
        let has = |p: &str| core.join(p).exists();
        assert!(has("versions/1.21.1/1.21.1.jar") && has("versions/fabric-loader-0.16.9-1.21.1") && has("versions/elle-konan/not.txt") && has("libraries/l.jar"));
        assert!(!has("versions/1.20.1") && !has("versions/fabric-loader-0.15.0-1.21.1") && !has("assets/indexes/5.json"));
        assert!(has(&format!("assets/objects/aa/{a}")) && has(&format!("assets/objects/bb/{b}")) && !has(&format!("assets/objects/cc/{c}")));
        assert!(d.path().join("cache/radio/yeni.mp3").exists() && d.path().join("backups/a/w/1.zip").exists());
        assert_eq!(usage(&paths, &metas).unused, 0);

        // kalan sürümün ses listesi bozuksa seslere dokunulmaz
        put(core.join("assets/indexes/17.json"), "bozuk");
        put(core.join("versions/1.20.1/1.20.1.json"), r#"{"assetIndex":{"id":"5"}}"#);
        put(core.join("assets/indexes/5.json"), &format!(r#"{{"objects":{{"x":{{"hash":"{a}"}}}}}}"#));
        clean(&paths, &metas);
        assert!(!has("versions/1.20.1") && has("assets/indexes/5.json") && has(&format!("assets/objects/aa/{a}")));
        // eski şarkı silinir
        let later = SystemTime::now() + Duration::from_secs(7200);
        assert_eq!(unused(&paths, &metas, later), [d.path().join("cache").join("radio").join("yeni.mp3")]);
    }
}
