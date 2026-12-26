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

/// Kurulu paketle sunucudaki yeni sürümü arasındaki fark.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PackChanges {
    /// Yayınlayanın notları, yeniden eskiye (kurulu sürümden sonrakiler).
    pub notes: Vec<String>,
    /// Değişen Minecraft / yükleyici sürümü: (ad, eski, yeni).
    pub game: Vec<(String, String, String)>,
    pub added: Vec<String>,
    /// (ad, eski sürüm, yeni sürüm)
    pub updated: Vec<(String, String, String)>,
    pub removed: Vec<String>,
}

/// Güncelleme neyi değiştirecek. Modlar kurulu içerikle karşılaştırılır (`pack_apply::apply` gibi proje başına ilk kayıt),
/// notlar paketin `changelog` listesinden okunur; bozuk ya da eksik kayıtlar atlanır.
pub fn changes(meta: &crate::instances::InstanceMeta, pack: &SharedPack) -> PackChanges {
    let mut out = PackChanges::default();
    if meta.mc_version != pack.mc_version {
        out.game.push(("Minecraft".into(), meta.mc_version.clone(), pack.mc_version.clone()));
    }
    let (lv, pv) = (meta.loader_version.as_deref().unwrap_or_default(), pack.loader_version.as_deref().unwrap_or_default());
    if meta.loader != pack.loader {
        let full = |l: &str, v: &str| format!("{l} {v}").trim().to_string();
        out.game.push((String::new(), full(&meta.loader, lv), full(&pack.loader, pv)));
    } else if lv != pv {
        let mut name = pack.loader.clone();
        if let Some(first) = name.get_mut(0..1) {
            first.make_ascii_uppercase();
        }
        out.game.push((name, lv.into(), pv.into()));
    }
    let mut seen = std::collections::HashSet::new();
    for m in pack.mods.iter().filter(|m| seen.insert(m.project_id.as_str())) {
        match meta.content.iter().find(|c| c.from_pack && c.project_id == m.project_id) {
            None => out.added.push(m.title.clone()),
            Some(c) if c.version_id != m.version_id => {
                out.updated.push((m.title.clone(), c.version_number.clone(), m.version_number.clone()));
            }
            Some(_) => {}
        }
    }
    out.removed = meta.content.iter().filter(|c| c.from_pack && !seen.contains(c.project_id.as_str())).map(|c| c.title.clone()).collect();
    for l in [&mut out.added, &mut out.removed] {
        l.sort_by_key(|t| t.to_lowercase());
    }
    out.updated.sort_by_key(|u| u.0.to_lowercase());

    let mut notes: Vec<(u64, String)> = pack
        .extra
        .get("changelog")
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
        .filter_map(|c| Some((c.get("revision")?.as_u64()?, c.get("note")?.as_str()?.trim().to_string())))
        .filter(|(rev, note)| *rev > u64::from(meta.shared_pack_revision) && !note.is_empty())
        .collect();
    notes.sort_by_key(|n| std::cmp::Reverse(n.0));
    out.notes = notes.into_iter().map(|n| n.1).collect();
    out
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
    fn changes_compare_installed_content_and_collect_newer_notes() {
        use crate::instances::{InstalledContent, InstanceMeta};
        let c = |id: &str, v: &str, from_pack| InstalledContent {
            project_id: id.into(),
            version_id: v.into(),
            version_number: v.into(),
            title: id.to_uppercase(),
            from_pack,
            ..Default::default()
        };
        let meta = InstanceMeta {
            mc_version: "1.21.1".into(),
            loader: "fabric".into(),
            loader_version: Some("0.16".into()),
            shared_pack_revision: 3,
            content: vec![c("ayni", "1", true), c("yeni-surum", "1", true), c("giden", "1", true), c("kendi-modum", "1", false)],
            ..Default::default()
        };
        let pack: SharedPack = serde_json::from_str(
            r#"{"id":"p","mcVersion":"1.21.1","loader":"fabric","loaderVersion":"0.17","revision":5,
              "mods":[{"projectId":"ayni","versionId":"1","title":"A"},{"projectId":"yeni-surum","versionId":"2","versionNumber":"2","title":"B"},
                      {"projectId":"gelen","versionId":"1","title":"C"},{"projectId":"gelen","versionId":"9","title":"C tekrar"}],
              "changelog":[{"revision":3,"note":"eski"},{"revision":4,"note":" dört "},{"revision":5,"note":"beş"},{"revision":5,"note":""},{"note":"revizyonsuz"},7]}"#,
        )
        .unwrap();
        let got = changes(&meta, &pack);
        assert_eq!(got.notes, ["beş", "dört"]);
        assert_eq!(got.game, [("Fabric".to_string(), "0.16".to_string(), "0.17".to_string())]);
        let other = SharedPack { mc_version: "26.3".into(), loader: "neoforge".into(), loader_version: Some("5".into()), ..pack.clone() };
        let game = changes(&meta, &other).game;
        assert_eq!(game[0], ("Minecraft".to_string(), "1.21.1".to_string(), "26.3".to_string()));
        assert_eq!(game[1], (String::new(), "fabric 0.16".to_string(), "neoforge 5".to_string()));
        assert_eq!(got.added, ["C"]);
        assert_eq!(got.updated, [("B".to_string(), "1".to_string(), "2".to_string())]);
        assert_eq!(got.removed, ["GIDEN"], "kullanıcının kendi modu çıkarılmış sayılmaz");
        // changelog hiç yoksa ya da liste değilse
        let bare: SharedPack = serde_json::from_str(r#"{"id":"p","changelog":null}"#).unwrap();
        assert!(changes(&InstanceMeta::default(), &bare).notes.is_empty());
    }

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
