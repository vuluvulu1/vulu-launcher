//! Kaynak (asset) indeksi ve nesneleri.

use std::collections::BTreeMap;
use std::path::Path;

use serde::Deserialize;
use vulu_net::DownloadItem;

pub const RESOURCES_URL: &str = "https://resources.download.minecraft.net/";

#[derive(Debug, Clone, Deserialize)]
pub struct AssetIndex {
    pub objects: BTreeMap<String, AssetObject>,
    /// 1.6 öncesi biçimler: desteklenmez.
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
    pub fn check_supported(&self) -> crate::Result<()> {
        if self.is_virtual || self.map_to_resources {
            return Err(crate::Error::LegacyUnsupported("sanal kaynak dizini"));
        }
        Ok(())
    }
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
    fn virtual_index_is_unsupported() {
        let idx: AssetIndex = serde_json::from_str(r#"{"virtual":true,"objects":{}}"#).unwrap();
        assert!(matches!(idx.check_supported(), Err(crate::Error::LegacyUnsupported(_))));
    }
}
