//! Mod yükleyiciler. Fabric/Quilt: meta sunucusundaki profil JSON'u `versions/<id>/<id>.json` olarak yazılır, gerisi
//! `inheritsFrom` ile vanilla yolundan gelir. Forge/NeoForge: `forge` modülü (kurucu + processor'lar).

use std::path::Path;

use serde::Deserialize;
use vulu_net::Net;

use crate::error::{Error, Result, io};

pub const FABRIC_META: &str = "https://meta.fabricmc.net/v2";
pub const QUILT_META: &str = "https://meta.quiltmc.org/v3";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Loader {
    Vanilla,
    Fabric,
    Quilt,
    Forge,
    NeoForge,
}

impl Loader {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s.to_ascii_lowercase().as_str() {
            "vanilla" => Self::Vanilla,
            "fabric" => Self::Fabric,
            "quilt" => Self::Quilt,
            "forge" => Self::Forge,
            "neoforge" => Self::NeoForge,
            _ => return None,
        })
    }

    fn meta(self) -> Option<&'static str> {
        match self {
            Self::Fabric => Some(FABRIC_META),
            Self::Quilt => Some(QUILT_META),
            _ => None,
        }
    }
}

/// Kurulan profilin sürüm kimliği (CmlLib `FabricInstaller.GetVersionName` / `QuiltInstaller.GetVersionName` ile aynı).
pub fn version_id(loader: Loader, mc: &str, loader_version: &str) -> String {
    match loader {
        Loader::Vanilla => mc.to_string(),
        Loader::Fabric => format!("fabric-loader-{loader_version}-{mc}"),
        Loader::Quilt => format!("quilt-loader-{loader_version}-{mc}"),
        Loader::Forge => crate::forge::version_id(crate::forge::Flavor::Forge, mc, loader_version),
        Loader::NeoForge => crate::forge::version_id(crate::forge::Flavor::NeoForge, mc, loader_version),
    }
}

pub fn profile_url(loader: Loader, mc: &str, loader_version: &str) -> Option<String> {
    Some(format!("{}/versions/loader/{}/{loader_version}/profile/json", loader.meta()?, mc.replace(' ', "%20")))
}

#[derive(Deserialize)]
struct LoaderEntry {
    loader: LoaderInfo,
}

#[derive(Deserialize)]
struct LoaderInfo {
    version: String,
    #[serde(default)]
    stable: Option<bool>,
}

/// Kurulu profil okunabiliyor ve kimliği doğru mu (yarım yazılmış dosya yeniden indirilir).
fn profile_ok(path: &Path, id: &str) -> bool {
    std::fs::read_to_string(path).ok().and_then(|t| crate::Version::from_json(&t).ok()).is_some_and(|v| v.id == id)
}

/// Bu MC sürümü için en yeni kararlı yükleyici (Fabric: `stable`, Quilt: sürüm adında `-` yok).
pub async fn latest_stable(net: &Net, loader: Loader, mc: &str) -> Result<String> {
    let meta = loader.meta().ok_or_else(|| Error::Other(format!("{loader:?}: liste yok")))?;
    let list: Vec<LoaderEntry> = net.get_json(&format!("{meta}/versions/loader/{mc}")).await?;
    pick_latest_stable(list.into_iter().map(|e| e.loader).collect())
        .ok_or_else(|| Error::Other(format!("{mc} için kararlı {loader:?} sürümü yok")))
}

/// Kararlı olanlar arasından en yüksek sürüm (Fabric: `stable` bayrağı; Quilt: adında `-` olmayan). Liste sırasına güvenilmez.
fn pick_latest_stable(list: Vec<LoaderInfo>) -> Option<String> {
    fn key(v: &str) -> Vec<u64> {
        v.split(['.', '+']).map(|p| p.parse().unwrap_or(0)).collect()
    }
    list.into_iter()
        .filter(|l| l.stable.unwrap_or(!l.version.contains('-')))
        .max_by(|a, b| key(&a.version).cmp(&key(&b.version)))
        .map(|l| l.version)
}

/// Kurucusu önce oyunun kendi dosyalarını ister mi (kurulu olmayan Forge/NeoForge). Onlar ayrı aşamada, yüzdesiyle iner.
pub fn needs_base(core: &Path, loader: Loader, mc: &str, loader_version: &str) -> bool {
    use crate::forge::{Flavor, installed};
    match loader {
        Loader::Forge => !installed(core, Flavor::Forge, mc, loader_version),
        Loader::NeoForge => !installed(core, Flavor::NeoForge, mc, loader_version),
        _ => false,
    }
}

