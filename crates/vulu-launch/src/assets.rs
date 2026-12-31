//! Kaynak (asset) indeksi ve nesneleri.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use vulu_net::DownloadItem;

use crate::error::io;

pub const RESOURCES_URL: &str = "https://resources.download.minecraft.net/";

#[derive(Debug, Clone, Deserialize)]
pub struct AssetIndex {
    pub objects: BTreeMap<String, AssetObject>,
    /// 1.7.2 ve öncesi kaynakları özetle değil adlarıyla açar.
    #[serde(default, rename = "virtual")]
    pub is_virtual: bool,
    #[serde(default)]
    pub map_to_resources: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AssetObject {
    pub hash: String,
    pub size: u64,
}

impl AssetIndex {
    /// Oyun kaynakları adlarıyla mı arıyor.
    pub fn by_name(&self) -> bool {
        self.is_virtual || self.map_to_resources
    }
}

/// Adlarıyla açılmış kaynakların klasörü (`assets/virtual/<indeks>`).
pub fn virtual_dir(assets_dir: &Path, index_id: &str) -> PathBuf {
    assets_dir.join("virtual").join(index_id)
}

/// İndirilmiş nesneleri `dir`'e adlarıyla kopyalar; boyutu tutan dosyaya dokunmaz, `..` ve mutlak yolları atlar.
pub fn place_named(index: &AssetIndex, assets_dir: &Path, dir: &Path) -> crate::Result<()> {
    for (name, o) in &index.objects {
        let rel = Path::new(name);
        if rel.components().any(|c| !matches!(c, std::path::Component::Normal(_))) {
            continue;
        }
        let out = dir.join(rel);
        if std::fs::metadata(&out).is_ok_and(|m| m.len() == o.size) {
            continue;
        }
        if let Some(p) = out.parent() {
            std::fs::create_dir_all(p).map_err(|e| io(p, e))?;
        }
        let src = assets_dir.join("objects").join(&o.hash[..2.min(o.hash.len())]).join(&o.hash);
        std::fs::copy(&src, &out).map_err(|e| io(&src, e))?;
    }
    Ok(())
}

/// Nesnelerin indirme listesi (`assets/objects/<hh>/<hash>`), aynı hash bir kez.
pub fn objects(index: &AssetIndex, assets_dir: &Path) -> Vec<DownloadItem> {
    let mut seen = std::collections::HashSet::new();
    index
        .objects
        .values()
        .filter(|o| seen.insert(o.hash.clone()))
        .map(|o| {
            let hh = &o.hash[..2.min(o.hash.len())];
            DownloadItem { sha512: None,
                url: format!("{RESOURCES_URL}{hh}/{}", o.hash),
                path: assets_dir.join("objects").join(hh).join(&o.hash),
                sha1: Some(o.hash.clone()),
                size: Some(o.size),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn object_paths_use_hash_prefix_and_dedupe() {
        let idx: AssetIndex = serde_json::from_str(
            r#"{"objects":{"a.ogg":{"hash":"ab12cd","size":3},"b.ogg":{"hash":"ab12cd","size":3},"c.png":{"hash":"ff00","size":1}}}"#,
        )
        .unwrap();
        let o = objects(&idx, Path::new("/r/assets"));
        assert_eq!(o.len(), 2);
        assert_eq!(o[0].path, Path::new("/r/assets/objects/ab/ab12cd"));
        assert_eq!(o[0].url, "https://resources.download.minecraft.net/ab/ab12cd");
    }

    #[test]
    fn named_assets_are_copied_inside_the_folder_only() {
        let d = tempfile::tempdir().unwrap();
        let idx: AssetIndex = serde_json::from_str(
            r#"{"virtual":true,"objects":{"sound/a.ogg":{"hash":"ab12cd","size":3},"../kacak":{"hash":"ab12cd","size":3}}}"#,
        )
        .unwrap();
        assert!(idx.by_name());
        std::fs::create_dir_all(d.path().join("objects/ab")).unwrap();
        std::fs::write(d.path().join("objects/ab/ab12cd"), "ses").unwrap();
        let out = virtual_dir(d.path(), "legacy");
        place_named(&idx, d.path(), &out).unwrap();
        assert_eq!(std::fs::read(out.join("sound/a.ogg")).unwrap(), b"ses");
        assert!(!d.path().join("virtual/kacak").exists());
    }
}
