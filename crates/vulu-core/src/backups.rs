//! Dünya yedekleri (C# `WorldBackups`): `saves/<dünya>` zip'lenir, güvenle geri yüklenir.
//!
//! Konum `Paths::backups()/<instance klasörü>/<dünya>/`; ad `<dünya>-<tür>-<yyyyMMdd-HHmmss>[-n].zip`.
//! Zip `.part` olarak yazılır, bitince adlandırılır; iptal ya da hata `.part`'ı siler. Geri yükleme yedeği
//! önce yan klasöre açar, `level.dat` varsa dünyayla değiştirir; hiçbir adımda dünya yarım kalmaz.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use vulu_net::CancellationToken;

use crate::fsutil::resolve_inside;
use crate::{Error, Paths, Result};

/// Dünya başına tutulan otomatik yedek sayısı.
pub const AUTO_KEPT: usize = 5;
/// Dünya adı için en çok karakter (C# ile aynı); yedek dosya adı ek olarak ek taşır, onun sınırı ayrı.
const MAX_WORLD_CHARS: usize = 120;
const MAX_FILE_CHARS: usize = 200;
/// Dosya sistemi ad sınırı 255 bayt: dünya adı + `-geri-yukleme-oncesi-yyyyMMdd-HHmmss-NN.zip` (≤ 45 bayt) sığmalı.
const MAX_WORLD_BYTES: usize = 200;
const MAX_FILE_BYTES: usize = 251;
/// Kullanıcının kendi dünya yedeğini geri yüklerken açılmış toplam boyut sınırı (zip bombası koruması için yine var;
/// `fsutil::ZIP_MAX_BYTES` indirilen paketler içindir ve yedeğin kendisinden küçüktür).
pub const RESTORE_MAX_BYTES: u64 = 256 * 1024 * 1024 * 1024;
/// Bu kadar eski `.part` ve `.restore-*` artıkları silinir.
const STALE_AFTER: std::time::Duration = std::time::Duration::from_secs(3600);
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
    /// "yyyy-MM-dd HH:mm" (dosya adındaki damgadan; damgasız dosyada değiştirme zamanından, yerel saat).
    pub when: String,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WorldInfo {
    pub name: String,
    pub size: u64,
    /// Dünya klasörü artık yok; yalnız yedekleri duruyor (geri yüklenebilir, yedeklenemez).
    pub deleted: bool,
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
fn safe_name(name: &str, max_chars: usize, max_bytes: usize, what: &str) -> Result<()> {
    let bad = name.trim().is_empty()
        || name.chars().count() > max_chars
        || name.len() > max_bytes
        || name == "."
        || name == ".."
        || name.ends_with('.')
        || name.ends_with(' ')
        || name.chars().any(|c| c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'));
    if bad { Err(invalid(format!("Geçersiz {what} adı."))) } else { Ok(()) }
}

fn backup_file_name_ok(file: &str) -> Result<()> {
    let stem = file.strip_suffix(".zip").ok_or_else(|| invalid("Geçersiz yedek adı."))?;
    safe_name(stem, MAX_FILE_CHARS, MAX_FILE_BYTES, "yedek")
}

/// `backups/<instance>` (galeride "Klasörü aç").
pub fn instance_backups(paths: &Paths, instance: &str) -> Result<PathBuf> {
    safe_name(instance, MAX_WORLD_CHARS, MAX_WORLD_BYTES, "instance")?;
    Ok(paths.backups().join(instance))
}

/// `backups/<instance>/<dünya>`; iki ad da doğrulanır.
pub fn backup_dir(paths: &Paths, instance: &str, world: &str) -> Result<PathBuf> {
    safe_name(instance, MAX_WORLD_CHARS, MAX_WORLD_BYTES, "instance")?;
    safe_name(world, MAX_WORLD_CHARS, MAX_WORLD_BYTES, "dünya")?;
    Ok(paths.backups().join(instance).join(world))
}

// ── zaman ────────────────────────────────────────────────────────────────

/// Zaman damgası verilen saat diliminde (`yyyyMMdd-HHmmss`).
fn stamp_in<Tz: chrono::TimeZone>(t: SystemTime, tz: &Tz) -> String
where
    Tz::Offset: std::fmt::Display,
{
    chrono::DateTime::<chrono::Utc>::from(t).with_timezone(tz).format("%Y%m%d-%H%M%S").to_string()
}

/// Yerel saatle damga (C# `DateTime.Now` gibi; devralınan yedeklerle uyumlu).
pub(crate) fn stamp_at(t: SystemTime) -> String {
    stamp_in(t, &chrono::Local)
}

/// Yerel saatle "yyyy-MM-dd HH:mm".
pub fn local_time(t: SystemTime) -> String {
    pretty(&stamp_at(t))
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
    safe_name(world, MAX_WORLD_CHARS, MAX_WORLD_BYTES, "dünya")?;
    if cancel.is_cancelled() {
        return Err(cancelled());
    }
    let files = collect_files(world_dir)?;
    clean_stale(Some(backup_dir), world_dir.parent());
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
    vulu_net::place::rename(&part, &target).map_err(|e| Error::io(&target, e))?;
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

/// Zip gerçekten bir dünya yedeği mi (kökte `level.dat`) ve makul boyutta mı. Hiçbir şeye dokunmadan, yedek almadan önce.
fn validate_world_zip<R: Read + std::io::Seek>(zip: &mut zip::ZipArchive<R>, max_bytes: u64) -> Result<()> {
    if zip.len() > crate::fsutil::ZIP_MAX_ENTRIES {
        return Err(invalid("Yedekte çok fazla dosya var; bozuk olabilir, geri yüklenmedi."));
    }
    let root = Path::new("/r");
    let (mut total, mut has_level) = (0u64, false);
    for i in 0..zip.len() {
        let e = zip.by_index_raw(i)?;
        total = total.saturating_add(e.size());
        if let Ok(name) = e.name()
            && !e.is_dir()
            && resolve_inside(root, &name).is_some_and(|p| p == root.join("level.dat"))
        {
            has_level = true;
        }
    }
    if total > max_bytes {
        return Err(invalid("Yedek açılınca çok büyük; bozuk olabilir, geri yüklenmedi."));
    }
    if !has_level {
        return Err(invalid("Yedekte level.dat yok; bu bir dünya yedeği değil."));
    }
    Ok(())
}

/// Eski `*.zip.part` (backup_dir) ve `.restore-<rastgele>` klasörlerini (saves) siler. Kenara alınmış eski dünya
/// (`.restore-old-*`) çift rename hatasında tek kalan kopya olabilir; ona asla dokunulmaz.
fn clean_stale(backup_dir: Option<&Path>, saves: Option<&Path>) {
    let old = |meta: &std::fs::Metadata| {
        meta.modified().ok().and_then(|m| SystemTime::now().duration_since(m).ok()).is_some_and(|age| age > STALE_AFTER)
    };
    if let Some(dir) = backup_dir
        && let Ok(rd) = std::fs::read_dir(dir)
    {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.ends_with(".zip.part") && e.metadata().is_ok_and(|m| m.is_file() && old(&m)) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    if let Some(dir) = saves
        && let Ok(rd) = std::fs::read_dir(dir)
    {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with(".restore-") && !name.starts_with(".restore-old-") && e.metadata().is_ok_and(|m| m.is_dir() && old(&m)) {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    }
}

/// Yedeği geri yükler. Önce zip'in dünya olduğu doğrulanır (kötü zip için yedek alınmaz); dünya şimdi varsa
/// `geri-yukleme-oncesi` yedeği alınır; zip yan klasöre açılır, ancak sonra eski dünyanın yerine konur.
pub fn restore(zip_path: &Path, world_dir: &Path, backup_dir: &Path, cancel: &CancellationToken, progress: &dyn Fn(u64, u64)) -> Result<()> {
    let file = std::fs::File::open(zip_path).map_err(|e| Error::io(zip_path, e))?;
    let mut zip = zip::ZipArchive::new(std::io::BufReader::new(file))?;
    validate_world_zip(&mut zip, RESTORE_MAX_BYTES)?;
    let world = world_dir.file_name().and_then(|n| n.to_str()).ok_or_else(|| invalid("Geçersiz dünya adı."))?;
    safe_name(world, MAX_WORLD_CHARS, MAX_WORLD_BYTES, "dünya")?;
    let saves = world_dir.parent().ok_or_else(|| invalid("Geçersiz dünya yolu."))?;
    clean_stale(Some(backup_dir), Some(saves));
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
    // eski dünya önce kenara alınır; yeni yerine oturamazsa geri konur. Kenardaki kopya yalnız takas başarılıysa silinir:
    // geri koyma da başarısız olursa orijinal dünya `.restore-old-*` altında kalır ve hata yolunu söyler.
    if world_dir.exists() {
        let old = saves.join(format!(".restore-old-{}", unique_suffix()));
        vulu_net::place::rename(world_dir, &old).map_err(|e| Error::io(world_dir, e))?;
        if let Err(e) = vulu_net::place::rename(&staging, world_dir) {
            if vulu_net::place::rename(&old, world_dir).is_err() {
                return Err(invalid(format!("Dünya geri konamadı; özgün dünya burada duruyor: {} ({e})", old.display())));
            }
            return Err(Error::io(world_dir, e));
        }
        let _ = std::fs::remove_dir_all(&old);
    } else {
        vulu_net::place::rename(&staging, world_dir).map_err(|e| Error::io(world_dir, e))?;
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
    safe_name(instance, MAX_WORLD_CHARS, MAX_WORLD_BYTES, "instance")?;
    clean_stale(None, Some(&instance_dir.join("saves")));
    let backups_of = |bd: &Path| -> Vec<BackupInfo> {
        zips_newest_first(bd)
            .into_iter()
            .map(|(file, mtime, size)| {
                let (kind, when) = match parse_name(&file) {
                    Some((k, stamp)) => (k, pretty(&stamp)),
                    None => (Kind::Manual, pretty(&stamp_at(mtime))),
                };
                BackupInfo { file, kind, when, size }
            })
            .collect()
    };
    let mut out = Vec::new();
    for (name, dir, _) in world_dirs(instance_dir) {
        // yedeklenemeyecek adlı dünya listelenmez
        let Ok(bd) = backup_dir(paths, instance, &name) else { continue };
        clean_stale(Some(&bd), None);
        out.push(WorldInfo { size: dir_size(&dir), deleted: false, backups: backups_of(&bd), name });
    }
    // dünya klasörü silinmiş ama yedekleri duruyor: geri yüklenebilsin
    let mut gone = Vec::new();
    if let Ok(rd) = std::fs::read_dir(instance_backups(paths, instance)?) {
        for e in rd.flatten() {
            let Ok(name) = e.file_name().into_string() else { continue };
            if !e.file_type().is_ok_and(|t| t.is_dir()) || out.iter().any(|w| w.name == name) {
                continue;
            }
            let Ok(bd) = backup_dir(paths, instance, &name) else { continue };
            clean_stale(Some(&bd), None);
            let backups = backups_of(&bd);
            if !backups.is_empty() {
                gone.push(WorldInfo { name, size: 0, deleted: true, backups });
            }
        }
    }
    gone.sort_by(|a, b| a.name.cmp(&b.name));
    out.extend(gone);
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
        let named = |e: Error| invalid(format!("{name}: {e}"));
        let bd = backup_dir(paths, instance, name).map_err(named)?;
        progress(name);
        backup(dir, &bd, Kind::Auto, cancel, &|_, _| {}).map_err(named)?;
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

    /// Klasörün de zamanı değişebilsin (Windows: yazma izni + FILE_FLAG_BACKUP_SEMANTICS).
    fn open_for_times(path: &Path) -> std::fs::File {
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            std::fs::OpenOptions::new().write(true).custom_flags(0x0200_0000).open(path).unwrap()
        }
        #[cfg(not(windows))]
        std::fs::File::open(path).unwrap()
    }

    fn age(path: &Path, hours: u64) {
        let t = SystemTime::now() - std::time::Duration::from_secs(hours * 3600);
        open_for_times(path).set_modified(t).unwrap();
    }

    #[test]
    fn stamp_uses_given_zone_offset() {
        let t = UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000); // 2001-09-09 01:46:40 UTC
        assert_eq!(stamp_in(t, &chrono::FixedOffset::east_opt(3 * 3600).unwrap()), "20010909-044640");
        assert_eq!(stamp_in(t, &chrono::Utc), "20010909-014640");
        assert_eq!(stamp_in(t, &chrono::FixedOffset::west_opt(5 * 3600).unwrap()), "20010908-204640");
    }

    #[test]
    fn deleted_world_backups_are_listed_and_restorable() {
        let dir = tempfile::tempdir().unwrap();
        let p = Paths::under(dir.path());
        let w = fake_world(dir.path(), "Silinmis");
        fake_world(dir.path(), "Duran");
        let bd = backup_dir(&p, "inst", "Silinmis").unwrap();
        let name = backup(&w, &bd, Kind::Manual, &token(), &|_, _| {}).unwrap();
        std::fs::remove_dir_all(&w).unwrap();
        let inst = dir.path().join("instances/inst");
        let worlds = list(&p, &inst, "inst").unwrap();
        let d = worlds.iter().find(|x| x.name == "Silinmis").expect("silinmiş dünya listelenmeli");
        assert!(d.deleted && d.size == 0 && d.backups.len() == 1);
        assert!(!worlds.iter().find(|x| x.name == "Duran").unwrap().deleted);
        assert_eq!(worlds.last().unwrap().name, "Silinmis", "silinmişler sonda");
        restore(&bd.join(&name), &w, &bd, &token(), &|_, _| {}).unwrap();
        assert_eq!(std::fs::read(w.join("level.dat")).unwrap(), b"v1");
        assert!(!list(&p, &inst, "inst").unwrap().iter().any(|x| x.deleted));
        // yedeği olmayan boş yedek klasörü listelenmez
        std::fs::create_dir_all(backup_dir(&p, "inst", "Bos").unwrap()).unwrap();
        assert!(!list(&p, &inst, "inst").unwrap().iter().any(|x| x.name == "Bos"));
    }

    #[test]
    fn restore_limit_exceeds_backup_zip_limit() {
        const { assert!(RESTORE_MAX_BYTES >= 256 * 1024 * 1024 * 1024 && RESTORE_MAX_BYTES > crate::fsutil::ZIP_MAX_BYTES) };
        let dir = tempfile::tempdir().unwrap();
        let z = dir.path().join("a.zip");
        make_zip(&z, &[("level.dat", b"v1"), ("x.bin", &[0u8; 1000])]);
        let open = || zip::ZipArchive::new(std::io::BufReader::new(std::fs::File::open(&z).unwrap())).unwrap();
        assert!(validate_world_zip(&mut open(), 2000).is_ok());
        assert!(validate_world_zip(&mut open(), 500).is_err(), "sınır aşılınca red");
    }

    #[test]
    fn backup_all_error_names_the_world() {
        let dir = tempfile::tempdir().unwrap();
        let p = Paths::under(dir.path());
        // iki sistemde de klasör olabilen ama yedek adı için fazla uzun bir dünya adı
        let long = "ü".repeat(120);
        fake_world(dir.path(), &long);
        let e = backup_all_before_update(&p, &dir.path().join("instances/inst"), "inst", &token(), &|_| {}).unwrap_err();
        assert!(e.to_string().contains(&long), "{e}");
    }

    #[test]
    fn name_limit_counts_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let p = Paths::under(dir.path());
        assert!(backup_dir(&p, "inst", &"ü".repeat(100)).is_ok(), "200 bayt");
        assert!(backup_dir(&p, "inst", &"ü".repeat(101)).is_err(), "202 bayt, dosya adı 255'i aşar");
        let bd = dir.path().join("b");
        assert!(backup_file(&bd, &format!("{}.zip", "ü".repeat(125))).is_ok());
        assert!(backup_file(&bd, &format!("{}.zip", "ü".repeat(126))).is_err());
    }

    #[test]
    fn stale_part_and_staging_are_cleaned_but_fresh_and_old_world_stay() {
        let dir = tempfile::tempdir().unwrap();
        let p = Paths::under(dir.path());
        let w = fake_world(dir.path(), "Dunya");
        let saves = w.parent().unwrap().to_path_buf();
        let bd = backup_dir(&p, "inst", "Dunya").unwrap();
        std::fs::create_dir_all(&bd).unwrap();
        let stale = bd.join("Dunya-elle-20200101-000000.zip.part");
        let fresh = bd.join("Dunya-elle-20200101-000001.zip.part");
        write(&stale, b"x");
        write(&fresh, b"x");
        age(&stale, 2);
        let st = saves.join(".restore-abc123");
        let st_old_world = saves.join(".restore-old-abc123");
        write(&st.join("level.dat"), b"x");
        write(&st_old_world.join("level.dat"), b"x");
        age(&st, 2);
        age(&st_old_world, 2);
        let inst = dir.path().join("instances/inst");
        list(&p, &inst, "inst").unwrap();
        assert!(!stale.exists() && !st.exists(), "eskimiş artıklar silinmeli");
        assert!(fresh.exists(), "taze .part (süren yedek) kalmalı");
        assert!(st_old_world.exists(), "kenara alınan eski dünya asla silinmez");
        // yedek alırken de temizlenir
        write(&stale, b"x");
        age(&stale, 2);
        backup(&w, &bd, Kind::Manual, &token(), &|_, _| {}).unwrap();
        assert!(!stale.exists());
    }

    #[test]
    fn bad_zip_creates_no_pre_restore_backup() {
        let dir = tempfile::tempdir().unwrap();
        let w = fake_world(dir.path(), "Dunya");
        let bd = dir.path().join("b");
        std::fs::create_dir_all(&bd).unwrap();
        let nolevel = bd.join("Dunya-elle-20260101-000000.zip");
        make_zip(&nolevel, &[("foo.txt", b"x"), ("sub/level.dat", b"y")]);
        assert!(restore(&nolevel, &w, &bd, &token(), &|_, _| {}).is_err());
        let bad = bd.join("Dunya-elle-20260101-000001.zip");
        std::fs::write(&bad, b"zip degil").unwrap();
        assert!(restore(&bad, &w, &bd, &token(), &|_, _| {}).is_err());
        let pre: Vec<_> = files_in(&bd).into_iter().filter(|f| f.contains("geri-yukleme-oncesi")).collect();
        assert!(pre.is_empty(), "{pre:?}");
        assert_eq!(std::fs::read(w.join("level.dat")).unwrap(), b"v1");
    }
}
