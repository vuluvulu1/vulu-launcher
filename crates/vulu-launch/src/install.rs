//! Kurulum: sürüm JSON zinciri → eksik dosyaların indirilmesi → natives açma. Kurulu sürümde ağa yalnız eksik varsa çıkılır.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use vulu_net::{DownloadItem, Existing, Net};

use crate::assets::{self, AssetIndex};
use crate::error::{Error, Result, io};
use crate::library::{self, LibFile};
use crate::manifest::{MANIFEST_URL, VersionManifest};
use crate::rules::Env;
use crate::version::Version;

/// Kurulmuş, başlatılmaya hazır sürüm.
#[derive(Debug, Clone)]
pub struct Prepared {
    pub version: Version,
    pub libs: Vec<LibFile>,
    /// 1.6 öncesi: kaynaklar oyun klasöründe `resources/` altında aranır (indeks, `assets` klasörü).
    pub resources: Option<(AssetIndex, PathBuf)>,
}

impl Prepared {
    /// Oyunun kendi klasörüne konması gereken kaynaklar (yalnız çok eski sürümler).
    pub fn place_resources(&self, game_dir: &Path) -> Result<()> {
        match &self.resources {
            Some((index, assets)) => assets::place_named(index, assets, &game_dir.join("resources")),
            None => Ok(()),
        }
    }
}

const MANIFEST_MAX_AGE: Duration = Duration::from_secs(3600);

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    let text = std::fs::read_to_string(path).map_err(|e| io(path, e))?;
    serde_json::from_str(&text).map_err(|source| Error::Json { what: path.display().to_string(), source })
}

/// Mojang sürüm listesi; önbellek bir saatten yeniyse ve `id` içindeyse ağa çıkılmaz.
async fn manifest(net: &Net, core: &Path, want: &str) -> Result<VersionManifest> {
    let path = core.join("versions").join("version_manifest_v2.json");
    let fresh = std::fs::metadata(&path)
        .and_then(|m| m.modified())
        .is_ok_and(|t| SystemTime::now().duration_since(t).unwrap_or_default() < MANIFEST_MAX_AGE);
    if fresh && let Ok(m) = read_json::<VersionManifest>(&path) && m.find(want).is_some() {
        return Ok(m);
    }
    let bytes = net.get_bytes(MANIFEST_URL).await?;
    let m: VersionManifest =
        serde_json::from_slice(&bytes).map_err(|source| Error::Json { what: "sürüm listesi".into(), source })?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| io(dir, e))?;
    }
    std::fs::write(&path, &bytes).map_err(|e| io(&path, e))?;
    Ok(m)
}

/// Sürüm JSON'u: yerelde varsa okunur, yoksa Mojang listesinden indirilir (sha1 doğrulamalı).
async fn version_json(net: &Net, core: &Path, id: &str) -> Result<Version> {
    let path = core.join("versions").join(id).join(format!("{id}.json"));
    if path.exists() {
        match read_json(&path) {
            Ok(v) => return Ok(v),
            // yarım ya da bozuk dosya kalıcı hataya dönüşmesin: silinir, aşağıda yeniden iner
            Err(_) => {
                let _ = std::fs::remove_file(&path);
            }
        }
    }
    let m = manifest(net, core, id).await?;
    let entry = m.find(id).ok_or_else(|| Error::UnknownVersion(id.to_string()))?;
    let item = DownloadItem { sha512: None, url: entry.url.clone(), path: path.clone(), sha1: Some(entry.sha1.clone()), size: None };
    net.download_all(vec![item], 1, |_, _| {}).await?;
    read_json(&path)
}

/// `inheritsFrom` zinciriyle birleşmiş sürüm.
pub async fn resolve_version(net: &Net, core: &Path, id: &str) -> Result<Version> {
    let mut v = version_json(net, core, id).await?;
    let mut depth = 0;
    while let Some(parent_id) = v.inherits_from.clone() {
        depth += 1;
        if depth > 8 {
            return Err(Error::Other(format!("{id}: inheritsFrom zinciri çok uzun")));
        }
        let parent = Box::pin(version_json(net, core, &parent_id)).await?;
        v = Version::merge(v, parent);
    }
    Ok(v)
}

/// Kurulu sürümün yalnız kendi JSON'u (ebeveyniyle birleştirilmeden).
pub fn installed_json(core: &Path, id: &str) -> Result<Version> {
    read_json(&core.join("versions").join(id).join(format!("{id}.json")))
}

/// Natives'in açılacağı klasör: `-Djava.library.path=` argümanının gösterdiği yer.
pub fn natives_extract_dir(core: &Path, v: &Version) -> PathBuf {
    let base = crate::args::natives_dir(core, &v.id);
    let uses_java_sub = v.arguments.as_ref().is_some_and(|a| {
        a.jvm.iter().any(|arg| matches!(arg, crate::version::Argument::Plain(s) if s.contains("${natives_directory}/java")))
    });
    if uses_java_sub { base.join("java") } else { base }
}