/// Yükleyici profilini kurar (varsa ağa çıkmaz) ve başlatılacak sürüm kimliğini döner.
/// `java` yalnız Forge/NeoForge kurucusunun adımları için kullanılır.
#[allow(clippy::too_many_arguments)]
pub async fn install(
    net: &Net,
    core: &Path,
    loader: Loader,
    mc: &str,
    loader_version: &str,
    java: &Path,
    env: &crate::Env,
    existing: vulu_net::Existing,
    progress: &(dyn Fn(u64, u64) + Send + Sync),
) -> Result<String> {
    match loader {
        Loader::Vanilla => Ok(mc.to_string()),
        Loader::Fabric | Loader::Quilt => {
            let id = version_id(loader, mc, loader_version);
            let path = core.join("versions").join(&id).join(format!("{id}.json"));
            if profile_ok(&path, &id) {
                return Ok(id);
            }
            let url = profile_url(loader, mc, loader_version).expect("fabric/quilt meta");
            let bytes = net.get_bytes(&url).await?;
            let v = crate::Version::from_json(std::str::from_utf8(&bytes).unwrap_or_default())?;
            if v.id != id {
                return Err(Error::Other(format!("beklenmeyen profil kimliği: {} (beklenen {id})", v.id)));
            }
            let dir = path.parent().expect("sürüm klasörü");
            std::fs::create_dir_all(dir).map_err(|e| io(dir, e))?;
            // .part → yeniden adlandırma: yarıda kesilen yazma bozuk profil bırakmaz
            let tmp = path.with_extension("json.part");
            std::fs::write(&tmp, &bytes).map_err(|e| io(&tmp, e))?;
            vulu_net::place::rename(&tmp, &path).map_err(|e| io(&path, e))?;
            Ok(id)
        }
        Loader::Forge => crate::forge::install(net, core, crate::forge::Flavor::Forge, mc, loader_version, java, env, existing, progress).await,
        Loader::NeoForge => crate::forge::install(net, core, crate::forge::Flavor::NeoForge, mc, loader_version, java, env, existing, progress).await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_ids_match_cmllib() {
        assert_eq!(version_id(Loader::Fabric, "26.3", "0.20.1"), "fabric-loader-0.20.1-26.3");
        assert_eq!(version_id(Loader::Quilt, "1.21.4", "0.29.2"), "quilt-loader-0.29.2-1.21.4");
    }

    #[test]
    fn profile_urls() {
        assert_eq!(
            profile_url(Loader::Fabric, "26.3", "0.20.1").unwrap(),
            "https://meta.fabricmc.net/v2/versions/loader/26.3/0.20.1/profile/json"
        );
        assert_eq!(profile_url(Loader::Vanilla, "26.3", "x"), None);
    }

    #[test]
    fn latest_stable_picks_highest_version_not_first() {
        let list = |v: &[(&str, Option<bool>)]| -> Vec<LoaderInfo> {
            v.iter().map(|(s, st)| LoaderInfo { version: s.to_string(), stable: *st }).collect()
        };
        // Quilt: stable alanı yok, liste sıralı değil
        let q = list(&[("0.20.0-beta.9", None), ("0.24.0", None), ("0.29.2", None), ("0.29.10", None), ("0.30.0-beta.1", None)]);
        assert_eq!(pick_latest_stable(q).as_deref(), Some("0.29.10"));
        // Fabric: stable bayrağına uyulur
        let f = list(&[("0.21.0", Some(false)), ("0.20.1", Some(true)), ("0.20.0", Some(true))]);
        assert_eq!(pick_latest_stable(f).as_deref(), Some("0.20.1"));
    }

    #[test]
    fn truncated_profile_is_not_trusted() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("fabric-loader-0.20.1-26.3.json");
        assert!(!profile_ok(&p, "fabric-loader-0.20.1-26.3"));
        let full = std::fs::read_to_string(format!("{}/tests/fixtures/fabric-loader-0.20.1-26.3.json", env!("CARGO_MANIFEST_DIR"))).unwrap();
        std::fs::write(&p, &full[..full.len() / 2]).unwrap();
        assert!(!profile_ok(&p, "fabric-loader-0.20.1-26.3"));
        std::fs::write(&p, &full).unwrap();
        assert!(profile_ok(&p, "fabric-loader-0.20.1-26.3"));
    }

    #[test]
    fn parse_names() {
        assert_eq!(Loader::parse("NeoForge"), Some(Loader::NeoForge));
        assert_eq!(Loader::parse("rift"), None);
    }
}
