//! vulu Packs istemcisi (C# `PackStore`, yalnız okuma tarafı).

use serde::{Deserialize, Serialize};
use vulu_net::Net;

use crate::instances::LOADERS;
use crate::{Error, Result};

type Extra = serde_json::Map<String, serde_json::Value>;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedPack {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub mc_version: String,
    #[serde(default)]
    pub loader: String,
    #[serde(default)]
    pub loader_version: Option<String>,
    #[serde(default)]
    pub recommended_ram_gb: u32,
    #[serde(default)]
    pub revision: u32,
    #[serde(default)]
    pub mods: Vec<PackMod>,
    #[serde(default)]
    pub includes: Vec<String>,
    #[serde(default)]
    pub overrides_size: u64,
    #[serde(flatten)]
    pub extra: Extra,
}

/// Paketteki içerik; sürümü yayınlandığı anda sabitlenmiş.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackMod {
    /// "curseforge" ya da "modrinth" (eski paketlerde boş: Modrinth).
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub project_id: String,
    #[serde(default)]
    pub version_id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub version_number: String,
    #[serde(default = "mod_type")]
    pub r#type: String,
    /// Instance klasörüne göre yol.
    #[serde(default)]
    pub file: String,
    #[serde(default)]
    pub icon_url: Option<String>,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub sha1: Option<String>,
    #[serde(default)]
    pub sha512: Option<String>,
    #[serde(default)]
    pub size: u64,
    /// CurseForge'un elle indirilmesini istediği dosya: `url` CurseForge sayfası.
    #[serde(default)]
    pub manual: bool,
    /// Kopyası vulu sunucusunda var.
    #[serde(default)]
    pub mirrored: bool,
}

fn mod_type() -> String {
    "mod".into()
}

pub async fn list(net: &Net) -> Result<Vec<SharedPack>> {
    Ok(net.api_get("/packs").await?)
}

/// 404 → `None`.
pub async fn get(net: &Net, id: &str) -> Result<Option<SharedPack>> {
    match net.api_get(&format!("/packs/{}", escape(id))).await {
        Ok(p) => Ok(Some(p)),
        Err(vulu_net::Error::Api { status: 404, .. }) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// Listeden kimliğe, ada ya da ad slug'ına göre (büyük/küçük harf duyarsız).
pub fn find<'a>(packs: &'a [SharedPack], key: &str) -> Option<&'a SharedPack> {
    packs.iter().find(|p| p.id == key).or_else(|| {
        packs.iter().find(|p| p.name.eq_ignore_ascii_case(key) || crate::instances::slug(&p.name).eq_ignore_ascii_case(key))
    })
}

pub fn overrides_url(api_base: &str, id: &str) -> String {
    format!("{api_base}/packs/{}/overrides", escape(id))
}

/// Dosyanın vulu sunucusundaki kopyası (SHA-1'e göre); hash geçersizse `None`.
pub fn blob_url(api_base: &str, sha1: Option<&str>) -> Option<String> {
    let s = sha1?;
    (s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| format!("{api_base}/packs/blob/{}", s.to_ascii_lowercase()))
}

/// Sürümler klasör ve dosya adına dönüşür: `^[A-Za-z0-9][A-Za-z0-9._+-]{0,39}$`.
pub fn valid_version(v: &str) -> bool {
    let b = v.as_bytes();
    !b.is_empty()
        && b.len() <= 40
        && b[0].is_ascii_alphanumeric()
        && b.iter().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'+' | b'-'))
}

pub fn validate_versions(pack: &SharedPack) -> Result<()> {
    let loader_ok = pack.loader == "vanilla" || pack.loader_version.as_deref().is_some_and(valid_version);
    if !valid_version(&pack.mc_version) || !LOADERS.contains(&pack.loader.as_str()) || !loader_ok {
        return Err(Error::Invalid(format!("{}: paketin sürüm bilgisi geçersiz.", pack.name)));
    }
    Ok(())
}

fn escape(s: &str) -> String {
    s.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_and_urls() {
        for ok in ["1.21.1", "26.3", "0.16.10+build.1", "47.4.28", "1.20.1-forge-47"] {
            assert!(valid_version(ok), "{ok}");
        }
        for bad in ["", "../x", ".1", "a b", "1/2", &"9".repeat(41)] {
            assert!(!valid_version(bad), "{bad}");
        }
        let mut p = SharedPack { name: "P".into(), mc_version: "1.21.1".into(), loader: "fabric".into(), ..Default::default() };
        assert!(validate_versions(&p).is_err(), "fabric sürümsüz olmaz");
        p.loader_version = Some("0.16.0".into());
        assert!(validate_versions(&p).is_ok());
        p.loader = "rift".into();
        assert!(validate_versions(&p).is_err());

        let sha = "ABCDEF0123456789abcdef0123456789ABCDEF01";
        assert_eq!(blob_url("https://s/api", Some(sha)).unwrap(), format!("https://s/api/packs/blob/{}", sha.to_lowercase()));
        assert_eq!(blob_url("https://s/api", Some("../../etc")), None);
        assert_eq!(overrides_url("https://s/api", "a/b"), "https://s/api/packs/a%2Fb/overrides");
    }

    #[test]
    fn find_by_id_name_or_slug() {
        let packs = vec![
            SharedPack { id: "6ade".into(), name: "vulu resmi".into(), ..Default::default() },
            SharedPack { id: "77".into(), name: "Başka".into(), ..Default::default() },
        ];
        assert_eq!(find(&packs, "6ade").unwrap().id, "6ade");
        assert_eq!(find(&packs, "VULU RESMI").unwrap().id, "6ade");
        assert_eq!(find(&packs, "vulu-resmi").unwrap().id, "6ade");
        assert!(find(&packs, "yok").is_none());
    }
}
