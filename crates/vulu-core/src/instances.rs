//! Instance deposu: `instances/<klasör>/instance.json` (C# `InstanceStore`, camelCase). Kullandığımız alanlar tipli;
//! bilinmeyenler (`updateHistory` ayrıntıları, ileride eklenenler) olduğu gibi korunur.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{Error, Result};

pub const META_FILE: &str = "instance.json";
/// Paket kurulumu sürerken instance klasörüne konur, başarıda silinir; çökmüş kurulumun izi.
pub const INSTALLING_MARKER: &str = ".installing";
pub const LOADERS: [&str; 5] = ["vanilla", "fabric", "quilt", "forge", "neoforge"];
/// Launcher'la gelen hazır paketlerin klasörleri; kullanıcı instance'ı bunları kullanamaz.
const RESERVED: [&str; 1] = ["Vanilla"];

type Extra = serde_json::Map<String, serde_json::Value>;

/// Instance'a kurulmuş içerik (mod, kaynak paketi, shader).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledContent {
    /// "curseforge"; boş/None Modrinth.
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
    /// Instance klasörüne göre yol: "mods/sodium.jar".
    #[serde(default)]
    pub file: String,
    #[serde(default)]
    pub icon_url: Option<String>,
    #[serde(default)]
    pub from_pack: bool,
    #[serde(flatten)]
    pub extra: Extra,
}

fn mod_type() -> String {
    "mod".into()
}

/// Yedeklenen dosya: asıl yeri (örn. "mods/x.jar.disabled") ve yedeğin yeri ("mod-yedekleri/...").
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModBackupFile {
    #[serde(default)]
    pub file: String,
    #[serde(default)]
    pub backup: String,
}

/// Bir mod güncellemesi: eski sürümün içerik kaydı ve yedeklenen dosyaları (geri almak için).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModUpdateRecord {
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub project_id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub from: String,
    #[serde(default)]
    pub to: String,
    #[serde(default)]
    pub date: String,
    /// Güncellemeden önceki kayıt; dosya elle eklenmişse boş.
    #[serde(default)]
    pub old_content: Option<InstalledContent>,
    #[serde(default)]
    pub backups: Vec<ModBackupFile>,
}

/// CurseForge'un elle indirilmesini istediği dosya (C# `ManualDownload`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManualDownload {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub folder: String,
    #[serde(default)]
    pub file_name: String,
    #[serde(default)]
    pub sha1: Option<String>,
    #[serde(default)]
    pub length: u64,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub file_id: Option<String>,
    #[serde(default = "mod_type")]
    pub r#type: String,
    #[serde(default)]
    pub icon_url: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// Yalnız bu pakette geçerli oyun ayarları; boş alan Ayarlar'daki değerdir.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PackGame {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub java_path: Option<String>,
    /// Ayarlar'dakilere eklenir.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jvm_args: Option<String>,
    /// İkisi de doluysa geçerli.
    #[serde(skip_serializing_if = "is_zero")]
    pub width: u32,
    #[serde(skip_serializing_if = "is_zero")]
    pub height: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fullscreen: Option<bool>,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