/// Sürümü kurar (yalnız eksikler) ve başlatmaya hazır hale getirir.
/// `existing`: var olan dosyalar için denetim (açılışta `Size`, "Dosyaları doğrula"da `Hash`).
pub async fn ensure(
    net: &Net,
    core: &Path,
    id: &str,
    env: &Env,
    existing: Existing,
    progress: impl Fn(u64, u64) + Send + Sync,
) -> Result<Prepared> {
    let v = resolve_version(net, core, id).await?;
    let libs = library::resolve(&v, env);
    let lib_dir = core.join("libraries");
    let assets_dir = core.join("assets");
    let mut items = Vec::new();
    let mut named = None;

    // İstemci jar'ı (mod yükleyicide ebeveynin jar'ı)
    let jar_id = v.jar_id().to_string();
    if let Some(client) = v.downloads.get("client") {
        items.push(DownloadItem { sha512: None,
            url: client.url.clone(),
            path: crate::args::client_jar(core, &v),
            sha1: client.sha1.clone(),
            size: client.size,
        });
    } else if !crate::args::client_jar(core, &v).exists() {
        return Err(Error::Other(format!("{jar_id}: istemci jar'ının indirme bilgisi yok")));
    }

    for l in &libs {
        let path = lib_dir.join(&l.path);
        // Hash'i olmayan jar (Fabric/Quilt Maven'ı): yarım kalmışsa silinir ki yeniden insin
        if l.sha1.is_none() && path.exists() && !is_complete_zip(&path) {
            let _ = std::fs::remove_file(&path);
        }
        match &l.url {
            Some(url) => items.push(DownloadItem { sha512: None, url: url.clone(), path, sha1: l.sha1.clone(), size: l.size }),
            // Adresi olmayan kütüphane (ör. Forge'un yerelde ürettikleri): var olmalı
            None if !path.exists() => return Err(Error::Other(format!("kütüphane eksik ve indirilemiyor: {}", l.path))),
            None => {}
        }
    }

    if let Some(log) = v.logging.as_ref().and_then(|l| l.client.as_ref()) {
        items.push(DownloadItem { sha512: None,
            url: log.file.url.clone(),
            path: assets_dir.join("log_configs").join(&log.file.id),
            sha1: Some(log.file.sha1.clone()),
            size: log.file.size,
        });
    }

    if let Some(ai) = &v.asset_index {
        let index_path = assets_dir.join("indexes").join(format!("{}.json", ai.id));
        net.download_all_with(
            vec![DownloadItem { sha512: None, url: ai.url.clone(), path: index_path.clone(), sha1: Some(ai.sha1.clone()), size: ai.size }],
            1,
            existing,
            |_, _| {},
        )
        .await?;
        let index: AssetIndex = read_json(&index_path)?;
        items.extend(assets::objects(&index, &assets_dir));
        named = index.by_name().then(|| (index, ai.id.clone()));
    }

    net.download_all_with(items, 16, existing, progress).await?;
    copy_launch_jar(core, &v)?;
    let mut resources = None;
    if let Some((index, id)) = named {
        assets::place_named(&index, &assets_dir, &assets::virtual_dir(&assets_dir, &id))?;
        resources = index.map_to_resources.then_some((index, assets_dir));
    }

    let natives = natives_extract_dir(core, &v);
    for l in libs.iter().filter(|l| l.native) {
        crate::natives::extract(&lib_dir.join(&l.path), &natives, &l.exclude)?;
    }
    Ok(Prepared { version: v, libs, resources })
}

/// Mod yükleyicide ebeveynin jar'ı `versions/<id>/<id>.jar` olarak kopyalanır (boyutu tutuyorsa dokunulmaz).
fn copy_launch_jar(core: &Path, v: &Version) -> Result<()> {
    let (src, dst) = (crate::args::client_jar(core, v), crate::args::launch_jar(core, v));
    if src == dst {
        return Ok(());
    }
    let src_len = std::fs::metadata(&src).map_err(|e| io(&src, e))?.len();
    if std::fs::metadata(&dst).is_ok_and(|m| m.len() == src_len) {
        return Ok(());
    }
    if let Some(dir) = dst.parent() {
        std::fs::create_dir_all(dir).map_err(|e| io(dir, e))?;
    }
    let tmp = dst.with_extension("jar.part");
    std::fs::copy(&src, &tmp).map_err(|e| io(&tmp, e))?;
    vulu_net::place::rename(&tmp, &dst).map_err(|e| io(&dst, e))
}

/// Zip'in sonundaki "end of central directory" kaydı var mı (yarım inmiş jar'ı yakalar; C# `IsCompleteZip`).
pub fn is_complete_zip(path: &Path) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    // EOCD 22 bayt + en çok 65535 bayt yorum
    let Ok(mut f) = std::fs::File::open(path) else { return false };
    let Ok(len) = f.metadata().map(|m| m.len()) else { return false };
    if len < 22 {
        return false;
    }
    let tail = len.min(22 + 65_535);
    let mut buf = vec![0u8; tail as usize];
    if f.seek(SeekFrom::Start(len - tail)).is_err() || f.read_exact(&mut buf).is_err() {
        return false;
    }
    buf.windows(4).rev().any(|w| w == [0x50, 0x4b, 0x05, 0x06])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncated_jar_is_not_complete() {
        let dir = tempfile::tempdir().unwrap();
        let jar = dir.path().join("a.jar");
        {
            use std::io::Write;
            let mut z = zip::ZipWriter::new(std::fs::File::create(&jar).unwrap());
            z.start_file("a.class", zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(&[7u8; 4000]).unwrap();
            z.finish().unwrap();
        }
        assert!(is_complete_zip(&jar));
        let bytes = std::fs::read(&jar).unwrap();
        std::fs::write(&jar, &bytes[..bytes.len() / 2]).unwrap();
        assert!(!is_complete_zip(&jar));
        std::fs::write(&jar, b"<html>404</html>").unwrap();
        assert!(!is_complete_zip(&jar));
    }
}
