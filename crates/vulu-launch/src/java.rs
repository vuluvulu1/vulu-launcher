//! Java: Mojang'ın java-runtime dağıtımı (sürüm JSON'undaki `javaVersion.component` ile bire bir). Dosyalar LZMA'lı
//! indirilir (Java 21: 77 MB yerine 110 MB değil), açılıp ham sha1 ile doğrulanır. Kurulum yeri `<core>/runtime/<bileşen>`.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use serde::Deserialize;
use vulu_net::{DownloadItem, Existing, Net};

use crate::error::{Error, Result, io};
use crate::rules::{Arch, Env, Os};

pub const RUNTIME_ALL_URL: &str =
    "https://launchermeta.mojang.com/v1/products/java-runtime/2ec0cc96c44e5a76b9c8b7c39df7210883d12871/all.json";

/// `javaVersion` olmayan eski sürümlerin bileşeni.
pub const LEGACY_COMPONENT: &str = "jre-legacy";

pub fn platform_key(env: &Env) -> &'static str {
    match (env.os, env.arch) {
        (Os::Windows, Arch::X86) => "windows-x86",
        (Os::Windows, Arch::Arm64) => "windows-arm64",
        (Os::Windows, _) => "windows-x64",
        (Os::Linux, Arch::X86) => "linux-i386",
        (Os::Linux, _) => "linux",
        (Os::Osx, Arch::Arm64) => "mac-os-arm64",
        (Os::Osx, _) => "mac-os",
    }
}

/// Kurulu Java'nın çalıştırılabilir dosyası (Windows'ta konsolsuz `javaw.exe`).
pub fn java_exe(runtime_dir: &Path, env: &Env) -> PathBuf {
    match env.os {
        Os::Windows => runtime_dir.join("bin").join("javaw.exe"),
        Os::Osx => runtime_dir.join("jre.bundle/Contents/Home/bin/java"),
        Os::Linux => runtime_dir.join("bin").join("java"),
    }
}

#[derive(Debug, Deserialize)]
struct AllEntry {
    manifest: Remote,
    version: RuntimeVersion,
}

