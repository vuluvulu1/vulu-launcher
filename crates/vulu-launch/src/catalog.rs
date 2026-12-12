//! Instance oluşturma ekranının sürüm listeleri (C# `LoaderCatalog`): Minecraft release sürümleri ve her yükleyici için
//! yükleyici sürümleri. Önerilen/kararlı olan başta durur.

use vulu_net::Net;

use crate::error::{Error, Result};
use crate::loader::Loader;

/// Listelerin okunduğu adresler; testlerde yerel sunucuya çevrilir.
#[derive(Debug, Clone)]
pub struct Sources {
    pub manifest: String,
    pub fabric_meta: String,
    pub quilt_meta: String,
    pub forge_metadata: String,
    pub forge_promos: String,
    pub neoforge_metadata: String,
    /// NeoForge 1.20.1: `net.neoforged:forge` altında yayımlandı.
    pub legacy_neoforge_metadata: String,
}

impl Default for Sources {
    fn default() -> Self {
        Self {
            manifest: crate::manifest::MANIFEST_URL.into(),
            fabric_meta: crate::loader::FABRIC_META.into(),
            quilt_meta: crate::loader::QUILT_META.into(),
            forge_metadata: "https://maven.minecraftforge.net/net/minecraftforge/forge/maven-metadata.xml".into(),
            forge_promos: "https://files.minecraftforge.net/net/minecraftforge/forge/promotions_slim.json".into(),
            neoforge_metadata: "https://maven.neoforged.net/releases/net/neoforged/neoforge/maven-metadata.xml".into(),
            legacy_neoforge_metadata: "https://maven.neoforged.net/releases/net/neoforged/forge/maven-metadata.xml".into(),
        }
    }
}

/// Launcher'ın çalıştırabildiği sürüm: 1.13 ve sonrası ya da yeni yıl şeması (26.x). Eski biçimler `LegacyUnsupported`.
pub fn supported_mc(v: &str) -> bool {
    let mut parts = v.split('.');
    let (Some(a), Some(b)) = (parts.next(), parts.next()) else { return false };
    let (Ok(a), Ok(b)) = (a.parse::<u32>(), b.parse::<u32>()) else { return false };
    a > 1 || (a == 1 && b >= 13)
}

/// Yayınlanmış (release) ve çalıştırılabilir Minecraft sürümleri, yeniden eskiye.
pub async fn minecraft_versions(net: &Net) -> Result<Vec<String>> {
    minecraft_versions_from(net, &Sources::default()).await
}

/// Bu Minecraft sürümü için yükleyici sürümleri; ilk sıradaki önerilendir. Vanilla: boş liste.
pub async fn loader_versions(net: &Net, loader: Loader, mc: &str) -> Result<Vec<String>> {
    loader_versions_from(net, &Sources::default(), loader, mc).await
}

pub async fn minecraft_versions_from(net: &Net, src: &Sources) -> Result<Vec<String>> {
    let m: crate::manifest::VersionManifest = net.get_json(&src.manifest).await?;
    let mut rel: Vec<_> = m.versions.into_iter().filter(|v| v.kind == "release").collect();
    // Yayın zamanları aynı biçimde (ISO 8601, +00:00) olduğundan metin sırası zaman sırasıdır
    rel.retain(|v| supported_mc(&v.id));
    rel.sort_by(|a, b| b.release_time.cmp(&a.release_time));
    Ok(dedup(rel.into_iter().map(|v| v.id).collect()))
}

