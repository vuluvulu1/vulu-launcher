//! CurseForge istemcisi (C# `CurseForgeService`): arama, modpack ayrıntısı, dosya listeleri. API anahtarı launcher'da
//! yok; bütün istekler vulu-api'nin `/curseforge/*` vekilinden (oturum gerekir) geçer.

use serde::Deserialize;
use vulu_net::Net;

use crate::{Error, Result};

/// CurseForge'da modpack sınıfı.
pub const MODPACK_CLASS: u32 = 4471;
/// Arama sayfası boyu (C# `PageSize`).
pub const PAGE_SIZE: u32 = 20;
/// İlişki türü: zorunlu bağımlılık.
pub const RELATION_REQUIRED: u32 = 3;

/// Arama sıralaması (C# `SortField`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Sort {
    /// Varsayılan: popülerlik (CurseForge sıralamasız aramada anlamsız sıra veriyor).
    #[default]
    Auto,
    /// Sıralama alanı verilmez (CurseForge'un kendi alaka sırası).
    Relevance,
    Downloads,
    Follows,
    Newest,
    Updated,
}

impl Sort {
    /// CurseForge `sortField` kodu; alaka sırasında yok.
    pub fn field(self) -> Option<u32> {
        match self {
            Sort::Auto | Sort::Follows => Some(2),
            Sort::Relevance => None,
            Sort::Downloads => Some(6),
            Sort::Newest => Some(11),
            Sort::Updated => Some(3),
        }
    }

    /// Arayüz adı → sıralama (bilinmeyen: varsayılan).
    pub fn from_name(name: &str) -> Self {
        match name {
            "relevance" => Sort::Relevance,
            "downloads" => Sort::Downloads,
            "follows" => Sort::Follows,
            "newest" => Sort::Newest,
            "updated" => Sort::Updated,
            _ => Sort::Auto,
        }
    }
}

