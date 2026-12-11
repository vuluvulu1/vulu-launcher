//! Dünya yedekleri (C# `WorldBackups`): `saves/<dünya>` zip'lenir, güvenle geri yüklenir.
//!
//! Konum `Paths::backups()/<instance klasörü>/<dünya>/`; ad `<dünya>-<tür>-<yyyyMMdd-HHmmss>[-n].zip`.
//! Zip `.part` olarak yazılır, bitince adlandırılır; iptal ya da hata `.part`'ı siler. Geri yükleme yedeği
//! önce yan klasöre açar, `level.dat` varsa dünyayla değiştirir; hiçbir adımda dünya yarım kalmaz.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use vulu_net::CancellationToken;

use crate::fsutil::{resolve_inside, zip_guard, ZIP_MAX_BYTES};
use crate::{Error, Paths, Result};

/// Dünya başına tutulan otomatik yedek sayısı.
pub const AUTO_KEPT: usize = 5;
/// Dünya adı için en çok karakter (C# ile aynı); yedek dosya adı ek olarak ek taşır, onun sınırı ayrı.
const MAX_WORLD_CHARS: usize = 120;
const MAX_FILE_CHARS: usize = 200;
const CHUNK: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Manual,
    Auto,
    PreRestore,
}

impl Kind {
    /// Dosya adındaki parça.
    pub fn tag(self) -> &'static str {
        match self {
            Kind::Manual => "elle",
            Kind::Auto => "otomatik",
            Kind::PreRestore => "geri-yukleme-oncesi",
        }
    }
    const ALL: [Kind; 3] = [Kind::Manual, Kind::Auto, Kind::PreRestore];
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupInfo {
    pub file: String,
    pub kind: Kind,
    /// "yyyy-MM-dd HH:mm" (dosya adındaki damgadan; damgasız dosyada değiştirme zamanından, UTC).
    pub when: String,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorldInfo {
    pub name: String,
    pub size: u64,
    /// Yeniden eskiye.
    pub backups: Vec<BackupInfo>,
}

fn invalid(msg: impl Into<String>) -> Error {
    Error::Invalid(msg.into())
}

fn cancelled() -> Error {
    invalid("İşlem iptal edildi.")
}

/// Tek seviyeli, yol karakteri ve Windows'ta geçersiz karakter içermeyen güvenli ad.
fn safe_name(name: &str, max_chars: usize, what: &str) -> Result<()> {
    let bad = name.trim().is_empty()
        || name.chars().count() > max_chars
        || name == "."
        || name == ".."
        || name.ends_with('.')
        || name.ends_with(' ')
        || name.chars().any(|c| c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'));
    if bad { Err(invalid(format!("Geçersiz {what} adı."))) } else { Ok(()) }
}

fn backup_file_name_ok(file: &str) -> Result<()> {
    let stem = file.strip_suffix(".zip").ok_or_else(|| invalid("Geçersiz yedek adı."))?;
    safe_name(stem, MAX_FILE_CHARS, "yedek")
}

/// `backups/<instance>` (galeride "Klasörü aç").
pub fn instance_backups(paths: &Paths, instance: &str) -> Result<PathBuf> {
    safe_name(instance, MAX_WORLD_CHARS, "instance")?;
    Ok(paths.backups().join(instance))
}

/// `backups/<instance>/<dünya>`; iki ad da doğrulanır.
pub fn backup_dir(paths: &Paths, instance: &str, world: &str) -> Result<PathBuf> {
    safe_name(instance, MAX_WORLD_CHARS, "instance")?;
    safe_name(world, MAX_WORLD_CHARS, "dünya")?;
    Ok(paths.backups().join(instance).join(world))
}

// ── zaman ────────────────────────────────────────────────────────────────

/// UTC saniyeden (yıl, ay, gün, saat, dakika, saniye).
fn civil(secs: u64) -> (i64, u32, u32, u32, u32, u32) {
    let days = (secs / 86400) as i64;
    let rem = secs % 86400;
    // Howard Hinnant, days_from_civil'in tersi
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d, (rem / 3600) as u32, (rem % 3600 / 60) as u32, (rem % 60) as u32)
}

fn stamp_at(t: SystemTime) -> String {
    let secs = t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let (y, mo, d, h, mi, s) = civil(secs);
    format!("{y:04}{mo:02}{d:02}-{h:02}{mi:02}{s:02}")
}

/// "yyyyMMdd-HHmmss" → "yyyy-MM-dd HH:mm".
fn pretty(stamp: &str) -> String {
    format!("{}-{}-{} {}:{}", &stamp[0..4], &stamp[4..6], &stamp[6..8], &stamp[9..11], &stamp[11..13])
}

fn is_stamp(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 15 && b[8] == b'-' && b.iter().enumerate().all(|(i, c)| i == 8 || c.is_ascii_digit())
}

/// `<dünya>-<tür>-<damga>[-n].zip` → (tür, damga). Dünya adında tür parçası geçse de en sağdaki geçerli eşleşme alınır.
fn parse_name(file: &str) -> Option<(Kind, String)> {
    let stem = file.strip_suffix(".zip")?;
    for kind in Kind::ALL {
        let marker = format!("-{}-", kind.tag());
        let mut from = stem.len();
        while let Some(i) = stem[..from].rfind(&marker) {
            let rest = &stem[i + marker.len()..];
            let (stamp, n) = if rest.is_char_boundary(15) && rest.len() >= 15 { rest.split_at(15) } else { ("", "x") };
            let n_ok = n.is_empty() || n.strip_prefix('-').is_some_and(|d| !d.is_empty() && d.bytes().all(|c| c.is_ascii_digit()));
            if is_stamp(stamp) && n_ok {
                return Some((kind, stamp.to_string()));
            }
            from = i;
        }
    }
    None
}

// ── yedek alma ───────────────────────────────────────────────────────────

struct PartGuard(PathBuf);
impl Drop for PartGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Dünyadaki dosyalar (göreli '/' yolu, mutlak yol, boyut); `session.lock` ve sembolik bağlar atlanır.
fn collect_files(root: &Path) -> Result<Vec<(String, PathBuf, u64)>> {
    let mut out = Vec::new();
    let mut stack = vec![(root.to_path_buf(), String::new())];
    while let Some((dir, rel)) = stack.pop() {
        for e in std::fs::read_dir(&dir).map_err(|e| Error::io(&dir, e))? {
            let e = e.map_err(|e| Error::io(&dir, e))?;
            let ty = e.file_type().map_err(|er| Error::io(&e.path(), er))?;
            let name = e.file_name().to_string_lossy().into_owned();
            let rel_name = if rel.is_empty() { name.clone() } else { format!("{rel}/{name}") };
            if ty.is_dir() {
                stack.push((e.path(), rel_name));
            } else if ty.is_file() && name != "session.lock" {
                let size = e.metadata().map_err(|er| Error::io(&e.path(), er))?.len();
                out.push((rel_name, e.path(), size));
            }
        }
    }
    out.sort();
    Ok(out)
}

/// Dünyayı yedekler; dosya adını döner. Otomatik yedekte eskiler budanır.
pub fn backup(world_dir: &Path, backup_dir: &Path, kind: Kind, cancel: &CancellationToken, progress: &dyn Fn(u64, u64)) -> Result<String> {
    backup_stamped(world_dir, backup_dir, kind, &stamp_at(SystemTime::now()), cancel, progress)
}

fn backup_stamped(
    world_dir: &Path,
    backup_dir: &Path,
    kind: Kind,
    stamp: &str,
    cancel: &CancellationToken,
    progress: &dyn Fn(u64, u64),
) -> Result<String> {
    if !world_dir.is_dir() {
        return Err(invalid("Dünya bulunamadı."));
    }
    let world = world_dir.file_name().and_then(|n| n.to_str()).ok_or_else(|| invalid("Geçersiz dünya adı."))?;
    safe_name(world, MAX_WORLD_CHARS, "dünya")?;
    if cancel.is_cancelled() {
        return Err(cancelled());
    }
    let files = collect_files(world_dir)?;
    std::fs::create_dir_all(backup_dir).map_err(|e| Error::io(backup_dir, e))?;
    let base = format!("{world}-{}-{stamp}", kind.tag());
    let mut name = format!("{base}.zip");
    let mut n = 2;
    while backup_dir.join(&name).exists() {
        name = format!("{base}-{n}.zip");
        n += 1;
    }
    let target = backup_dir.join(&name);
    let part = backup_dir.join(format!("{name}.part"));
    let _guard = PartGuard(part.clone());
    write_zip(&part, &files, cancel, progress)?;
    if cancel.is_cancelled() {
        return Err(cancelled());
    }
    std::fs::rename(&part, &target).map_err(|e| Error::io(&target, e))?;
    if kind == Kind::Auto {
        prune_auto(backup_dir);
    }
    Ok(name)
}

fn write_zip(part: &Path, files: &[(String, PathBuf, u64)], cancel: &CancellationToken, progress: &dyn Fn(u64, u64)) -> Result<()> {
    let total: u64 = files.iter().map(|f| f.2).sum();
    let out = std::fs::File::create(part).map_err(|e| Error::io(part, e))?;
    let mut zip = zip::ZipWriter::new(std::io::BufWriter::new(out));
    let mut done = 0u64;
    let mut buf = vec![0u8; CHUNK];
    for (rel, path, size) in files {
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .compression_level(Some(1))
            .large_file(*size >= u64::from(u32::MAX));
        zip.start_file(rel.as_str(), opts)?;
        let mut input = std::fs::File::open(path).map_err(|e| Error::io(path, e))?;
        loop {
            if cancel.is_cancelled() {
                return Err(cancelled());
            }
            let n = input.read(&mut buf).map_err(|e| Error::io(path, e))?;
            if n == 0 {
                break;
            }
            zip.write_all(&buf[..n]).map_err(|e| Error::io(part, e))?;
            done += n as u64;
            progress(done, total);
        }
    }
    zip.finish()?.flush().map_err(|e| Error::io(part, e))?;
    Ok(())
}

/// (dosya adı, değiştirme zamanı, boyut) — yalnız `.zip`, yeniden eskiye (zaman, sonra ad).
fn zips_newest_first(dir: &Path) -> Vec<(String, SystemTime, u64)> {
    let Ok(rd) = std::fs::read_dir(dir) else { return vec![] };
    let mut v: Vec<_> = rd
        .filter_map(|e| {
            let e = e.ok()?;
            let name = e.file_name().into_string().ok()?;
            let meta = e.metadata().ok()?;
            (meta.is_file() && name.ends_with(".zip")).then(|| (name, meta.modified().unwrap_or(UNIX_EPOCH), meta.len()))
        })
        .collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| b.0.cmp(&a.0)));
    v
}

