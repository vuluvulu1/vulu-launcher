//! CurseForge modpack kurulumu, zip içe aktarma ve sürüm değiştirme (C# `CurseForgeService` modpack bölümü +
//! `ModpackFiles`). Dosyalar yalnız `pack_apply::allowed_source` kaynaklarından, sha1 doğrulamalı iner; indirme adresi
//! olmayan ya da izinsiz adresli dosyalar kurulumu durdurmaz, "elle indir" listesine düşer.

use std::path::{Path, PathBuf};

use futures_util::TryStreamExt;
use serde::Deserialize;
use vulu_net::{CancellationToken, DownloadItem, Net};

use crate::curseforge::{self, CfFile, CfMod};
use crate::fsutil::{make_writable, resolve_inside, zip_guard, ZIP_MAX_BYTES};
use crate::instances::{InstalledContent, InstanceMeta, InstanceStore, ManualDownload, INSTALLING_MARKER};
use crate::pack_apply::{allowed_source, manual_page_ok, Job};
use crate::{packs, Error, Result};

const CONCURRENCY: usize = 6;
const SOURCE: &str = "curseforge";
/// Paket içerik klasörleri (C# `ModpackFiles.ContentDirs`).
const CONTENT_DIRS: [&str; 3] = ["mods/", "resourcepacks/", "shaderpacks/"];
const MANIFEST_MAX: u64 = 32 * 1024 * 1024;

/// Ağ ve (yalnız testlerde) CDN adreslerinin yerel sunucuya yönlendirilmesi.
pub(crate) struct Ctx<'a> {
    pub net: &'a Net,
    /// `https://<izinli CDN>/yol` → `<bu taban>/yol`.
    pub cdn: Option<String>,
}

impl Ctx<'_> {
    /// İzinli adres gerçekte nereden inecek.
    pub(crate) fn fetch_url(&self, url: &str) -> String {
        match &self.cdn {
            Some(base) => {
                let rest = url.strip_prefix("https://").unwrap_or(url);
                let path = rest.find('/').map_or("", |i| &rest[i..]);
                format!("{base}{path}")
            }
            None => url.to_string(),
        }
    }
}

fn cancelled() -> Error {
    vulu_net::Error::Cancelled.into()
}

fn invalid(msg: impl Into<String>) -> Error {
    Error::Invalid(msg.into())
}

// --- manifest ---

#[derive(Debug, Default, Deserialize)]
struct Manifest {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    version: Option<String>,
    #[serde(default)]
    minecraft: Option<Mc>,
    #[serde(default)]
    files: Vec<MFile>,
    #[serde(default)]
    overrides: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct Mc {
    #[serde(default)]
    version: Option<String>,
    #[serde(default, rename = "modLoaders")]
    mod_loaders: Option<Vec<ModLoader>>,
    /// Yapımcının önerdiği bellek (MB).
    #[serde(default, rename = "recommendedRam")]
    recommended_ram: Option<f64>,
}

#[derive(Debug, Default, Deserialize)]
struct ModLoader {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    primary: bool,
}

#[derive(Debug, Deserialize)]
struct MFile {
    #[serde(default, rename = "projectID", alias = "projectId")]
    project_id: u32,
    #[serde(default, rename = "fileID", alias = "fileId")]
    file_id: u32,
    #[serde(default = "yes")]
    required: bool,
}

fn yes() -> bool {
    true
}

/// "forge-47.2.0", "neoforge-20.4.190", "fabric-0.15.7", "quilt-0.20.0" biçiminden.
fn read_loader(m: &Manifest) -> (String, Option<String>) {
    let loaders = m.minecraft.as_ref().and_then(|mc| mc.mod_loaders.as_ref());
    let entry = loaders.and_then(|l| l.iter().find(|l| l.primary).or_else(|| l.first()));
    let Some(id) = entry.and_then(|e| e.id.as_deref()) else { return ("vanilla".into(), None) };
    match id.split_once('-') {
        Some((loader, version)) if !version.is_empty() => {
            let loader = loader.to_ascii_lowercase();
            // "neoforge-1.20.1-47.1.106", "fabric-0.15.7-1.20.1" gibi Minecraft sürümünü de taşıyan adlar
            let mc = m.minecraft.as_ref().and_then(|mc| mc.version.as_deref()).unwrap_or("?");
            let version = version.strip_prefix(mc).and_then(|v| v.strip_prefix('-')).unwrap_or(version);
            let version = version.strip_suffix(mc).and_then(|v| v.strip_suffix('-')).unwrap_or(version);
            if matches!(loader.as_str(), "forge" | "neoforge" | "fabric" | "quilt") {
                return (loader, Some(version.to_string()));
            }
            ("vanilla".into(), None)
        }
        _ => ("vanilla".into(), None),
    }
}

/// Zip'ten manifest.json'u okur (zip bombası denetimiyle).
fn read_manifest(zip_path: &Path) -> Result<Manifest> {
    use std::io::Read;
    let file = std::fs::File::open(zip_path).map_err(|e| Error::io(zip_path, e))?;
    let mut zip = zip::ZipArchive::new(std::io::BufReader::new(file))?;
    zip_guard(&mut zip, ZIP_MAX_BYTES)?;
    let mut bytes = Vec::new();
    match zip.by_name("manifest.json") {
        Ok(e) => {
            e.take(MANIFEST_MAX).read_to_end(&mut bytes).map_err(|e| Error::io(zip_path, e))?;
        }
        Err(zip::result::ZipError::FileNotFound) => return Err(invalid("Modpack bozuk: manifest.json yok.")),
        Err(e) => return Err(e.into()),
    }
    // UTF-8 BOM'lu manifestler de gelir
    let text = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
    serde_json::from_slice(text).map_err(|_| invalid("Modpack bozuk: manifest okunamadı."))
}

fn overrides_prefix(m: &Manifest) -> String {
    let o = m.overrides.as_deref().map(|o| o.trim_end_matches('/')).filter(|o| !o.is_empty()).unwrap_or("overrides");
    format!("{o}/")
}

// --- içerik çözümleme ---

/// Manifestte indirilecek dosya.
struct Dl {
    file: CfFile,
    project: Option<CfMod>,
    /// "mods/ad.jar"
    relative: String,
}

struct Resolved {
    downloads: Vec<Dl>,
    manual: Vec<ManualDownload>,
}

pub(crate) fn type_of(class_id: u32) -> &'static str {
    match class_id {
        12 => "resourcepack",
        6552 => "shader",
        4471 => "modpack",
        _ => "mod",
    }
}

/// Proje türünün instance klasörü (modpack ve bilinmeyenler `mods`; C# `FolderFor(...) ?? "mods"`).
pub(crate) fn folder_of(class_id: u32) -> &'static str {
    match class_id {
        12 => "resourcepacks",
        6552 => "shaderpacks",
        _ => "mods",
    }
}

pub(crate) fn file_name_of(name: &str) -> String {
    name.rsplit(['/', '\\']).next().unwrap_or(name).to_string()
}

pub(crate) fn manual_of(project: Option<&CfMod>, file: &CfFile, folder: &str) -> ManualDownload {
    let page = project.map(|p| format!("{}/download/{}", p.page_url(), file.id)).filter(|u| manual_page_ok(u));
    ManualDownload {
        title: project.map_or_else(|| file.display_name.clone(), |p| p.name.clone()),
        url: page.unwrap_or_else(|| "https://www.curseforge.com/minecraft".into()),
        folder: folder.to_string(),
        file_name: file_name_of(&file.file_name),
        sha1: file.sha1(),
        length: file.file_length,
        project_id: Some(file.mod_id.to_string()),
        file_id: Some(file.id.to_string()),
        r#type: type_of(project.map_or(6, |p| p.class_id)).to_string(),
        icon_url: project.and_then(CfMod::icon),
        extra: Default::default(),
    }
}

/// Manifestteki dosyaların indirme adresleri ve gittikleri klasörler; indirilemeyen (adres yok ya da izinsiz) dosyalar
/// elle listesine. CurseForge'un artık döndürmediği dosyalar günlüğe yazılıp atlanır.
async fn resolve(net: &Net, m: &Manifest, job: &Job<'_>) -> Result<Resolved> {
    let wanted: Vec<&MFile> = m.files.iter().filter(|f| f.required).collect();
    let file_ids: Vec<u32> = wanted.iter().map(|f| f.file_id).collect();
    let mod_ids: Vec<u32> = wanted.iter().map(|f| f.project_id).collect();
    let files: std::collections::HashMap<u32, CfFile> =
        curseforge::files_by_ids(net, &file_ids).await?.into_iter().map(|f| (f.id, f)).collect();
    let projects: std::collections::HashMap<u32, CfMod> =
        curseforge::mods_by_ids(net, &mod_ids).await?.into_iter().map(|p| (p.id, p)).collect();
    let mut out = Resolved { downloads: Vec::new(), manual: Vec::new() };
    for entry in wanted {
        let Some(file) = files.get(&entry.file_id) else {
            job.say(&format!("CurseForge'da bulunamayan dosya atlandı (proje {}, dosya {}).", entry.project_id, entry.file_id));
            continue;
        };
        let project = projects.get(&entry.project_id);
        let folder = folder_of(project.map_or(6, |p| p.class_id));
        let relative = format!("{folder}/{}", file_name_of(&file.file_name));
        if resolve_inside(Path::new("/"), &relative).is_none() {
            job.say(&format!("{}: geçersiz dosya adı ({}), atlandı.", file.display_name, file.file_name));
            continue;
        }
        // Aynı yola iki kayıt: ilki kalır (paralel indirme aynı dosyayı bozmasın)
        if out.downloads.iter().any(|d| d.relative.eq_ignore_ascii_case(&relative)) {
            continue;
        }
        let url = file.download_url.as_deref().unwrap_or("");
        if url.is_empty() || !allowed_source(url) {
            if !url.is_empty() {
                job.say(&format!("{}: indirme adresi izinli kaynaklardan değil, elle indirilmesi gerekecek.", file.display_name));
            }
            out.manual.push(manual_of(project, file, folder));
        } else {
            out.downloads.push(Dl { file: file.clone(), project: project.cloned(), relative });
        }
    }
    Ok(out)
}

