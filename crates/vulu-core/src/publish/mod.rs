//! vulu Packs yayını (yalnız admin; asıl yetki denetimi sunucuda). C# `PublishPackAsync`, `PackStore.PublishAsync`,
//! `DeletePackAsync`; vulu-api `routes/packs.js` (`POST /packs/files`, `POST /packs`, `PUT /packs/:id/roles`,
//! `DELETE /packs/:id`).

pub mod build;
pub mod check;
pub mod entries;
pub mod modrinth;

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use vulu_net::Net;

pub use build::{Built, Sources};
pub use check::{Issue, IssueKind};
pub use entries::Entry;

use crate::instances::{InstanceMeta, InstanceStore};
use crate::packs::SharedPack;
use crate::{Error, Result};

/// Seçilebilir önerilen RAM (GB; C# `PackCatalog.RamOptionsGb`).
pub const RAM_OPTIONS_GB: [u32; 4] = [4, 8, 12, 16];
/// Paket dosyası sınırı (vulu-api `LIMITS.overrides`).
pub const MAX_OVERRIDES: u64 = 200 * 1024 * 1024;
/// Bağlantı sınırı (vulu-api `POST /packs`).
pub const MAX_MODS: usize = 2000;
const IMAGE_EXTS: [&str; 4] = ["png", "jpg", "jpeg", "webp"];

/// Görsel türleri ve sınırları (vulu-api `LIMITS`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Image {
    Cover,
    Logo,
    Icon,
}

impl Image {
    fn kind(self) -> &'static str {
        match self {
            Image::Cover => "cover",
            Image::Logo => "logo",
            Image::Icon => "icon",
        }
    }
    fn limit(self) -> u64 {
        match self {
            Image::Cover => 8 * 1024 * 1024,
            Image::Logo | Image::Icon => 4 * 1024 * 1024,
        }
    }
    fn label(self) -> &'static str {
        match self {
            Image::Cover => "Kapak resmi",
            Image::Logo => "Logo",
            Image::Icon => "Simge",
        }
    }
}

/// Yayın formu.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Form {
    /// Güncellenecek paket; `None` yeni paket. Yalnız bu instance'tan yayınlanmış paket güncellenir.
    pub update: Option<String>,
    pub name: String,
    pub description: String,
    pub change_note: String,
    pub ram_gb: u32,
    /// Pakete girecek üst düzey girdiler.
    pub includes: Vec<String>,
    /// Kimler görebilir (rol kimlikleri; boş = herkes). `None`: güncellemede değişmez.
    pub roles: Option<Vec<String>>,
    /// Test paketi: bütün modlar sunucuya kopyalanır, paketi yalnız yayınlayan görür. `None`: güncellemede değişmez.
    pub mirror_all: Option<bool>,
    pub cover: Option<PathBuf>,
    pub logo: Option<PathBuf>,
    pub icon: Option<PathBuf>,
}

/// Rol (vulu-api `GET /admin/roles`).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct Role {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub color: String,
}

/// Paylaşanın seçmediği durumda önerilen RAM: instance'ın ayarı ya da yükleyiciye göre.
pub fn default_ram(meta: &InstanceMeta) -> u32 {
    if meta.ram_gb > 0 {
        meta.ram_gb
    } else if meta.loader == "vanilla" {
        4
    } else {
        8
    }
}

/// Tek tıkla güncelleme formu: paketin sunucudaki adı, açıklaması, RAM'i ve girdileri aynen; roller ve görseller
/// değişmez. Yalnız güncelleme notu yeni.
pub fn update_form(pack: &SharedPack, meta: &InstanceMeta, note: &str) -> Form {
    Form {
        update: Some(pack.id.clone()),
        name: pack.name.clone(),
        description: pack.description.clone(),
        change_note: note.to_string(),
        ram_gb: if RAM_OPTIONS_GB.contains(&pack.recommended_ram_gb) { pack.recommended_ram_gb } else { default_ram(meta) },
        includes: pack.includes.clone(),
        ..Default::default()
    }
}

/// Yeni paket için varsayılan girdiler (işaretli gelenler).
pub fn default_includes(dir: &Path, meta: &InstanceMeta) -> Vec<String> {
    entries::entries(dir, meta).into_iter().filter(|e| e.default_on).map(|e| e.path).collect()
}

/// Görsel denetimi: biçim ve boyut.
pub fn check_image(kind: Image, path: &Path) -> Result<()> {
    let ext = path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).unwrap_or_default();
    if !IMAGE_EXTS.contains(&ext.as_str()) {
        return Err(Error::Invalid(format!("{}: desteklenen biçimler PNG, JPG, WEBP.", kind.label())));
    }
    let md = std::fs::metadata(path).map_err(|_| Error::Invalid(format!("{} bulunamadı.", kind.label())))?;
    if !md.is_file() {
        return Err(Error::Invalid(format!("{} bulunamadı.", kind.label())));
    }
    if md.len() > kind.limit() {
        return Err(Error::Invalid(format!("{} {} MB'tan büyük olamaz.", kind.label(), kind.limit() / 1024 / 1024)));
    }
    Ok(())
}