impl PackGame {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Oyun açılırken kullanılacak ayarlar.
    pub fn over(&self, s: &crate::settings::Settings) -> crate::settings::Settings {
        let mut s = s.clone();
        if let Some(j) = self.java_path.as_deref().map(str::trim).filter(|j| !j.is_empty()) {
            s.java_mode = Some("custom".into());
            s.custom_java_path = Some(j.into());
        }
        if let Some(a) = self.jvm_args.as_deref().map(str::trim).filter(|a| !a.is_empty()) {
            s.jvm_args = Some(format!("{} {a}", s.jvm_args.as_deref().unwrap_or("")).trim().into());
        }
        if self.width > 0 && self.height > 0 {
            (s.game_width, s.game_height) = (self.width, self.height);
        }
        s.fullscreen = self.fullscreen.unwrap_or(s.fullscreen);
        s
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstanceMeta {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub mc_version: String,
    #[serde(default = "vanilla")]
    pub loader: String,
    #[serde(default)]
    pub loader_version: Option<String>,
    /// 0 = ayarlardaki varsayılan.
    #[serde(default)]
    pub ram_gb: u32,
    #[serde(default, skip_serializing_if = "PackGame::is_empty")]
    pub game: PackGame,
    /// Modpack'in simgesi (CurseForge kurulumunda).
    #[serde(default)]
    pub icon_url: Option<String>,
    /// Modpack'ten kurulduysa projenin kimliği: CurseForge'da `curseforge:<id>`.
    #[serde(default)]
    pub modpack_project_id: Option<String>,
    #[serde(default)]
    pub modpack_version: Option<String>,
    /// Modpack'in getirdiği içerik dosyaları (mods/, resourcepacks/, shaderpacks/); sürüm değişince bunlar yenisiyle
    /// eşitlenir. Eski kurulumlarda yok (null).
    #[serde(default)]
    pub pack_files: Option<Vec<String>>,
    #[serde(default)]
    pub shared_pack_id: Option<String>,
    #[serde(default)]
    pub shared_pack_revision: u32,
    #[serde(default)]
    pub description: Option<String>,
    /// C# `DateTime` metni; olduğu gibi saklanır.
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub content: Vec<InstalledContent>,
    #[serde(default)]
    pub pending_manual: Vec<ManualDownload>,
    /// Mod güncellemeleri (proje başına son kayıt geri alınabilir).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub update_history: Vec<ModUpdateRecord>,
    #[serde(flatten)]
    pub extra: Extra,
    /// Klasör adı; dosyaya yazılmaz.
    #[serde(skip)]
    pub folder: String,
}

fn vanilla() -> String {
    "vanilla".into()
}

pub struct InstanceStore {
    root: PathBuf,
}

impl InstanceStore {
    pub fn new(instances_dir: &Path) -> Self {
        Self { root: instances_dir.to_path_buf() }
    }

    pub fn path_of(&self, folder: &str) -> PathBuf {
        self.root.join(folder)
    }

    /// Okunabilen bütün instance'lar, oluşturulma sırasıyla.
    pub fn list(&self) -> Vec<InstanceMeta> {
        let Ok(rd) = std::fs::read_dir(&self.root) else { return vec![] };
        let mut out: Vec<InstanceMeta> =
            rd.flatten().filter_map(|e| e.file_name().to_str().and_then(|n| self.try_load(n))).collect();
        out.sort_by(|a, b| a.created_at.cmp(&b.created_at));
        out
    }

    /// Klasörde kurulum işareti var mı (sembolik bağ izlenmez).
    fn is_marked(&self, folder: &str) -> bool {
        std::fs::symlink_metadata(self.path_of(folder).join(INSTALLING_MARKER)).is_ok()
    }

    /// Kurulum başlarken işaret koyar.
    pub fn mark_installing(&self, folder: &str) -> Result<()> {
        let p = self.path_of(folder).join(INSTALLING_MARKER);
        std::fs::write(&p, b"").map_err(|e| Error::io(&p, e))
    }

    /// Kurulum bitince işareti kaldırır; instance listede görünür olur.
    pub fn finish_install(&self, folder: &str) -> Result<()> {
        let p = self.path_of(folder).join(INSTALLING_MARKER);
        std::fs::remove_file(&p).map_err(|e| Error::io(&p, e))
    }

    /// Yarım kalan kurulumun klasörünü (işaretli de olsa) siler; yalnız kurulumun kendi hata temizliği için.
    pub(crate) fn discard(&self, folder: &str) -> Result<()> {
        if !valid_folder(folder) || is_reserved(folder) {
            return Err(Error::Invalid("Geçersiz instance klasörü.".into()));
        }
        let p = self.path_of(folder);
        std::fs::remove_dir_all(&p).map_err(|e| Error::io(&p, e))
    }

    /// Açılışta: kurulum işareti taşıyan (çökmüş kurulum) klasörleri siler, adlarını döndürür.
    /// Yalnız doğrudan altındaki gerçek klasörlere bakar; sembolik bağları izlemez. Kurulum sürerken çağrılmamalı.
    pub fn sweep_unfinished(&self) -> Vec<String> {
        let Ok(rd) = std::fs::read_dir(&self.root) else { return vec![] };
        let mut swept = Vec::new();
        for e in rd.flatten() {
            let Some(name) = e.file_name().to_str().map(str::to_string) else { continue };
            if !e.file_type().is_ok_and(|t| t.is_dir()) || !valid_folder(&name) || !self.is_marked(&name) {
                continue;
            }
            // Silinemeyen klasör işaretli kalır, gizli durur; bir sonraki açılışta yeniden denenir
            if std::fs::remove_dir_all(e.path()).is_ok() {
                swept.push(name);
            }
        }
        swept.sort();
        swept
    }

    pub fn try_load(&self, folder: &str) -> Option<InstanceMeta> {
        if !valid_folder(folder) || is_reserved(folder) || self.is_marked(folder) {
            return None;
        }
        let bytes = std::fs::read(self.path_of(folder).join(META_FILE)).ok()?;
        let mut meta: InstanceMeta = serde_json::from_slice(&bytes).ok()?;
        meta.folder = folder.to_string();
        Some(meta)
    }

    pub fn get(&self, folder: &str) -> Result<InstanceMeta> {
        self.try_load(folder).ok_or_else(|| Error::Invalid(format!("Instance bulunamadı: {folder}")))
    }

    pub fn find_by_pack(&self, pack_id: &str) -> Option<InstanceMeta> {
        self.list().into_iter().find(|m| m.shared_pack_id.as_deref() == Some(pack_id))
    }

    pub fn save(&self, meta: &InstanceMeta) -> Result<()> {
        if !valid_folder(&meta.folder) || is_reserved(&meta.folder) {
            return Err(Error::Invalid("Geçersiz instance klasörü.".into()));
        }
        let json = serde_json::to_vec_pretty(meta).expect("instance.json");
        crate::fsutil::write_atomic(&self.path_of(&meta.folder).join(META_FILE), &json)
    }

    /// Yeni instance: klasörü açar, bilgiyi kaydeder.
    pub fn create(&self, name: &str, mc_version: &str, loader: &str, loader_version: Option<&str>) -> Result<InstanceMeta> {
        self.create_at(self.unique_folder(name.trim()), name, mc_version, loader, loader_version)
    }

    fn create_at(&self, folder: String, name: &str, mc_version: &str, loader: &str, loader_version: Option<&str>) -> Result<InstanceMeta> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 40 {
            return Err(Error::Invalid("Instance adı 1-40 karakter olmalı.".into()));
        }
        if !LOADERS.contains(&loader) {
            return Err(Error::Invalid(format!("Bilinmeyen mod yükleyici: {loader}")));
        }
        let lv = loader_version.map(str::trim).filter(|v| !v.is_empty());
        if loader != "vanilla" && lv.is_none() {
            return Err(Error::Invalid("Mod yükleyici sürümü seçilmedi.".into()));
        }
        let meta = InstanceMeta {
            name: name.to_string(),
            mc_version: mc_version.trim().to_string(),
            loader: loader.to_string(),
            loader_version: if loader == "vanilla" { None } else { lv.map(str::to_string) },
            created_at: now_iso(),
            folder,
            ..Default::default()
        };
        self.save(&meta)?;
        Ok(meta)
    }

    /// Kullanıcının kendi instance'ı (C# `InstanceStore.Create` + arayüz doğrulaması): ad 1-40 karakter, kontrol karakteri
    /// yok, başka bir instance'ın adıyla (büyük/küçük harf farksız) çakışmaz; sürüm adları dosya/yol karakteri taşımaz.
    /// Hata olursa klasör açılmaz (ya da açıldıysa silinir).
    pub fn create_custom(&self, name: &str, mc_version: &str, loader: &str, loader_version: Option<&str>) -> Result<InstanceMeta> {
        self.create_custom_hooked(name, mc_version, loader, loader_version, &|_| {})
    }

    /// `create_custom`; `hook(klasör)` klasör adı seçildikten sonra, yazmadan önce çağrılır (testler yarışı taklit eder).
    pub(crate) fn create_custom_hooked(
        &self,
        name: &str,
        mc_version: &str,
        loader: &str,
        loader_version: Option<&str>,
        hook: &dyn Fn(&str),
    ) -> Result<InstanceMeta> {
        let name = name.trim();
        self.check_name(name, None)?;
        check_versions(mc_version.trim(), loader, loader_version)?;
        let folder = self.unique_folder(name);
        hook(&folder);
        // Yazım yarıda kalırsa yalnız bu çağrının seçtiği klasör silinir
        self.create_at(folder.clone(), name, mc_version, loader, loader_version).inspect_err(|_| {
            let _ = std::fs::remove_dir_all(self.path_of(&folder));
        })
    }

    /// Ad kuralları; `folder` düzenlenen instance'ın kendisidir (adı kendisiyle çakışmaz).
    fn check_name(&self, name: &str, folder: Option<&str>) -> Result<()> {
        if name.is_empty() || name.chars().count() > 40 {
            return Err(Error::Invalid("Instance adı 1-40 karakter olmalı.".into()));
        }
        if name.chars().any(char::is_control) {
            return Err(Error::Invalid("Instance adı özel karakter içeremez.".into()));
        }
        if self.list().iter().any(|m| Some(m.folder.as_str()) != folder && m.name.trim().to_lowercase() == name.to_lowercase()) {
            return Err(Error::Invalid(format!("\"{name}\" adlı bir instance zaten var.")));
        }
        Ok(())
    }

    /// Kullanıcının kendi instance'ının adını, Minecraft sürümünü ve yükleyicisini değiştirir; klasörü, dünyaları ve
    /// içeriği aynı kalır. vulu paketi değiştirilemez; modpack'in yalnız adı değişir (sürümünü modpack belirler).
    pub fn edit(&self, folder: &str, name: &str, mc_version: &str, loader: &str, loader_version: Option<&str>) -> Result<InstanceMeta> {
        let mut meta = self.get(folder)?;
        if meta.shared_pack_id.is_some() {
            return Err(Error::Invalid("vulu paketi düzenlenemez.".into()));
        }
        let (name, mc) = (name.trim(), mc_version.trim());
        self.check_name(name, Some(folder))?;
        let lv = loader_version.map(str::trim).filter(|v| !v.is_empty() && loader != "vanilla");
        if mc != meta.mc_version || loader != meta.loader || lv != meta.loader_version.as_deref() {
            if meta.modpack_project_id.is_some() {
                return Err(Error::Invalid("Modpack'in sürümü Sürüm sekmesinden değiştirilir.".into()));
            }
            check_versions(mc, loader, lv)?;
            meta.mc_version = mc.into();
            meta.loader = loader.into();
            meta.loader_version = lv.map(str::to_string);
        }
        meta.name = name.into();
        self.save(&meta)?;
        Ok(meta)
    }

    /// Yalnız instance.json'u olan klasör silinir.
    pub fn delete(&self, folder: &str) -> Result<()> {
        self.get(folder)?;
        let p = self.path_of(folder);
        std::fs::remove_dir_all(&p).map_err(|e| Error::io(&p, e))
    }

    /// Paketi dünyaları, modları ve ayarlarıyla kopyalar; günlükler gitmez. vulu paketinin kopyası paketten bağımsızdır:
    /// güncelleme almaz, içeriği serbestçe değiştirilir. Yarıda kalan kopya silinir. `progress(biten, toplam)` bayt.
    pub fn duplicate(&self, folder: &str, cancel: &vulu_net::CancellationToken, progress: &dyn Fn(u64, u64)) -> Result<InstanceMeta> {
        const SKIP: [&str; 6] = ["logs", "crash-reports", ".cache", "debug", META_FILE, INSTALLING_MARKER];
        let src = self.get(folder)?;
        let from = self.path_of(folder);
        let mut files = Vec::new();
        let mut dirs = Vec::new();
        for e in std::fs::read_dir(&from).map_err(|e| Error::io(&from, e))? {
            let name = e.map_err(|e| Error::io(&from, e))?.file_name();
            let skip = name.to_str().is_some_and(|n| SKIP.iter().any(|s| s.eq_ignore_ascii_case(n)) || crate::game_marker::is_marker(n));
            if !skip {
                collect(&from, Path::new(&name), 0, &mut dirs, &mut files)?;
            }
        }
        let name = self.copy_name(if src.name.trim().is_empty() { folder } else { src.name.trim() });
        let mut meta = InstanceMeta { name: name.clone(), folder: self.unique_folder(&name), created_at: now_iso(), ..src };
        if meta.shared_pack_id.take().is_some() {
            meta.shared_pack_revision = 0;
            meta.pack_files = None;
            for c in &mut meta.content {
                c.from_pack = false;
            }
        }
        let to = self.path_of(&meta.folder);
        std::fs::create_dir_all(&to).map_err(|e| Error::io(&to, e))?;
        // işaret önce: launcher kopyalarken kapanırsa yarım klasör açılışta süpürülür
        let done = (|| {
            self.mark_installing(&meta.folder)?;
            for d in &dirs {
                let d = to.join(d);
                std::fs::create_dir_all(&d).map_err(|e| Error::io(&d, e))?;
            }
            let total: u64 = files.iter().map(|f| f.1).sum();
            let mut copied = 0;
            for (f, size) in &files {
                if cancel.is_cancelled() {
                    return Err(Error::Invalid("Kopyalama iptal edildi.".into()));
                }
                std::fs::copy(from.join(f), to.join(f)).map_err(|e| Error::io(&from.join(f), e))?;
                copied += size;
                progress(copied, total);
            }
            self.save(&meta)?;
            self.finish_install(&meta.folder)
        })();
        if let Err(e) = done {
            let _ = self.discard(&meta.folder);
            return Err(e);
        }
        Ok(meta)
    }

    /// "Ad (kopya)", doluysa "Ad (kopya 2)"…; 40 karaktere sığar.
    fn copy_name(&self, name: &str) -> String {
        let taken: Vec<String> = self.list().iter().map(|m| m.name.trim().to_lowercase()).collect();
        // kopyanın kopyası: "Ad (kopya) (kopya)" olmasın
        let base = name.rfind(" (kopya").filter(|_| name.ends_with(')')).map_or(name, |i| &name[..i]);
        (1..)
            .map(|i| {
                let tail = if i == 1 { " (kopya)".to_string() } else { format!(" (kopya {i})") };
                let head: String = base.chars().take(40 - tail.chars().count()).collect();
                format!("{}{tail}", head.trim_end())
            })
            .find(|n| !taken.contains(&n.to_lowercase()))
            .expect("sonsuz sıra")
    }

    fn unique_folder(&self, name: &str) -> String {
        let base = slug(name);
        let mut folder = base.clone();
        let mut i = 2;
        while is_reserved(&folder) || self.path_of(&folder).exists() {
            folder = format!("{base}-{i}");
            i += 1;
        }
        folder
    }
}

/// `root/rel` altındaki klasörler ve dosyalar (göreli yol, boyut). Bağlar izlenir; döngüye karşı derinlik sınırlı.
fn collect(root: &Path, rel: &Path, depth: u32, dirs: &mut Vec<PathBuf>, files: &mut Vec<(PathBuf, u64)>) -> Result<()> {
    let p = root.join(rel);
    let md = std::fs::metadata(&p).map_err(|e| Error::io(&p, e))?;
    if !md.is_dir() {
        files.push((rel.to_path_buf(), md.len()));
        return Ok(());
    }
    if depth > 40 {
        return Err(Error::Invalid(format!("Klasör çok derin: {}", p.display())));
    }
    dirs.push(rel.to_path_buf());
    for e in std::fs::read_dir(&p).map_err(|e| Error::io(&p, e))? {
        collect(root, &rel.join(e.map_err(|e| Error::io(&p, e))?.file_name()), depth + 1, dirs, files)?;
    }
    Ok(())
}

/// C# `UniqueFolder` kuralı: NFD, yalnız ASCII harf/rakam; boşluk, `-`, `_` tek tire; en çok 32 karakter.
pub fn slug(name: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    let mut s = String::new();
    for c in name.nfd() {
        if c.is_ascii_alphanumeric() {
            s.push(c);
        } else if matches!(c, ' ' | '-' | '_') && !s.is_empty() && !s.ends_with('-') {
            s.push('-');
        }
    }
    let mut out = s.trim_matches('-').to_string();
    if out.is_empty() {
        out = "instance".into();
    }
    if out.len() > 32 {
        out = out[..32].trim_matches('-').to_string();
    }
    out
}

/// Kullanıcının seçtiği sürümler: adları dosya/yol karakteri taşımaz, yükleyici tanınır, Minecraft 1.13 ya da sonrasıdır.
fn check_versions(mc: &str, loader: &str, loader_version: Option<&str>) -> Result<()> {
    if !LOADERS.contains(&loader) {
        return Err(Error::Invalid(format!("Bilinmeyen mod yükleyici: {loader}")));
    }
    if !plain_version(mc) {
        return Err(Error::Invalid("Minecraft sürümü seçilmedi ya da geçersiz.".into()));
    }
    if loader != "vanilla" && !loader_version.map(str::trim).is_some_and(plain_version) {
        return Err(Error::Invalid("Mod yükleyici sürümü seçilmedi ya da geçersiz.".into()));
    }
    if !modern_mc(mc) {
        return Err(Error::Invalid("Bu Minecraft sürümü (1.13 öncesi) desteklenmiyor.".into()));
    }
    Ok(())
}

/// Launcher'ın çalıştırabildiği Minecraft sürümü: 1.13 ve sonrası ya da yeni yıl şeması (26.x).
fn modern_mc(v: &str) -> bool {
    let mut p = v.split('.').map(|x| x.parse::<u32>());
    match (p.next(), p.next()) {
        (Some(Ok(a)), Some(Ok(b))) => a > 1 || (a == 1 && b >= 13),
        _ => false,
    }
}

/// Sürüm adı dosya/yol karakteri taşımaz: harf, rakam ve `. _ + -`.
fn plain_version(v: &str) -> bool {
    !v.is_empty() && v.len() <= 64 && v.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-')) && !v.starts_with('.')
}

fn is_reserved(folder: &str) -> bool {
    RESERVED.iter().any(|r| r.eq_ignore_ascii_case(folder))
}

fn valid_folder(folder: &str) -> bool {
    const BAD: &[char] = &['/', '\\', ':', '*', '?', '"', '<', '>', '|', '\0'];
    !folder.trim().is_empty() && !folder.contains(BAD) && !folder.trim_matches('.').is_empty()
}

/// UTC şimdi, C#'ın yazdığı biçimde: `2026-12-05T15:56:57.1237148Z`.
pub fn now_iso() -> String {
    let d = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    let secs = d.as_secs() as i64;
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Howard Hinnant'ın civil_from_days algoritması
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:07}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60,
        d.subsec_nanos() / 100
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pack_game_settings_go_over_the_general_ones() {
        use crate::settings::Settings;
        let general = Settings { jvm_args: Some("-Da=1".into()), game_width: 800, game_height: 600, fullscreen: true, ..Default::default() };
        assert_eq!(PackGame::default().over(&general), general, "boşsa genel ayar");
        let own = PackGame { java_path: Some(" C:/j/java.exe ".into()), jvm_args: Some("-Db=2".into()), width: 1280, height: 0, fullscreen: Some(false) };
        let s = own.over(&general);
        assert_eq!((s.java_mode(), s.custom_java_path.as_deref(), s.jvm_args.as_deref()), ("custom", Some("C:/j/java.exe"), Some("-Da=1 -Db=2")));
        assert_eq!((s.game_width, s.game_height, s.fullscreen), (800, 600, false), "yarım boyut sayılmaz");
        let raw = serde_json::to_value(InstanceMeta::default()).unwrap();
        assert!(raw.get("game").is_none(), "boşken yazılmaz");
        let back: InstanceMeta = serde_json::from_value(serde_json::to_value(InstanceMeta { game: own.clone(), ..Default::default() }).unwrap()).unwrap();
        assert_eq!(back.game, own);
    }