fn content_of(d: &Dl) -> InstalledContent {
    InstalledContent {
        source: Some(SOURCE.into()),
        project_id: d.file.mod_id.to_string(),
        version_id: d.file.id.to_string(),
        title: d.project.as_ref().map_or_else(|| d.file.display_name.clone(), |p| p.name.clone()),
        version_number: d.file.display_name.clone(),
        r#type: type_of(d.project.as_ref().map_or(6, |p| p.class_id)).into(),
        file: d.relative.clone(),
        icon_url: d.project.as_ref().and_then(CfMod::icon),
        from_pack: false,
        extra: Default::default(),
    }
}

/// `\` → `/`, baştaki `/` atılır (C# `ModpackFiles.Normalize`).
pub(crate) fn normalize(relative: &str) -> String {
    relative.replace('\\', "/").trim_start_matches('/').to_string()
}

/// Yol bir paket içerik klasöründe mi.
pub(crate) fn is_content(relative: &str) -> bool {
    let r = normalize(relative).to_ascii_lowercase();
    CONTENT_DIRS.iter().any(|d| r.starts_with(d))
}

/// Paketin getirdiği içerik dosyaları: indirilenler, elle olanlar ve overrides içindeki içerik.
fn pack_content(r: &Resolved, overrides: &[String]) -> Vec<String> {
    let all = r
        .downloads
        .iter()
        .map(|d| d.relative.clone())
        .chain(r.manual.iter().map(|m| format!("{}/{}", m.folder, m.file_name)))
        .chain(overrides.iter().filter(|o| is_content(o)).cloned())
        .map(|p| normalize(&p));
    let mut seen = std::collections::HashSet::new();
    all.filter(|p| seen.insert(p.to_ascii_lowercase())).collect()
}

// --- indirme ve açma ---

/// Dosyaları `root` altına (`relative` yollarıyla) indirir; sha1 ve boyut doğrulanır.
async fn download_all(ctx: &Ctx<'_>, downloads: &[Dl], root: &Path, job: &Job<'_>) -> Result<()> {
    let mut items = Vec::with_capacity(downloads.len());
    for d in downloads {
        let path = resolve_inside(root, &d.relative).ok_or_else(|| invalid(format!("Modpack geçersiz bir dosya yolu içeriyor: {}", d.relative)))?;
        let url = d.file.download_url.as_deref().unwrap_or("");
        if !allowed_source(url) {
            return Err(invalid(format!("Modpack izin verilmeyen bir adresten indirme istiyor: {}", d.relative)));
        }
        items.push(DownloadItem {
            url: ctx.fetch_url(url),
            path,
            sha1: d.file.sha1(),
            size: (d.file.file_length > 0).then_some(d.file.file_length),
            sha512: None,
        });
    }
    let meter = crate::pack_apply::Meter::new(job, "Dosyalar", items.iter().map(|i| i.size.unwrap_or(0)));
    let net = ctx.net;
    let cancel = job.cancel;
    futures_util::stream::iter(items.into_iter().map(Ok::<DownloadItem, Error>))
        .map_ok(|item| {
            let meter = &meter;
            async move {
                let mine = std::sync::atomic::AtomicU64::new(0);
                net.download_all_cancel(vec![item], 1, vulu_net::Existing::Hash, cancel, |n, _| meter.got(&mine, n)).await?;
                meter.file_done();
                Ok::<_, Error>(())
            }
        })
        .try_buffer_unordered(CONCURRENCY)
        .try_collect::<Vec<()>>()
        .await?;
    Ok(())
}

/// Overrides klasörünü `dir` altına açar; açılan dosyaların (`dir`'e göre, `/`'lı) yollarını döndürür.
/// `instance.json` ve kurulum işareti yazılmaz, kök dışına çıkan yollar atlanır.
fn extract_overrides(zip_path: &Path, prefix: &str, dir: &Path, cancel: &CancellationToken) -> Result<Vec<String>> {
    let file = std::fs::File::open(zip_path).map_err(|e| Error::io(zip_path, e))?;
    let mut zip = zip::ZipArchive::new(std::io::BufReader::new(file))?;
    zip_guard(&mut zip, ZIP_MAX_BYTES)?;
    std::fs::create_dir_all(dir).map_err(|e| Error::io(dir, e))?;
    let mut written = Vec::new();
    for i in 0..zip.len() {
        if cancel.is_cancelled() {
            return Err(cancelled());
        }
        let mut entry = zip.by_index(i)?;
        let Ok(name) = entry.name().map(|n| n.to_string()) else { continue };
        if name.ends_with('/') || !name.starts_with(prefix) {
            continue;
        }
        let Some(path) = resolve_inside(dir, &name[prefix.len()..]) else { continue };
        let rel = path.strip_prefix(dir).unwrap_or(&path).to_string_lossy().replace('\\', "/");
        if rel.eq_ignore_ascii_case(crate::instances::META_FILE) || rel == INSTALLING_MARKER {
            continue;
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| Error::io(parent, e))?;
        }
        make_writable(&path);
        let mut out = std::fs::File::create(&path).map_err(|e| Error::io(&path, e))?;
        std::io::copy(&mut entry, &mut out).map_err(|e| Error::io(&path, e))?;
        written.push(rel);
    }
    Ok(written)
}

/// Kurulan instance'ın kaynağı (zip içe aktarmada hepsi boş).
struct Origin {
    title: Option<String>,
    icon: Option<String>,
    project_ref: Option<String>,
    version: Option<String>,
}

/// CurseForge modpack zip'inden instance kurar (manifest + overrides). Ağ işi (içerik çözümleme) instance açılmadan
/// önce yapılır; sonrası hata ya da iptalde yarım instance silinir.
async fn create_from_zip(ctx: &Ctx<'_>, store: &InstanceStore, zip_path: &Path, origin: Origin, job: &Job<'_>) -> Result<InstanceMeta> {
    let zp = zip_path.to_path_buf();
    let manifest = tokio::task::spawn_blocking(move || read_manifest(&zp)).await.expect("zip görevi")?;
    let (mc, loader, loader_version) = pack_versions(&manifest)?;
    let stem = zip_path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
    let name: String = [origin.title.as_deref(), manifest.name.as_deref(), Some(stem)]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|n| !n.is_empty())
        .unwrap_or("Modpack")
        .chars()
        .take(40)
        .collect();

    job.say("Mod listesi alınıyor...");
    let resolved = resolve(ctx.net, &manifest, job).await?;
    if job.cancel.is_cancelled() {
        return Err(cancelled());
    }

    let mut meta = store.create(&name, &mc, &loader, loader_version.as_deref())?;
    let result = async {
        // İşaret her şeyden önce: çökerse açılışta klasör süpürülür
        store.mark_installing(&meta.folder)?;
        let dir = store.path_of(&meta.folder);
        meta.icon_url = origin.icon.clone();
        meta.ram_gb = ram_of(&manifest, crate::memory::total());
        meta.modpack_project_id = origin.project_ref.clone();
        meta.modpack_version = origin.version.clone().or_else(|| manifest.version.clone());
        store.save(&meta)?;

        job.say(&format!("{name} kuruluyor..."));
        download_all(ctx, &resolved.downloads, &dir, job).await?;
        meta.content = resolved.downloads.iter().map(content_of).collect();
        meta.pending_manual = resolved.manual.clone();
        store.save(&meta)?;

        job.say("Modpack ayarları açılıyor...");
        let (zp, d, prefix, c) = (zip_path.to_path_buf(), dir.clone(), overrides_prefix(&manifest), job.cancel.clone());
        let written = tokio::task::spawn_blocking(move || extract_overrides(&zp, &prefix, &d, &c)).await.expect("zip görevi")?;
        meta.pack_files = Some(pack_content(&resolved, &written));
        store.save(&meta)?;
        store.finish_install(&meta.folder)
    }
    .await;
    if let Err(e) = result {
        let _ = store.discard(&meta.folder);
        return Err(e);
    }
    Ok(meta)
}

/// Geçici zip yolu: instances/.vulu-tmp/cf-<işlem>-<sıra>.zip
fn temp_zip(store: &InstanceStore) -> Result<PathBuf> {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let dir = store.path_of(".vulu-tmp");
    std::fs::create_dir_all(&dir).map_err(|e| Error::io(&dir, e))?;
    Ok(dir.join(format!("cf-{}-{}.zip", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed))))
}

fn remove_temp(zip: &Path) {
    let _ = std::fs::remove_file(zip);
    if let Some(dir) = zip.parent() {
        let _ = std::fs::remove_dir(dir);
    }
}

/// vulu paketi hazırlık klasörünün ömrü.
const STAGE_KEEP: std::time::Duration = std::time::Duration::from_secs(3 * 24 * 3600);

/// Yarım kalmış geçici dosyaları (`instances/.vulu-tmp`) siler: `age`'den eski her şey. Silinen girdi sayısı.
/// vulu paketinin hazırlık klasörü (`stage-`) üç gün durur: yarıda kalan indirme kaldığı yerden sürebilsin.
/// Kurulum/değiştirme sürerken çağrılmamalı.
pub fn sweep_stale_temp(store: &InstanceStore, age: std::time::Duration) -> usize {
    let dir = store.path_of(".vulu-tmp");
    let Ok(rd) = std::fs::read_dir(&dir) else { return 0 };
    let now = std::time::SystemTime::now();
    let mut swept = 0;
    for e in rd.flatten() {
        let old = e.metadata().and_then(|m| m.modified()).is_ok_and(|m| now.duration_since(m).is_ok_and(|d| d >= age));
        let name = e.file_name().to_string_lossy().into_owned();
        let staged = name.starts_with("stage-");
        let expired = !staged || e.metadata().and_then(|m| m.modified()).is_ok_and(|m| now.duration_since(m).is_ok_and(|d| d >= STAGE_KEEP));
        if !old || !expired || !(staged || name.starts_with("cf-") || name.starts_with("pack-")) {
            continue;
        }
        let p = e.path();
        let gone = if e.file_type().is_ok_and(|t| t.is_dir()) { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) };
        swept += usize::from(gone.is_ok());
    }
    let _ = std::fs::remove_dir(&dir);
    swept
}