/// Formu denetler ve düzeltir (boşluklar, girdiler, RAM). Hata metinleri sunucununkiyle aynı.
pub fn normalize(meta: &InstanceMeta, dir: &Path, mut form: Form) -> Result<Form> {
    form.name = form.name.trim().to_string();
    form.description = form.description.trim().to_string();
    form.change_note = form.change_note.trim().to_string();
    // Sunucu JavaScript uzunluğuyla (UTF-16 birimi) sayar
    if !(1..=40).contains(&form.name.encode_utf16().count()) {
        return Err(Error::Invalid("Paket adı 1-40 karakter olmalı.".into()));
    }
    if form.description.encode_utf16().count() > 600 {
        return Err(Error::Invalid("Açıklama en fazla 600 karakter olabilir.".into()));
    }
    if form.change_note.encode_utf16().count() > 1000 {
        return Err(Error::Invalid("Güncelleme notu en fazla 1000 karakter olabilir.".into()));
    }
    if let Some(id) = &form.update
        && meta.shared_pack_id.as_deref() != Some(id.as_str())
    {
        return Err(Error::Invalid("Bu paket bu instance'tan yayınlanmamış; güncellenemez.".into()));
    }
    // Yeni paket herkese ancak açıkça seçilirse açılır (sunucu `roles` yoksa herkese açık yayınlar)
    if form.update.is_none() && form.roles.is_none() && form.mirror_all != Some(true) {
        return Err(Error::Invalid("Yeni pakette kimlerin görebileceği seçilmeli (herkes ya da roller).".into()));
    }
    if !crate::packs::valid_version(&meta.mc_version)
        || (meta.loader != "vanilla" && !meta.loader_version.as_deref().is_some_and(crate::packs::valid_version))
        || !crate::instances::LOADERS.contains(&meta.loader.as_str())
    {
        return Err(Error::Invalid("Instance'ın sürüm bilgisi geçersiz; sunucu kabul etmez.".into()));
    }
    // Sunucudaki yazım diskle harf farkı taşıyabilir (Windows'ta yayınlanmış "Config"): diskteki gerçek ad kullanılır
    let on_disk: Vec<String> = std::fs::read_dir(dir)
        .map(|rd| rd.flatten().filter_map(|e| e.file_name().to_str().map(str::to_string)).collect())
        .unwrap_or_default();
    let mut includes: Vec<String> = Vec::new();
    for i in form.includes.iter().map(|i| i.trim()) {
        let i = on_disk.iter().find(|d| d.as_str() == i).or_else(|| on_disk.iter().find(|d| d.eq_ignore_ascii_case(i))).map_or(i, |d| d.as_str());
        if entries::valid_include(dir, i) && !includes.iter().any(|x| x.eq_ignore_ascii_case(i)) {
            includes.push(i.to_string());
        }
    }
    if includes.len() > 100 {
        return Err(Error::Invalid("En çok 100 girdi seçilebilir (sunucu fazlasını keser).".into()));
    }
    form.includes = includes;
    if !RAM_OPTIONS_GB.contains(&form.ram_gb) {
        form.ram_gb = default_ram(meta);
    }
    if let Some(roles) = &mut form.roles {
        let mut seen = std::collections::HashSet::new();
        roles.retain(|r| seen.insert(r.clone()));
    }
    for (kind, path) in [(Image::Cover, &form.cover), (Image::Logo, &form.logo), (Image::Icon, &form.icon)] {
        if let Some(p) = path {
            check_image(kind, p)?;
        }
    }
    Ok(form)
}

/// Yayın sırasında oluşan geçici zip; her durumda silinir.
struct TempZip(PathBuf);

impl TempZip {
    fn new() -> Self {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        Self(std::env::temp_dir().join(format!("vulu-publish-{}-{nanos}.zip", std::process::id())))
    }
}

