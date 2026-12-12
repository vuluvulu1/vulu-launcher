//! Modrinth'e yalnız yayın sırasında bakılır (kullanıcı kararı 2026-12-13): paketteki Modrinth içeriği bağlantı olarak
//! kalsın diye sürüm dosyaları ve hash araması. Launcher'da Modrinth yok.

use std::collections::HashMap;

use serde::Deserialize;
use vulu_net::{Net, Request};

use crate::Result;

pub const API: &str = "https://api.modrinth.com/v2";
/// Modrinth dosyalarının izinli adresi (vulu-api `MOD_HOSTS`).
pub const CDN: &str = "https://cdn.modrinth.com/";

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct MrHashes {
    #[serde(default)]
    pub sha1: Option<String>,
    #[serde(default)]
    pub sha512: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct MrFile {
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub filename: String,
    #[serde(default)]
    pub primary: bool,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub hashes: MrHashes,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct MrVersion {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub project_id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub version_number: String,
    #[serde(default)]
    pub files: Vec<MrFile>,
}

impl MrVersion {
    /// sha1'i tutan ve izinli adresten inen dosya.
    pub fn file_with_sha1(&self, sha1: &str) -> Option<&MrFile> {
        self.files
            .iter()
            .find(|f| f.hashes.sha1.as_deref().is_some_and(|h| h.eq_ignore_ascii_case(sha1)) && f.url.starts_with(CDN))
    }
}

#[derive(Clone)]
pub struct Modrinth {
    net: Net,
    base: String,
}

impl Modrinth {
    pub fn new(net: Net) -> Self {
        Self::with_base(net, API)
    }

    /// Testler için başka kök.
    pub fn with_base(net: Net, base: &str) -> Self {
        Self { net, base: base.trim_end_matches('/').to_string() }
    }

    /// Kimliklerle sürümler (100'lük parçalarla; adres uzamasın).
    pub async fn versions(&self, ids: &[String]) -> Result<Vec<MrVersion>> {
        let mut out = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let ids: Vec<&String> = ids.iter().filter(|i| seen.insert(i.as_str())).collect();
        for chunk in ids.chunks(100) {
            let list = serde_json::to_string(chunk).expect("kimlik listesi");
            let url = format!("{}/versions?ids={}", self.base, crate::curseforge::enc(&list));
            out.extend(self.net.get_json::<Vec<MrVersion>>(&url).await?);
        }
        Ok(out)
    }

    /// sha1 → sürüm (bulunamayanlar listede yok).
    pub async fn by_sha1(&self, hashes: &[String]) -> Result<HashMap<String, MrVersion>> {
        let mut out = HashMap::new();
        for chunk in hashes.chunks(500) {
            let body = serde_json::json!({ "hashes": chunk, "algorithm": "sha1" });
            let resp = self.net.send(Request::post(&format!("{}/version_files", self.base), &body)).await?;
            let found: HashMap<String, MrVersion> = resp.error_for_status().map_err(vulu_net::Error::from)?.json().await.map_err(vulu_net::Error::from)?;
            out.extend(found.into_iter().map(|(k, v)| (k.to_ascii_lowercase(), v)));
        }
        Ok(out)
    }
}