/// Kurulacak dosya: istenen kimlik (listede yoksa hata, başka sürüme düşülmez); istenmediyse en yeni release, yoksa en yeni.
fn pick_file(files: &[CfFile], wanted: Option<u32>, name: &str) -> Result<CfFile> {
    let found = match wanted {
        Some(w) => files.iter().find(|f| f.id == w),
        None => files.iter().find(|f| f.release_type == 1).or_else(|| files.first()),
    };
    found.cloned().ok_or_else(|| invalid(if wanted.is_some() { format!("{name}: seçilen sürüm bulunamadı.") } else { format!("{name}: yayınlanmış sürüm yok.") }))
}

/// Modpack zip'ini geçici dosyaya indirir (adres ve sha1 denetimiyle).
async fn download_pack_zip(ctx: &Ctx<'_>, store: &InstanceStore, file: &CfFile, name: &str, text: String, job: &Job<'_>) -> Result<PathBuf> {
    let url = file.download_url.as_deref().unwrap_or("");
    if url.is_empty() {
        return Err(invalid(format!(
            "{name}: yapımcısı modpack'in başka uygulamalardan indirilmesine izin vermiyor. CurseForge uygulamasıyla kurulabilir."
        )));
    }
    if !allowed_source(url) {
        return Err(invalid(format!("{name}: modpack izin verilmeyen bir adresten indirme istiyor.")));
    }
    let zip = temp_zip(store)?;
    let item = DownloadItem {
        url: ctx.fetch_url(url),
        path: zip.clone(),
        sha1: file.sha1(),
        size: (file.file_length > 0).then_some(file.file_length),
        sha512: None,
    };
    if let Err(e) = ctx.net.download_all_cancel(vec![item], 1, vulu_net::Existing::Hash, job.cancel, job.bar(text)).await {
        remove_temp(&zip);
        return Err(e.into());
    }
    Ok(zip)
}

pub(crate) async fn install_modpack_in(ctx: &Ctx<'_>, store: &InstanceStore, project_id: u32, file_id: Option<u32>, job: &Job<'_>) -> Result<InstanceMeta> {
    let project = curseforge::modpack(ctx.net, project_id).await?;
    let files = curseforge::files(ctx.net, project.id).await?;
    let file = &pick_file(&files, file_id, &project.name)?;
    let text = format!("{} {} indiriliyor...", project.name, file.display_name);
    let zip = download_pack_zip(ctx, store, file, &project.name, text, job).await?;
    let origin = Origin {
        title: Some(project.name.clone()),
        icon: project.icon(),
        project_ref: Some(format!("{SOURCE}:{}", project.id)),
        version: Some(file.display_name.clone()),
    };
    let r = create_from_zip(ctx, store, &zip, origin, job).await;
    remove_temp(&zip);
    r
}

pub(crate) async fn import_zip_in(ctx: &Ctx<'_>, store: &InstanceStore, zip_path: &Path, job: &Job<'_>) -> Result<InstanceMeta> {
    job.say("Modpack okunuyor...");
    create_from_zip(ctx, store, zip_path, Origin { title: None, icon: None, project_ref: None, version: None }, job).await
}

/// Manifestin Minecraft sürümü ve yükleyicisi (yol olarak kullanılacağı için doğrulanır).
/// Yapımcının önerdiği bellek (GB): varsayılan 4 GB büyük paketleri ana menüye bile getirmez. Bilgisayarın
/// kaldırabileceği en büyük seçeneği aşmaz; 4 GB ve altı için 0 (kullanıcının varsayılanı).
fn ram_of(m: &Manifest, total: Option<u64>) -> u32 {
    let mb = m.minecraft.as_ref().and_then(|m| m.recommended_ram).unwrap_or(0.0);
    let gb = (mb / 1024.0).ceil() as u32;
    let fits = |o: &u32| crate::memory::too_much(*o, total).is_none();
    let options = crate::settings::RAM_OPTIONS_GB;
    let want = options.iter().copied().find(|o| *o >= gb).unwrap_or(options[options.len() - 1]);
    options.into_iter().filter(|o| *o <= want && fits(o)).max().filter(|o| *o > options[0]).unwrap_or(0)
}

fn pack_versions(manifest: &Manifest) -> Result<(String, String, Option<String>)> {
    let mc = manifest
        .minecraft
        .as_ref()
        .and_then(|m| m.version.clone())
        .filter(|v| !v.is_empty())
        .ok_or_else(|| invalid("Modpack hangi Minecraft sürümünü istediğini belirtmiyor."))?;
    let (loader, loader_version) = read_loader(manifest);
    if !packs::valid_version(&mc) || loader_version.as_deref().is_some_and(|v| !packs::valid_version(v)) {
        return Err(invalid("Modpack'in sürüm bilgisi geçersiz."));
    }
    Ok((mc, loader, loader_version))
}

/// Zip'teki overrides dosyalarının (açılacak olanların) yolları; açmadan.
fn list_overrides(zip_path: &Path, prefix: &str) -> Result<Vec<String>> {
    let file = std::fs::File::open(zip_path).map_err(|e| Error::io(zip_path, e))?;
    let mut zip = zip::ZipArchive::new(std::io::BufReader::new(file))?;
    zip_guard(&mut zip, ZIP_MAX_BYTES)?;
    let root = Path::new("/");
    let mut out = Vec::new();
    for i in 0..zip.len() {
        let entry = zip.by_index_raw(i)?;
        let Ok(name) = entry.name().map(|n| n.to_string()) else { continue };
        if name.ends_with('/') || !name.starts_with(prefix) {
            continue;
        }
        let Some(path) = resolve_inside(root, &name[prefix.len()..]) else { continue };
        let rel = path.strip_prefix(root).unwrap_or(&path).to_string_lossy().replace('\\', "/");
        if !rel.eq_ignore_ascii_case(crate::instances::META_FILE) && rel != INSTALLING_MARKER {
            out.push(rel);
        }
    }
    Ok(out)
}

/// Hazırlık klasöründeki dosyaları instance'a taşır (var olanın üzerine yazar). Aynı diskte yeniden adlandırma, olmazsa
/// kopya. Ortada hata olursa bu çağrının yeni yarattığı dosyalar silinir (iki sürüm yan yana kalmasın).
pub(crate) fn place_staged(stage: &Path, dir: &Path) -> Result<()> {
    fn walk(base: &Path, cur: &Path, dir: &Path, created: &mut Vec<PathBuf>) -> Result<()> {
        let mut entries: Vec<_> = std::fs::read_dir(cur).map_err(|e| Error::io(cur, e))?.collect::<std::io::Result<_>>().map_err(|e| Error::io(cur, e))?;
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let src = e.path();
            if e.file_type().map_err(|e| Error::io(&src, e))?.is_dir() {
                walk(base, &src, dir, created)?;
                continue;
            }
            let rel = src.strip_prefix(base).unwrap_or(&src).to_string_lossy().replace('\\', "/");
            let dest = resolve_inside(dir, &rel).ok_or_else(|| invalid(format!("Geçersiz dosya yolu: {rel}")))?;
            if let Some(parent) = dest.parent() {
                std::fs::create_dir_all(parent).map_err(|e| Error::io(parent, e))?;
            }
            let existed = dest.exists();
            make_writable(&dest);
            if vulu_net::place::rename(&src, &dest).is_err() {
                std::fs::copy(&src, &dest).map_err(|e| Error::io(&dest, e))?;
                let _ = std::fs::remove_file(&src);
            }
            if !existed {
                created.push(dest);
            }
        }
        Ok(())
    }
    if !stage.exists() {
        return Ok(());
    }
    let mut created = Vec::new();
    let r = walk(stage, stage, dir, &mut created);
    if r.is_err() {
        for p in created {
            let _ = std::fs::remove_file(p);
        }
    }
    r
}

/// Ayar dosyaları/klasörleri (C# `ModpackFiles.ConfigItems`).
const CONFIG_ITEMS: [&str; 4] = ["config", "defaultconfigs", "kubejs", "options.txt"];
pub const CONFIG_BACKUP_DIR: &str = "surum-yedekleri";