impl Drop for TempZip {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Uploaded {
    file_id: String,
}

async fn upload(net: &Net, kind: &str, path: &Path) -> Result<String> {
    let r: Uploaded = net.api_post_file(&format!("/packs/files?kind={kind}"), path, "application/octet-stream").await?;
    Ok(r.file_id)
}

fn ext(path: &Path) -> String {
    format!(".{}", path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase())
}

/// Paketi hazırlar (yüklemeden): denetim aracı ve `--dry-run` için. Zip'i `zip_path`'e yazar.
pub async fn prepare(src: &Sources<'_>, meta: &InstanceMeta, dir: &Path, includes: &[String], zip_path: &Path, log: &(dyn Fn(&str) + Send + Sync)) -> Result<Built> {
    build::build(src, meta, dir, includes, zip_path, log).await
}

/// Instance'ı vulu Packs'te yayınlar ya da paketini yeni revizyonla günceller; instance kaydını pakete bağlar.
pub async fn publish(src: &Sources<'_>, store: &InstanceStore, folder: &str, form: Form, log: &(dyn Fn(&str) + Send + Sync)) -> Result<SharedPack> {
    let meta = store.get(folder)?;
    let dir = store.path_of(folder);
    let form = normalize(&meta, &dir, form)?;

    log(&format!("{} hazırlanıyor…", form.name));
    let zip = TempZip::new();
    let built = build::build(src, &meta, &dir, &form.includes, &zip.0, log).await?;
    for w in &built.warnings {
        log(w);
    }
    if built.mods.len() > MAX_MODS {
        return Err(Error::Invalid(format!("Pakette {} bağlantı var; sunucu en çok {MAX_MODS} kabul eder.", built.mods.len())));
    }
    if built.zip_size > MAX_OVERRIDES {
        return Err(Error::Invalid("Paket dosyaları 200 MB'ı aşıyor. Büyük klasörleri (ör. resourcepacks) çıkarmayı dene.".into()));
    }

    log(&format!("{} yükleniyor ({} dosya, {} bağlantı)…", form.name, built.files, built.mods.len()));
    let overrides = upload(src.net, "overrides", &zip.0).await?;
    let mut body = serde_json::json!({
        "name": form.name,
        "description": form.description,
        "changeNote": form.change_note,
        "mcVersion": meta.mc_version,
        "loader": meta.loader,
        "loaderVersion": meta.loader_version,
        "recommendedRamGb": form.ram_gb,
        "mods": built.mods,
        "includes": form.includes,
        "overridesFileId": overrides,
    });
    if let Some(id) = &form.update {
        body["id"] = id.clone().into();
    }
    if let Some(roles) = &form.roles {
        body["roles"] = roles.clone().into();
    }
    if let Some(on) = form.mirror_all {
        body["mirrorAll"] = on.into();
        if on {
            // Sunucu test paketinde rolleri okumaz; bu alanı tanımayan eski sunucu ise geçersiz listeyi reddeder,
            // böylece paket yanlışlıkla herkese açılmaz
            body["roles"] = "author".into();
        }
    }
    // Görsel seçilmezse sunucudaki kalır (kaldırma yok: yanlışlıkla silinmesin)
    for (kind, path) in [(Image::Cover, &form.cover), (Image::Logo, &form.logo), (Image::Icon, &form.icon)] {
        if let Some(p) = path {
            let id = upload(src.net, kind.kind(), p).await?;
            body[format!("{}FileId", kind.kind())] = id.into();
            body[format!("{}Ext", kind.kind())] = ext(p).into();
        }
    }
    let pack: SharedPack = src.net.api_post("/packs", &body).await?;

    // Yükleme sürerken launcher instance kaydına yazmış olabilir: güncel kayıt okunur, yalnız paket alanları değişir
    // (instance o arada silinmiş ya da taşınmışsa kayıt yeniden yaratılmaz)
    let mut meta = store
        .get(folder)
        .map_err(|e| Error::Invalid(format!("Paket yayınlandı (rev {}) ama instance kaydı okunamadı, bağ yazılmadı: {e}", pack.revision)))?;
    meta.shared_pack_id = Some(pack.id.clone());
    meta.shared_pack_revision = pack.revision;
    meta.description = Some(form.description.clone());
    // Yalnız pakete bağlantı olarak girenler "paketten" sayılır: yükleme sürerken eklenen mod sonraki güncellemede silinmesin
    let sent: HashSet<String> = built.mods.iter().map(|m| entries::key(&m.file)).collect();
    for c in &mut meta.content {
        if sent.contains(&entries::key(&c.file)) {
            c.from_pack = true;
        }
    }
    store
        .save(&meta)
        .map_err(|e| Error::Invalid(format!("Paket yayınlandı (rev {}) ama instance kaydı yazılamadı: {e}", pack.revision)))?;
    log(&format!("{} vulu Packs'te yayınlandı (rev {}).", pack.name, pack.revision));
    Ok(pack)
}

pub async fn roles(net: &Net) -> Result<Vec<Role>> {
    Ok(net.api_get("/admin/roles").await?)
}

/// Yalnız kimlerin görebileceği değişir; yeni revizyon açılmaz.
pub async fn set_roles(net: &Net, id: &str, roles: &[String]) -> Result<()> {
    let path = format!("/packs/{}/roles", crate::curseforge::enc(id));
    let _: serde_json::Value = net.api_put(&path, &serde_json::json!({ "roles": roles })).await?;
    Ok(())
}

/// Paketi vulu Packs'ten kaldırır; kuranların instance'ları yerinde kalır.
pub async fn delete(net: &Net, id: &str) -> Result<()> {
    let _: serde_json::Value = net.api_delete(&format!("/packs/{}", crate::curseforge::enc(id))).await?;
    Ok(())
}

#[cfg(test)]
mod tests;