/// Yalnız `-otomatik-` yedekleri; son `AUTO_KEPT` kalır.
fn prune_auto(dir: &Path) {
    let autos = zips_newest_first(dir).into_iter().filter(|(n, ..)| parse_name(n).is_some_and(|(k, _)| k == Kind::Auto));
    for (name, ..) in autos.skip(AUTO_KEPT) {
        let _ = std::fs::remove_file(dir.join(name));
    }
}

// ── geri yükleme ─────────────────────────────────────────────────────────

fn unique_suffix() -> String {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    format!("{:x}{:x}{:x}", nanos, std::process::id(), SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
}

struct DirGuard(PathBuf);
impl Drop for DirGuard {
    fn drop(&mut self) {
        if self.0.exists() {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

/// Yedeği geri yükler. Dünya şimdi varsa önce `geri-yukleme-oncesi` yedeği alınır; zip yan klasöre açılır,
/// `level.dat` yoksa hata ve dünya değişmez.
pub fn restore(zip_path: &Path, world_dir: &Path, backup_dir: &Path, cancel: &CancellationToken, progress: &dyn Fn(u64, u64)) -> Result<()> {
    let file = std::fs::File::open(zip_path).map_err(|e| Error::io(zip_path, e))?;
    let mut zip = zip::ZipArchive::new(std::io::BufReader::new(file))?;
    zip_guard(&mut zip, ZIP_MAX_BYTES)?;
    let world = world_dir.file_name().and_then(|n| n.to_str()).ok_or_else(|| invalid("Geçersiz dünya adı."))?;
    safe_name(world, MAX_WORLD_CHARS, "dünya")?;
    let saves = world_dir.parent().ok_or_else(|| invalid("Geçersiz dünya yolu."))?;
    if world_dir.exists() {
        backup(world_dir, backup_dir, Kind::PreRestore, cancel, progress)?;
    }
    std::fs::create_dir_all(saves).map_err(|e| Error::io(saves, e))?;
    let staging = saves.join(format!(".restore-{}", unique_suffix()));
    let _staging_guard = DirGuard(staging.clone());
    extract(&mut zip, &staging, cancel, progress)?;
    if !staging.join("level.dat").is_file() {
        return Err(invalid("Yedekte level.dat yok; bu bir dünya yedeği değil."));
    }
    if cancel.is_cancelled() {
        return Err(cancelled());
    }
    // eski dünya önce kenara alınır; yeni yerine oturamazsa geri konur
    if world_dir.exists() {
        let old = saves.join(format!(".restore-old-{}", unique_suffix()));
        let _old_guard = DirGuard(old.clone());
        std::fs::rename(world_dir, &old).map_err(|e| Error::io(world_dir, e))?;
        if let Err(e) = std::fs::rename(&staging, world_dir) {
            let _ = std::fs::rename(&old, world_dir);
            return Err(Error::io(world_dir, e));
        }
    } else {
        std::fs::rename(&staging, world_dir).map_err(|e| Error::io(world_dir, e))?;
    }
    Ok(())
}

fn extract<R: Read + std::io::Seek>(zip: &mut zip::ZipArchive<R>, staging: &Path, cancel: &CancellationToken, progress: &dyn Fn(u64, u64)) -> Result<()> {
    let total: u64 = (0..zip.len()).filter_map(|i| zip.by_index_raw(i).ok().map(|e| e.size())).sum();
    std::fs::create_dir_all(staging).map_err(|e| Error::io(staging, e))?;
    let mut done = 0u64;
    let mut buf = vec![0u8; CHUNK];
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i)?;
        let Ok(name) = entry.name().map(|n| n.to_string()) else { continue };
        if entry.is_dir() || name.ends_with('/') {
            continue;
        }
        // klasör dışına çıkan, mutlak ya da geçersiz yollar atlanır
        let Some(path) = resolve_inside(staging, &name) else { continue };
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| Error::io(parent, e))?;
        }
        let mut out = std::fs::File::create(&path).map_err(|e| Error::io(&path, e))?;
        loop {
            if cancel.is_cancelled() {
                return Err(cancelled());
            }
            let n = entry.read(&mut buf).map_err(|e| Error::io(&path, e))?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n]).map_err(|e| Error::io(&path, e))?;
            done += n as u64;
            progress(done, total);
        }
    }
    Ok(())
}