/// Sürüm değişmeden önce ayarların yedeği: `surum-yedekleri/<sürüm>-<yerel yyyyMMdd-HHmmss>.zip` (.part + yeniden adlandırma).
/// Yedeklenecek bir şey yoksa `None`.
fn backup_configs(dir: &Path, version: Option<&str>) -> Result<Option<PathBuf>> {
    fn collect(base: &Path, cur: &Path, out: &mut Vec<(PathBuf, String)>) -> Result<()> {
        for e in std::fs::read_dir(cur).map_err(|e| Error::io(cur, e))? {
            let e = e.map_err(|e| Error::io(cur, e))?;
            let p = e.path();
            let t = e.file_type().map_err(|x| Error::io(&p, x))?;
            if t.is_dir() {
                collect(base, &p, out)?;
            } else if t.is_file() {
                let rel = p.strip_prefix(base).unwrap_or(&p).to_string_lossy().replace('\\', "/");
                out.push((p, rel));
            }
        }
        Ok(())
    }
    let mut files = Vec::new();
    for item in CONFIG_ITEMS {
        let p = dir.join(item);
        match std::fs::symlink_metadata(&p) {
            Ok(m) if m.is_dir() => collect(dir, &p, &mut files)?,
            Ok(m) if m.is_file() => files.push((p, item.to_string())),
            _ => {}
        }
    }
    if files.is_empty() {
        return Ok(None);
    }
    let safe: String = version
        .unwrap_or("eski")
        .chars()
        .map(|c| if c.is_alphanumeric() || matches!(c, '.' | '-' | '_') { c } else { '_' })
        .take(40)
        .collect();
    let out_dir = dir.join(CONFIG_BACKUP_DIR);
    std::fs::create_dir_all(&out_dir).map_err(|e| Error::io(&out_dir, e))?;
    let target = out_dir.join(format!("{safe}-{}.zip", crate::backups::stamp_at(std::time::SystemTime::now())));
    let mut part = target.as_os_str().to_owned();
    part.push(".part");
    let part = PathBuf::from(part);
    let write = || -> Result<()> {
        let mut w = zip::ZipWriter::new(std::io::BufWriter::new(std::fs::File::create(&part).map_err(|e| Error::io(&part, e))?));
        for (path, name) in &files {
            w.start_file(name.as_str(), zip::write::SimpleFileOptions::default())?;
            let mut f = std::fs::File::open(path).map_err(|e| Error::io(path, e))?;
            std::io::copy(&mut f, &mut w).map_err(|e| Error::io(path, e))?;
        }
        std::io::Write::flush(&mut w.finish()?).map_err(|e| Error::io(&part, e))?;
        vulu_net::place::rename(&part, &target).map_err(|e| Error::io(&target, e))
    };
    if let Err(e) = write() {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    Ok(Some(target))
}

/// Kurulu CurseForge modpack'ini başka bir sürüme geçirir. Önce dünyalar yedeklenir, yeni sürüm indirilip hazırlık
/// klasöründe toplanır; ancak hepsi hazırsa instance'a yerleştirilir ve eski paket dosyalarından yenisinde olmayanlar
/// silinir. Sonradan eklenen içeriğe, ayarlara ve dünyalara dokunulmaz. Hata ya da iptalde instance olduğu gibi kalır.
pub(crate) async fn switch_version_in(
    ctx: &Ctx<'_>,
    store: &InstanceStore,
    paths: &crate::Paths,
    folder: &str,
    file_id: u32,
    job: &Job<'_>,
) -> Result<InstanceMeta> {
    let meta = store.get(folder)?;
    let project_id = meta
        .modpack_project_id
        .as_deref()
        .and_then(|r| r.strip_prefix(&format!("{SOURCE}:")))
        .and_then(|i| i.parse::<u32>().ok())
        .filter(|i| *i > 0)
        .ok_or_else(|| invalid("Bu paket bir CurseForge modpack'i değil."))?;
    let files = curseforge::files(ctx.net, project_id).await?;
    let target = files.iter().find(|f| f.id == file_id).ok_or_else(|| invalid("Sürüm bulunamadı."))?;
    let mut temps = Temps::default();
    let r = switch_inner(ctx, store, paths, meta, &files, target, &mut temps, job).await;
    temps.clean();
    r
}

/// Sürüm değiştirmenin geçici zip'leri ve hazırlık klasörü.
#[derive(Default)]
struct Temps {
    zips: Vec<PathBuf>,
    stage: Option<PathBuf>,
}

impl Temps {
    fn clean(&mut self) {
        for z in self.zips.drain(..) {
            remove_temp(&z);
        }
        if let Some(s) = self.stage.take() {
            let _ = std::fs::remove_dir_all(&s);
            if let Some(parent) = s.parent() {
                let _ = std::fs::remove_dir(parent);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn switch_inner(
    ctx: &Ctx<'_>,
    store: &InstanceStore,
    paths: &crate::Paths,
    mut meta: InstanceMeta,
    files: &[CfFile],
    target: &CfFile,
    temps: &mut Temps,
    job: &Job<'_>,
) -> Result<InstanceMeta> {
    let folder = meta.folder.clone();
    let dir = store.path_of(&folder);

    // Eski sürümün paket dosyaları: kayıtlıysa o, yoksa eski sürümün zip'inden
    let old_files: Vec<String> = match meta.pack_files.clone() {
        Some(list) => list,
        None => {
            let old = files
                .iter()
                .find(|f| meta.modpack_version.as_deref() == Some(f.display_name.as_str()))
                .ok_or_else(|| {
                    invalid("Kurulu sürüm CurseForge'da bulunamadı; eski dosyalar güvenle ayrılamıyor. Paketi yeniden kurmak daha güvenli.")
                })?;
            let zip = download_pack_zip(ctx, store, old, &meta.name, "Kurulu sürüm okunuyor...".into(), job).await?;
            temps.zips.push(zip.clone());
            let (zp, zp2) = (zip.clone(), zip);
            let manifest = tokio::task::spawn_blocking(move || read_manifest(&zp)).await.expect("zip görevi")?;
            let prefix = overrides_prefix(&manifest);
            let names = tokio::task::spawn_blocking(move || list_overrides(&zp2, &prefix)).await.expect("zip görevi")?;
            let resolved = resolve(ctx.net, &manifest, job).await?;
            pack_content(&resolved, &names)
        }
    };

    let text = format!("{} {} indiriliyor...", meta.name, target.display_name);
    let zip = download_pack_zip(ctx, store, target, &meta.name, text, job).await?;
    temps.zips.push(zip.clone());
    let zp = zip.clone();
    let manifest = tokio::task::spawn_blocking(move || read_manifest(&zp)).await.expect("zip görevi")?;
    let (mc, loader, loader_version) = pack_versions(&manifest)?;
    job.say("Mod listesi alınıyor...");
    let resolved = resolve(ctx.net, &manifest, job).await?;

    // Değişiklikten önce dünyalar yedeklenir; yedek alınamazsa hiçbir şeye dokunulmaz
    // Yeni dosyalar önce hazırlık klasörüne
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let stage = store.path_of(".vulu-tmp").join(format!("cf-switch-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    std::fs::create_dir_all(&stage).map_err(|e| Error::io(&stage, e))?;
    temps.stage = Some(stage.clone());
    download_all(ctx, &resolved.downloads, &stage, job).await?;
    job.say("Modpack ayarları açılıyor...");
    let (zp, st, prefix, c) = (zip, stage.clone(), overrides_prefix(&manifest), job.cancel.clone());
    let written = tokio::task::spawn_blocking(move || extract_overrides(&zp, &prefix, &st, &c)).await.expect("zip görevi")?;
    if job.cancel.is_cancelled() {
        return Err(cancelled());
    }

    // Değişiklikten hemen önce (indirme bittikten sonra): ayarların ve dünyaların yedeği. Yedek alınamazsa dokunulmaz.
    job.say("Ayarlar yedekleniyor...");
    let (d, v) = (dir.clone(), meta.modpack_version.clone());
    tokio::task::spawn_blocking(move || backup_configs(&d, v.as_deref()))
        .await
        .expect("yedek görevi")
        .map_err(|e| invalid(format!("Ayarlar yedeklenemedi, sürüm değiştirilmedi: {e}")))?;
    job.say("Dünyalar yedekleniyor...");
    let (p, d, f, c) = (paths.clone(), dir.clone(), folder.clone(), job.cancel.clone());
    tokio::task::spawn_blocking(move || crate::backups::backup_all_before_update(&p, &d, &f, &c, &|_| {}))
        .await
        .expect("yedek görevi")
        .map_err(|e| match e {
            Error::Net(vulu_net::Error::Cancelled) => e,
            e => invalid(format!("Dünyalar yedeklenemedi, sürüm değiştirilmedi: {e}")),
        })?;

    if job.cancel.is_cancelled() {
        return Err(cancelled());
    }

    // Burdan sonrası iptal edilmez: önce yeni dosyalar yerine konur, sonra eskiden kalanlar silinir
    let new_files = pack_content(&resolved, &written);
    let (st, d) = (stage.clone(), dir.clone());
    tokio::task::spawn_blocking(move || place_staged(&st, &d)).await.expect("yerleştirme görevi")?;
    let keep: std::collections::HashSet<String> = new_files.iter().map(|f| normalize(f).to_ascii_lowercase()).collect();
    let mut old_set = std::collections::HashSet::new();
    for rel in old_files.iter().map(|f| normalize(f)) {
        old_set.insert(rel.to_ascii_lowercase());
        if !keep.contains(&rel.to_ascii_lowercase()) && is_content(&rel) {
            crate::pack_apply::delete_content_file(&dir, &rel);
        }
    }
    let fresh: std::collections::HashSet<String> = resolved.downloads.iter().map(|d| d.relative.to_ascii_lowercase()).collect();
    meta.content.retain(|c| {
        let f = normalize(&c.file).to_ascii_lowercase();
        !old_set.contains(&f) && !fresh.contains(&f)
    });
    meta.content.extend(resolved.downloads.iter().map(content_of));
    meta.pending_manual = resolved.manual;
    meta.mc_version = mc;
    meta.loader = loader;
    meta.loader_version = loader_version;
    meta.modpack_version = Some(target.display_name.clone());
    meta.pack_files = Some(new_files);
    store.save(&meta)?;
    job.say(&format!("{} artık {}.", meta.name, target.display_name));
    Ok(meta)
}

/// Modpack'i CurseForge'dan (proje ve dosya kimliğiyle) yeni instance olarak kurar. `file_id` yoksa en yeni release.
pub async fn install_modpack(net: &Net, store: &InstanceStore, project_id: u32, file_id: Option<u32>, job: &Job<'_>) -> Result<InstanceMeta> {
    install_modpack_in(&Ctx { net, cdn: None }, store, project_id, file_id, job).await
}

/// Kurulu CurseForge modpack'ini `file_id` sürümüne geçirir (önce dünya yedeği; hata/iptalde instance eski hâlinde kalır).
pub async fn switch_version(net: &Net, store: &InstanceStore, paths: &crate::Paths, folder: &str, file_id: u32, job: &Job<'_>) -> Result<InstanceMeta> {
    switch_version_in(&Ctx { net, cdn: None }, store, paths, folder, file_id, job).await
}

/// Bilgisayardaki CurseForge modpack zip'inden yeni instance.
pub async fn import_zip(net: &Net, store: &InstanceStore, zip_path: &Path, job: &Job<'_>) -> Result<InstanceMeta> {
    import_zip_in(&Ctx { net, cdn: None }, store, zip_path, job).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::instances::INSTALLING_MARKER;
    use std::collections::HashMap;
    use std::io::Write;
    use vulu_net::testsrv::{Reply, Server, serve_body};
    use vulu_net::{CancellationToken, ServerConfig};

    fn sha1(b: &[u8]) -> String {
        use sha1::Digest;
        hex::encode(sha1::Sha1::digest(b))
    }

    fn zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, body) in entries {
            w.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            w.write_all(body).unwrap();
        }
        w.finish().unwrap().into_inner()
    }

    fn net(port: u16) -> Net {
        let n = Net::with_server(ServerConfig {
            base: format!("http://127.0.0.1:{port}"),
            static_addrs: vec![],
            doh: vec![],
            relays: vec![],
            cache_path: None,
        })
        .unwrap();
        n.set_token(Some("t".into()));
        n
    }

    fn job(cancel: &CancellationToken) -> Job<'_> {
        Job { cancel, log: &|_, _| {} }
    }

    /// Sahte CurseForge: vekil uçları + CDN yolları. Proje/dosya JSON'ları `files`/`mods`; CDN gövdeleri `blobs`.
    struct Cf {
        files: Vec<serde_json::Value>,
        mods: Vec<serde_json::Value>,
        /// "/files/1/a.jar" → gövde
        blobs: HashMap<String, Vec<u8>>,
    }

    impl Cf {
        fn new() -> Self {
            Cf { files: vec![], mods: vec![], blobs: HashMap::new() }
        }

        /// CDN'de duran dosya: dosya ve proje kaydı + gövde.
        fn cdn_file(&mut self, mod_id: u32, file_id: u32, class: u32, name: &str, body: &[u8]) {
            let path = format!("/files/{file_id}/{name}");
            self.files.push(serde_json::json!({
                "id": file_id, "modId": mod_id, "displayName": format!("{name} sürümü"), "fileName": name,
                "fileLength": body.len(), "downloadUrl": format!("https://edge.forgecdn.net{path}"),
                "hashes": [{"value": sha1(body), "algo": 1}], "fileDate": "2026-01-01T00:00:00Z"
            }));
            self.blobs.insert(path, body.to_vec());
            self.add_mod(mod_id, class, &format!("Proje {mod_id}"));
        }

        fn add_mod(&mut self, mod_id: u32, class: u32, name: &str) {
            if !self.mods.iter().any(|m| m["id"] == mod_id) {
                self.mods.push(serde_json::json!({
                    "id": mod_id, "name": name, "slug": format!("p{mod_id}"), "classId": class,
                    "logo": {"thumbnailUrl": format!("https://media.forgecdn.net/{mod_id}.png")}
                }));
            }
        }

        /// İndirme adresi vermeyen dosya.
        fn closed_file(&mut self, mod_id: u32, file_id: u32, name: &str, body: &[u8]) {
            self.files.push(serde_json::json!({
                "id": file_id, "modId": mod_id, "displayName": name, "fileName": name, "fileLength": body.len(),
                "downloadUrl": null, "hashes": [{"value": sha1(body), "algo": 1}], "fileDate": "2026-01-01T00:00:00Z"
            }));
            self.add_mod(mod_id, 6, &format!("Kapalı {mod_id}"));
        }

        /// Listede ama izinsiz adresli dosya.
        fn evil_file(&mut self, mod_id: u32, file_id: u32, name: &str) {
            self.files.push(serde_json::json!({
                "id": file_id, "modId": mod_id, "displayName": name, "fileName": name, "fileLength": 1,
                "downloadUrl": "https://evil.example/x.jar", "fileDate": "2026-01-01T00:00:00Z"
            }));
            self.add_mod(mod_id, 6, &format!("Kötü {mod_id}"));
        }

        async fn serve(self) -> Server {
            serve_body(move |_, path, body| {
                let ids = |key: &str| -> Vec<u64> {
                    serde_json::from_str::<serde_json::Value>(body)
                        .ok()
                        .and_then(|v| v[key].as_array().map(|a| a.iter().filter_map(|x| x.as_u64()).collect()))
                        .unwrap_or_default()
                };
                let json = |v: serde_json::Value| Reply::json(&serde_json::json!({ "data": v }).to_string());
                if path == "/api/curseforge/files" {
                    let want = ids("fileIds");
                    json(self.files.iter().filter(|f| want.contains(&f["id"].as_u64().unwrap())).cloned().collect())
                } else if path == "/api/curseforge/mods" {
                    let want = ids("modIds");
                    json(self.mods.iter().filter(|m| want.contains(&m["id"].as_u64().unwrap())).cloned().collect())
                } else if let Some(id) = path.strip_prefix("/api/curseforge/mods/").and_then(|r| r.strip_suffix("/files?pageSize=50")) {
                    let id: u64 = id.parse().unwrap();
                    json(self.files.iter().filter(|f| f["modId"] == id).cloned().collect())
                } else if let Some(id) = path.strip_prefix("/api/curseforge/mods/") {
                    let id: u64 = id.parse().unwrap();
                    match self.mods.iter().find(|m| m["id"] == id) {
                        Some(m) => json(m.clone()),
                        None => Reply::status(404, r#"{"error":"yok"}"#),
                    }
                } else if let Some(b) = self.blobs.get(path) {
                    Reply { status: 200, content_type: "application/octet-stream", body: b.clone() }
                } else {
                    Reply::status(404, r#"{"error":"yok"}"#)
                }
            })
            .await
        }
    }

    /// Modpack zip'i: manifest + overrides.
    fn pack_zip(manifest: serde_json::Value, extra: &[(&str, &[u8])]) -> Vec<u8> {
        let m = manifest.to_string();
        let mut entries: Vec<(&str, &[u8])> = vec![("manifest.json", m.as_bytes())];
        entries.extend_from_slice(extra);
        zip(&entries)
    }

    fn manifest(files: &[(u32, u32)]) -> serde_json::Value {
        serde_json::json!({
            "name": "Süper Paket", "version": "1.4",
            "minecraft": {"version": "1.20.1", "modLoaders": [{"id": "forge-47.2.0", "primary": true}]},
            "files": files.iter().map(|(p, f)| serde_json::json!({"projectID": p, "fileID": f, "required": true})).collect::<Vec<_>>(),
            "overrides": "overrides"
        })
    }

    fn write_zip(dir: &Path, bytes: &[u8]) -> std::path::PathBuf {
        let p = dir.join("paket.zip");
        std::fs::write(&p, bytes).unwrap();
        p
    }

    fn instance_dirs(root: &Path) -> Vec<String> {
        let mut v: Vec<String> =
            std::fs::read_dir(root).map(|r| r.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
        v.sort();
        v
    }

    fn ctx(net: &Net, port: u16) -> Ctx<'_> {
        Ctx { net, cdn: Some(format!("http://127.0.0.1:{port}")) }
    }

    fn setup() -> (tempfile::TempDir, InstanceStore, CancellationToken) {
        let tmp = tempfile::tempdir().unwrap();
        let store = InstanceStore::new(&tmp.path().join("instances"));
        std::fs::create_dir_all(tmp.path().join("instances")).unwrap();
        (tmp, store, CancellationToken::new())
    }

    fn big_cf() -> Cf {
        let mut cf = Cf::new();
        cf.cdn_file(10, 100, 6, "a.jar", b"mod a");
        cf.cdn_file(11, 101, 12, "paket.zip", b"kaynak paketi");
        cf.closed_file(12, 102, "kapali.jar", b"kapali");
        cf.evil_file(13, 103, "kotu.jar");
        cf
    }

    const ALL_FILES: [(u32, u32); 4] = [(10, 100), (11, 101), (12, 102), (13, 103)];

    fn full_zip() -> Vec<u8> {
        pack_zip(
            manifest(&ALL_FILES),
            &[
                ("overrides/config/ayar.toml", b"x=1"),
                ("overrides/mods/ekstra.jar", b"ekstra"),
                ("overrides/../kacis.txt", b"kotu"),
                ("overrides/instance.json", b"{}"),
                ("baska/yok.txt", b"y"),
            ],
        )
    }

    #[tokio::test]
    async fn import_zip_builds_instance_with_overrides_and_manual_list() {
        let srv = big_cf().serve().await;
        let (tmp, store, cancel) = setup();
        let zp = write_zip(tmp.path(), &full_zip());
        let n = net(srv.port);
        let meta = import_zip_in(&ctx(&n, srv.port), &store, &zp, &job(&cancel)).await.unwrap();

        let dir = store.path_of(&meta.folder);
        assert_eq!(meta.name, "Süper Paket");
        assert_eq!((meta.mc_version.as_str(), meta.loader.as_str(), meta.loader_version.as_deref()), ("1.20.1", "forge", Some("47.2.0")));
        assert_eq!(meta.modpack_version.as_deref(), Some("1.4"));
        assert_eq!(meta.modpack_project_id, None, "içe aktarmada proje yok");
        assert_eq!(std::fs::read(dir.join("mods/a.jar")).unwrap(), b"mod a");
        assert_eq!(std::fs::read(dir.join("resourcepacks/paket.zip")).unwrap(), b"kaynak paketi");
        assert_eq!(std::fs::read_to_string(dir.join("config/ayar.toml")).unwrap(), "x=1");
        assert!(dir.join("mods/ekstra.jar").exists());
        assert!(!tmp.path().join("instances/kacis.txt").exists() && !tmp.path().join("kacis.txt").exists(), "overrides dışına yazılmaz");
        assert!(!dir.join("baska").exists() && !dir.join("yok.txt").exists());
        assert!(!dir.join(INSTALLING_MARKER).exists());

        // içerik kayıtları (C# alanları) ve elle indirilecekler
        let mut content: Vec<_> = meta.content.iter().map(|c| (c.project_id.as_str(), c.version_id.as_str(), c.r#type.as_str(), c.file.as_str())).collect();
        content.sort();
        assert_eq!(content, [("10", "100", "mod", "mods/a.jar"), ("11", "101", "resourcepack", "resourcepacks/paket.zip")]);
        assert!(meta.content.iter().all(|c| c.source.as_deref() == Some("curseforge") && c.icon_url.is_some()));
        let mut manual: Vec<_> = meta.pending_manual.iter().map(|m| (m.file_id.as_deref().unwrap(), m.file_name.as_str(), m.folder.as_str())).collect();
        manual.sort();
        assert_eq!(manual, [("102", "kapali.jar", "mods"), ("103", "kotu.jar", "mods")], "kapalı ve izinsiz adresli ikisi de elle");
        assert!(meta.pending_manual[0].url.starts_with("https://www.curseforge.com/"), "{}", meta.pending_manual[0].url);
        assert_eq!(meta.pending_manual[0].sha1.as_deref(), Some(sha1(b"kapali").as_str()));

        // paket dosyaları: indirilenler + elle olanlar + overrides içeriği (config içerik sayılmaz)
        let mut files = meta.pack_files.clone().unwrap();
        files.sort();
        assert_eq!(
            files,
            ["mods/a.jar", "mods/ekstra.jar", "mods/kapali.jar", "mods/kotu.jar", "resourcepacks/paket.zip"]
        );
        // diske yazılan instance.json aynı
        let saved = store.get(&meta.folder).unwrap();
        assert_eq!(saved.pack_files, meta.pack_files);
        assert_eq!(saved.pending_manual.len(), 2);
        assert_eq!(store.list().len(), 1);
    }

    #[tokio::test]
    async fn bad_zips_leave_no_instance() {
        let srv = big_cf().serve().await;
        let n = net(srv.port);
        let bad_manifests = [
            ("manifest yok", zip(&[("overrides/a.txt", b"x")])),
            ("bozuk json", zip(&[("manifest.json", b"{ bozuk")])),
            (
                "Minecraft sürümü yok",
                pack_zip(serde_json::json!({"name": "x", "minecraft": {}, "files": []}), &[]),
            ),
            (
                "geçersiz sürüm",
                pack_zip(serde_json::json!({"name": "x", "minecraft": {"version": "../x"}, "files": []}), &[]),
            ),
            ("zip değil", b"PK bozuk".to_vec()),
        ];
        for (what, bytes) in bad_manifests {
            let (tmp, store, cancel) = setup();
            let zp = write_zip(tmp.path(), &bytes);
            let r = import_zip_in(&ctx(&n, srv.port), &store, &zp, &job(&cancel)).await;
            assert!(r.is_err(), "{what}");
            assert!(instance_dirs(&tmp.path().join("instances")).is_empty(), "{what}: klasör kalmadı: {:?}", instance_dirs(&tmp.path().join("instances")));
        }
    }

    #[tokio::test]
    async fn download_failure_removes_half_installed_instance() {
        let mut cf = big_cf();
        // listede var ama CDN'de yok (404)
        cf.files.push(serde_json::json!({
            "id": 200, "modId": 20, "displayName": "yok", "fileName": "yok.jar", "fileLength": 1,
            "downloadUrl": "https://edge.forgecdn.net/files/200/yok.jar", "fileDate": "2026-01-01T00:00:00Z"
        }));
        cf.add_mod(20, 6, "Yok");
        let srv = cf.serve().await;
        let (tmp, store, cancel) = setup();
        let mut m = manifest(&ALL_FILES);
        m["files"].as_array_mut().unwrap().push(serde_json::json!({"projectID": 20, "fileID": 200, "required": true}));
        let zp = write_zip(tmp.path(), &pack_zip(m, &[("overrides/a.txt", b"x")]));
        let n = net(srv.port);
        let r = import_zip_in(&ctx(&n, srv.port), &store, &zp, &job(&cancel)).await;
        assert!(r.is_err());
        assert!(instance_dirs(&tmp.path().join("instances")).is_empty(), "{:?}", instance_dirs(&tmp.path().join("instances")));
    }

    #[tokio::test]
    async fn wrong_sha1_is_rejected() {
        let mut cf = Cf::new();
        cf.cdn_file(10, 100, 6, "a.jar", b"mod a");
        cf.blobs.insert("/files/100/a.jar".into(), b"BASKA ICERIK".to_vec());
        let srv = cf.serve().await;
        let (tmp, store, cancel) = setup();
        let zp = write_zip(tmp.path(), &pack_zip(manifest(&[(10, 100)]), &[]));
        let n = net(srv.port);
        assert!(import_zip_in(&ctx(&n, srv.port), &store, &zp, &job(&cancel)).await.is_err());
        assert!(instance_dirs(&tmp.path().join("instances")).is_empty());
    }

    #[tokio::test]
    async fn cancel_midway_leaves_no_instance() {
        let srv = big_cf().serve().await;
        let (tmp, store, cancel) = setup();
        let zp = write_zip(tmp.path(), &full_zip());
        let n = net(srv.port);
        let c = cancel.clone();
        let log = move |s: &str, _: Option<u8>| {
            if s.starts_with("Dosyalar · ") {
                c.cancel();
            }
        };
        let r = import_zip_in(&ctx(&n, srv.port), &store, &zp, &Job { cancel: &cancel, log: &log }).await;
        assert!(matches!(r, Err(Error::Net(vulu_net::Error::Cancelled))), "{r:?}");
        assert!(instance_dirs(&tmp.path().join("instances")).is_empty(), "{:?}", instance_dirs(&tmp.path().join("instances")));
    }

    #[tokio::test]
    async fn install_modpack_downloads_pack_and_records_origin() {
        let mut cf = big_cf();
        let pack = full_zip();
        cf.add_mod(500, 4471, "Büyük Paket");
        cf.files.push(serde_json::json!({
            "id": 900, "modId": 500, "displayName": "Büyük Paket 2.0", "fileName": "pack.zip", "fileLength": pack.len(),
            "downloadUrl": "https://edge.forgecdn.net/files/900/pack.zip", "releaseType": 1,
            "hashes": [{"value": sha1(&pack), "algo": 1}], "fileDate": "2026-02-01T00:00:00Z"
        }));
        cf.blobs.insert("/files/900/pack.zip".into(), pack);
        let srv = cf.serve().await;
        let (tmp, store, cancel) = setup();
        let n = net(srv.port);
        let meta = install_modpack_in(&ctx(&n, srv.port), &store, 500, None, &job(&cancel)).await.unwrap();
        assert_eq!(meta.name, "Büyük Paket", "ad proje adından");
        assert_eq!(meta.modpack_project_id.as_deref(), Some("curseforge:500"));
        assert_eq!(meta.modpack_version.as_deref(), Some("Büyük Paket 2.0"), "sürüm adı dosyanın adından");
        assert_eq!(meta.icon_url.as_deref(), Some("https://media.forgecdn.net/500.png"));
        assert!(store.path_of(&meta.folder).join("mods/a.jar").exists());
        assert!(!tmp.path().join("instances/.vulu-tmp").exists(), "geçici zip temizlenir");

        // verilen sürüm kimliği listede varsa o dosya kurulur
        let (tmp2, store2, cancel2) = setup();
        let m2 = install_modpack_in(&ctx(&n, srv.port), &store2, 500, Some(900), &job(&cancel2)).await.unwrap();
        assert_eq!(m2.modpack_version.as_deref(), Some("Büyük Paket 2.0"));
        drop(tmp2);
    }

    #[tokio::test]
    async fn install_modpack_refuses_non_modpacks_and_closed_packs() {
        let mut cf = Cf::new();
        cf.add_mod(1, 6, "Sodium");
        cf.add_mod(2, 4471, "Kapalı Paket");
        cf.closed_file(2, 20, "kapali.zip", b"z");
        cf.add_mod(3, 4471, "Kötü Paket");
        cf.evil_file(3, 30, "kotu.zip");
        cf.add_mod(4, 4471, "Boş Paket");
        let srv = cf.serve().await;
        let n = net(srv.port);
        for (id, want) in [(1, "bir modpack değil"), (2, "indirilmesine izin vermiyor"), (3, "izin verilmeyen"), (4, "yayınlanmış sürüm yok"), (99, "")] {
            let (tmp, store, cancel) = setup();
            let e = install_modpack_in(&ctx(&n, srv.port), &store, id, None, &job(&cancel)).await.unwrap_err();
            assert!(e.to_string().contains(want), "{id}: {e}");
            assert!(instance_dirs(&tmp.path().join("instances")).is_empty());
        }
    }

    #[test]
    fn recommended_ram_is_taken_within_what_the_computer_has() {
        let ram = |mb: &str, gb: u64| ram_of(&serde_json::from_str(&format!(r#"{{"minecraft":{{"version":"1.21.1"{mb}}}}}"#)).unwrap(), Some(gb << 30));
        assert_eq!(ram("", 16), 0);
        assert_eq!(ram(r#","recommendedRam":4096"#, 16), 0, "varsayılan kalır");
        assert_eq!(ram(r#","recommendedRam":6144"#, 16), 6);
        assert_eq!(ram(r#","recommendedRam":10240"#, 32), 12);
        assert_eq!(ram(r#","recommendedRam":16384"#, 16), 12, "bilgisayarın kaldıracağı kadar");
        assert_eq!(ram(r#","recommendedRam":8192"#, 8), 0);
        assert_eq!(ram(r#","recommendedRam":null"#, 8), 0);
    }

    #[test]
    fn loader_ids_parse() {
        let m = |ids: &[(&str, bool)]| Manifest {
            minecraft: Some(Mc {
                version: Some("1.20.1".into()),
                mod_loaders: Some(ids.iter().map(|(i, p)| ModLoader { id: Some((*i).into()), primary: *p }).collect()),
                recommended_ram: None,
            }),
            ..Default::default()
        };
        assert_eq!(read_loader(&m(&[("forge-47.2.0", true)])), ("forge".into(), Some("47.2.0".into())));
        assert_eq!(read_loader(&m(&[("neoforge-20.4.190", true)])), ("neoforge".into(), Some("20.4.190".into())));
        assert_eq!(read_loader(&m(&[("Fabric-0.15.7", true)])), ("fabric".into(), Some("0.15.7".into())));
        assert_eq!(read_loader(&m(&[("quilt-0.20.0", false)])), ("quilt".into(), Some("0.20.0".into())));
        for (id, want) in [("neoforge-1.20.1-47.1.106", "47.1.106"), ("fabric-0.15.7-1.20.1", "0.15.7"), ("forge-47.1.20", "47.1.20")] {
            assert_eq!(read_loader(&m(&[(id, true)])).1.as_deref(), Some(want));
        }
        assert_eq!(read_loader(&m(&[("forge-1", false), ("fabric-2", true)])), ("fabric".into(), Some("2".into())), "primary önce");
        for none in [m(&[]), m(&[("rift-1", true)]), m(&[("forge", true)]), m(&[("-1", true)])] {
            assert_eq!(read_loader(&none), ("vanilla".into(), None));
        }
        assert_eq!(read_loader(&Manifest::default()), ("vanilla".into(), None));
    }

    // --- sürüm değiştirme ---

    fn versioned(files: &[(u32, u32)], mc: &str, version: &str) -> serde_json::Value {
        let mut m = manifest(files);
        m["minecraft"]["version"] = mc.into();
        m["version"] = version.into();
        m
    }

    impl Cf {
        fn pack_file(&mut self, mod_id: u32, file_id: u32, display: &str, date: &str, zip: Vec<u8>) {
            let path = format!("/files/{file_id}/pack.zip");
            self.files.push(serde_json::json!({
                "id": file_id, "modId": mod_id, "displayName": display, "fileName": "pack.zip", "fileLength": zip.len(),
                "downloadUrl": format!("https://edge.forgecdn.net{path}"), "releaseType": 1,
                "hashes": [{"value": sha1(&zip), "algo": 1}], "fileDate": date
            }));
            self.blobs.insert(path, zip);
        }
    }

    /// Paket 500: sürüm 1.0 (900) a-1 + b + o1; sürüm 2.0 (901) a-2 + c + o2, Minecraft 1.20.2.
    fn two_versions() -> Cf {
        let mut cf = Cf::new();
        cf.add_mod(500, 4471, "Paket");
        cf.cdn_file(10, 100, 6, "a-1.jar", b"a1");
        cf.cdn_file(11, 101, 6, "b.jar", b"b");
        cf.cdn_file(10, 110, 6, "a-2.jar", b"a2");
        cf.cdn_file(12, 120, 6, "c.jar", b"c");
        cf.pack_file(
            500,
            900,
            "Paket 1.0",
            "2026-01-01T00:00:00Z",
            pack_zip(versioned(&[(10, 100), (11, 101)], "1.20.1", "1.0"), &[("overrides/config/x.toml", b"v1"), ("overrides/mods/o1.jar", b"o1")]),
        );
        cf.pack_file(
            500,
            901,
            "Paket 2.0",
            "2026-02-01T00:00:00Z",
            pack_zip(versioned(&[(10, 110), (12, 120)], "1.20.2", "2.0"), &[("overrides/config/x.toml", b"v2"), ("overrides/mods/o2.jar", b"o2")]),
        );
        cf
    }

    struct Installed {
        _srv: Server,
        tmp: tempfile::TempDir,
        store: InstanceStore,
        paths: crate::Paths,
        net: Net,
        port: u16,
        folder: String,
        cancel: CancellationToken,
    }

    /// Sürüm 1.0 kurulu; kullanıcı kendi modunu, ayarını ve bir dünyayı eklemiş.
    async fn installed_v1(cf: Cf) -> Installed {
        let srv = cf.serve().await;
        let (tmp, store, cancel) = setup();
        let paths = crate::Paths::under(tmp.path());
        let n = net(srv.port);
        let meta = install_modpack_in(&ctx(&n, srv.port), &store, 500, Some(900), &job(&cancel)).await.unwrap();
        let dir = store.path_of(&meta.folder);
        for (f, b) in [("mods/kullanici.jar", "u"), ("options.txt", "fov:90"), ("saves/Dunya/level.dat", "lvl"), ("saves/Dunya/region/r.mca", "reg")] {
            std::fs::create_dir_all(dir.join(f).parent().unwrap()).unwrap();
            std::fs::write(dir.join(f), b).unwrap();
        }
        let port = srv.port;
        Installed { _srv: srv, tmp, store, paths, net: n, port, folder: meta.folder, cancel }
    }

    impl Installed {
        fn dir(&self) -> std::path::PathBuf {
            self.store.path_of(&self.folder)
        }
        async fn switch(&self, file: u32) -> Result<InstanceMeta> {
            switch_version_in(&ctx(&self.net, self.port), &self.store, &self.paths, &self.folder, file, &job(&self.cancel)).await
        }
    }

    #[tokio::test]
    async fn switch_syncs_pack_files_and_keeps_user_files() {
        let t = installed_v1(two_versions()).await;
        let dir = t.dir();
        for f in ["mods/a-1.jar", "mods/b.jar", "mods/o1.jar"] {
            assert!(dir.join(f).exists(), "{f} v1'de olmalı");
        }
        let meta = t.switch(901).await.unwrap();

        let has = |f: &str| dir.join(f).exists();
        assert!(!has("mods/a-1.jar") && !has("mods/b.jar") && !has("mods/o1.jar"), "eski paket dosyaları silinir");
        assert!(has("mods/a-2.jar") && has("mods/c.jar") && has("mods/o2.jar"), "yeni paket dosyaları gelir");
        assert!(has("mods/kullanici.jar"), "kullanıcının modu kalır");
        assert_eq!(std::fs::read_to_string(dir.join("options.txt")).unwrap(), "fov:90", "kullanıcı ayarı kalır");
        assert_eq!(std::fs::read(dir.join("saves/Dunya/region/r.mca")).unwrap(), b"reg", "dünya kalır");
        assert_eq!(std::fs::read_to_string(dir.join("config/x.toml")).unwrap(), "v2", "paketin config'i yenilenir");
        assert!(!dir.join(INSTALLING_MARKER).exists());
        assert!(!t.tmp.path().join("instances/.vulu-tmp").exists(), "geçici klasör temizlenir");

        assert_eq!(meta.modpack_version.as_deref(), Some("Paket 2.0"));
        assert_eq!(meta.mc_version, "1.20.2");
        assert_eq!(meta.modpack_project_id.as_deref(), Some("curseforge:500"));
        let mut files = meta.pack_files.clone().unwrap();
        files.sort();
        assert_eq!(files, ["mods/a-2.jar", "mods/c.jar", "mods/o2.jar"]);
        let mut content: Vec<_> = meta.content.iter().map(|c| c.file.as_str()).collect();
        content.sort();
        assert_eq!(content, ["mods/a-2.jar", "mods/c.jar"]);
        assert_eq!(t.store.get(&t.folder).unwrap().pack_files, meta.pack_files, "diske yazıldı");

        // yedek: dünya otomatik yedeklendi
        let backups = t.paths.backups().join(&t.folder).join("Dunya");
        let zips: Vec<_> = std::fs::read_dir(&backups).unwrap().flatten().collect();
        assert_eq!(zips.len(), 1, "{zips:?}");
        assert!(zips[0].file_name().to_string_lossy().contains("-otomatik-"), "{:?}", zips[0].file_name());
    }

    #[tokio::test]
    async fn failed_switch_leaves_instance_as_it_was() {
        let mut cf = two_versions();
        cf.blobs.remove("/files/120/c.jar"); // v2'nin bir dosyası inemez
        let t = installed_v1(cf).await;
        let before = t.store.get(&t.folder).unwrap();
        let r = t.switch(901).await;
        assert!(r.is_err());
        let dir = t.dir();
        for f in ["mods/a-1.jar", "mods/b.jar", "mods/o1.jar", "mods/kullanici.jar"] {
            assert!(dir.join(f).exists(), "{f} yerinde kalmalı");
        }
        assert!(!dir.join("mods/a-2.jar").exists() && !dir.join("mods/o2.jar").exists(), "yeni dosyalar yerleştirilmedi");
        assert_eq!(std::fs::read_to_string(dir.join("config/x.toml")).unwrap(), "v1");
        let after = t.store.get(&t.folder).unwrap();
        assert_eq!(after, before, "instance.json değişmedi");
        assert!(!t.tmp.path().join("instances/.vulu-tmp").exists());
    }

    #[tokio::test]
    async fn cancelled_switch_leaves_instance_as_it_was() {
        let t = installed_v1(two_versions()).await;
        let before = t.store.get(&t.folder).unwrap();
        let c = t.cancel.clone();
        let log = move |s: &str, _: Option<u8>| {
            if s.starts_with("Dosyalar · ") {
                c.cancel();
            }
        };
        let r = switch_version_in(&ctx(&t.net, t.port), &t.store, &t.paths, &t.folder, 901, &Job { cancel: &t.cancel, log: &log }).await;
        assert!(matches!(r, Err(Error::Net(vulu_net::Error::Cancelled))), "{r:?}");
        assert!(t.dir().join("mods/a-1.jar").exists() && t.dir().join("mods/b.jar").exists());
        assert!(!t.dir().join("mods/a-2.jar").exists());
        assert_eq!(t.store.get(&t.folder).unwrap(), before);
        assert!(!t.tmp.path().join("instances/.vulu-tmp").exists());
    }

    #[tokio::test]
    async fn switch_rejects_foreign_instances_and_unknown_versions() {
        let t = installed_v1(two_versions()).await;
        let plain = t.store.create("Duz", "1.21.1", "vanilla", None).unwrap();
        let e = switch_version_in(&ctx(&t.net, t.port), &t.store, &t.paths, &plain.folder, 901, &job(&t.cancel)).await.unwrap_err();
        assert!(e.to_string().contains("CurseForge modpack'i değil"), "{e}");
        let e = t.switch(777).await.unwrap_err();
        assert!(e.to_string().contains("Sürüm bulunamadı"), "{e}");
        assert!(t.dir().join("mods/a-1.jar").exists());
    }

    #[tokio::test]
    async fn switch_without_pack_files_reads_old_version_zip() {
        let t = installed_v1(two_versions()).await;
        let mut m = t.store.get(&t.folder).unwrap();
        m.pack_files = None;
        t.store.save(&m).unwrap();
        let meta = t.switch(901).await.unwrap();
        let dir = t.dir();
        assert!(!dir.join("mods/b.jar").exists() && !dir.join("mods/o1.jar").exists(), "eski sürümün zip'inden öğrenilen dosyalar silindi");
        assert!(dir.join("mods/kullanici.jar").exists() && dir.join("mods/c.jar").exists());
        assert_eq!(meta.pack_files.as_ref().map(Vec::len), Some(3));

        // kurulu sürüm CurseForge'da bulunamıyorsa güvenle durur
        let mut m = t.store.get(&t.folder).unwrap();
        m.pack_files = None;
        m.modpack_version = Some("kayıp sürüm".into());
        t.store.save(&m).unwrap();
        let e = t.switch(900).await.unwrap_err();
        assert!(e.to_string().contains("yeniden kur"), "{e}");
        assert!(dir.join("mods/a-2.jar").exists(), "hata değişiklik yapmadı");
    }

    #[tokio::test]
    async fn switch_replaces_pending_manual_with_new_versions_list() {
        let mut cf = two_versions();
        cf.closed_file(30, 300, "kapali.jar", b"k");
        cf.pack_file(
            500,
            902,
            "Paket 3.0",
            "2026-03-01T00:00:00Z",
            pack_zip(versioned(&[(10, 110), (30, 300)], "1.20.2", "3.0"), &[]),
        );
        let t = installed_v1(cf).await;
        let meta = t.switch(902).await.unwrap();
        assert_eq!(meta.pending_manual.iter().map(|m| m.file_name.as_str()).collect::<Vec<_>>(), ["kapali.jar"]);
        assert!(meta.pack_files.unwrap().contains(&"mods/kapali.jar".to_string()), "elle dosya paket dosyası sayılır");
    }

    // --- inceleme düzeltmeleri ---

    #[tokio::test]
    async fn switch_backs_up_configs_before_replacing_them() {
        let t = installed_v1(two_versions()).await;
        std::fs::write(t.dir().join("config/x.toml"), "kullanicinin degisikligi").unwrap();
        std::fs::create_dir_all(t.dir().join("kubejs")).unwrap();
        std::fs::write(t.dir().join("kubejs/a.js"), "js").unwrap();
        t.switch(901).await.unwrap();
        assert_eq!(std::fs::read_to_string(t.dir().join("config/x.toml")).unwrap(), "v2");
        let dir = t.dir().join("surum-yedekleri");
        let zips: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(zips.len(), 1, "{zips:?} (.part kalmaz)");
        let name = &zips[0];
        assert!(name.starts_with("Paket_1.0-") && name.ends_with(".zip") && name.len() == "Paket_1.0-20260101-120000.zip".len(), "{name}");
        let mut z = zip::ZipArchive::new(std::fs::File::open(dir.join(name)).unwrap()).unwrap();
        let mut read = |n: &str| {
            let mut s = String::new();
            std::io::Read::read_to_string(&mut z.by_name(n).unwrap(), &mut s).unwrap();
            s
        };
        assert_eq!(read("options.txt"), "fov:90");
        assert_eq!(read("config/x.toml"), "kullanicinin degisikligi");
        assert_eq!(read("kubejs/a.js"), "js");
    }

    #[tokio::test]
    async fn config_backup_failure_fails_the_switch_unchanged() {
        let t = installed_v1(two_versions()).await;
        std::fs::write(t.dir().join("surum-yedekleri"), "klasör olamaz").unwrap();
        let before = t.store.get(&t.folder).unwrap();
        assert!(t.switch(901).await.is_err());
        assert_eq!(t.store.get(&t.folder).unwrap(), before);
        assert!(t.dir().join("mods/a-1.jar").exists() && !t.dir().join("mods/a-2.jar").exists());
        assert!(!t.tmp.path().join("instances/.vulu-tmp").exists());
    }

    #[tokio::test]
    async fn stage_download_failure_makes_no_world_backup() {
        let mut cf = two_versions();
        cf.blobs.remove("/files/120/c.jar");
        let t = installed_v1(cf).await;
        assert!(t.switch(901).await.is_err());
        assert!(!t.paths.backups().exists(), "indirme olmadan dünya yedeği birikmez");
        assert!(!t.dir().join("surum-yedekleri").exists());
    }

    #[test]
    fn place_staged_failure_removes_newly_created_files() {
        let tmp = tempfile::tempdir().unwrap();
        let (stage, dir) = (tmp.path().join("stage"), tmp.path().join("inst"));
        std::fs::create_dir_all(stage.join("mods")).unwrap();
        std::fs::create_dir_all(stage.join("zzz")).unwrap();
        std::fs::create_dir_all(dir.join("mods")).unwrap();
        std::fs::write(stage.join("mods/yeni.jar"), "y").unwrap();
        std::fs::write(stage.join("zzz/x"), "x").unwrap();
        std::fs::write(dir.join("zzz"), "dosya, klasör değil").unwrap(); // yerleştirmeyi bozar
        assert!(place_staged(&stage, &dir).is_err());
        assert!(!dir.join("mods/yeni.jar").exists(), "bu işlemin yarattığı dosya geri alınır");
        assert_eq!(std::fs::read_to_string(dir.join("zzz")).unwrap(), "dosya, klasör değil");
    }

    #[tokio::test]
    async fn requested_unknown_file_is_an_error_not_a_fallback() {
        let mut cf = big_cf();
        let pack = full_zip();
        cf.add_mod(500, 4471, "Büyük Paket");
        cf.pack_file(500, 900, "Büyük Paket 2.0", "2026-02-01T00:00:00Z", pack);
        let srv = cf.serve().await;
        let (tmp, store, cancel) = setup();
        let n = net(srv.port);
        let e = install_modpack_in(&ctx(&n, srv.port), &store, 500, Some(12345), &job(&cancel)).await.unwrap_err();
        assert!(e.to_string().contains("sürüm bulunamadı"), "{e}");
        assert!(instance_dirs(&tmp.path().join("instances")).is_empty());
    }

    #[tokio::test]
    async fn unsafe_manifest_file_name_is_skipped_and_install_continues() {
        let mut cf = Cf::new();
        cf.cdn_file(10, 100, 6, "a.jar", b"mod a");
        cf.files.push(serde_json::json!({
            "id": 101, "modId": 11, "displayName": "kötü", "fileName": "CON.jar", "fileLength": 1,
            "downloadUrl": "https://edge.forgecdn.net/files/101/CON.jar", "fileDate": "2026-01-01T00:00:00Z"
        }));
        cf.add_mod(11, 6, "Kötü");
        let srv = cf.serve().await;
        let (tmp, store, cancel) = setup();
        let zp = write_zip(tmp.path(), &pack_zip(manifest(&[(10, 100), (11, 101)]), &[]));
        let n = net(srv.port);
        let logs = std::sync::Mutex::new(Vec::<String>::new());
        let log = |s: &str, _: Option<u8>| logs.lock().unwrap().push(s.into());
        let meta = import_zip_in(&ctx(&n, srv.port), &store, &zp, &Job { cancel: &cancel, log: &log }).await.unwrap();
        assert_eq!(meta.content.len(), 1);
        assert!(meta.pending_manual.is_empty());
        assert!(logs.lock().unwrap().iter().any(|l| l.contains("geçersiz dosya adı")), "{:?}", logs.lock().unwrap());
    }

    #[test]
    fn stale_temp_entries_are_swept_but_fresh_ones_stay() {
        let tmp = tempfile::tempdir().unwrap();
        let store = InstanceStore::new(tmp.path());
        let t = tmp.path().join(".vulu-tmp");
        std::fs::create_dir_all(t.join("cf-switch-1-0/mods")).unwrap();
        std::fs::write(t.join("cf-switch-1-0/mods/a.jar"), "a").unwrap();
        std::fs::write(t.join("cf-1-0.zip"), "z").unwrap();
        std::fs::write(t.join("cf-1-1.zip"), "taze").unwrap();
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(2 * 3600);
        for p in [t.join("cf-1-0.zip"), t.join("cf-switch-1-0")] {
            #[cfg(windows)]
            let f = {
                use std::os::windows::fs::OpenOptionsExt;
                std::fs::OpenOptions::new().write(true).custom_flags(0x0200_0000).open(&p).unwrap()
            };
            #[cfg(not(windows))]
            let f = std::fs::File::open(&p).unwrap();
            f.set_modified(old).unwrap();
        }
        assert_eq!(sweep_stale_temp(&store, std::time::Duration::from_secs(3600)), 2);
        assert!(!t.join("cf-1-0.zip").exists() && !t.join("cf-switch-1-0").exists());
        assert!(t.join("cf-1-1.zip").exists(), "taze dosya kalır");
        std::fs::remove_file(t.join("cf-1-1.zip")).unwrap();
        sweep_stale_temp(&store, std::time::Duration::ZERO);
        assert!(!t.exists(), "boşalan klasör kaldırılır");
    }
}