    #[test]
    fn edit_changes_name_and_versions_but_not_the_folder() {
        let d = tempfile::tempdir().unwrap();
        let store = InstanceStore::new(d.path());
        let m = store.create("Paket", "1.21.1", "fabric", Some("0.16")).unwrap();
        store.create("Başka", "1.21.1", "vanilla", None).unwrap();
        let e = store.edit(&m.folder, " Yeni Ad ", "1.21.4", "vanilla", Some("0.16")).unwrap();
        assert_eq!((e.name.as_str(), e.mc_version.as_str(), e.loader.as_str(), e.loader_version.as_deref()), ("Yeni Ad", "1.21.4", "vanilla", None));
        assert_eq!(store.get(&m.folder).unwrap(), e, "aynı klasörde kalır");
        assert!(store.edit(&m.folder, "yeni ad", "1.21.4", "vanilla", None).is_ok(), "kendi adıyla çakışmaz");
        for (name, mc, loader, lv) in [("BAŞKA", "1.21.4", "vanilla", None), ("", "1.21.4", "vanilla", None), ("x", "../1", "vanilla", None), ("x", "1.21.4", "forge", None), ("x", "1.12.2", "vanilla", None)] {
            assert!(store.edit(&m.folder, name, mc, loader, lv).is_err(), "{name} {mc} {loader}");
        }
        let mut pack = store.get(&m.folder).unwrap();
        pack.modpack_project_id = Some("curseforge:1".into());
        store.save(&pack).unwrap();
        assert!(store.edit(&m.folder, "Modpack", "1.21.4", "vanilla", None).is_ok());
        assert!(store.edit(&m.folder, "Modpack", "1.21.1", "vanilla", None).is_err(), "sürümünü modpack belirler");
        pack.shared_pack_id = Some("p".into());
        store.save(&pack).unwrap();
        assert!(store.edit(&m.folder, "x", "1.21.4", "vanilla", None).is_err());
    }