/// Yedek klasörü içindeki yedeğin yolu; ad doğrulanır (yol ayırıcı, `..`, `.zip` dışı → hata).
pub fn backup_file(backup_dir: &Path, file: &str) -> Result<PathBuf> {
    backup_file_name_ok(file)?;
    Ok(backup_dir.join(file))
}

/// Yedeği siler (yoksa sessiz).
pub fn delete(backup_dir: &Path, file: &str) -> Result<()> {
    let path = backup_file(backup_dir, file)?;
    match std::fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(Error::io(&path, e)),
    }
}

// ── listeleme ────────────────────────────────────────────────────────────

fn dir_size(dir: &Path) -> u64 {
    collect_files(dir).map_or(0, |f| f.iter().map(|x| x.2).sum())
}

/// Instance'taki dünyalar (`saves/<ad>/level.dat` olanlar); yeniden eskiye (level.dat zamanı).
fn world_dirs(instance_dir: &Path) -> Vec<(String, PathBuf, SystemTime)> {
    let saves = instance_dir.join("saves");
    let Ok(rd) = std::fs::read_dir(&saves) else { return vec![] };
    let mut v: Vec<_> = rd
        .filter_map(|e| {
            let e = e.ok()?;
            let name = e.file_name().into_string().ok()?;
            let level = e.path().join("level.dat");
            let meta = std::fs::metadata(&level).ok().filter(|m| m.is_file())?;
            (e.file_type().ok()?.is_dir() && !name.starts_with(".restore-")).then(|| (name, e.path(), meta.modified().unwrap_or(UNIX_EPOCH)))
        })
        .collect();
    v.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(&b.0)));
    v
}