#[derive(Debug, Deserialize)]
struct RuntimeVersion {
    name: String,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct Remote {
    pub sha1: String,
    pub size: u64,
    pub url: String,
}

#[derive(Debug, Deserialize)]
pub struct RuntimeManifest {
    pub files: BTreeMap<String, RuntimeEntry>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum RuntimeEntry {
    Directory,
    File {
        downloads: FileDownloads,
        #[serde(default)]
        executable: bool,
    },
    Link {
        target: String,
    },
}

#[derive(Debug, Deserialize)]
pub struct FileDownloads {
    pub raw: Remote,
    #[serde(default)]
    pub lzma: Option<Remote>,
}

/// Güvenli göreli yol mu (`..`, mutlak yol yok).
fn safe(rel: &str) -> bool {
    !rel.is_empty() && Path::new(rel).components().all(|c| matches!(c, Component::Normal(_)))
}

/// Kurulacak dosya planı.
#[derive(Debug, PartialEq, Eq)]
pub struct Plan {
    pub dirs: Vec<String>,
    /// (yol, ham, lzma, çalıştırılabilir)
    pub files: Vec<(String, Remote, Option<Remote>, bool)>,
    /// (yol, hedef)
    pub links: Vec<(String, String)>,
}

pub fn plan(m: RuntimeManifest) -> Result<Plan> {
    let mut p = Plan { dirs: vec![], files: vec![], links: vec![] };
    for (path, e) in m.files {
        if !safe(&path) {
            return Err(Error::Other(format!("Java listesinde güvensiz yol: {path}")));
        }
        match e {
            RuntimeEntry::Directory => p.dirs.push(path),
            RuntimeEntry::File { downloads, executable } => p.files.push((path, downloads.raw, downloads.lzma, executable)),
            RuntimeEntry::Link { target } => p.links.push((path, target)),
        }
    }
    Ok(p)
}

/// Bileşeni kurar (kurulu ve sürüm işareti tutuyorsa ağa çıkmaz; `existing == Hash` ise her dosyayı yeniden doğrular).
pub async fn ensure(net: &Net, core: &Path, component: &str, env: &Env, existing: Existing, progress: impl Fn(u64, u64) + Send + Sync) -> Result<PathBuf> {
    let dir = core.join("runtime").join(component);
    let exe = java_exe(&dir, env);
    let marker = dir.join(".vulu-version");
    if existing == Existing::Size && exe.exists() && marker.exists() {
        return Ok(exe);
    }

    let all: BTreeMap<String, BTreeMap<String, Vec<AllEntry>>> = net.get_json(RUNTIME_ALL_URL).await?;
    let entry = all
        .get(platform_key(env))
        .and_then(|p| p.get(component))
        .and_then(|v| v.first())
        .ok_or_else(|| Error::Other(format!("Mojang bu sistem için {component} Java'sını sunmuyor")))?;
    let manifest_bytes = net.get_bytes(&entry.manifest.url).await?;
    let manifest: RuntimeManifest = serde_json::from_slice(&manifest_bytes)
        .map_err(|source| Error::Json { what: format!("{component} dosya listesi"), source })?;
    let plan = plan(manifest)?;

    for d in &plan.dirs {
        let p = dir.join(d);
        std::fs::create_dir_all(&p).map_err(|e| io(&p, e))?;
    }

    // Ham dosyası zaten doğru olanlar atlanır; diğerleri LZMA'lı (yoksa ham) iner.
    let mut downloads = Vec::new();
    let mut to_unpack = Vec::new();
    for (rel, raw, lzma, _) in &plan.files {
        let path = dir.join(rel);
        let ok = DownloadItem { sha512: None, url: raw.url.clone(), path: path.clone(), sha1: Some(raw.sha1.clone()), size: Some(raw.size) };
        if file_matches(&ok, existing) {
            continue;
        }
        match lzma {
            Some(l) => {
                let packed = with_suffix(&path, ".lzma");
                downloads.push(DownloadItem { sha512: None, url: l.url.clone(), path: packed.clone(), sha1: Some(l.sha1.clone()), size: Some(l.size) });
                to_unpack.push((packed, path, raw.clone()));
            }
            None => downloads.push(ok),
        }
    }
    net.download_all(downloads, 16, progress).await?;
    let unpack = tokio::task::spawn_blocking(move || -> Result<()> {
        for (packed, path, raw) in to_unpack {
            unpack_lzma(&packed, &path, &raw)?;
        }
        Ok(())
    });
    unpack.await.map_err(|e| Error::Other(e.to_string()))??;

    for (rel, _, _, executable) in &plan.files {
        if *executable {
            set_executable(&dir.join(rel))?;
        }
    }
    for (rel, target) in &plan.links {
        make_link(&dir.join(rel), target)?;
    }
    if !exe.exists() {
        return Err(Error::Other(format!("Java kuruldu ama {} yok", exe.display())));
    }
    std::fs::write(&marker, &entry.version.name).map_err(|e| io(&marker, e))?;
    Ok(exe)
}

fn with_suffix(p: &Path, suffix: &str) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(suffix);
    PathBuf::from(s)
}

fn file_matches(item: &DownloadItem, existing: Existing) -> bool {
    let Ok(meta) = std::fs::metadata(&item.path) else { return false };
    if item.size.is_some_and(|s| s != meta.len()) {
        return false;
    }
    existing == Existing::Size || item.sha1.as_deref().is_some_and(|h| sha1_file(&item.path).is_ok_and(|a| a.eq_ignore_ascii_case(h)))
}

fn sha1_file(p: &Path) -> std::io::Result<String> {
    use sha1::{Digest, Sha1};
    Ok(hex::encode(Sha1::digest(std::fs::read(p)?)))
}

/// `.lzma` dosyasını açar, ham sha1'i doğrular, yerine koyar ve `.lzma`'yı siler.
pub fn unpack_lzma(packed: &Path, out: &Path, raw: &Remote) -> Result<()> {
    use sha1::{Digest, Sha1};
    let input = std::fs::read(packed).map_err(|e| io(packed, e))?;
    let mut data = Vec::with_capacity(raw.size as usize);
    lzma_rs::lzma_decompress(&mut std::io::Cursor::new(&input), &mut data)
        .map_err(|e| Error::Other(format!("LZMA açılamadı ({}): {e}", packed.display())))?;
    let actual = hex::encode(Sha1::digest(&data));
    if !actual.eq_ignore_ascii_case(&raw.sha1) || data.len() as u64 != raw.size {
        let _ = std::fs::remove_file(packed);
        return Err(Error::Other(format!("Java dosyası doğrulanamadı: {}", out.display())));
    }
    let tmp = with_suffix(out, ".part");
    std::fs::write(&tmp, &data).map_err(|e| io(&tmp, e))?;
    vulu_net::place::rename(&tmp, out).map_err(|e| io(out, e))?;
    let _ = std::fs::remove_file(packed);
    Ok(())
}

#[cfg(unix)]
fn set_executable(p: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755)).map_err(|e| io(p, e))
}