pub async fn loader_versions_from(net: &Net, src: &Sources, loader: Loader, mc: &str) -> Result<Vec<String>> {
    let mc = mc.trim();
    if mc.is_empty() {
        return Err(Error::Other("Minecraft sürümü seçilmedi.".into()));
    }
    if !supported_mc(mc) {
        return Ok(Vec::new());
    }
    match loader {
        Loader::Vanilla => Ok(Vec::new()),
        Loader::Fabric => {
            let list: Vec<Entry> = net.get_json(&format!("{}/versions/loader/{mc}", src.fabric_meta)).await?;
            // Kararlılar önde (sıra korunur), sonra kararsızlar
            let (stable, rest): (Vec<_>, Vec<_>) = list.into_iter().map(|e| e.loader).partition(|l| l.stable.unwrap_or(false));
            Ok(dedup(stable.into_iter().chain(rest).map(|l| l.version).collect()))
        }
        Loader::Quilt => {
            let list: Vec<Entry> = net.get_json(&format!("{}/versions/loader/{mc}", src.quilt_meta)).await?;
            let mut v: Vec<String> = list.into_iter().map(|e| e.loader.version).collect();
            v.sort_by_key(|a| std::cmp::Reverse(version_key(a)));
            Ok(stable_first(v))
        }
        Loader::Forge => {
            let all = maven_versions(net, &src.forge_metadata).await?;
            let mut v = strip_prefix_plain(&all, &format!("{mc}-"));
            v.sort_by_key(|a| std::cmp::Reverse(version_key(a)));
            // Önerilen ve en yeni (promotions) en başa; liste alınamazsa sıra kalır
            if let Ok(p) = net.get_json::<Promos>(&src.forge_promos).await {
                let top: Vec<&String> =
                    [format!("{mc}-recommended"), format!("{mc}-latest")].iter().filter_map(|k| p.promos.get(k)).collect();
                let mut front: Vec<String> = Vec::new();
                for t in top {
                    if v.contains(t) && !front.contains(t) {
                        front.push(t.clone());
                    }
                }
                v.retain(|x| !front.contains(x));
                front.extend(v);
                v = front;
            }
            Ok(dedup(v))
        }
        Loader::NeoForge if mc == "1.20.1" => {
            let all = maven_versions(net, &src.legacy_neoforge_metadata).await?;
            let mut v = strip_prefix_plain(&all, &format!("{mc}-"));
            v.sort_by_key(|a| std::cmp::Reverse(version_key(a)));
            Ok(dedup(v))
        }
        Loader::NeoForge => {
            let all = maven_versions(net, &src.neoforge_metadata).await?;
            let prefix = neoforge_prefix(mc);
            let mut v: Vec<String> = all.into_iter().filter(|x| x.starts_with(&prefix)).collect();
            v.sort_by_key(|a| std::cmp::Reverse(version_key(a)));
            Ok(stable_first(v))
        }
    }
}

#[derive(serde::Deserialize)]
struct Entry {
    loader: Info,
}

#[derive(serde::Deserialize)]
struct Info {
    version: String,
    #[serde(default)]
    stable: Option<bool>,
}

#[derive(serde::Deserialize)]
struct Promos {
    #[serde(default)]
    promos: std::collections::HashMap<String, String>,
}

fn dedup(v: Vec<String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    v.into_iter().filter(|x| seen.insert(x.clone())).collect()
}

/// Adında `-` (beta, rc) olmayanlar önde; sıra korunur.
fn stable_first(v: Vec<String>) -> Vec<String> {
    let (stable, rest): (Vec<_>, Vec<_>) = dedup(v).into_iter().partition(|x| !x.contains('-'));
    stable.into_iter().chain(rest).collect()
}

/// NeoForge sürümleri Minecraft'ın `1.` sonrasını izler: 1.21.1 → `21.1.`, 1.21 → `21.0.`.
fn neoforge_prefix(mc: &str) -> String {
    let rest = mc.strip_prefix("1.").unwrap_or(mc);
    let parts: Vec<&str> = rest.split('.').collect();
    match parts.as_slice() {
        [major] => format!("{major}.0."),
        [major, minor, ..] => format!("{major}.{minor}."),
        [] => String::new(),
    }
}

/// `1.20.1-47.2.0` gibi girdilerden `önek` ile başlayanın kalanı; kalanda başka ek (`-`) ya da sayısal olmayan parça varsa atılır.
fn strip_prefix_plain(all: &[String], prefix: &str) -> Vec<String> {
    all.iter()
        .filter_map(|v| v.strip_prefix(prefix))
        .filter(|r| !r.is_empty() && r.split('.').all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())))
        .map(str::to_string)
        .collect()
}

/// Sayısal karşılaştırma anahtarı (`21.1.172` > `21.1.5`; `-beta` eki sayılmaz).
fn version_key(v: &str) -> Vec<u64> {
    v.split('-').next().unwrap_or(v).split('.').map(|p| p.parse().unwrap_or(0)).collect()
}