    #[test]
    fn duplicate_copies_everything_but_logs_and_detaches_from_the_pack() {
        let d = tempfile::tempdir().unwrap();
        let store = InstanceStore::new(d.path());
        let mut m = store.create("Paket", "1.21.1", "fabric", Some("0.16")).unwrap();
        m.shared_pack_id = Some("p1".into());
        m.shared_pack_revision = 4;
        m.content = vec![InstalledContent { project_id: "x".into(), file: "mods/x.jar".into(), from_pack: true, ..Default::default() }];
        store.save(&m).unwrap();
        for f in ["mods/x.jar", "saves/D/level.dat", "saves/D/region/r.mca", "options.txt", "logs/latest.log", ".vulu-oyun"] {
            let p = store.path_of(&m.folder).join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b"12345").unwrap();
        }
        std::fs::create_dir_all(store.path_of(&m.folder).join("resourcepacks")).unwrap();
        let cancel = vulu_net::CancellationToken::new();
        let last = std::cell::Cell::new((0, 0));
        let c = store.duplicate(&m.folder, &cancel, &|a, b| last.set((a, b))).unwrap();
        assert_eq!(last.get(), (20, 20));
        let dir = store.path_of(&c.folder);
        for f in ["mods/x.jar", "saves/D/level.dat", "saves/D/region/r.mca", "options.txt", "resourcepacks"] {
            assert!(dir.join(f).exists(), "{f}");
        }
        assert!(!dir.join("logs").exists() && !dir.join(".vulu-oyun").exists() && !dir.join(INSTALLING_MARKER).exists());
        let c = store.get(&c.folder).unwrap();
        assert_eq!((c.name.as_str(), c.shared_pack_id, c.shared_pack_revision, c.content[0].from_pack), ("Paket (kopya)", None, 0, false));
        assert_eq!(store.get(&m.folder).unwrap(), m, "asıl paket değişmez");
        assert_eq!(store.duplicate(&c.folder, &cancel, &|_, _| {}).unwrap().name, "Paket (kopya 2)");
        // iptal: yarım klasör kalmaz
        cancel.cancel();
        assert!(store.duplicate(&m.folder, &cancel, &|_, _| {}).is_err());
        assert_eq!(std::fs::read_dir(d.path()).unwrap().count(), 3);
        // uzun ad 40 karaktere sığar
        let long = store.copy_name(&"ş".repeat(40));
        assert_eq!(long.chars().count(), 40);
    }

    #[test]
    fn slug_matches_csharp_rule() {
        assert_eq!(slug("vulu resmi"), "vulu-resmi");
        assert_eq!(slug("Fabulously Optimized"), "Fabulously-Optimized");
        assert_eq!(slug("Şeker  Çiçek_Gölü"), "Seker-Cicek-Golu");
        assert_eq!(slug("Kılıç İnşa"), "Klc-Insa", "ı ayrışmaz, düşer; İ → I");
        assert_eq!(slug("--- !!! ---"), "instance");
        assert_eq!(slug(&format!("{}-bbb", "a".repeat(31))), "a".repeat(31));
    }

    #[test]
    fn create_uses_unique_folders_and_reserved_names() {
        let dir = tempfile::tempdir().unwrap();
        let store = InstanceStore::new(dir.path());
        let a = store.create("Paket", "1.21.1", "fabric", Some("0.16.0")).unwrap();
        let b = store.create("Paket", "1.21.1", "vanilla", Some("yok sayılır")).unwrap();
        let v = store.create("vanilla", "1.21.1", "vanilla", None).unwrap();
        assert_eq!((a.folder.as_str(), b.folder.as_str(), v.folder.as_str()), ("Paket", "Paket-2", "vanilla-2"));
        assert_eq!(b.loader_version, None);
        assert!(store.create("x", "1.21.1", "forge", None).is_err());
        assert!(store.create("x", "1.21.1", "rift", Some("1")).is_err());
        assert_eq!(store.list().len(), 3);
        assert!(a.created_at.ends_with('Z') && a.created_at.len() == 28, "{}", a.created_at);
    }

    #[test]
    fn create_custom_validates_name_and_versions_without_leaving_folders() {
        let dir = tempfile::tempdir().unwrap();
        let store = InstanceStore::new(dir.path());
        let a = store.create_custom("  Benim Dünyam ", "1.21.1", "fabric", Some("0.16.9")).unwrap();
        assert_eq!((a.name.as_str(), a.folder.as_str(), a.loader_version.as_deref()), ("Benim Dünyam", "Benim-Dunyam", Some("0.16.9")));
        let count = || std::fs::read_dir(dir.path()).unwrap().count();
        assert_eq!(count(), 1);
        for (name, mc, loader, lv) in [
            ("", "1.21.1", "vanilla", None),
            ("   ", "1.21.1", "vanilla", None),
            (&"a".repeat(41)[..], "1.21.1", "vanilla", None),
            ("tab\there", "1.21.1", "vanilla", None),
            ("benim dünyam", "1.21.1", "vanilla", None),
            ("BENIM DÜNYAM", "1.21.1", "vanilla", None),
            ("Yeni", "", "vanilla", None),
            ("Yeni", "1.21/../x", "vanilla", None),
            ("Yeni", "1.21.1", "rift", Some("1")),
            ("Yeni", "1.21.1", "forge", None),
            ("Yeni", "1.21.1", "forge", Some("  ")),
            ("Yeni", "1.21.1", "forge", Some("../../x")),
        ] {
            assert!(store.create_custom(name, mc, loader, lv).is_err(), "{name:?} {mc:?} {loader:?} {lv:?}");
            assert_eq!(count(), 1, "hatalı istek klasör bırakmamalı: {name:?}");
        }
        // vanilla'da yükleyici sürümü yok sayılır
        let v = store.create_custom("Duz", "1.21.1", "vanilla", Some("../x")).unwrap();
        assert_eq!(v.loader_version, None);
        assert_eq!(store.list().len(), 2);
    }

    #[test]
    fn create_custom_rejects_legacy_minecraft_versions() {
        let dir = tempfile::tempdir().unwrap();
        let store = InstanceStore::new(dir.path());
        for bad in ["1.12.2", "1.8.9", "1.7"] {
            assert!(store.create_custom("Eski", bad, "vanilla", None).is_err(), "{bad}");
        }
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
        for (i, ok) in ["1.13", "1.21.1", "26.3"].iter().enumerate() {
            store.create_custom(&format!("Yeni{i}"), ok, "vanilla", None).unwrap();
        }
    }

    #[test]
    fn create_custom_failure_removes_only_its_own_folder() {
        let dir = tempfile::tempdir().unwrap();
        let store = InstanceStore::new(dir.path());
        let r = store.create_custom_hooked("Yeni", "1.21.1", "vanilla", None, &|folder| {
            // başka bir işin aynı anda açtığı klasör ve yazmayı bozan engel
            std::fs::create_dir_all(dir.path().join("baska-is")).unwrap();
            std::fs::create_dir_all(dir.path().join(folder).join(META_FILE)).unwrap();
        });
        assert!(r.is_err());
        assert!(!dir.path().join("Yeni").exists(), "kendi klasörü silinir");
        assert!(dir.path().join("baska-is").exists(), "başkasının klasörüne dokunulmaz");
    }

    #[cfg(unix)]
    #[test]
    fn create_custom_failure_to_save_leaves_no_half_instance() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("instances");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o555)).unwrap();
        let store = InstanceStore::new(&root);
        let r = store.create_custom("Yeni", "1.21.1", "vanilla", None);
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o755)).unwrap();
        if r.is_ok() {
            return; // kök kullanıcı: izin denetimi işlemez
        }
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0);
    }

    #[test]
    fn real_instance_json_roundtrips_with_unknown_fields() {
        let dir = tempfile::tempdir().unwrap();
        let store = InstanceStore::new(dir.path());
        let inst = dir.path().join("vulu-resmi");
        std::fs::create_dir_all(&inst).unwrap();
        std::fs::write(inst.join(META_FILE), include_str!("../tests/fixtures/instance.json")).unwrap();

        let mut meta = store.get("vulu-resmi").unwrap();
        assert_eq!(meta.shared_pack_id.as_deref(), Some("6ade911fe4638251410ad81e"));
        assert_eq!(meta.content[0].source.as_deref(), Some("curseforge"));
        assert!(meta.content[0].from_pack);
        meta.shared_pack_revision += 1;
        store.save(&meta).unwrap();

        let before: serde_json::Value = serde_json::from_str(include_str!("../tests/fixtures/instance.json")).unwrap();
        let after: serde_json::Value = serde_json::from_slice(&std::fs::read(inst.join(META_FILE)).unwrap()).unwrap();
        let mut expected = before.clone();
        expected["sharedPackRevision"] = (before["sharedPackRevision"].as_u64().unwrap() + 1).into();
        assert_eq!(after, expected, "bilinmeyen alanlar ve değerler korunmalı");
    }

    #[test]
    fn modpack_fields_use_csharp_names_and_keep_unknowns() {
        let dir = tempfile::tempdir().unwrap();
        let store = InstanceStore::new(dir.path());
        let mut m = store.create("Paket", "1.20.1", "forge", Some("47.2.0")).unwrap();
        m.icon_url = Some("https://media.forgecdn.net/i.png".into());
        m.modpack_project_id = Some("curseforge:238222".into());
        m.modpack_version = Some("Paket 1.2".into());
        m.pack_files = Some(vec!["mods/a.jar".into(), "config/x.toml".into()]);
        m.extra.insert("ileriAlan".into(), serde_json::json!({"x": 1}));
        store.save(&m).unwrap();
        let raw: serde_json::Value = serde_json::from_slice(&std::fs::read(store.path_of("Paket").join(META_FILE)).unwrap()).unwrap();
        assert_eq!(raw["iconUrl"], "https://media.forgecdn.net/i.png");
        assert_eq!(raw["modpackProjectId"], "curseforge:238222");
        assert_eq!(raw["modpackVersion"], "Paket 1.2");
        assert_eq!(raw["packFiles"], serde_json::json!(["mods/a.jar", "config/x.toml"]));
        assert_eq!(raw["ileriAlan"]["x"], 1);
        let back = store.get("Paket").unwrap();
        assert_eq!(back.pack_files.as_deref().map(<[String]>::len), Some(2));
        assert_eq!(back.modpack_project_id.as_deref(), Some("curseforge:238222"));
        assert_eq!(back.extra["ileriAlan"]["x"], 1);
        // null ve eksik alanlar None
        let plain = store.create("Duz", "1.21.1", "vanilla", None).unwrap();
        assert!(plain.pack_files.is_none() && plain.icon_url.is_none());
    }

    #[test]
    fn bad_folders_are_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let store = InstanceStore::new(dir.path());
        assert!(store.try_load("..").is_none());
        assert!(store.try_load("a/b").is_none());
        assert!(store.try_load("Vanilla").is_none());
        let mut m = InstanceMeta { folder: "../kacis".into(), ..Default::default() };
        assert!(store.save(&m).is_err());
        m.folder = "ok".into();
        store.save(&m).unwrap();
        // Bozuk JSON listeyi düşürmez
        std::fs::create_dir_all(dir.path().join("bozuk")).unwrap();
        std::fs::write(dir.path().join("bozuk").join(META_FILE), "{").unwrap();
        assert_eq!(store.list().len(), 1);
    }

    #[test]
    fn marked_instance_is_hidden_and_swept() {
        let dir = tempfile::tempdir().unwrap();
        let store = InstanceStore::new(dir.path());
        let ok = store.create("Tamam", "1.21.1", "vanilla", None).unwrap();
        let half = store.create("Yarim", "1.21.1", "vanilla", None).unwrap();
        std::fs::write(store.path_of(&half.folder).join(INSTALLING_MARKER), b"").unwrap();
        // İç içe işaret ve işaretsiz, instance.json'suz klasör dokunulmaz
        let nested = dir.path().join(&ok.folder).join("alt");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::write(nested.join(INSTALLING_MARKER), b"").unwrap();
        std::fs::create_dir_all(dir.path().join("baska")).unwrap();

        assert_eq!(store.list().iter().map(|m| m.folder.as_str()).collect::<Vec<_>>(), ["Tamam"]);
        assert!(store.try_load("Yarim").is_none());
        assert!(store.get("Yarim").is_err());
        assert!(store.delete("Yarim").is_err(), "yarım kurulum arayüzden silinemez");

        assert_eq!(store.sweep_unfinished(), ["Yarim"]);
        assert!(!store.path_of("Yarim").exists());
        assert!(store.path_of("Tamam").join("alt").join(INSTALLING_MARKER).exists(), "özyineleme yok");
        assert!(dir.path().join("baska").exists());
        assert!(store.sweep_unfinished().is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn sweep_never_follows_symlinks() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join(INSTALLING_MARKER), b"").unwrap();
        std::fs::write(outside.path().join("onemli.txt"), b"x").unwrap();
        std::os::unix::fs::symlink(outside.path(), dir.path().join("baglanti")).unwrap();
        let store = InstanceStore::new(dir.path());
        assert!(store.sweep_unfinished().is_empty());
        assert!(outside.path().join("onemli.txt").exists());
    }

    #[test]
    fn marked_instance_is_not_found_by_pack() {
        let dir = tempfile::tempdir().unwrap();
        let store = InstanceStore::new(dir.path());
        let mut m = store.create("Paket", "1.21.1", "vanilla", None).unwrap();
        m.shared_pack_id = Some("p1".into());
        store.save(&m).unwrap();
        assert!(store.find_by_pack("p1").is_some());
        std::fs::write(store.path_of(&m.folder).join(INSTALLING_MARKER), b"").unwrap();
        assert!(store.find_by_pack("p1").is_none(), "çökmüş kurulum yeniden kurulumu engellemez");
    }
}