/// Mod yükleyici → CurseForge `modLoaderType`.
pub fn loader_type(loader: &str) -> Option<u32> {
    match loader {
        "forge" => Some(1),
        "fabric" => Some(4),
        "quilt" => Some(5),
        "neoforge" => Some(6),
        _ => None,
    }
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CfLogo {
    #[serde(default)]
    pub thumbnail_url: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
}

/// Proje sayfasındaki ekran görüntüsü.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct CfScreenshot {
    #[serde(default)]
    pub url: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct CfAuthor {
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct CfCategory {
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CfFileIndex {
    #[serde(default)]
    pub game_version: String,
    #[serde(default)]
    pub mod_loader: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CfLinks {
    #[serde(default)]
    pub website_url: Option<String>,
}

/// CurseForge projesi.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CfMod {
    #[serde(default)]
    pub id: u32,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub slug: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub download_count: u64,
    #[serde(default)]
    pub thumbs_up_count: u64,
    #[serde(default)]
    pub class_id: u32,
    #[serde(default)]
    pub categories: Vec<CfCategory>,
    #[serde(default)]
    pub authors: Vec<CfAuthor>,
    #[serde(default)]
    pub logo: Option<CfLogo>,
    #[serde(default)]
    pub screenshots: Vec<CfScreenshot>,
    #[serde(default)]
    pub date_modified: Option<String>,
    #[serde(default)]
    pub latest_files_indexes: Vec<CfFileIndex>,
    #[serde(default)]
    pub links: Option<CfLinks>,
    /// `false`: yapımcı başka uygulamalardan indirmeye izin vermiyor.
    #[serde(default)]
    pub allow_mod_distribution: Option<bool>,
    #[serde(default)]
    pub main_file_id: u32,
}

impl CfMod {
    pub fn icon(&self) -> Option<String> {
        self.logo.as_ref().and_then(|l| l.thumbnail_url.clone().or_else(|| l.url.clone())).filter(|u| !u.is_empty())
    }

    /// CurseForge proje sayfası (C# `PageUrl`).
    pub fn page_url(&self) -> String {
        if let Some(u) = self.links.as_ref().and_then(|l| l.website_url.as_deref()).filter(|u| !u.is_empty()) {
            return u.trim_end_matches('/').to_string();
        }
        let class = match self.class_id {
            12 => "texture-packs",
            6552 => "shaders",
            4471 => "modpacks",
            _ => "mc-mods",
        };
        format!("https://www.curseforge.com/minecraft/{class}/{}", self.slug)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct CfHash {
    #[serde(default)]
    pub value: String,
    #[serde(default)]
    pub algo: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CfDependency {
    #[serde(default)]
    pub mod_id: u32,
    #[serde(default)]
    pub relation_type: u32,
}

/// CurseForge dosyası.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CfFile {
    #[serde(default)]
    pub id: u32,
    #[serde(default)]
    pub mod_id: u32,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub file_name: String,
    #[serde(default)]
    pub file_length: u64,
    /// Yapımcı indirmeye izin vermiyorsa boş.
    #[serde(default)]
    pub download_url: Option<String>,
    #[serde(default)]
    pub hashes: Vec<CfHash>,
    /// 1 release, 2 beta, 3 alpha.
    #[serde(default)]
    pub release_type: u32,
    #[serde(default)]
    pub game_versions: Vec<String>,
    #[serde(default)]
    pub dependencies: Vec<CfDependency>,
    #[serde(default)]
    pub file_date: String,
    #[serde(default = "yes")]
    pub is_available: bool,
    /// CurseForge parmak izi (MurmurHash2); parmak izi aramasında sha1'i olmayan kaydı eşlemek için.
    #[serde(default)]
    pub file_fingerprint: u32,
}

fn yes() -> bool {
    true
}

impl CfFile {
    /// Elle indirilmesi gereken (CurseForge indirme adresi vermiyor) dosya mı.
    pub fn manual_only(&self) -> bool {
        self.download_url.as_deref().is_none_or(str::is_empty)
    }

    pub fn sha1(&self) -> Option<String> {
        self.hashes.iter().find(|h| h.algo == 1).map(|h| h.value.to_ascii_lowercase()).filter(|v| !v.is_empty())
    }
}

#[derive(Deserialize)]
struct Pagination {
    #[serde(default, rename = "totalCount")]
    total_count: u32,
}

#[derive(Deserialize)]
struct Resp<T> {
    data: Option<T>,
    #[serde(default)]
    pagination: Option<Pagination>,
}

/// Adres parçası için yüzde kodlaması (yalnız korunmamış karakterler açık kalır).
pub(crate) fn enc(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Ağ hatasını kullanıcıya gösterilecek hâle getirir: oturum yoksa açık metin.
fn api_err(e: vulu_net::Error) -> Error {
    match e {
        vulu_net::Error::Api { status: 401, .. } => {
            Error::Invalid("CurseForge için oturum gerekli; çıkış yapıp yeniden giriş yap.".into())
        }
        other => other.into(),
    }
}

async fn get<T: serde::de::DeserializeOwned>(net: &Net, path: &str) -> Result<Resp<T>> {
    net.api_get(path).await.map_err(api_err)
}

async fn post<T: serde::de::DeserializeOwned>(net: &Net, path: &str, body: serde_json::Value) -> Result<Resp<T>> {
    net.api_post(path, &body).await.map_err(api_err)
}

/// CurseForge sınıfları: mod, kaynak paketi, shader (C# `CurseForgeService`).
pub const MOD_CLASS: u32 = 6;
pub const RESOURCE_PACK_CLASS: u32 = 12;
pub const SHADER_CLASS: u32 = 6552;

/// Verilen sınıfta arar (modpack, mod, kaynak paketi, shader): ad, Minecraft sürümü, yükleyici, sıralama; sayfa
/// `offset`'ten. Yükleyici yalnız mod ve modpack aramasında anlamlıdır. (sonuçlar, toplam)
pub async fn search(
    net: &Net,
    class_id: u32,
    query: &str,
    mc_version: Option<&str>,
    loader: Option<&str>,
    sort: Sort,
    offset: u32,
) -> Result<(Vec<CfMod>, u32)> {
    let mut q = vec![format!("classId={class_id}"), format!("index={offset}"), format!("pageSize={PAGE_SIZE}")];
    if !query.trim().is_empty() {
        q.push(format!("searchFilter={}", enc(query.trim())));
    }
    if let Some(v) = mc_version.map(str::trim).filter(|v| !v.is_empty()) {
        q.push(format!("gameVersion={}", enc(v)));
    }
    if let Some(t) = loader.and_then(loader_type) {
        q.push(format!("modLoaderType={t}"));
    }
    if let Some(f) = sort.field() {
        q.push(format!("sortField={f}&sortOrder=desc"));
    }
    let r: Resp<Vec<CfMod>> = get(net, &format!("/curseforge/search?{}", q.join("&"))).await?;
    Ok((r.data.unwrap_or_default(), r.pagination.map_or(0, |p| p.total_count)))
}

/// Projenin kendisi; modpack sınıfında değilse hata.
pub async fn modpack(net: &Net, id: u32) -> Result<CfMod> {
    let r: Resp<CfMod> = get(net, &format!("/curseforge/mods/{id}")).await?;
    let m = r.data.ok_or_else(|| Error::Invalid("CurseForge projesi bulunamadı.".into()))?;
    if m.class_id != MODPACK_CLASS {
        return Err(Error::Invalid(format!("{} bir modpack değil.", m.name)));
    }
    Ok(m)
}

/// Projenin açıklaması (HTML).
pub async fn description(net: &Net, id: u32) -> Result<String> {
    let r: Resp<String> = get(net, &format!("/curseforge/mods/{id}/description")).await?;
    Ok(r.data.unwrap_or_default())
}

/// Projenin dosyaları, en yeniden eskiye; kaldırılmışlar çıkar.
pub async fn files(net: &Net, id: u32) -> Result<Vec<CfFile>> {
    let r: Resp<Vec<CfFile>> = get(net, &format!("/curseforge/mods/{id}/files?pageSize=50")).await?;
    let mut v: Vec<CfFile> = r.data.unwrap_or_default().into_iter().filter(|f| f.is_available).collect();
    v.sort_by(|a, b| b.file_date.cmp(&a.file_date));
    Ok(v)
}

/// Instance'a uyan dosyalar, en yeniden eskiye (C# `CompatibleFilesAsync`): sürüm ve (modlarda) yükleyiciye göre;
/// Quilt'te dosya yoksa Fabric dosyaları da uyar. Mod olmayanlar (kaynak paketi, shader) yalnız sürüme göre.
pub async fn compatible_files(net: &Net, id: u32, mc_version: &str, loader: &str, is_mod: bool) -> Result<Vec<CfFile>> {
    if !is_mod {
        return files_for(net, id, Some(mc_version), None).await;
    }
    let found = files_for(net, id, Some(mc_version), Some(loader)).await?;
    if found.is_empty() && loader == "quilt" {
        return files_for(net, id, Some(mc_version), Some("fabric")).await;
    }
    Ok(found)
}

async fn files_for(net: &Net, id: u32, mc_version: Option<&str>, loader: Option<&str>) -> Result<Vec<CfFile>> {
    let mut q = vec!["pageSize=50".to_string()];
    if let Some(v) = mc_version.map(str::trim).filter(|v| !v.is_empty()) {
        q.push(format!("gameVersion={}", enc(v)));
    }
    if let Some(t) = loader.and_then(loader_type) {
        q.push(format!("modLoaderType={t}"));
    }
    let r: Resp<Vec<CfFile>> = get(net, &format!("/curseforge/mods/{id}/files?{}", q.join("&"))).await?;
    let mut v: Vec<CfFile> = r.data.unwrap_or_default().into_iter().filter(|f| f.is_available).collect();
    v.sort_by(|a, b| b.file_date.cmp(&a.file_date));
    Ok(v)
}

/// Kimliklerle dosyalar (1000'lik parçalarla).
pub async fn files_by_ids(net: &Net, ids: &[u32]) -> Result<Vec<CfFile>> {
    let mut out = Vec::new();
    for chunk in unique(ids).chunks(1000) {
        let r: Resp<Vec<CfFile>> = post(net, "/curseforge/files", serde_json::json!({ "fileIds": chunk })).await?;
        out.extend(r.data.unwrap_or_default());
    }
    Ok(out)
}

/// Kimliklerle projeler (1000'lik parçalarla).
pub async fn mods_by_ids(net: &Net, ids: &[u32]) -> Result<Vec<CfMod>> {
    let mut out = Vec::new();
    for chunk in unique(ids).chunks(1000) {
        let r: Resp<Vec<CfMod>> = post(net, "/curseforge/mods", serde_json::json!({ "modIds": chunk })).await?;
        out.extend(r.data.unwrap_or_default());
    }
    Ok(out)
}

/// CurseForge parmak izi (C# `FileHashes.CurseForgeFingerprint`): 9, 10, 13 ve 32 baytları atılır, kalan MurmurHash2
/// (tohum 1) ile özetlenir. Uzunluk özetin başında gerektiği için dosya iki kez okunur.
pub fn fingerprint_file(path: &std::path::Path) -> std::io::Result<u32> {
    use std::io::Read;
    fn each(path: &std::path::Path, mut f: impl FnMut(u8)) -> std::io::Result<()> {
        let mut file = std::fs::File::open(path)?;
        let mut buf = vec![0u8; 1 << 16];
        loop {
            let n = file.read(&mut buf)?;
            if n == 0 {
                return Ok(());
            }
            buf[..n].iter().copied().filter(|b| !matches!(b, 9 | 10 | 13 | 32)).for_each(&mut f);
        }
    }
    let mut len: u32 = 0;
    each(path, |_| len = len.wrapping_add(1))?;
    let mut m = Murmur::new(len);
    each(path, |b| m.push(b))?;
    Ok(m.finish())
}

/// Bellekteki baytların parmak izi.
pub fn fingerprint(bytes: &[u8]) -> u32 {
    let kept = || bytes.iter().copied().filter(|b| !matches!(b, 9 | 10 | 13 | 32));
    let mut m = Murmur::new(kept().count() as u32);
    kept().for_each(|b| m.push(b));
    m.finish()
}

struct Murmur {
    h: u32,
    word: u32,
    shift: u32,
}

impl Murmur {
    const M: u32 = 0x5bd1_e995;

    fn new(len: u32) -> Self {
        Self { h: 1 ^ len, word: 0, shift: 0 }
    }

    fn push(&mut self, b: u8) {
        self.word |= u32::from(b) << self.shift;
        self.shift += 8;
        if self.shift == 32 {
            let mut k = self.word.wrapping_mul(Self::M);
            k ^= k >> 24;
            k = k.wrapping_mul(Self::M);
            self.h = self.h.wrapping_mul(Self::M) ^ k;
            self.word = 0;
            self.shift = 0;
        }
    }

    fn finish(mut self) -> u32 {
        if self.shift > 0 {
            self.h ^= self.word;
            self.h = self.h.wrapping_mul(Self::M);
        }
        self.h ^= self.h >> 13;
        self.h = self.h.wrapping_mul(Self::M);
        self.h ^ (self.h >> 15)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FingerprintMatches {
    #[serde(default)]
    exact_matches: Vec<FingerprintMatch>,
}

#[derive(Deserialize)]
struct FingerprintMatch {
    file: Option<CfFile>,
}

/// Parmak izleri tam tutan CurseForge dosyaları (1000'lik parçalarla).
pub async fn match_fingerprints(net: &Net, fingerprints: &[u32]) -> Result<Vec<CfFile>> {
    let mut out = Vec::new();
    for chunk in unique(fingerprints).chunks(1000) {
        let r: Resp<FingerprintMatches> = post(net, "/curseforge/fingerprints", serde_json::json!({ "fingerprints": chunk })).await?;
        out.extend(r.data.map(|d| d.exact_matches).unwrap_or_default().into_iter().filter_map(|m| m.file));
    }
    Ok(out)
}

fn unique(ids: &[u32]) -> Vec<u32> {
    let mut seen = std::collections::HashSet::new();
    ids.iter().copied().filter(|i| seen.insert(*i)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn fingerprint_matches_reference_values_and_file_version() {
        // Bağımsız MurmurHash2 (Python) ile hesaplanan değerler; boşluk/sekme/CR/LF atılır
        assert_eq!(fingerprint(b""), 1_540_447_798);
        assert_eq!(fingerprint(b"hello world\n"), 2_824_650_221);
        assert_eq!(fingerprint(b"abcde fgh\r\n\tij"), 125_300_744);
        let d = tempfile::tempdir().unwrap();
        let big: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        std::fs::write(d.path().join("a.jar"), &big).unwrap();
        assert_eq!(fingerprint_file(&d.path().join("a.jar")).unwrap(), fingerprint(&big));
    }
    use vulu_net::ServerConfig;
    use vulu_net::testsrv::{Reply, Server, serve_body};

    fn net(port: u16) -> Net {
        let n = Net::with_server(ServerConfig {
            base: format!("http://127.0.0.1:{port}"),
            static_addrs: vec![],
            doh: vec![],
            relays: vec![],
            cache_path: None,
        })
        .unwrap();
        n.set_token(Some("jeton".into()));
        n
    }

    /// Sunucu: yola göre cevap; kaydı `Server.seen`'de.
    async fn srv(f: impl Fn(&str, &str) -> Reply + Send + Sync + 'static) -> Server {
        serve_body(move |_, path, body| f(path, body)).await
    }

    fn data(v: serde_json::Value) -> Reply {
        Reply::json(&v.to_string())
    }

    #[tokio::test]
    async fn search_sends_filters_and_reads_total() {
        let s = srv(|_, _| {
            data(serde_json::json!({
                "data": [{"id": 7, "name": "Büyük Paket", "slug": "buyuk", "classId": 4471, "summary": "özet",
                          "downloadCount": 12, "authors": [{"name": "ali"}],
                          "logo": {"thumbnailUrl": "https://media.forgecdn.net/t.png"},
                          "latestFilesIndexes": [{"gameVersion": "1.20.1", "modLoader": 1}], "mainFileId": 99}],
                "pagination": {"index": 40, "pageSize": 20, "totalCount": 123}
            }))
        })
        .await;
        let (hits, total) = search(&net(s.port), MODPACK_CLASS, "all the mods", Some("1.20.1"), Some("forge"), Sort::Downloads, 40).await.unwrap();
        assert_eq!(total, 123);
        assert_eq!((hits[0].id, hits[0].name.as_str(), hits[0].authors[0].name.as_str()), (7, "Büyük Paket", "ali"));
        assert_eq!(hits[0].icon().as_deref(), Some("https://media.forgecdn.net/t.png"));
        let seen = s.seen.lock().unwrap();
        let p = &seen[0].path;
        for want in [
            "/api/curseforge/search?",
            "classId=4471",
            "index=40",
            "pageSize=20",
            "searchFilter=all%20the%20mods",
            "gameVersion=1.20.1",
            "modLoaderType=1",
            "sortField=6&sortOrder=desc",
        ] {
            assert!(p.contains(want), "{want} yok: {p}");
        }
        assert!(seen[0].auth.as_deref().is_some_and(|a| a.contains("jeton")), "oturum jetonu gider: {:?}", seen[0].auth);
    }

    #[tokio::test]
    async fn search_defaults_and_omissions() {
        let s = srv(|_, _| data(serde_json::json!({"data": []}))).await;
        let n = net(s.port);
        search(&n, MODPACK_CLASS, "  ", None, Some("vanilla"), Sort::Auto, 0).await.unwrap();
        search(&n, MODPACK_CLASS, "x", None, None, Sort::Relevance, 0).await.unwrap();
        search(&n, MODPACK_CLASS, "", Some(""), Some("neoforge"), Sort::from_name("newest"), 0).await.unwrap();
        let seen = s.seen.lock().unwrap();
        assert!(seen[0].path.contains("sortField=2&sortOrder=desc"), "{}", seen[0].path);
        assert!(!seen[0].path.contains("searchFilter") && !seen[0].path.contains("modLoaderType") && !seen[0].path.contains("gameVersion"));
        assert!(!seen[1].path.contains("sortField"), "alakada sıralama alanı yok: {}", seen[1].path);
        assert!(seen[2].path.contains("modLoaderType=6") && seen[2].path.contains("sortField=11"), "{}", seen[2].path);
        assert_eq!([Sort::Follows.field(), Sort::Updated.field(), Sort::from_name("?").field()], [Some(2), Some(3), Some(2)]);
    }

    #[tokio::test]
    async fn modpack_rejects_other_classes_and_missing() {
        let s = srv(|path, _| match path {
            p if p.ends_with("/mods/1") => data(serde_json::json!({"data": {"id": 1, "name": "Paket", "classId": 4471}})),
            p if p.ends_with("/mods/2") => data(serde_json::json!({"data": {"id": 2, "name": "Sodium", "classId": 6}})),
            _ => Reply::status(404, r#"{"error":"CurseForge'da bulunamadı."}"#),
        })
        .await;
        let n = net(s.port);
        assert_eq!(modpack(&n, 1).await.unwrap().name, "Paket");
        let e = modpack(&n, 2).await.unwrap_err();
        assert!(e.to_string().contains("Sodium bir modpack değil"), "{e}");
        assert!(modpack(&n, 3).await.is_err());
    }

    #[tokio::test]
    async fn unauthorized_is_a_clear_error() {
        let s = srv(|_, _| Reply::status(401, r#"{"error":"giriş gerekli"}"#)).await;
        let e = search(&net(s.port), MODPACK_CLASS, "x", None, None, Sort::Auto, 0).await.unwrap_err();
        assert!(matches!(e, Error::Invalid(_)), "{e:?}");
        assert!(e.to_string().contains("oturum gerekli"), "{e}");
        let e = modpack(&net(s.port), 1).await.unwrap_err();
        assert!(e.to_string().contains("oturum gerekli"), "{e}");
    }

    #[tokio::test]
    async fn files_are_newest_first_without_unavailable() {
        let s = srv(|_, _| {
            data(serde_json::json!({"data": [
                {"id": 1, "displayName": "eski", "fileDate": "2024-01-01T00:00:00Z"},
                {"id": 2, "displayName": "yeni", "fileDate": "2025-06-01T00:00:00Z", "downloadUrl": "https://edge.forgecdn.net/x.zip",
                 "hashes": [{"value": "ABCD", "algo": 1}, {"value": "md5", "algo": 2}]},
                {"id": 3, "displayName": "kalkmis", "fileDate": "2026-01-01T00:00:00Z", "isAvailable": false}
            ]}))
        })
        .await;
        let f = files(&net(s.port), 5).await.unwrap();
        assert_eq!(f.iter().map(|f| f.id).collect::<Vec<_>>(), [2, 1]);
        assert!(s.seen.lock().unwrap()[0].path.contains("/mods/5/files?pageSize=50"));
        assert!(!f[0].manual_only() && f[1].manual_only());
        assert_eq!(f[0].sha1().as_deref(), Some("abcd"));
    }

    #[tokio::test]
    async fn batch_lookups_chunk_and_dedupe() {
        let calls = Arc::new(std::sync::Mutex::new(Vec::<usize>::new()));
        let c = calls.clone();
        let s = srv(move |path, body| {
            let v: serde_json::Value = serde_json::from_str(body).unwrap();
            let ids = v["fileIds"].as_array().or(v["modIds"].as_array()).unwrap();
            c.lock().unwrap().push(ids.len());
            let rows: Vec<_> = ids.iter().map(|i| serde_json::json!({"id": i, "modId": i})).collect();
            let _ = path;
            data(serde_json::json!({ "data": rows }))
        })
        .await;
        let n = net(s.port);
        let ids: Vec<u32> = (1..=1500).chain([1, 2, 3]).collect();
        let f = files_by_ids(&n, &ids).await.unwrap();
        assert_eq!(f.len(), 1500);
        assert_eq!(*calls.lock().unwrap(), [1000, 500], "tekrarlar atılır, 1000'lik parçalar");
        let m = mods_by_ids(&n, &[4, 4, 5]).await.unwrap();
        assert_eq!(m.len(), 2);
        let seen = s.seen.lock().unwrap();
        assert!(seen[0].path.ends_with("/curseforge/files") && seen[2].path.ends_with("/curseforge/mods"));
        assert_eq!(seen[0].method, "POST");
    }

    #[tokio::test]
    async fn compatible_files_filter_by_version_and_loader() {
        let s = srv(|path, _| {
            if path.contains("modLoaderType=5") {
                data(serde_json::json!({"data": []}))
            } else {
                data(serde_json::json!({"data": [{"id": 1, "fileDate": "2025-01-01T00:00:00Z"}, {"id": 2, "fileDate": "2026-01-01T00:00:00Z"}]}))
            }
        })
        .await;
        let n = net(s.port);
        let f = compatible_files(&n, 7, "1.21.1", "fabric", true).await.unwrap();
        assert_eq!(f.iter().map(|f| f.id).collect::<Vec<_>>(), [2, 1], "en yeni önde");
        compatible_files(&n, 7, "1.21.1", "quilt", true).await.unwrap();
        compatible_files(&n, 7, "1.21.1", "forge", false).await.unwrap();
        let seen = s.seen.lock().unwrap();
        assert!(seen[0].path.contains("/mods/7/files?pageSize=50&gameVersion=1.21.1&modLoaderType=4"), "{}", seen[0].path);
        assert!(seen[1].path.contains("modLoaderType=5") && seen[2].path.contains("modLoaderType=4"), "quilt boşsa fabric: {:?}", (&seen[1].path, &seen[2].path));
        assert!(!seen[3].path.contains("modLoaderType") && seen[3].path.contains("gameVersion=1.21.1"), "kaynak paketi/shader yükleyiciye bakmaz: {}", seen[3].path);
    }

    #[tokio::test]
    async fn search_takes_the_class() {
        let s = srv(|_, _| data(serde_json::json!({"data": []}))).await;
        search(&net(s.port), SHADER_CLASS, "", None, None, Sort::Auto, 0).await.unwrap();
        assert!(s.seen.lock().unwrap()[0].path.contains("classId=6552"));
    }

    #[tokio::test]
    async fn description_reads_html() {
        let s = srv(|_, _| data(serde_json::json!({"data": "<p>merhaba</p>"}))).await;
        assert_eq!(description(&net(s.port), 9).await.unwrap(), "<p>merhaba</p>");
    }

    #[test]
    fn page_urls_and_encoding() {
        let m = CfMod { slug: "x".into(), class_id: 4471, ..Default::default() };
        assert_eq!(m.page_url(), "https://www.curseforge.com/minecraft/modpacks/x");
        let m = CfMod { links: Some(CfLinks { website_url: Some("https://www.curseforge.com/minecraft/modpacks/y/".into()) }), ..m };
        assert_eq!(m.page_url(), "https://www.curseforge.com/minecraft/modpacks/y");
        assert_eq!(enc("ç a&b"), "%C3%A7%20a%26b");
    }
}