/// Maven `maven-metadata.xml` içindeki `<version>` değerleri.
async fn maven_versions(net: &Net, url: &str) -> Result<Vec<String>> {
    let bytes = net.get_bytes(url).await?;
    let xml = String::from_utf8_lossy(&bytes);
    let mut out = Vec::new();
    let mut rest: &str = &xml;
    while let Some(i) = rest.find("<version>") {
        let after = &rest[i + "<version>".len()..];
        let Some(j) = after.find("</version>") else { break };
        out.push(after[..j].trim().to_string());
        rest = &after[j..];
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use vulu_net::testsrv::{Reply, Server, serve};

    async fn srv() -> (Server, Sources) {
        let s = serve(|_, path| match path {
            "/manifest" => Reply::json(
                r#"{"latest":{"release":"1.21.1","snapshot":"x"},"versions":[
                {"id":"24w01a","type":"snapshot","url":"u","sha1":"s","releaseTime":"2024-01-03T00:00:00+00:00"},
                {"id":"1.20.1","type":"release","url":"u","sha1":"s","releaseTime":"2023-06-12T00:00:00+00:00"},
                {"id":"1.21.1","type":"release","url":"u","sha1":"s","releaseTime":"2024-08-08T00:00:00+00:00"},
                {"id":"1.12.2","type":"release","url":"u","sha1":"s","releaseTime":"2017-09-18T00:00:00+00:00"},
                {"id":"1.8.9","type":"release","url":"u","sha1":"s","releaseTime":"2015-12-09T00:00:00+00:00"},
                {"id":"1.13","type":"release","url":"u","sha1":"s","releaseTime":"2018-07-18T00:00:00+00:00"},
                {"id":"26.3","type":"release","url":"u","sha1":"s","releaseTime":"2026-06-01T00:00:00+00:00"},
                {"id":"b1.7.3","type":"old_beta","url":"u","sha1":"s","releaseTime":"2011-07-01T00:00:00+00:00"},
                {"id":"1.21","type":"release","url":"u","sha1":"s","releaseTime":"2024-06-13T00:00:00+00:00"}]}"#,
            ),
            "/fabric/versions/loader/1.21.1" => Reply::json(
                r#"[{"loader":{"version":"0.17.0-beta.1","stable":false}},{"loader":{"version":"0.16.9","stable":true}},
                {"loader":{"version":"0.16.5","stable":true}},{"loader":{"version":"0.16.9","stable":true}}]"#,
            ),
            "/quilt/versions/loader/1.21.1" => Reply::json(
                r#"[{"loader":{"version":"0.30.0-beta.2"}},{"loader":{"version":"0.29.2"}},{"loader":{"version":"0.29.1"}}]"#,
            ),
            "/forge/meta.xml" => Reply::html(
                "<metadata><versioning><versions><version>1.20.1-47.1.0</version><version>1.20.1-47.2.0</version>\
                 <version>1.20.1-47.10.1</version><version>1.21.1-52.0.1</version><version>1.20.10-1.0</version>\
                 <version>1.20.1-47.0.1-1.20.1</version></versions></versioning></metadata>",
            ),
            "/forge/promos.json" => Reply::json(r#"{"promos":{"1.20.1-recommended":"47.2.0","1.20.1-latest":"47.10.1"}}"#),
            "/neo/meta.xml" => Reply::html(
                "<metadata><versioning><versions><version>20.4.1</version><version>21.1.5</version><version>21.1.172</version>\
                 <version>21.1.200-beta</version><version>21.0.9</version><version>21.10.1</version></versions></versioning></metadata>",
            ),
            "/legacy/meta.xml" => Reply::html(
                "<metadata><versioning><versions><version>1.20.1-47.1.5</version><version>1.20.1-47.1.106</version>\
                 <version>1.20.1-47.1.20</version><version>1.20.2-48.0.1</version><version>1.20.1-bozuk</version></versions></versioning></metadata>",
            ),
            _ => Reply::status(404, r#"{"error":"yok"}"#),
        })
        .await;
        let b = format!("http://127.0.0.1:{}", s.port);
        let src = Sources {
            manifest: format!("{b}/manifest"),
            fabric_meta: format!("{b}/fabric"),
            quilt_meta: format!("{b}/quilt"),
            forge_metadata: format!("{b}/forge/meta.xml"),
            forge_promos: format!("{b}/forge/promos.json"),
            neoforge_metadata: format!("{b}/neo/meta.xml"),
            legacy_neoforge_metadata: format!("{b}/legacy/meta.xml"),
        };
        (s, src)
    }

    #[tokio::test]
    async fn minecraft_versions_are_releases_newest_first() {
        let (_s, src) = srv().await;
        let v = minecraft_versions_from(&Net::new().unwrap(), &src).await.unwrap();
        assert_eq!(v, ["26.3", "1.21.1", "1.21", "1.20.1", "1.13"], "1.13 öncesi çalıştırılamaz");
    }

    #[tokio::test]
    async fn fabric_lists_stable_first_without_duplicates() {
        let (s, src) = srv().await;
        let v = loader_versions_from(&Net::new().unwrap(), &src, Loader::Fabric, "1.21.1").await.unwrap();
        assert_eq!(v, ["0.16.9", "0.16.5", "0.17.0-beta.1"]);
        assert_eq!(s.seen.lock().unwrap()[0].path, "/fabric/versions/loader/1.21.1");
    }

    #[tokio::test]
    async fn quilt_lists_non_beta_first() {
        let (s, src) = srv().await;
        let v = loader_versions_from(&Net::new().unwrap(), &src, Loader::Quilt, "1.21.1").await.unwrap();
        assert_eq!(v, ["0.29.2", "0.29.1", "0.30.0-beta.2"]);
        assert_eq!(s.seen.lock().unwrap()[0].path, "/quilt/versions/loader/1.21.1");
    }

    #[tokio::test]
    async fn forge_puts_recommended_then_latest_first_then_newest() {
        let (_s, src) = srv().await;
        let v = loader_versions_from(&Net::new().unwrap(), &src, Loader::Forge, "1.20.1").await.unwrap();
        assert_eq!(v, ["47.2.0", "47.10.1", "47.1.0"], "yalnız 1.20.1 önekli, sürüm eki olanlar ve 1.20.10 dışarıda");
        // Öneri listesi alınamazsa yine sürümler gelir
        let mut broken = src.clone();
        broken.forge_promos = format!("{}/yok", src.forge_promos);
        let v = loader_versions_from(&Net::new().unwrap(), &broken, Loader::Forge, "1.20.1").await.unwrap();
        assert_eq!(v, ["47.10.1", "47.2.0", "47.1.0"]);
    }

    #[tokio::test]
    async fn neoforge_uses_minor_patch_prefix_and_stable_first() {
        let (_s, src) = srv().await;
        let n = Net::new().unwrap();
        let v = loader_versions_from(&n, &src, Loader::NeoForge, "1.21.1").await.unwrap();
        assert_eq!(v, ["21.1.172", "21.1.5", "21.1.200-beta"]);
        let v = loader_versions_from(&n, &src, Loader::NeoForge, "1.21").await.unwrap();
        assert_eq!(v, ["21.0.9"], "1.21 → 21.0.x");
        let v = loader_versions_from(&n, &src, Loader::NeoForge, "1.20.4").await.unwrap();
        assert_eq!(v, ["20.4.1"]);
    }

    #[tokio::test]
    async fn neoforge_1_20_1_comes_from_the_legacy_forge_artifact() {
        let (s, src) = srv().await;
        let v = loader_versions_from(&Net::new().unwrap(), &src, Loader::NeoForge, "1.20.1").await.unwrap();
        assert_eq!(v, ["47.1.106", "47.1.20", "47.1.5"], "sayısal olmayanlar ve başka MC sürümleri dışarıda, sayısal sıra");
        assert_eq!(s.seen.lock().unwrap()[0].path, "/legacy/meta.xml");
    }

    #[test]
    fn supported_versions() {
        for ok in ["1.13", "1.13.2", "1.21.1", "26.3", "26.1.2"] {
            assert!(supported_mc(ok), "{ok}");
        }
        for bad in ["1.12.2", "1.8.9", "1.7.10", "1.0", "", "abc", "1."] {
            assert!(!supported_mc(bad), "{bad}");
        }
    }

    #[tokio::test]
    async fn unsupported_versions_have_no_loader_versions_and_no_request() {
        let (s, src) = srv().await;
        let n = Net::new().unwrap();
        for l in [Loader::Fabric, Loader::Forge, Loader::NeoForge, Loader::Quilt] {
            assert!(loader_versions_from(&n, &src, l, "1.12.2").await.unwrap().is_empty(), "{l:?}");
        }
        assert_eq!(s.hits(), 0);
    }

    #[tokio::test]
    async fn vanilla_has_no_loader_versions_and_no_request() {
        let (s, src) = srv().await;
        let v = loader_versions_from(&Net::new().unwrap(), &src, Loader::Vanilla, "1.21.1").await.unwrap();
        assert!(v.is_empty());
        assert_eq!(s.hits(), 0);
    }

    #[tokio::test]
    async fn network_failure_is_an_error_not_an_empty_list() {
        let (_s, mut src) = srv().await;
        src.manifest = "http://127.0.0.1:1/manifest".into();
        assert!(minecraft_versions_from(&Net::new().unwrap(), &src).await.is_err());
        src.fabric_meta = "http://127.0.0.1:1/fabric".into();
        assert!(loader_versions_from(&Net::new().unwrap(), &src, Loader::Fabric, "1.21.1").await.is_err());
        src.forge_metadata = "http://127.0.0.1:1/x".into();
        assert!(loader_versions_from(&Net::new().unwrap(), &src, Loader::Forge, "1.20.1").await.is_err());
    }
}