pub fn list(paths: &Paths, instance_dir: &Path, instance: &str) -> Result<Vec<WorldInfo>> {
    safe_name(instance, MAX_WORLD_CHARS, "instance")?;
    let mut out = Vec::new();
    for (name, dir, _) in world_dirs(instance_dir) {
        // yedeklenemeyecek adlı dünya listelenmez
        let Ok(bd) = backup_dir(paths, instance, &name) else { continue };
        let backups = zips_newest_first(&bd)
            .into_iter()
            .map(|(file, mtime, size)| {
                let (kind, when) = match parse_name(&file) {
                    Some((k, stamp)) => (k, pretty(&stamp)),
                    None => (Kind::Manual, pretty(&stamp_at(mtime))),
                };
                BackupInfo { file, kind, when, size }
            })
            .collect();
        out.push(WorldInfo { size: dir_size(&dir), name, backups });
    }
    Ok(out)
}

/// Paket güncellemesinden önce: instance'taki her dünya otomatik yedeklenir. Yedeklenen dünya sayısı; saves yoksa 0.
/// `progress` her dünyadan önce dünyanın adıyla çağrılır. Bir dünya yedeklenemezse hata döner.
pub fn backup_all_before_update(
    paths: &Paths,
    instance_dir: &Path,
    instance: &str,
    cancel: &CancellationToken,
    progress: &dyn Fn(&str),
) -> Result<usize> {
    let worlds = world_dirs(instance_dir);
    for (name, dir, _) in &worlds {
        if cancel.is_cancelled() {
            return Err(cancelled());
        }
        let bd = backup_dir(paths, instance, name)?;
        progress(name);
        backup(dir, &bd, Kind::Auto, cancel, &|_, _| {})?;
    }
    Ok(worlds.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    fn write(path: &Path, bytes: &[u8]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    /// `<root>/instances/inst/saves/<name>` altında level.dat + region + session.lock.
    fn fake_world(root: &Path, name: &str) -> PathBuf {
        let w = root.join("instances/inst/saves").join(name);
        write(&w.join("level.dat"), b"v1");
        write(&w.join("region/r.0.0.mca"), &vec![7u8; 4096]);
        write(&w.join("session.lock"), b"kilit");
        w
    }

    fn token() -> CancellationToken {
        CancellationToken::new()
    }

    fn zip_names(zip: &Path) -> Vec<String> {
        let mut z = zip::ZipArchive::new(std::fs::File::open(zip).unwrap()).unwrap();
        let mut v: Vec<String> = (0..z.len()).map(|i| z.by_index(i).unwrap().name().unwrap().to_string()).collect();
        v.sort();
        v
    }

    fn zip_entry(zip: &Path, name: &str) -> Vec<u8> {
        let mut z = zip::ZipArchive::new(std::fs::File::open(zip).unwrap()).unwrap();
        let mut out = Vec::new();
        z.by_name(name).unwrap().read_to_end(&mut out).unwrap();
        out
    }

    fn files_in(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(dir)
            .map(|r| r.map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect())
            .unwrap_or_default();
        v.sort();
        v
    }

    fn make_zip(path: &Path, entries: &[(&str, &[u8])]) {
        let mut w = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
        for (n, b) in entries {
            w.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
            w.write_all(b).unwrap();
        }
        w.finish().unwrap();
    }

    #[test]
    fn backup_zips_world_without_session_lock() {
        let dir = tempfile::tempdir().unwrap();
        let w = fake_world(dir.path(), "Dunya");
        let bd = dir.path().join("backups/inst/Dunya");
        let name = backup(&w, &bd, Kind::Manual, &token(), &|_, _| {}).unwrap();
        assert!(name.starts_with("Dunya-elle-") && name.ends_with(".zip"), "{name}");
        assert_eq!(zip_names(&bd.join(&name)), vec!["level.dat", "region/r.0.0.mca"]);
        assert_eq!(files_in(&bd), vec![name], ".part kalmamalı");
    }

    #[test]
    fn same_second_gets_suffix() {
        let dir = tempfile::tempdir().unwrap();
        let w = fake_world(dir.path(), "Dunya");
        let bd = dir.path().join("b");
        let a = backup_stamped(&w, &bd, Kind::Manual, "20260101-120000", &token(), &|_, _| {}).unwrap();
        let b = backup_stamped(&w, &bd, Kind::Manual, "20260101-120000", &token(), &|_, _| {}).unwrap();
        let c = backup_stamped(&w, &bd, Kind::Manual, "20260101-120000", &token(), &|_, _| {}).unwrap();
        assert_eq!((a.as_str(), b.as_str(), c.as_str()), ("Dunya-elle-20260101-120000.zip", "Dunya-elle-20260101-120000-2.zip", "Dunya-elle-20260101-120000-3.zip"));
    }

    #[test]
    fn auto_prune_keeps_five_and_spares_manual() {
        let dir = tempfile::tempdir().unwrap();
        let w = fake_world(dir.path(), "Dunya");
        let bd = dir.path().join("b");
        let t = token();
        backup_stamped(&w, &bd, Kind::Manual, "20250101-000001", &t, &|_, _| {}).unwrap();
        backup_stamped(&w, &bd, Kind::PreRestore, "20250101-000002", &t, &|_, _| {}).unwrap();
        for i in 1..=7 {
            backup_stamped(&w, &bd, Kind::Auto, &format!("20260101-00000{i}"), &t, &|_, _| {}).unwrap();
        }
        let files = files_in(&bd);
        let autos: Vec<_> = files.iter().filter(|f| f.contains("-otomatik-")).collect();
        assert_eq!(autos.len(), AUTO_KEPT, "{files:?}");
        assert!(autos.iter().all(|f| !f.contains("000001") && !f.contains("000002")), "en eskiler silinmeli: {files:?}");
        assert!(files.iter().any(|f| f.contains("-elle-")) && files.iter().any(|f| f.contains("-geri-yukleme-oncesi-")), "{files:?}");
    }

    #[test]
    fn cancel_leaves_no_part_and_world_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let w = fake_world(dir.path(), "Dunya");
        write(&w.join("region/buyuk.mca"), &vec![1u8; 3 * 1024 * 1024]);
        let bd = dir.path().join("b");
        // önceden iptal
        let c = token();
        c.cancel();
        assert!(backup(&w, &bd, Kind::Manual, &c, &|_, _| {}).is_err());
        assert!(files_in(&bd).is_empty(), "{:?}", files_in(&bd));
        // yarıda iptal: ilk ilerleme bildiriminde
        let c = token();
        let c2 = c.clone();
        let r = backup(&w, &bd, Kind::Auto, &c, &|_, _| c2.cancel());
        assert!(r.is_err());
        assert!(files_in(&bd).is_empty(), "{:?}", files_in(&bd));
        assert_eq!(std::fs::read(w.join("level.dat")).unwrap(), b"v1");
        // eski yedeğe dokunulmaz
        let ok = backup(&w, &bd, Kind::Manual, &token(), &|_, _| {}).unwrap();
        let c = token();
        let c2 = c.clone();
        assert!(backup(&w, &bd, Kind::Auto, &c, &|_, _| c2.cancel()).is_err());
        assert_eq!(files_in(&bd), vec![ok]);
    }

    #[test]
    fn restore_replaces_world_and_saves_pre_restore() {
        let dir = tempfile::tempdir().unwrap();
        let w = fake_world(dir.path(), "Dunya");
        let bd = dir.path().join("b");
        let name = backup(&w, &bd, Kind::Manual, &token(), &|_, _| {}).unwrap();
        write(&w.join("level.dat"), b"v2");
        write(&w.join("yeni.txt"), b"x");
        restore(&bd.join(&name), &w, &bd, &token(), &|_, _| {}).unwrap();
        assert_eq!(std::fs::read(w.join("level.dat")).unwrap(), b"v1");
        assert!(!w.join("yeni.txt").exists());
        assert_eq!(std::fs::read(w.join("region/r.0.0.mca")).unwrap().len(), 4096);
        let pre: Vec<_> = files_in(&bd).into_iter().filter(|f| f.contains("-geri-yukleme-oncesi-")).collect();
        assert_eq!(pre.len(), 1, "{:?}", files_in(&bd));
        assert_eq!(zip_entry(&bd.join(&pre[0]), "level.dat"), b"v2");
        assert_eq!(files_in(w.parent().unwrap()), vec!["Dunya"], "staging/eski klasör artığı kalmamalı");
    }

    #[test]
    fn restore_rejects_zip_without_level_dat() {
        let dir = tempfile::tempdir().unwrap();
        let w = fake_world(dir.path(), "Dunya");
        let bd = dir.path().join("b");
        std::fs::create_dir_all(&bd).unwrap();
        let z = bd.join("Dunya-elle-20260101-000000.zip");
        make_zip(&z, &[("foo.txt", b"x"), ("region/r.0.0.mca", b"y")]);
        assert!(restore(&z, &w, &bd, &token(), &|_, _| {}).is_err());
        assert_eq!(std::fs::read(w.join("level.dat")).unwrap(), b"v1");
        assert!(w.join("region/r.0.0.mca").exists());
        assert_eq!(files_in(w.parent().unwrap()), vec!["Dunya"]);
        // bozuk zip
        let bad = bd.join("Dunya-elle-20260101-000001.zip");
        std::fs::write(&bad, b"zip degil").unwrap();
        assert!(restore(&bad, &w, &bd, &token(), &|_, _| {}).is_err());
        assert_eq!(std::fs::read(w.join("level.dat")).unwrap(), b"v1");
        assert_eq!(files_in(w.parent().unwrap()), vec!["Dunya"]);
    }

    #[test]
    fn restore_skips_escaping_entries() {
        let dir = tempfile::tempdir().unwrap();
        let w = fake_world(dir.path(), "Dunya");
        let bd = dir.path().join("b");
        std::fs::create_dir_all(&bd).unwrap();
        let z = bd.join("Dunya-elle-20260101-000000.zip");
        make_zip(
            &z,
            &[("level.dat", b"v9"), ("../evil.txt", b"x"), ("..\\evil2.txt", b"x"), ("/abs.txt", b"x"), ("ok/a.txt", b"a")],
        );
        restore(&z, &w, &bd, &token(), &|_, _| {}).unwrap();
        assert_eq!(std::fs::read(w.join("level.dat")).unwrap(), b"v9");
        assert_eq!(std::fs::read(w.join("ok/a.txt")).unwrap(), b"a");
        let saves = w.parent().unwrap();
        for p in [saves.join("evil.txt"), saves.join("evil2.txt"), saves.parent().unwrap().join("evil.txt"), w.join("evil.txt"), w.join("abs.txt")] {
            assert!(!p.exists(), "{}", p.display());
        }
    }

    #[test]
    fn bad_names_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let p = Paths::under(dir.path());
        for bad in ["", "  ", ".", "..", "a/b", "a\\b", "a:b", "x*", "a?b", "a\"b", "a<b", "a>b", "a|b", "a\nb"] {
            assert!(backup_dir(&p, "inst", bad).is_err(), "dünya {bad:?}");
            assert!(backup_dir(&p, bad, "Dunya").is_err(), "instance {bad:?}");
        }
        assert!(backup_dir(&p, "inst", &"a".repeat(121)).is_err());
        assert!(backup_dir(&p, "inst", &"a".repeat(120)).is_ok());
        assert_eq!(backup_dir(&p, "inst", "Yeni Dünya").unwrap(), dir.path().join("backups/inst/Yeni Dünya"));
        // yedek adı
        let bd = dir.path().join("b");
        for bad in ["", "..", "../x.zip", "a/b.zip", "x.txt", "a:b.zip", ".zip"] {
            assert!(delete(&bd, bad).is_err(), "{bad:?}");
        }
        assert!(delete(&bd, "yok-elle-20260101-000000.zip").is_ok(), "olmayan yedeği silmek sessiz");
        assert_eq!(backup_file(&bd, "a-elle-20260101-000000.zip").unwrap(), bd.join("a-elle-20260101-000000.zip"));
        assert!(backup_file(&bd, "../a.zip").is_err());
    }

    #[test]
    fn list_reports_worlds_and_backups_newest_first() {
        let dir = tempfile::tempdir().unwrap();
        let p = Paths::under(dir.path());
        let w = fake_world(dir.path(), "Dunya");
        fake_world(dir.path(), "Obur");
        std::fs::create_dir_all(w.parent().unwrap().join("dunya-degil")).unwrap();
        write(&w.parent().unwrap().join("dunya-degil/x.txt"), b"x");
        let bd = backup_dir(&p, "inst", "Dunya").unwrap();
        let t = token();
        backup_stamped(&w, &bd, Kind::Manual, "20260101-000001", &t, &|_, _| {}).unwrap();
        backup_stamped(&w, &bd, Kind::Auto, "20260101-000002", &t, &|_, _| {}).unwrap();
        backup_stamped(&w, &bd, Kind::PreRestore, "20260101-000003", &t, &|_, _| {}).unwrap();
        write(&bd.join("Dunya-elle-20260101-000009.zip.part"), b"yarim");
        let worlds = list(&p, &dir.path().join("instances/inst"), "inst").unwrap();
        let names: Vec<_> = worlds.iter().map(|w| w.name.as_str()).collect();
        assert_eq!(worlds.len(), 2, "{names:?}");
        let d = worlds.iter().find(|w| w.name == "Dunya").unwrap();
        assert!(d.size > 4000);
        let kinds: Vec<_> = d.backups.iter().map(|b| b.kind).collect();
        assert_eq!(kinds, vec![Kind::PreRestore, Kind::Auto, Kind::Manual]);
        assert_eq!(d.backups[0].file, "Dunya-geri-yukleme-oncesi-20260101-000003.zip");
        assert_eq!(d.backups[0].when, "2026-01-01 00:00");
        assert!(d.backups[0].size > 0);
        assert!(worlds.iter().find(|w| w.name == "Obur").unwrap().backups.is_empty());
    }

    #[test]
    fn backup_all_without_saves_is_zero() {
        let dir = tempfile::tempdir().unwrap();
        let p = Paths::under(dir.path());
        let inst = dir.path().join("instances/inst");
        std::fs::create_dir_all(&inst).unwrap();
        assert_eq!(backup_all_before_update(&p, &inst, "inst", &token(), &|_| {}).unwrap(), 0);
        assert!(!p.backups().exists(), "yedek klasörü bile açılmamalı");
        // saves var ama boş / dünyasız
        std::fs::create_dir_all(inst.join("saves/dunya-degil")).unwrap();
        assert_eq!(backup_all_before_update(&p, &inst, "inst", &token(), &|_| {}).unwrap(), 0);
    }

    #[test]
    fn backup_all_backs_up_every_world() {
        let dir = tempfile::tempdir().unwrap();
        let p = Paths::under(dir.path());
        fake_world(dir.path(), "Bir");
        fake_world(dir.path(), "Iki");
        let seen = std::sync::Mutex::new(Vec::new());
        let n = backup_all_before_update(&p, &dir.path().join("instances/inst"), "inst", &token(), &|w| seen.lock().unwrap().push(w.to_string())).unwrap();
        assert_eq!(n, 2);
        let mut s = seen.into_inner().unwrap();
        s.sort();
        assert_eq!(s, vec!["Bir", "Iki"]);
        for w in ["Bir", "Iki"] {
            let f = files_in(&backup_dir(&p, "inst", w).unwrap());
            assert!(f.len() == 1 && f[0].starts_with(&format!("{w}-otomatik-")), "{f:?}");
        }
        // iptal: hiçbir şey yazılmaz, hata
        let c = token();
        c.cancel();
        assert!(backup_all_before_update(&p, &dir.path().join("instances/inst"), "inst", &c, &|_| {}).is_err());
    }

    #[test]
    fn turkish_world_name_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let p = Paths::under(dir.path());
        let w = fake_world(dir.path(), "Yeni Dünya");
        let bd = backup_dir(&p, "inst", "Yeni Dünya").unwrap();
        let name = backup(&w, &bd, Kind::Manual, &token(), &|_, _| {}).unwrap();
        assert!(name.starts_with("Yeni Dünya-elle-"), "{name}");
        let worlds = list(&p, &dir.path().join("instances/inst"), "inst").unwrap();
        assert_eq!(worlds[0].name, "Yeni Dünya");
        assert_eq!(worlds[0].backups[0].file, name);
        write(&w.join("level.dat"), b"v2");
        restore(&bd.join(&name), &w, &bd, &token(), &|_, _| {}).unwrap();
        assert_eq!(std::fs::read(w.join("level.dat")).unwrap(), b"v1");
    }
}