#[cfg(not(unix))]
fn set_executable(_: &Path) -> Result<()> {
    Ok(())
}

#[cfg(unix)]
fn make_link(path: &Path, target: &str) -> Result<()> {
    if std::fs::symlink_metadata(path).is_ok() {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| io(parent, e))?;
    }
    std::os::unix::fs::symlink(target, path).map_err(|e| io(path, e))
}

/// Windows'ta sembolik bağ yönetici izni ister; hedef dosya kopyalanır (Mojang listesinde bağlar yalnız lisans dosyaları).
#[cfg(not(unix))]
fn make_link(path: &Path, target: &str) -> Result<()> {
    if path.exists() {
        return Ok(());
    }
    let src = path.parent().map(|p| p.join(target)).unwrap_or_else(|| PathBuf::from(target));
    if src.is_file() {
        std::fs::copy(&src, path).map_err(|e| io(path, e))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn platform_keys() {
        let mut env = Env::current();
        env.os = Os::Linux;
        env.arch = Arch::X64;
        assert_eq!(platform_key(&env), "linux");
        env.os = Os::Windows;
        assert_eq!(platform_key(&env), "windows-x64");
        assert_eq!(java_exe(Path::new("/r"), &env), Path::new("/r/bin/javaw.exe"));
    }

    #[test]
    fn plan_splits_entries_and_rejects_traversal() {
        let m: RuntimeManifest = serde_json::from_str(
            r#"{"files":{
              "bin":{"type":"directory"},
              "bin/java":{"type":"file","executable":true,"downloads":{"raw":{"sha1":"a","size":1,"url":"u"},"lzma":{"sha1":"b","size":1,"url":"v"}}},
              "legal/x":{"type":"link","target":"../y"}}}"#,
        )
        .unwrap();
        let p = plan(m).unwrap();
        assert_eq!(p.dirs, vec!["bin".to_string()]);
        assert_eq!(p.files.len(), 1);
        assert!(p.files[0].3);
        assert_eq!(p.links, vec![("legal/x".to_string(), "../y".to_string())]);

        let bad: RuntimeManifest =
            serde_json::from_str(r#"{"files":{"../evil":{"type":"directory"}}}"#).unwrap();
        assert!(plan(bad).is_err());
    }

    #[test]
    fn lzma_unpack_verifies_raw_sha1() {
        use sha1::{Digest, Sha1};
        let dir = tempfile::tempdir().unwrap();
        let data = b"vulu java dosyasi".repeat(50);
        let mut packed = Vec::new();
        lzma_rs::lzma_compress(&mut std::io::Cursor::new(&data), &mut packed).unwrap();
        let p = dir.path().join("f.lzma");
        std::fs::write(&p, &packed).unwrap();
        let raw = Remote { sha1: hex::encode(Sha1::digest(&data)), size: data.len() as u64, url: String::new() };
        let out = dir.path().join("f");
        unpack_lzma(&p, &out, &raw).unwrap();
        assert_eq!(std::fs::read(&out).unwrap(), data);
        assert!(!p.exists());

        std::fs::write(&p, &packed).unwrap();
        let wrong = Remote { sha1: "00".into(), ..raw };
        assert!(unpack_lzma(&p, &dir.path().join("g"), &wrong).is_err());
        assert!(!dir.path().join("g").exists());
    }
}
