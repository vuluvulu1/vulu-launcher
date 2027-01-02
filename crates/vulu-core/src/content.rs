//! Instance içeriği (mod, kaynak paketi, shader): listeleme, aç-kapat, silme, dosyadan ekleme (C# `ListContent`,
//! `SetContentEnabled`, `RemoveContent`). Kapalı dosya `<ad>.disabled` adını taşır. Kilitli içerik (vulu Packs
//! instance'ının hepsi; CurseForge modpack'inin getirdikleri) değiştirilemez.

use std::path::{Path, PathBuf};

use vulu_net::DownloadItem;

use crate::cf_modpack::Ctx;
use crate::curseforge;
use crate::fsutil::{make_writable, resolve_inside};
use crate::instances::{InstalledContent, InstanceMeta, InstanceStore, ManualDownload};
use crate::pack_apply::allowed_source;
use crate::{Error, Result};

pub const DISABLED: &str = ".disabled";
/// Yerel dosyadan eklenen içeriğin kaynağı.
pub const LOCAL: &str = "local";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Mod,
    ResourcePack,
    Shader,
}

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::Mod, Kind::ResourcePack, Kind::Shader];

    /// Instance klasöründeki alt klasör.
    pub fn folder(self) -> &'static str {
        match self {
            Kind::Mod => "mods",
            Kind::ResourcePack => "resourcepacks",
            Kind::Shader => "shaderpacks",
        }
    }

    /// `instance.json` içindeki `type` değeri.
    pub fn type_name(self) -> &'static str {
        match self {
            Kind::Mod => "mod",
            Kind::ResourcePack => "resourcepack",
            Kind::Shader => "shader",
        }
    }

    pub fn from_folder(folder: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.folder() == folder)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ContentItem {
    pub kind: Kind,
    /// Instance klasörüne göre yol, `.disabled` eki olmadan: `mods/sodium.jar`.
    pub file: String,
    pub title: String,
    pub enabled: bool,
    /// Paketten geldi: silinemez, kapatılamaz.
    pub locked: bool,
    /// `curseforge`, `local` ya da kayıtsız dosyada `None`.
    pub source: Option<String>,
    pub project_id: Option<String>,
    pub version_number: Option<String>,
    pub icon_url: Option<String>,
    pub size: u64,
    /// Bu projenin son güncellemesi geri alınabilir.
    pub can_rollback: bool,
    /// Kullanıcının koyduğu grup.
    pub group: Option<String>,
    /// Bu sürümde kalsın: güncellemesi önerilmez.
    pub held: bool,
}

/// İki içerik yolu aynı dosyayı mı gösteriyor (Windows'ta büyük/küçük harf farksız).
pub(crate) fn same(a: &str, b: &str) -> bool {
    if cfg!(windows) { a.eq_ignore_ascii_case(b) } else { a == b }
}

fn invalid(msg: impl Into<String>) -> Error {
    Error::Invalid(msg.into())
}

/// `\` → `/`, `.disabled` eki atılır.
pub(crate) fn base_of(file: &str) -> String {
    let f = file.replace('\\', "/");
    match f.len().checked_sub(DISABLED.len()) {
        Some(i) if f.is_char_boundary(i) && f[i..].eq_ignore_ascii_case(DISABLED) => f[..i].to_string(),
        _ => f,
    }
}

/// Yarım indirilmiş / geçici dosya mı (listede görünmez).
fn is_temp(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    l.ends_with(".part") || l.contains(".part-")
}

/// `<kind klasörü>/<ad>` biçimindeki, instance içinde kalan yolu doğrular; `.disabled` eksiz yolu döner.
pub(crate) fn checked_base(dir: &Path, kind: Kind, file: &str) -> Result<String> {
    let base = base_of(file);
    let parts: Vec<&str> = base.split('/').collect();
    let ok = parts.len() == 2
        && parts[0] == kind.folder()
        && !parts[1].is_empty()
        && !parts[1].starts_with('.')
        && resolve_inside(dir, &base).is_some_and(|p| p.parent() == Some(&dir.join(kind.folder())));
    if ok { Ok(base) } else { Err(invalid("Geçersiz dosya.")) }
}

/// vulu Packs instance'ında içerik değiştirilemez.
pub(crate) fn writable(store: &InstanceStore, folder: &str) -> Result<InstanceMeta> {
    let meta = store.get(folder)?;
    if meta.shared_pack_id.is_some() {
        return Err(invalid("Bu vulu Packs paketinin içeriği değiştirilemez; paketi güncelleyerek yenileyebilirsin."));
    }
    Ok(meta)
}

fn locked(meta: &InstanceMeta, base: &str) -> bool {
    meta.shared_pack_id.is_some()
        || meta.content.iter().any(|c| c.from_pack && same(&base_of(&c.file), base))
        || meta.pack_files.as_ref().is_some_and(|p| p.iter().any(|f| same(&base_of(f), base)))
}

fn path_with_disabled(on: &Path) -> PathBuf {
    let mut s = on.as_os_str().to_owned();
    s.push(DISABLED);
    PathBuf::from(s)
}

fn exists(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok()
}

/// Instance'ın içeriği: klasörlerdeki dosyalar + `content` kaydı birleşik (kayıtsız dosya da listelenir).
pub fn list(store: &InstanceStore, folder: &str) -> Result<Vec<ContentItem>> {
    let meta = store.get(folder)?;
    let dir = store.path_of(folder);
    let mut out = Vec::new();
    for kind in Kind::ALL {
        let Ok(rd) = std::fs::read_dir(dir.join(kind.folder())) else { continue };
        let mut items = Vec::new();
        for e in rd.flatten() {
            let Some(name) = e.file_name().to_str().map(str::to_string) else { continue };
            let Ok(md) = std::fs::metadata(e.path()) else { continue };
            if !md.is_file() || is_temp(&name) {
                continue;
            }
            let enabled = !name.to_ascii_lowercase().ends_with(DISABLED);
            let base = format!("{}/{}", kind.folder(), base_of(&name));
            let info = meta.content.iter().find(|c| same(&base_of(&c.file), &base));
            items.push(ContentItem {
                kind,
                title: info.map(|c| c.title.clone()).filter(|t| !t.is_empty()).unwrap_or_else(|| base_of(&name)),
                enabled,
                locked: locked(&meta, &base),
                source: info.map(|c| c.source.clone().unwrap_or_else(|| "modrinth".into())),
                project_id: info.map(|c| c.project_id.clone()).filter(|p| !p.is_empty()),
                version_number: info.map(|c| c.version_number.clone()).filter(|v| !v.is_empty()),
                icon_url: info.and_then(|c| c.icon_url.clone()),
                size: md.len(),
                can_rollback: info.is_some_and(|c| c.source.as_deref() == Some(CURSEFORGE) && meta.update_history.iter().any(|r| r.project_id == c.project_id)),
                group: meta.content_groups.get(&key_of(&meta, &base)).cloned(),
                held: info.is_some_and(|c| meta.update_locks.contains(&c.project_id)),
                file: base,
            });
        }
        items.sort_by(|a, b| a.file.to_lowercase().cmp(&b.file.to_lowercase()).then(b.enabled.cmp(&a.enabled)));
        out.extend(items);
    }
    Ok(out)
}

/// İçeriğin kalıcı adı: güncellemede dosya adı değişir, proje kimliği değişmez.
fn key_of(meta: &InstanceMeta, base: &str) -> String {
    let id = meta.content.iter().find(|c| same(&base_of(&c.file), base)).map(|c| c.project_id.clone());
    id.filter(|p| !p.is_empty()).unwrap_or_else(|| base.to_string())
}

/// Dosyaları gruba alır; `None` gruptan çıkarır.
pub fn set_group(store: &InstanceStore, folder: &str, kind: Kind, files: &[String], group: Option<&str>) -> Result<()> {
    let mut meta = writable(store, folder)?;
    let dir = store.path_of(folder);
    for f in files {
        let key = key_of(&meta, &checked_base(&dir, kind, f)?);
        match group {
            Some(g) => meta.content_groups.insert(key, g.to_string()),
            None => meta.content_groups.remove(&key),
        };
    }
    store.save(&meta)
}

/// İçeriğin güncellemesini kilitler ya da açar.
pub fn set_held(store: &InstanceStore, folder: &str, project_id: u32, on: bool) -> Result<()> {
    let mut meta = writable(store, folder)?;
    let id = project_id.to_string();
    meta.update_locks.retain(|x| *x != id);
    if on {
        meta.update_locks.push(id);
    }
    store.save(&meta)
}

fn item_of(store: &InstanceStore, folder: &str, base: &str) -> Result<ContentItem> {
    let items = list(store, folder)?;
    items.into_iter().find(|i| same(&i.file, base)).ok_or_else(|| invalid("Dosya bulunamadı."))
}

/// Açar/kapatır (`.disabled` eki). Zaten istenen durumdaysa değişiklik yok; iki kopya varsa hata (üzerine yazılmaz).
pub fn set_enabled(store: &InstanceStore, folder: &str, kind: Kind, file: &str, on: bool) -> Result<ContentItem> {
    let meta = writable(store, folder)?;
    let dir = store.path_of(folder);
    let base = checked_base(&dir, kind, file)?;
    if locked(&meta, &base) {
        return Err(invalid("Bu içerik paketten geliyor; açılıp kapatılamaz."));
    }
    let path_on = resolve_inside(&dir, &base).ok_or_else(|| invalid("Geçersiz dosya."))?;
    let path_off = path_with_disabled(&path_on);
    match (exists(&path_on), exists(&path_off)) {
        (false, false) => return Err(invalid("Dosya bulunamadı.")),
        (true, true) => return Err(invalid("Hem açık hem kapalı bir kopya var; birini silip yeniden dene.")),
        (true, false) if !on => rename(&path_on, &path_off)?,
        (false, true) if on => rename(&path_off, &path_on)?,
        _ => {}
    }
    item_of(store, folder, &base)
}

/// Kapatılabilen bir mod.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Culprit {
    pub id: String,
    pub name: String,
    /// `mods/<dosya>`
    pub file: String,
}

/// Bu kimlikleri veren, açık ve kullanıcının kapatabildiği modlar (paketten gelenler hariç).
pub fn culprits(store: &InstanceStore, folder: &str, ids: &[String]) -> Vec<Culprit> {
    let Ok(meta) = writable(store, folder) else { return vec![] };
    if ids.is_empty() {
        return vec![];
    }
    let mods = crate::modscan::scan(&store.path_of(folder), &meta.loader).mods;
    ids.iter()
        .filter_map(|id| {
            let has = |v: &[String]| v.iter().any(|x| x.eq_ignore_ascii_case(id));
            // gömülü kütüphanenin suçlu olduğu durumda onu taşıyan mod
            let m = mods.iter().find(|m| has(&m.primary_ids)).or_else(|| mods.iter().find(|m| has(&m.ids)))?;
            let file = format!("mods/{}", m.file);
            (!locked(&meta, &file)).then(|| Culprit { id: id.clone(), name: m.name.clone(), file })
        })
        .collect()
}

fn rename(from: &Path, to: &Path) -> Result<()> {
    make_writable(from);
    vulu_net::place::rename(from, to).map_err(|e| Error::io(from, e))
}

/// Dosyayı (açık ve kapalı kopyasıyla) ve kaydını siler. Kilitli içerik silinmez.
pub fn remove(store: &InstanceStore, folder: &str, kind: Kind, file: &str, how: crate::trash::Remove) -> Result<()> {
    let mut meta = writable(store, folder)?;
    let dir = store.path_of(folder);
    let base = checked_base(&dir, kind, file)?;
    if locked(&meta, &base) {
        return Err(invalid("Bu içerik paketten geliyor; silinemez."));
    }
    let path_on = resolve_inside(&dir, &base).ok_or_else(|| invalid("Geçersiz dosya."))?;
    let path_off = path_with_disabled(&path_on);
    if !exists(&path_on) && !exists(&path_off) {
        return Err(invalid("Dosya bulunamadı."));
    }
    for p in [&path_on, &path_off] {
        if exists(p) {
            make_writable(p);
            crate::trash::remove(p, how)?;
        }
    }
    let key = key_of(&meta, &base);
    meta.content_groups.remove(&key);
    let removed: Vec<String> = meta.content.iter().filter(|c| own_record(c, &c.project_id) && same(&base_of(&c.file), &base)).map(|c| c.project_id.clone()).collect();
    meta.content.retain(|c| !same(&base_of(&c.file), &base));
    meta.update_locks.retain(|x| !removed.contains(x));
    // Silinen modun geri alma kaydı ve yedeği de gider
    while let Some(i) = meta.update_history.iter().position(|r| removed.contains(&r.project_id)) {
        forget_record(&dir, &mut meta, i);
    }
    store.save(&meta)
}

pub(crate) fn file_sha1(path: &Path) -> Result<String> {
    use sha1::Digest;
    use std::io::Read;
    let mut f = std::fs::File::open(path).map_err(|e| Error::io(path, e))?;
    let mut h = sha1::Sha1::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf).map_err(|e| Error::io(path, e))?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex::encode(h.finalize()))
}

/// Bilgisayardaki `.jar` (mod) ya da `.zip` (kaynak paketi; `tab` shader ise shader) dosyasını instance'a kopyalar.
/// Aynı adlı dosya (açık ya da kapalı) varsa: içerik aynıysa o öğe döner, farklıysa hata; üzerine yazılmaz.
pub fn add_local(store: &InstanceStore, folder: &str, path: &Path, tab: Kind) -> Result<ContentItem> {
    let mut meta = writable(store, folder)?;
    let dir = store.path_of(folder);
    let name = path.file_name().and_then(|n| n.to_str()).ok_or_else(|| invalid("Geçersiz dosya adı."))?.to_string();
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    let kind = match ext.as_str() {
        "jar" => Kind::Mod,
        "zip" if tab == Kind::Shader => Kind::Shader,
        "zip" if tab == Kind::ResourcePack => Kind::ResourcePack,
        "zip" => return Err(invalid("Zip dosyası mod sekmesine eklenemez; kaynak paketi ya da shader sekmesini kullanın.")),
        _ => return Err(invalid("Yalnız .jar (mod) ya da .zip (kaynak paketi, shader) eklenebilir.")),
    };
    if kind != tab {
        return Err(invalid("Jar dosyası yalnız mod sekmesine eklenebilir; doğru sekmeye geçip yeniden deneyin."));
    }
    if kind == Kind::Mod && meta.loader == "vanilla" {
        return Err(invalid("Vanilla pakete mod kurulamaz; mod yükleyicili bir paket seçin."));
    }
    let md = std::fs::metadata(path).map_err(|e| Error::io(path, e))?;
    if !md.is_file() {
        return Err(invalid("Seçilen bir dosya değil."));
    }
    {
        let f = std::fs::File::open(path).map_err(|e| Error::io(path, e))?;
        let mut z = zip::ZipArchive::new(std::io::BufReader::new(f)).map_err(|_| invalid(format!("{name} geçerli bir zip/jar dosyası değil.")))?;
        crate::fsutil::zip_guard(&mut z, crate::fsutil::ZIP_MAX_BYTES)?;
    }
    let base = checked_base(&dir, kind, &format!("{}/{name}", kind.folder()))?;
    let target = resolve_inside(&dir, &base).ok_or_else(|| invalid("Geçersiz dosya adı."))?;
    let existing: Vec<PathBuf> = [target.clone(), path_with_disabled(&target)].into_iter().filter(|p| exists(p)).collect();
    if !existing.is_empty() {
        let mine = file_sha1(path)?;
        for p in &existing {
            if file_sha1(p).is_ok_and(|h| h == mine) {
                return item_of(store, folder, &base);
            }
        }
        return Err(invalid(format!("{name} zaten var ve içeriği farklı; önce eskisini sil.")));
    }
    let folder_dir = dir.join(kind.folder());
    std::fs::create_dir_all(&folder_dir).map_err(|e| Error::io(&folder_dir, e))?;
    let part = {
        let mut s = target.as_os_str().to_owned();
        s.push(".part");
        PathBuf::from(s)
    };
    let placed = std::fs::copy(path, &part).map_err(|e| Error::io(&part, e)).and_then(|_| vulu_net::place::rename(&part, &target).map_err(|e| Error::io(&target, e)));
    if let Err(e) = placed {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    meta.content.retain(|c| !same(&base_of(&c.file), &base));
    meta.content.push(InstalledContent {
        source: Some(LOCAL.into()),
        title: name.rsplit_once('.').map_or(name.clone(), |(s, _)| s.to_string()),
        r#type: kind.type_name().into(),
        file: base.clone(),
        ..Default::default()
    });
    store.save(&meta)?;
    item_of(store, folder, &base)
}

/// `slug` sonrası kalan metin sürüm gibi mi: rakam, v+rakam, mc+rakam; ya da önce bir yükleyici adı.
fn version_like(rest: &str) -> bool {
    let rest = rest.trim_start_matches(['-', '_', '+']);
    let starts = |r: &str| r.starts_with(|c: char| c.is_ascii_digit()) || ["v", "mc"].iter().any(|p| r.strip_prefix(p).is_some_and(|x| x.starts_with(|c: char| c.is_ascii_digit())));
    if starts(rest) {
        return true;
    }
    ["neoforge", "fabric", "forge", "quilt"].iter().any(|l| rest.strip_prefix(l).is_some_and(|x| x.starts_with(['-', '_', '+']) && starts(x.trim_start_matches(['-', '_', '+']))))
}

/// Klasörde (açık ya da kapalı) bağımlılığa denk, hiçbir kayıtta ve paket listesinde olmayan dosya: sha1 aynı ya da ad
/// `<slug>` / `<slug>-<sürüm>` / `<slug>-<yükleyici>-<sürüm>` biçiminde. `sodium-extra` gibi başka modlar eşleşmez.
fn untracked_copy(dir: &Path, meta: &InstanceMeta, kind: Kind, slug: &str, sha1: Option<&str>) -> Option<String> {
    let slug = slug.trim().to_ascii_lowercase();
    for e in std::fs::read_dir(dir.join(kind.folder())).ok()?.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let base = format!("{}/{}", kind.folder(), name.strip_suffix(DISABLED).unwrap_or(&name));
        let tracked = meta.content.iter().any(|c| same(&base_of(&c.file), &base)) || meta.pack_files.as_ref().is_some_and(|p| p.iter().any(|f| same(&base_of(f), &base)));
        if tracked {
            continue;
        }
        let lower = base.to_ascii_lowercase();
        let Some(stem) = lower.rsplit('/').next().and_then(|n| n.strip_suffix(".jar").or_else(|| n.strip_suffix(".zip"))) else { continue };
        let by_name = !slug.is_empty() && stem.strip_prefix(slug.as_str()).is_some_and(|r| r.is_empty() || version_like(r));
        let by_hash = sha1.is_some_and(|w| file_sha1(&e.path()).is_ok_and(|h| h.eq_ignore_ascii_case(w)));
        if by_name || by_hash {
            return Some(name);
        }
    }
    None
}

/// Kurulum bağlamı ve bildirimleri.
pub use crate::pack_apply::Job;

/// CurseForge projesini (mod, kaynak paketi, shader) ve zorunlu bağımlılıklarını instance'a kurar. `file_id` yoksa en yeni
/// release (yoksa en yeni dosya). (kurulan başlıklar, elle indirilecekler). Zaten kurulu bağımlılık atlanır; kapalı
/// kopya varsa ikinci kopya açılmaz; aynı adlı başka dosyanın üzerine yazılmaz.
pub async fn install_cf(
    net: &vulu_net::Net,
    store: &InstanceStore,
    folder: &str,
    project_id: u32,
    file_id: Option<u32>,
    job: &Job<'_>,
) -> Result<(Vec<String>, Vec<ManualDownload>)> {
    install_cf_in(&crate::cf_modpack::Ctx { net, cdn: None }, store, folder, project_id, file_id, job).await
}

/// Bağımlılık zincirinde en çok bu kadar proje işlenir (sonsuz/aşırı büyük zincirlere karşı).
const MAX_PROJECTS: usize = 100;
const CURSEFORGE: &str = "curseforge";

fn kind_of_class(class_id: u32) -> Option<Kind> {
    match class_id {
        curseforge::MOD_CLASS => Some(Kind::Mod),
        curseforge::RESOURCE_PACK_CLASS => Some(Kind::ResourcePack),
        curseforge::SHADER_CLASS => Some(Kind::Shader),
        _ => None,
    }
}

fn own_record(c: &InstalledContent, id: &str) -> bool {
    c.source.as_deref() == Some(CURSEFORGE) && c.project_id == id
}

fn remove_both(path: &Path) {
    for p in [path.to_path_buf(), path_with_disabled(path)] {
        if exists(&p) {
            make_writable(&p);
            let _ = std::fs::remove_file(&p);
        }
    }
}

pub(crate) async fn install_cf_in(
    ctx: &Ctx<'_>,
    store: &InstanceStore,
    folder: &str,
    project_id: u32,
    file_id: Option<u32>,
    job: &Job<'_>,
) -> Result<(Vec<String>, Vec<ManualDownload>)> {
    let mut meta = writable(store, folder)?;
    let dir = store.path_of(folder);
    let mut visited = std::collections::HashSet::new();
    let mut queue: std::collections::VecDeque<(u32, Option<u32>, bool)> = [(project_id, file_id, false)].into();
    let (mut installed, mut manual) = (Vec::new(), Vec::new());

    while let Some((id, wanted, is_dep)) = queue.pop_front() {
        if job.cancel.is_cancelled() {
            return Err(vulu_net::Error::Cancelled.into());
        }
        if !visited.insert(id) {
            continue;
        }
        if visited.len() > MAX_PROJECTS {
            job.say("Bağımlılık zinciri çok uzun; kalanı atlandı.");
            break;
        }
        let sid = id.to_string();
        // Kurulu bağımlılık (kapalı olsa da, paketten gelse de) yeniden kurulmaz
        if is_dep && meta.content.iter().any(|c| own_record(c, &sid)) {
            continue;
        }
        // Başarısızlık: doğrudan istenende hata, bağımlılıkta günlük ve atla
        macro_rules! skip_or_fail {
            ($msg:expr) => {{
                let msg: String = $msg;
                if is_dep {
                    job.say(&format!("{msg} Atlandı."));
                    continue;
                }
                return Err(invalid(msg));
            }};
        }
        let Some(project) = curseforge::mods_by_ids(ctx.net, &[id]).await?.into_iter().next() else {
            skip_or_fail!(format!("CurseForge projesi bulunamadı ({id})."));
        };
        let Some(kind) = kind_of_class(project.class_id) else {
            skip_or_fail!(format!("{}: bu içerik türü pakete kurulamıyor.", project.name));
        };
        if kind == Kind::Mod && meta.loader == "vanilla" {
            skip_or_fail!("Vanilla pakete mod kurulamaz; mod yükleyicili bir paket seçin.".to_string());
        }
        let files = curseforge::compatible_files(ctx.net, id, &meta.mc_version, &meta.loader, kind == Kind::Mod).await?;
        let chosen = match wanted {
            Some(w) => files.iter().find(|f| f.id == w),
            None => files.iter().find(|f| f.release_type == 1).or(files.first()),
        };
        let Some(file) = chosen.cloned() else {
            let target = if kind == Kind::Mod { format!("{} / {}", meta.mc_version, meta.loader) } else { meta.mc_version.clone() };
            skip_or_fail!(format!("{}: {target} için uyumlu sürüm yok.", project.name));
        };
        let relative = format!("{}/{}", kind.folder(), crate::cf_modpack::file_name_of(&file.file_name));
        if checked_base(&dir, kind, &relative).ok().as_deref() != Some(relative.as_str()) {
            skip_or_fail!(format!("{}: geçersiz dosya adı ({}).", project.name, file.file_name));
        }
        let previous = meta.content.iter().position(|c| own_record(c, &sid));
        // Elle konmuş (kayıtsız) eşdeğer dosya varsa bağımlılığın ikinci kopyası kurulmaz
        if is_dep
            && previous.is_none()
            && let Some(found) = untracked_copy(&dir, &meta, kind, &project.slug, file.sha1().as_deref())
        {
            job.say(&format!("{}: {found} zaten var, bağımlılık atlandı.", project.name));
            continue;
        }
        if previous.is_some_and(|i| meta.content[i].from_pack) {
            skip_or_fail!(format!("{}: paketten geliyor, değiştirilemez.", project.name));
        }

        let url = file.download_url.as_deref().unwrap_or("");
        if url.is_empty() || !allowed_source(url) {
            // Yapımcı başka uygulamalardan indirmeye izin vermiyor (ya da adres izinli değil): kullanıcı elle indirecek
            job.say(&format!("{}: CurseForge sitesinden elle indirilmesi gerekiyor.", project.name));
            let m = crate::cf_modpack::manual_of(Some(&project), &file, kind.folder());
            meta.pending_manual.retain(|p| p.project_id.as_deref() != Some(sid.as_str()));
            meta.pending_manual.push(m.clone());
            manual.push(m);
            store.save(&meta)?;
        } else {
            let target = resolve_inside(&dir, &relative).ok_or_else(|| invalid("Geçersiz dosya adı."))?;
            let target_off = path_with_disabled(&target);
            let (old_on, was_disabled) = match previous {
                Some(i) => {
                    let on = resolve_inside(&dir, &meta.content[i].file);
                    let off_only = on.as_ref().is_some_and(|p| !exists(p) && exists(&path_with_disabled(p)));
                    (on, off_only)
                }
                None => (None, false),
            };
            // Hedefte duran dosya bu projenin kendi önceki kurulumu değilse üzerine yazılmaz
            let owned = previous.is_some_and(|i| same(&base_of(&meta.content[i].file), &relative));
            let claimed_by_other = meta.content.iter().enumerate().any(|(i, c)| Some(i) != previous && same(&base_of(&c.file), &relative));
            let present: Vec<PathBuf> = [target.clone(), target_off.clone()].into_iter().filter(|p| exists(p)).collect();
            let mut adopt_disabled = None;
            if !owned && !present.is_empty() {
                let want = file.sha1();
                let same_content = !claimed_by_other && want.is_some_and(|w| present.iter().any(|p| file_sha1(p).is_ok_and(|h| h.eq_ignore_ascii_case(&w))));
                if !same_content {
                    skip_or_fail!(format!("{}: {} zaten var ve içeriği farklı; önce onu sil.", project.name, relative));
                }
                adopt_disabled = Some(!exists(&target));
            }
            match adopt_disabled {
                Some(_) => job.say(&format!("{} zaten kurulu, kaydedildi.", project.name)),
                None => {
                    let bar = job.bar(format!("{} indiriliyor ({})...", project.name, file.display_name));
                    let item = DownloadItem {
                        url: ctx.fetch_url(url),
                        path: target.clone(),
                        sha1: file.sha1(),
                        size: (file.file_length > 0).then_some(file.file_length),
                        sha512: None,
                    };
                    ctx.net.download_all_cancel(vec![item], 1, vulu_net::Existing::Hash, job.cancel, bar).await?;
                }
            }
            // Önceki sürümün dosyaları (açık/kapalı) kalkar; yeni dosya eski durumunu (kapalıysa kapalı) alır
            if let Some(old) = old_on.as_ref().filter(|o| **o != target) {
                remove_both(old);
            }
            if adopt_disabled.is_none() {
                if exists(&target_off) {
                    make_writable(&target_off);
                    let _ = std::fs::remove_file(&target_off);
                }
                if was_disabled {
                    rename(&target, &target_off)?;
                }
            }
            let record = InstalledContent {
                source: Some(CURSEFORGE.into()),
                project_id: sid.clone(),
                version_id: file.id.to_string(),
                title: project.name.clone(),
                version_number: file.display_name.clone(),
                r#type: kind.type_name().into(),
                file: relative.clone(),
                icon_url: project.icon(),
                from_pack: false,
                extra: Default::default(),
            };
            match previous {
                Some(i) => meta.content[i] = record,
                None => meta.content.push(record),
            }
            meta.pending_manual.retain(|p| p.project_id.as_deref() != Some(sid.as_str()));
            store.save(&meta)?;
            installed.push(project.name.clone());
        }

        for d in file.dependencies.iter().filter(|d| d.relation_type == curseforge::RELATION_REQUIRED) {
            queue.push_back((d.mod_id, None, true));
        }
    }
    Ok((installed, manual))
}

// --- Mod güncelleme ve geri alma (yalnız CurseForge kaynaklı, kilitsiz içerik) ---

/// Güncelleme yedeklerinin klasörü (instance içinde).
pub const BACKUP_DIR: &str = "mod-yedekleri";
/// Geri alınabilir güncelleme kaydı sınırı.
const MAX_RECORDS: usize = 30;

/// Bulunan bir güncelleme.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModUpdate {
    /// `mods/sodium.jar`
    pub file: String,
    pub title: String,
    pub project_id: u32,
    pub file_id: u32,
    pub from: String,
    pub to: String,
    /// Kararlı (release) sürüm mü; değilse beta/alpha.
    pub stable: bool,
}

/// İçeriğin CurseForge'daki daha yeni sürümlerini arar (kilitli, paketten gelen, CurseForge dışı ve diskte olmayan atlanır).
/// Her proje için bu Minecraft sürümü ve yükleyiciyle uyumlu en yeni dosya; kararlı sürüm varsa o, yoksa en yeni beta/alpha.
pub async fn check_updates(net: &vulu_net::Net, store: &InstanceStore, folder: &str) -> Result<Vec<ModUpdate>> {
    use futures_util::StreamExt;
    let meta = store.get(folder)?;
    let dir = store.path_of(folder);
    let tracked: Vec<InstalledContent> = meta
        .content
        .iter()
        .filter(|c| c.source.as_deref() == Some(CURSEFORGE) && !c.from_pack && c.project_id.parse::<u32>().is_ok() && c.version_id.parse::<u32>().is_ok())
        .filter(|c| {
            let base = base_of(&c.file);
            !locked(&meta, &base) && resolve_inside(&dir, &base).is_some_and(|p| exists(&p) || exists(&path_with_disabled(&p)))
        })
        .cloned()
        .collect();
    let (mc, loader) = (meta.mc_version.clone(), meta.loader.clone());
    let mut found: Vec<(usize, ModUpdate)> = futures_util::stream::iter(tracked.into_iter().enumerate())
        .map(|(i, c)| {
            let (mc, loader) = (mc.clone(), loader.clone());
            async move {
                let (project, current_id) = (c.project_id.parse::<u32>().ok()?, c.version_id.parse::<u32>().ok()?);
                // Bu proje denetlenemediyse (ağ/API hatası) atlanır; diğerleri gösterilir
                let files = curseforge::compatible_files(net, project, &mc, &loader, c.r#type == "mod").await.ok()?;
                let current = files.iter().find(|f| f.id == current_id);
                let newest = files.first()?;
                if newest.id == current_id || current.is_some_and(|cur| newest.file_date <= cur.file_date) {
                    return None;
                }
                let release = files.iter().find(|f| f.release_type == 1 && f.id != current_id && current.is_none_or(|cur| f.file_date > cur.file_date));
                let pick = release.unwrap_or(newest);
                Some((i, ModUpdate {
                    file: base_of(&c.file),
                    title: c.title.clone(),
                    project_id: project,
                    file_id: pick.id,
                    from: c.version_number.clone(),
                    to: pick.display_name.clone(),
                    stable: pick.release_type == 1,
                }))
            }
        })
        .buffer_unordered(6)
        .filter_map(|x| async move { x })
        .collect()
        .await;
    found.sort_by_key(|(i, _)| *i);
    Ok(found.into_iter().map(|(_, u)| u).collect())
}

/// Bir projeyi `file_id` sürümüne günceller; önce eski dosyalar `mod-yedekleri`ne kopyalanır. İndirme/kurulum başarısız
/// olursa yedek silinir ve eski dosyalar yerinde kalır. Kapalı mod kapalı kalır.
pub async fn update(net: &vulu_net::Net, store: &InstanceStore, folder: &str, project_id: u32, file_id: u32, job: &Job<'_>) -> Result<(Vec<String>, Vec<ManualDownload>)> {
    update_in(&Ctx { net, cdn: None }, store, folder, project_id, file_id, job).await
}

fn same_project(c: &InstalledContent, id: &str) -> bool {
    own_record(c, id)
}

/// Aynı projenin eski kayıtları ve yedekleri silinir.
fn forget_record(dir: &Path, meta: &mut InstanceMeta, idx: usize) {
    let r = meta.update_history.remove(idx);
    for b in &r.backups {
        if let Some(p) = resolve_inside(dir, &b.backup) {
            let _ = std::fs::remove_file(p);
        }
    }
}

pub(crate) async fn update_in(ctx: &Ctx<'_>, store: &InstanceStore, folder: &str, project_id: u32, file_id: u32, job: &Job<'_>) -> Result<(Vec<String>, Vec<ManualDownload>)> {
    use crate::instances::{ModBackupFile, ModUpdateRecord};
    let meta = writable(store, folder)?;
    let dir = store.path_of(folder);
    let sid = project_id.to_string();
    let old = meta.content.iter().find(|c| same_project(c, &sid)).cloned().ok_or_else(|| invalid("Bu içerik güncellenemez (CurseForge'dan kurulu değil)."))?;
    let base = base_of(&old.file);
    if old.from_pack || locked(&meta, &base) {
        return Err(invalid("Bu içerik paketten geliyor; güncellenemez."));
    }
    // Eski dosyalar (açık ve kapalı hâli) yedeklenir
    let on = resolve_inside(&dir, &base).ok_or_else(|| invalid("Geçersiz dosya."))?;
    let stamp = crate::backups::stamp_at(std::time::SystemTime::now());
    let mut record = ModUpdateRecord {
        source: Some(CURSEFORGE.into()),
        project_id: sid.clone(),
        title: old.title.clone(),
        from: old.version_number.clone(),
        date: chrono::Utc::now().to_rfc3339(),
        old_content: Some(old.clone()),
        ..Default::default()
    };
    let backup_dir = dir.join(BACKUP_DIR);
    let discard = |record: &ModUpdateRecord| {
        for b in &record.backups {
            if let Some(p) = resolve_inside(&dir, &b.backup) {
                let _ = std::fs::remove_file(p);
            }
        }
    };
    for path in [on.clone(), path_with_disabled(&on)] {
        if !path.is_file() {
            continue;
        }
        let file_name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let result = (|| -> Result<()> {
            std::fs::create_dir_all(&backup_dir).map_err(|e| Error::io(&backup_dir, e))?;
            let mut name = format!("{stamp}-{file_name}");
            let mut n = 2;
            while backup_dir.join(&name).exists() {
                name = format!("{stamp}-{n}-{file_name}");
                n += 1;
            }
            std::fs::copy(&path, backup_dir.join(&name)).map_err(|e| Error::io(&path, e))?;
            let rel = path.strip_prefix(&dir).map(|p| p.to_string_lossy().replace('\\', "/")).unwrap_or_default();
            record.backups.push(ModBackupFile { file: rel, backup: format!("{BACKUP_DIR}/{name}") });
            Ok(())
        })();
        if let Err(e) = result {
            discard(&record);
            return Err(e);
        }
    }

    let installed = install_cf_in(ctx, store, folder, project_id, Some(file_id), job).await;
    // Ana mod değiştiyse (bağımlılık hatası olsa bile) kayıt yazılır: "Geri al" çalışsın
    let committed = commit_update(store, folder, &dir, &sid, &old.version_id, record);
    match installed {
        Ok(r) => committed.map(|_| r),
        Err(e) => Err(e),
    }
}

/// Güncelleme sonrası: sürüm değiştiyse kayıt yazılır (projenin önceki kaydı ve yedeği gider), değişmediyse yedek silinir.
fn commit_update(store: &InstanceStore, folder: &str, dir: &Path, sid: &str, old_version: &str, mut record: crate::instances::ModUpdateRecord) -> Result<()> {
    let discard = |record: &crate::instances::ModUpdateRecord| {
        for b in &record.backups {
            if let Some(p) = resolve_inside(dir, &b.backup) {
                let _ = std::fs::remove_file(p);
            }
        }
    };
    let mut meta = match store.get(folder) {
        Ok(m) => m,
        Err(e) => {
            discard(&record);
            return Err(e);
        }
    };
    let current = meta.content.iter().find(|c| same_project(c, sid)).cloned();
    match current {
        Some(cur) if cur.version_id != old_version && !record.backups.is_empty() => {
            record.to = cur.version_number.clone();
            while let Some(i) = meta.update_history.iter().position(|r| r.project_id == sid) {
                forget_record(dir, &mut meta, i);
            }
            meta.update_history.push(record);
            while meta.update_history.len() > MAX_RECORDS {
                forget_record(dir, &mut meta, 0);
            }
            store.save(&meta)
        }
        _ => {
            discard(&record);
            Ok(())
        }
    }
}

/// Projenin son güncellemesini geri alır: yeni dosyalar kalkar, yedekler ve eski kayıt yerine konur.
pub fn rollback(store: &InstanceStore, folder: &str, project_id: u32) -> Result<crate::instances::ModUpdateRecord> {
    let mut meta = writable(store, folder)?;
    let dir = store.path_of(folder);
    let sid = project_id.to_string();
    let idx = meta.update_history.iter().rposition(|r| r.project_id == sid).ok_or_else(|| invalid("Bu mod için geri alınacak güncelleme yok."))?;
    let record = meta.update_history[idx].clone();
    let restore: Vec<(Option<PathBuf>, Option<PathBuf>)> =
        record.backups.iter().map(|b| (resolve_inside(&dir, &b.backup), resolve_inside(&dir, &b.file))).collect();
    if restore.iter().any(|(b, t)| b.is_none() || t.is_none() || !b.as_ref().is_some_and(|b| b.is_file())) {
        forget_record(&dir, &mut meta, idx);
        store.save(&meta)?;
        return Err(invalid("Eski sürümün yedeği bulunamadı; geri alınamıyor."));
    }
    // Hedef dosya adları geçerli içerik yolları olmalı (kayıt elle bozulmuş olabilir)
    for b in &record.backups {
        let base = base_of(&b.file);
        let ok = Kind::ALL.iter().any(|k| checked_base(&dir, *k, &base).is_ok());
        if !ok {
            return Err(invalid("Geri alma kaydı geçersiz."));
        }
    }
    // Önce yedekler yerine KOPYALANIR; biri başarısız olursa yeni dosyalara ve kayda dokunulmamış, yarım kopyalar silinmiş olur
    let mut created: Vec<PathBuf> = vec![];
    let mut targets: Vec<PathBuf> = vec![];
    for (backup, target) in &restore {
        let (backup, target) = (backup.as_ref().expect("denetlendi"), target.as_ref().expect("denetlendi"));
        let existed = exists(target);
        let r = (|| -> Result<()> {
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).map_err(|e| Error::io(parent, e))?;
            }
            if existed {
                make_writable(target);
            }
            std::fs::copy(backup, target).map(|_| ()).map_err(|e| Error::io(target, e))
        })();
        if let Err(e) = r {
            for p in &created {
                let _ = std::fs::remove_file(p);
            }
            return Err(e);
        }
        if !existed {
            created.push(target.clone());
        }
        targets.push(target.clone());
    }
    // Yeni sürümün dosyaları (geri yüklenenlerin yolları hariç) kalkar
    for c in meta.content.iter().filter(|c| same_project(c, &sid)) {
        if let Some(p) = resolve_inside(&dir, &base_of(&c.file)) {
            for f in [p.clone(), path_with_disabled(&p)] {
                if !targets.contains(&f) {
                    remove_both(&f);
                }
            }
        }
    }
    meta.content.retain(|c| !same_project(c, &sid));
    meta.pending_manual.retain(|p| p.project_id.as_deref() != Some(sid.as_str()));
    if let Some(old) = record.old_content.clone() {
        meta.content.push(old);
    }
    meta.update_history.remove(idx);
    store.save(&meta)?;
    for (backup, _) in &restore {
        if let Some(b) = backup {
            let _ = std::fs::remove_file(b);
        }
    }
    Ok(record)
}

// --- Dosya doğrulama ---

/// Doğrulama sonucu.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct VerifyReport {
    /// Denetlenen dosya sayısı.
    pub checked: usize,
    /// Bozuk ya da eksik olup yeniden indirilenler.
    pub repaired: Vec<String>,
    /// Onarılamayanlar ("ad: neden").
    pub failed: Vec<String>,
    /// CurseForge'un elle indirilmesini istediği ve bekleyenlere eklenenler.
    pub manual: Vec<String>,
}

/// Instance'ın kayıtlı içeriğini ve (vulu Packs ise) paket dosyalarını sha1'e göre denetler; bozuk ya da eksik olanı
/// yeniden indirir. Kullanıcının kendi dosyalarına, ayarlara ve dünyalara dokunmaz. Kapalı dosya kapalı kalır.
pub async fn verify(net: &vulu_net::Net, store: &InstanceStore, folder: &str, job: &Job<'_>) -> Result<VerifyReport> {
    let meta = store.get(folder)?;
    let pack = match &meta.shared_pack_id {
        Some(id) => {
            let pack = crate::packs::get(net, id).await?.ok_or_else(|| invalid("Paket sunucuda bulunamadı."))?;
            crate::packs::validate_versions(&pack)?;
            Some(pack)
        }
        None => None,
    };
    let api_base = net.server().map(|s| s.api_base()).unwrap_or_default();
    verify_in(&Ctx { net, cdn: None }, store, folder, pack.as_ref(), &api_base, job).await
}

/// Dosya beklenenle aynı mı: sha1 biliniyorsa sha1, yoksa boş olmaması yeter.
fn file_ok(path: &Path, sha1: Option<&str>) -> bool {
    match std::fs::metadata(path) {
        Ok(m) if m.is_file() && m.len() > 0 => sha1.is_none_or(|w| file_sha1(path).is_ok_and(|h| h.eq_ignore_ascii_case(w))),
        _ => false,
    }
}

/// Dosyanın diskteki hâli: açıksa kendisi, yalnız kapalı kopya varsa o, hiçbiri yoksa açık yol (eksik).
fn actual_path(path: &Path) -> PathBuf {
    let off = path_with_disabled(path);
    if !exists(path) && exists(&off) { off } else { path.to_path_buf() }
}

pub(crate) async fn verify_in(
    ctx: &Ctx<'_>,
    store: &InstanceStore,
    folder: &str,
    pack: Option<&crate::packs::SharedPack>,
    api_base: &str,
    job: &Job<'_>,
) -> Result<VerifyReport> {
    let mut meta = store.get(folder)?;
    let dir = store.path_of(folder);
    let mut report = VerifyReport::default();
    let cancelled = || -> Error { vulu_net::Error::Cancelled.into() };

    // 1. vulu Packs: paket dosyaları (proje başına ilk kayıt)
    if let Some(pack) = pack {
        let mut seen: Vec<&str> = vec![];
        for m in &pack.mods {
            if seen.contains(&m.project_id.as_str()) {
                continue;
            }
            seen.push(&m.project_id);
            if job.cancel.is_cancelled() {
                return Err(cancelled());
            }
            let name = if m.title.is_empty() { m.file.clone() } else { m.title.clone() };
            let sha1 = m.sha1.as_deref().filter(|s| !s.is_empty());
            let Some(path) = resolve_inside(&dir, &m.file) else {
                report.failed.push(format!("{name}: geçersiz dosya yolu"));
                continue;
            };
            report.checked += 1;
            let actual = actual_path(&path);
            if file_ok(&actual, sha1) {
                continue;
            }
            job.say(&format!("{name} onarılıyor..."));
            if m.manual {
                crate::pack_apply::queue_manual(&dir, &mut meta, m);
                report.manual.push(name);
                continue;
            }
            match crate::pack_apply::download_mod(ctx.net, api_base, m, actual, job, |_| {}).await {
                Ok(()) => report.repaired.push(name),
                Err(Error::Net(vulu_net::Error::Cancelled)) => return Err(cancelled()),
                Err(e) => report.failed.push(format!("{name}: {e}")),
            }
        }
    }

    // 2. CurseForge'dan kurulan kayıtlı içerik (vulu Packs'in kendi dosyaları yukarıda denetlendi)
    let records: Vec<InstalledContent> = meta
        .content
        .iter()
        .filter(|c| c.source.as_deref() == Some(CURSEFORGE) && c.version_id.parse::<u32>().is_ok() && !(pack.is_some() && c.from_pack))
        .cloned()
        .collect();
    if !records.is_empty() {
        let ids: Vec<u32> = records.iter().filter_map(|c| c.version_id.parse().ok()).collect();
        match curseforge::files_by_ids(ctx.net, &ids).await {
            Err(e) => report.failed.push(format!("CurseForge'a ulaşılamadı: {e}")),
            Ok(files) => {
                let mut projects: Option<Vec<curseforge::CfMod>> = None;
                for c in &records {
                    if job.cancel.is_cancelled() {
                        return Err(cancelled());
                    }
                    let Some(path) = resolve_inside(&dir, &base_of(&c.file)) else { continue };
                    report.checked += 1;
                    let Some(file) = files.iter().find(|f| f.id.to_string() == c.version_id) else {
                        if !file_ok(&actual_path(&path), None) {
                            report.failed.push(format!("{}: dosya bozuk ya da eksik ve kaynağında artık bulunamıyor", c.title));
                        }
                        continue;
                    };
                    let actual = actual_path(&path);
                    let sha1 = file.sha1();
                    if file_ok(&actual, sha1.as_deref()) {
                        continue;
                    }
                    let url = file.download_url.as_deref().unwrap_or("");
                    if url.is_empty() || !allowed_source(url) {
                        // Yapımcı başka uygulamalardan indirmeye izin vermiyor: elle indirilecekler listesine
                        if projects.is_none() {
                            let pids: Vec<u32> = records.iter().filter_map(|c| c.project_id.parse().ok()).collect();
                            projects = Some(curseforge::mods_by_ids(ctx.net, &pids).await.unwrap_or_default());
                        }
                        let project = projects.as_ref().and_then(|p| p.iter().find(|p| p.id.to_string() == c.project_id));
                        let folder_name = c.file.split('/').next().unwrap_or("mods");
                        let manual = crate::cf_modpack::manual_of(project, file, folder_name);
                        meta.pending_manual.retain(|p| p.file_id != manual.file_id);
                        meta.pending_manual.push(manual);
                        report.manual.push(c.title.clone());
                        continue;
                    }
                    job.say(&format!("{} onarılıyor...", c.title));
                    let item = DownloadItem { url: ctx.fetch_url(url), path: actual, sha1, size: (file.file_length > 0).then_some(file.file_length), sha512: None };
                    match ctx.net.download_all_cancel(vec![item], 1, vulu_net::Existing::Hash, job.cancel, |_, _| {}).await {
                        Ok(()) => report.repaired.push(c.title.clone()),
                        Err(vulu_net::Error::Cancelled) => return Err(cancelled()),
                        Err(e) => report.failed.push(format!("{}: {e}", c.title)),
                    }
                }
            }
        }
    }
    store.save(&meta)?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    const FOREVER: crate::trash::Remove = crate::trash::Remove::Forever;
    use std::io::Write;

    fn zip_bytes(tag: &str) -> Vec<u8> {
        let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        w.start_file("pack.mcmeta", zip::write::SimpleFileOptions::default()).unwrap();
        w.write_all(tag.as_bytes()).unwrap();
        w.finish().unwrap().into_inner()
    }

    struct Env {
        _tmp: tempfile::TempDir,
        store: InstanceStore,
        src: PathBuf,
    }

    impl Env {
        fn new() -> Self {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path().join("instances");
            std::fs::create_dir_all(&root).unwrap();
            let src = tmp.path().join("kaynak");
            std::fs::create_dir_all(&src).unwrap();
            Env { store: InstanceStore::new(&root), _tmp: tmp, src }
        }

        fn inst(&self, loader: &str) -> InstanceMeta {
            let lv = (loader != "vanilla").then_some("1.0");
            self.store.create("Deneme", "1.21.1", loader, lv).unwrap()
        }

        fn put(&self, folder: &str, rel: &str, body: &[u8]) {
            let p = self.store.path_of(folder).join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, body).unwrap();
        }

        fn has(&self, folder: &str, rel: &str) -> bool {
            self.store.path_of(folder).join(rel).exists()
        }

        fn source_file(&self, name: &str, body: &[u8]) -> PathBuf {
            let p = self.src.join(name);
            std::fs::write(&p, body).unwrap();
            p
        }

        fn record(&self, folder: &str, file: &str, title: &str, from_pack: bool) {
            let mut m = self.store.get(folder).unwrap();
            m.content.push(InstalledContent {
                source: Some("curseforge".into()),
                project_id: "10".into(),
                version_id: "100".into(),
                title: title.into(),
                version_number: "1.0".into(),
                file: file.into(),
                from_pack,
                ..Default::default()
            });
            self.store.save(&m).unwrap();
        }
    }

    #[test]
    fn list_merges_records_with_untracked_and_disabled_files() {
        let e = Env::new();
        let m = e.inst("fabric");
        e.put(&m.folder, "mods/b-mod.jar.disabled", b"bb");
        e.put(&m.folder, "mods/a-mod.jar", b"aaaa");
        e.put(&m.folder, "mods/yarim.jar.part", b"x");
        e.put(&m.folder, "mods/altklasor/c.jar", b"x");
        e.put(&m.folder, "resourcepacks/r.zip", b"r");
        e.put(&m.folder, "shaderpacks/s.zip", b"s");
        e.put(&m.folder, "config/x.toml", b"x");
        e.record(&m.folder, "mods/b-mod.jar", "B Mod", false);
        let items = list(&e.store, &m.folder).unwrap();
        #[allow(clippy::type_complexity)]
        let view: Vec<(Kind, &str, &str, bool, Option<&str>, u64)> =
            items.iter().map(|i| (i.kind, i.file.as_str(), i.title.as_str(), i.enabled, i.source.as_deref(), i.size)).collect();
        assert_eq!(
            view,
            [
                (Kind::Mod, "mods/a-mod.jar", "a-mod.jar", true, None, 4),
                (Kind::Mod, "mods/b-mod.jar", "B Mod", false, Some("curseforge"), 2),
                (Kind::ResourcePack, "resourcepacks/r.zip", "r.zip", true, None, 1),
                (Kind::Shader, "shaderpacks/s.zip", "s.zip", true, None, 1),
            ]
        );
        assert!(items.iter().all(|i| !i.locked));
        assert_eq!(items[1].project_id.as_deref(), Some("10"));
        assert!(list(&e.store, "yok").is_err());
    }

    #[test]
    fn enable_disable_round_trip_keeps_one_copy() {
        let e = Env::new();
        let m = e.inst("fabric");
        e.put(&m.folder, "mods/a.jar", b"a");
        e.record(&m.folder, "mods/a.jar", "A", false);
        let off = set_enabled(&e.store, &m.folder, Kind::Mod, "mods/a.jar", false).unwrap();
        assert!(!off.enabled && off.file == "mods/a.jar" && off.title == "A");
        assert!(!e.has(&m.folder, "mods/a.jar") && e.has(&m.folder, "mods/a.jar.disabled"));
        // Zaten kapalı: değişiklik yok
        set_enabled(&e.store, &m.folder, Kind::Mod, "mods/a.jar", false).unwrap();
        // `.disabled` ekli ad da kabul edilir
        let on = set_enabled(&e.store, &m.folder, Kind::Mod, "mods/a.jar.disabled", true).unwrap();
        assert!(on.enabled);
        assert!(e.has(&m.folder, "mods/a.jar") && !e.has(&m.folder, "mods/a.jar.disabled"));
        // Dosya yok
        assert!(set_enabled(&e.store, &m.folder, Kind::Mod, "mods/yok.jar", false).is_err());
        // İki kopya varsa üzerine yazılmaz
        e.put(&m.folder, "mods/a.jar.disabled", b"eski");
        assert!(set_enabled(&e.store, &m.folder, Kind::Mod, "mods/a.jar", false).is_err());
        assert!(set_enabled(&e.store, &m.folder, Kind::Mod, "mods/a.jar", true).is_err());
        assert_eq!(std::fs::read(e.store.path_of(&m.folder).join("mods/a.jar")).unwrap(), b"a");
        assert_eq!(std::fs::read(e.store.path_of(&m.folder).join("mods/a.jar.disabled")).unwrap(), b"eski");
    }

    #[test]
    fn unsafe_file_names_are_rejected_everywhere() {
        let e = Env::new();
        let m = e.inst("fabric");
        e.put(&m.folder, "mods/a.jar", b"a");
        e.put(&m.folder, "config/a.jar", b"c");
        for bad in ["mods/../instance.json", "../mods/a.jar", "mods/alt/a.jar", "config/a.jar", "mods", "", "/etc/passwd", "mods\\..\\config\\a.jar", "resourcepacks/a.jar"] {
            assert!(set_enabled(&e.store, &m.folder, Kind::Mod, bad, false).is_err(), "{bad:?}");
            assert!(remove(&e.store, &m.folder, Kind::Mod, bad, FOREVER).is_err(), "{bad:?}");
        }
        assert!(e.has(&m.folder, "mods/a.jar") && e.has(&m.folder, "config/a.jar") && e.has(&m.folder, "instance.json"));
    }

    #[test]
    fn remove_deletes_file_disabled_copy_and_record() {
        let e = Env::new();
        let m = e.inst("fabric");
        e.put(&m.folder, "mods/a.jar.disabled", b"a");
        e.put(&m.folder, "mods/b.jar", b"b");
        e.record(&m.folder, "mods/a.jar", "A", false);
        e.record(&m.folder, "mods/b.jar", "B", false);
        remove(&e.store, &m.folder, Kind::Mod, "mods/a.jar", FOREVER).unwrap();
        assert!(!e.has(&m.folder, "mods/a.jar.disabled"));
        let left = e.store.get(&m.folder).unwrap();
        assert_eq!(left.content.iter().map(|c| c.file.as_str()).collect::<Vec<_>>(), ["mods/b.jar"], "yalnız kendi kaydı gider");
        // `.disabled` ekiyle verilen ad da çalışır; kayıtsız dosya da silinir
        e.put(&m.folder, "shaderpacks/s.zip.disabled", b"s");
        remove(&e.store, &m.folder, Kind::Shader, "shaderpacks/s.zip.disabled", FOREVER).unwrap();
        assert!(!e.has(&m.folder, "shaderpacks/s.zip.disabled"));
        // Olmayan dosya hata
        assert!(remove(&e.store, &m.folder, Kind::Mod, "mods/yok.jar", FOREVER).is_err());
    }

    #[test]
    fn pack_content_is_locked_in_core_too() {
        let e = Env::new();
        let mut m = e.inst("forge");
        e.put(&m.folder, "mods/paket.jar", b"p");
        e.put(&m.folder, "mods/ekstra.jar", b"e");
        e.put(&m.folder, "mods/benim.jar", b"b");
        e.record(&m.folder, "mods/paket.jar", "Paket Modu", true);
        e.record(&m.folder, "mods/benim.jar", "Benim", false);
        m = e.store.get(&m.folder).unwrap();
        m.pack_files = Some(vec!["mods/ekstra.jar".into(), "config/x.toml".into()]);
        e.store.save(&m).unwrap();
        let items = list(&e.store, &m.folder).unwrap();
        let locked: Vec<(&str, bool)> = items.iter().map(|i| (i.file.as_str(), i.locked)).collect();
        assert_eq!(locked, [("mods/benim.jar", false), ("mods/ekstra.jar", true), ("mods/paket.jar", true)]);
        for f in ["mods/paket.jar", "mods/ekstra.jar"] {
            assert!(set_enabled(&e.store, &m.folder, Kind::Mod, f, false).is_err(), "{f}");
            assert!(remove(&e.store, &m.folder, Kind::Mod, f, FOREVER).is_err(), "{f}");
            assert!(e.has(&m.folder, f));
        }
        // Kapalı hâli de kilitli
        assert!(remove(&e.store, &m.folder, Kind::Mod, "mods/paket.jar.disabled", FOREVER).is_err());
        // Kullanıcının eklediği serbest
        set_enabled(&e.store, &m.folder, Kind::Mod, "mods/benim.jar", false).unwrap();
        remove(&e.store, &m.folder, Kind::Mod, "mods/benim.jar", FOREVER).unwrap();
        assert!(!e.has(&m.folder, "mods/benim.jar.disabled"));
        // Kilitli dosya kapalıysa listede kapalı ve kilitli görünür
        e.put(&m.folder, "mods/paket2.jar.disabled", b"x");
        let mut m2 = e.store.get(&m.folder).unwrap();
        m2.pack_files.as_mut().unwrap().push("mods/paket2.jar".into());
        e.store.save(&m2).unwrap();
        let it = list(&e.store, &m.folder).unwrap().into_iter().find(|i| i.file == "mods/paket2.jar").unwrap();
        assert!(it.locked && !it.enabled);
    }

    #[test]
    fn vulu_packs_instance_is_read_only() {
        let e = Env::new();
        let mut m = e.inst("fabric");
        m.shared_pack_id = Some("p1".into());
        e.store.save(&m).unwrap();
        e.put(&m.folder, "mods/a.jar", b"a");
        let items = list(&e.store, &m.folder).unwrap();
        assert!(items.len() == 1 && items[0].locked);
        assert!(set_enabled(&e.store, &m.folder, Kind::Mod, "mods/a.jar", false).is_err());
        assert!(remove(&e.store, &m.folder, Kind::Mod, "mods/a.jar", FOREVER).is_err());
        let src = e.source_file("yeni.jar", &zip_bytes("y"));
        assert!(add_local(&e.store, &m.folder, &src, Kind::Mod).is_err());
        assert!(e.has(&m.folder, "mods/a.jar") && !e.has(&m.folder, "mods/yeni.jar"));
    }

    #[test]
    fn add_local_routes_by_extension_and_tab_and_records_source() {
        let e = Env::new();
        let m = e.inst("fabric");
        let jar = e.source_file("kendi-mod.jar", &zip_bytes("jar"));
        let zip = e.source_file("doku.zip", &zip_bytes("zip"));
        let shader = e.source_file("golge.zip", &zip_bytes("shader"));
        let a = add_local(&e.store, &m.folder, &jar, Kind::Mod).unwrap();
        let b = add_local(&e.store, &m.folder, &zip, Kind::ResourcePack).unwrap();
        let c = add_local(&e.store, &m.folder, &shader, Kind::Shader).unwrap();
        assert_eq!((a.kind, a.file.as_str()), (Kind::Mod, "mods/kendi-mod.jar"));
        assert_eq!((b.kind, b.file.as_str()), (Kind::ResourcePack, "resourcepacks/doku.zip"));
        assert_eq!((c.kind, c.file.as_str()), (Kind::Shader, "shaderpacks/golge.zip"));
        assert!(a.enabled && !a.locked && a.source.as_deref() == Some(LOCAL));
        let jar2 = e.source_file("baska.jar", &zip_bytes("j2"));
        // sekmeyle uyuşmayan dosya sessizce başka yere gitmez
        let zip2 = e.source_file("baska.zip", &zip_bytes("z2"));
        for (p, tab) in [(&jar2, Kind::Shader), (&jar2, Kind::ResourcePack), (&zip2, Kind::Mod)] {
            let err = add_local(&e.store, &m.folder, p, tab).unwrap_err().to_string();
            assert!(err.contains("sekme"), "{err}");
        }
        assert_eq!(files_in(&e, &m.folder, "mods"), ["kendi-mod.jar"]);
        let meta = e.store.get(&m.folder).unwrap();
        assert_eq!(meta.content.len(), 3);
        let rec = meta.content.iter().find(|c| c.file == "mods/kendi-mod.jar").unwrap();
        assert_eq!((rec.source.as_deref(), rec.r#type.as_str(), rec.from_pack, rec.title.as_str()), (Some("local"), "mod", false, "kendi-mod"));
        assert_eq!(std::fs::read(e.store.path_of(&m.folder).join("mods/kendi-mod.jar")).unwrap(), zip_bytes("jar"));
        assert_eq!(list(&e.store, &m.folder).unwrap().len(), 3);
        assert!(!std::fs::read_dir(e.store.path_of(&m.folder).join("mods")).unwrap().flatten().any(|f| f.file_name().to_string_lossy().contains(".part")));
    }

    #[test]
    fn add_local_refuses_bad_input() {
        let e = Env::new();
        let m = e.inst("fabric");
        let txt = e.source_file("not.txt", b"x");
        let fake = e.source_file("sahte.jar", b"zip degil");
        let con = e.source_file("con.jar", &zip_bytes("c"));
        assert!(add_local(&e.store, &m.folder, &txt, Kind::Mod).is_err());
        assert!(add_local(&e.store, &m.folder, &fake, Kind::Mod).is_err(), "zip olmayan jar");
        assert!(add_local(&e.store, &m.folder, &con, Kind::Mod).is_err(), "Windows aygıt adı");
        assert!(add_local(&e.store, &m.folder, &e.src.join("yok.jar"), Kind::Mod).is_err());
        assert!(add_local(&e.store, &m.folder, &e.src, Kind::Mod).is_err(), "klasör");
        assert!(list(&e.store, &m.folder).unwrap().is_empty());
        // vanilla'ya mod kurulmaz, kaynak paketi kurulur
        let v = e.store.create("Duz", "1.21.1", "vanilla", None).unwrap();
        let jar = e.source_file("a.jar", &zip_bytes("a"));
        let err = add_local(&e.store, &v.folder, &jar, Kind::Mod).unwrap_err();
        assert!(err.to_string().contains("Vanilla"), "{err}");
        let zip = e.source_file("a.zip", &zip_bytes("a"));
        add_local(&e.store, &v.folder, &zip, Kind::ResourcePack).unwrap();
    }

    #[test]
    fn add_local_never_overwrites_an_existing_file() {
        let e = Env::new();
        let m = e.inst("fabric");
        let first = e.source_file("a.jar", &zip_bytes("bir"));
        add_local(&e.store, &m.folder, &first, Kind::Mod).unwrap();
        // Aynı içerik: aynı öğe sayılır, ikinci kayıt yok
        let again = add_local(&e.store, &m.folder, &first, Kind::Mod).unwrap();
        assert_eq!(again.file, "mods/a.jar");
        assert_eq!(e.store.get(&m.folder).unwrap().content.len(), 1);
        // Farklı içerik aynı ad: açık hata, dosya değişmez
        let other_dir = e.src.join("baska");
        std::fs::create_dir_all(&other_dir).unwrap();
        let other = other_dir.join("a.jar");
        std::fs::write(&other, zip_bytes("iki")).unwrap();
        let err = add_local(&e.store, &m.folder, &other, Kind::Mod).unwrap_err();
        assert!(err.to_string().contains("a.jar"), "{err}");
        assert_eq!(std::fs::read(e.store.path_of(&m.folder).join("mods/a.jar")).unwrap(), zip_bytes("bir"));
        // Kapalı kopya varken: ikinci (açık) kopya oluşmaz
        set_enabled(&e.store, &m.folder, Kind::Mod, "mods/a.jar", false).unwrap();
        let same = add_local(&e.store, &m.folder, &first, Kind::Mod).unwrap();
        assert!(!same.enabled, "kapalı kopya aynı içerik sayılır");
        assert!(!e.has(&m.folder, "mods/a.jar") && e.has(&m.folder, "mods/a.jar.disabled"));
        assert!(add_local(&e.store, &m.folder, &other, Kind::Mod).is_err());
        assert!(!e.has(&m.folder, "mods/a.jar"));
        // Kayıtsız (elle atılmış) dosya da korunur
        e.put(&m.folder, "mods/elle.jar", b"elle");
        let elle = e.source_file("elle.jar", &zip_bytes("e"));
        assert!(add_local(&e.store, &m.folder, &elle, Kind::Mod).is_err());
        assert_eq!(std::fs::read(e.store.path_of(&m.folder).join("mods/elle.jar")).unwrap(), b"elle");
    }

    // --- CurseForge kurulumu ---

    use std::collections::HashMap;
    use vulu_net::testsrv::{Reply, Server, serve_body};
    use vulu_net::{CancellationToken, Net, ServerConfig};

    fn sha1(b: &[u8]) -> String {
        use sha1::Digest;
        hex::encode(sha1::Sha1::digest(b))
    }

    /// Sahte CurseForge: proje/dosya kayıtları (sürüm ve yükleyici süzmesi sunucu tarafında), CDN gövdeleri.
    #[derive(Default)]
    struct Cf {
        mods: Vec<serde_json::Value>,
        files: Vec<serde_json::Value>,
        blobs: HashMap<String, Vec<u8>>,
    }

    impl Cf {
        fn project(&mut self, id: u32, class: u32) {
            self.mods.push(serde_json::json!({"id": id, "name": format!("Proje {id}"), "slug": format!("p{id}"), "classId": class}));
        }

        fn slug(&mut self, id: u32, slug: &str) {
            let m = self.mods.iter_mut().find(|m| m["id"] == id).unwrap();
            m["slug"] = serde_json::json!(slug);
        }

        /// `loader`: "Fabric", "Forge", "Quilt" ya da boş (kaynak paketi).
        #[allow(clippy::too_many_arguments)]
        fn file(&mut self, mod_id: u32, id: u32, name: &str, body: &[u8], release: u32, date: &str, mc: &str, loader: &str, deps: &[(u32, u32)]) {
            let path = format!("/f/{id}/{name}");
            let mut gv = vec![mc.to_string()];
            if !loader.is_empty() {
                gv.push(loader.to_string());
            }
            self.files.push(serde_json::json!({
                "id": id, "modId": mod_id, "displayName": format!("{name} v"), "fileName": name, "fileLength": body.len(),
                "downloadUrl": format!("https://edge.forgecdn.net{path}"), "hashes": [{"value": sha1(body), "algo": 1}],
                "releaseType": release, "fileDate": date, "gameVersions": gv,
                "dependencies": deps.iter().map(|(m, r)| serde_json::json!({"modId": m, "relationType": r})).collect::<Vec<_>>()
            }));
            self.blobs.insert(path, body.to_vec());
        }

        fn simple(&mut self, mod_id: u32, id: u32, name: &str, body: &[u8], deps: &[(u32, u32)]) {
            self.file(mod_id, id, name, body, 1, "2026-01-01T00:00:00Z", "1.21.1", "Fabric", deps);
        }

        async fn serve(self) -> Server {
            serve_body(move |_, path, body| {
                let json = |v: serde_json::Value| Reply::json(&serde_json::json!({ "data": v }).to_string());
                if path == "/api/curseforge/mods" {
                    let want: Vec<u64> = serde_json::from_str::<serde_json::Value>(body).unwrap()["modIds"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter_map(|x| x.as_u64())
                        .collect();
                    json(self.mods.iter().filter(|m| want.contains(&m["id"].as_u64().unwrap())).cloned().collect())
                } else if path == "/api/curseforge/files" {
                    let want: Vec<u64> = serde_json::from_str::<serde_json::Value>(body).unwrap()["fileIds"].as_array().unwrap().iter().filter_map(|x| x.as_u64()).collect();
                    json(self.files.iter().filter(|f| want.contains(&f["id"].as_u64().unwrap())).cloned().collect())
                } else if let Some(rest) = path.strip_prefix("/api/curseforge/mods/") {
                    let (id, query) = rest.split_once("/files?").expect("dosya sorgusu");
                    let id: u64 = id.parse().unwrap();
                    let q: HashMap<&str, &str> = query.split('&').filter_map(|p| p.split_once('=')).collect();
                    let loader = q.get("modLoaderType").map(|t| match *t {
                        "1" => "Forge",
                        "4" => "Fabric",
                        "5" => "Quilt",
                        _ => "Neo",
                    });
                    let list: Vec<_> = self
                        .files
                        .iter()
                        .filter(|f| f["modId"] == id)
                        .filter(|f| q.get("gameVersion").is_none_or(|v| f["gameVersions"].as_array().unwrap().iter().any(|g| g == v)))
                        .filter(|f| loader.is_none_or(|l| f["gameVersions"].as_array().unwrap().iter().any(|g| g == l)))
                        .cloned()
                        .collect();
                    json(list.into())
                } else if let Some(b) = self.blobs.get(path) {
                    Reply { status: 200, content_type: "application/octet-stream", body: b.clone() }
                } else {
                    Reply::status(404, r#"{"error":"yok"}"#)
                }
            })
            .await
        }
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

    async fn run(e: &Env, srv: &Server, folder: &str, id: u32, file: Option<u32>) -> Result<(Vec<String>, Vec<ManualDownload>)> {
        let n = net(srv.port);
        let cancel = CancellationToken::new();
        let job = Job { cancel: &cancel, log: &|_, _| {} };
        install_cf_in(&Ctx { net: &n, cdn: Some(format!("http://127.0.0.1:{}", srv.port)) }, &e.store, folder, id, file, &job).await
    }

    fn blob_hits(srv: &Server) -> usize {
        srv.seen.lock().unwrap().iter().filter(|s| s.path.starts_with("/f/")).count()
    }

    fn files_in(e: &Env, folder: &str, sub: &str) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(e.store.path_of(folder).join(sub))
            .map(|r| r.flatten().map(|f| f.file_name().to_string_lossy().into_owned()).collect())
            .unwrap_or_default();
        v.sort();
        v
    }

    #[tokio::test]
    async fn picks_newest_release_for_the_instance_version_and_loader() {
        let mut cf = Cf::default();
        cf.project(10, 6);
        cf.file(10, 1, "eski.jar", b"1", 1, "2025-01-01T00:00:00Z", "1.21.1", "Fabric", &[]);
        cf.file(10, 2, "yeni.jar", b"2", 1, "2025-06-01T00:00:00Z", "1.21.1", "Fabric", &[]);
        cf.file(10, 3, "beta.jar", b"3", 2, "2026-01-01T00:00:00Z", "1.21.1", "Fabric", &[]);
        cf.file(10, 4, "forge.jar", b"4", 1, "2026-02-01T00:00:00Z", "1.21.1", "Forge", &[]);
        cf.file(10, 5, "sürüm.jar", b"5", 1, "2026-03-01T00:00:00Z", "1.20.1", "Fabric", &[]);
        let srv = cf.serve().await;
        let e = Env::new();
        let m = e.inst("fabric");
        let (installed, manual) = run(&e, &srv, &m.folder, 10, None).await.unwrap();
        assert_eq!((installed, manual.len()), (vec!["Proje 10".to_string()], 0));
        assert_eq!(files_in(&e, &m.folder, "mods"), ["yeni.jar"], "uyumlu en yeni release; beta, forge ve eski sürüm değil");
        let rec = &e.store.get(&m.folder).unwrap().content[0];
        assert_eq!((rec.source.as_deref(), rec.project_id.as_str(), rec.version_id.as_str(), rec.file.as_str(), rec.r#type.as_str()), (Some("curseforge"), "10", "2", "mods/yeni.jar", "mod"));
        // Forge instance'ı forge dosyasını alır
        let f = e.store.create("Forge", "1.21.1", "forge", Some("52.0.1")).unwrap();
        run(&e, &srv, &f.folder, 10, None).await.unwrap();
        assert_eq!(files_in(&e, &f.folder, "mods"), ["forge.jar"]);
        // Yalnız beta varsa o seçilir
        let g = e.store.create("Fabric2", "1.21.1", "fabric", Some("0.16.9")).unwrap();
        let mut cf2 = Cf::default();
        cf2.project(11, 6);
        cf2.file(11, 9, "tek-beta.jar", b"b", 2, "2026-01-01T00:00:00Z", "1.21.1", "Fabric", &[]);
        let srv2 = cf2.serve().await;
        run(&e, &srv2, &g.folder, 11, None).await.unwrap();
        assert_eq!(files_in(&e, &g.folder, "mods"), ["tek-beta.jar"]);
    }

    #[tokio::test]
    async fn explicit_file_must_be_compatible() {
        let mut cf = Cf::default();
        cf.project(10, 6);
        cf.file(10, 1, "a.jar", b"1", 1, "2025-01-01T00:00:00Z", "1.21.1", "Fabric", &[]);
        cf.file(10, 3, "beta.jar", b"3", 2, "2026-01-01T00:00:00Z", "1.21.1", "Fabric", &[]);
        cf.file(10, 5, "eski-surum.jar", b"5", 1, "2026-03-01T00:00:00Z", "1.20.1", "Fabric", &[]);
        let srv = cf.serve().await;
        let e = Env::new();
        let m = e.inst("fabric");
        run(&e, &srv, &m.folder, 10, Some(3)).await.unwrap();
        assert_eq!(files_in(&e, &m.folder, "mods"), ["beta.jar"]);
        assert!(run(&e, &srv, &m.folder, 10, Some(5)).await.is_err(), "başka sürümün dosyası");
        assert!(run(&e, &srv, &m.folder, 10, Some(99)).await.is_err());
        assert_eq!(files_in(&e, &m.folder, "mods"), ["beta.jar"]);
        // Uyumlu dosyası olmayan proje
        let mut cf = Cf::default();
        cf.project(12, 6);
        cf.file(12, 7, "x.jar", b"7", 1, "2026-01-01T00:00:00Z", "1.19", "Fabric", &[]);
        let srv = cf.serve().await;
        let err = run(&e, &srv, &m.folder, 12, None).await.unwrap_err();
        assert!(err.to_string().contains("uyumlu"), "{err}");
    }

    #[tokio::test]
    async fn required_dependencies_are_installed_recursively_and_others_are_not() {
        let mut cf = Cf::default();
        for (id, class) in [(10, 6), (20, 6), (30, 6), (40, 6), (50, 6)] {
            cf.project(id, class);
        }
        cf.simple(10, 100, "ana.jar", b"ana", &[(20, 3), (30, 2), (40, 1)]);
        cf.simple(20, 200, "kutuphane.jar", b"kutuphane", &[(50, 3)]);
        cf.simple(30, 300, "istege-bagli.jar", b"o", &[]);
        cf.simple(40, 400, "gomulu.jar", b"g", &[]);
        cf.simple(50, 500, "alt.jar", b"alt", &[]);
        let srv = cf.serve().await;
        let e = Env::new();
        let m = e.inst("fabric");
        let (installed, manual) = run(&e, &srv, &m.folder, 10, None).await.unwrap();
        assert!(manual.is_empty());
        assert_eq!(installed, ["Proje 10", "Proje 20", "Proje 50"]);
        assert_eq!(files_in(&e, &m.folder, "mods"), ["alt.jar", "ana.jar", "kutuphane.jar"]);
        assert_eq!(e.store.get(&m.folder).unwrap().content.len(), 3);
    }

    #[tokio::test]
    async fn dependency_cycles_end_and_install_each_once() {
        let mut cf = Cf::default();
        cf.project(10, 6);
        cf.project(20, 6);
        cf.simple(10, 100, "a.jar", b"a", &[(20, 3), (10, 3)]);
        cf.simple(20, 200, "b.jar", b"b", &[(10, 3)]);
        let srv = cf.serve().await;
        let e = Env::new();
        let m = e.inst("fabric");
        let (installed, _) = run(&e, &srv, &m.folder, 10, None).await.unwrap();
        assert_eq!(installed, ["Proje 10", "Proje 20"]);
        assert_eq!(blob_hits(&srv), 2);
        assert_eq!(e.store.get(&m.folder).unwrap().content.len(), 2);
    }

    #[tokio::test]
    async fn installed_dependency_is_skipped_even_when_disabled() {
        let mut cf = Cf::default();
        cf.project(10, 6);
        cf.project(20, 6);
        cf.simple(10, 100, "ana.jar", b"ana", &[(20, 3)]);
        cf.simple(20, 200, "lib-yeni.jar", b"lib", &[]);
        let srv = cf.serve().await;
        let e = Env::new();
        let m = e.inst("fabric");
        e.put(&m.folder, "mods/lib-eski.jar.disabled", b"eski lib");
        let mut meta = e.store.get(&m.folder).unwrap();
        meta.content.push(InstalledContent { source: Some("curseforge".into()), project_id: "20".into(), version_id: "199".into(), title: "Lib".into(), file: "mods/lib-eski.jar".into(), ..Default::default() });
        e.store.save(&meta).unwrap();
        let (installed, _) = run(&e, &srv, &m.folder, 10, None).await.unwrap();
        assert_eq!(installed, ["Proje 10"]);
        assert_eq!(files_in(&e, &m.folder, "mods"), ["ana.jar", "lib-eski.jar.disabled"], "kapalı bağımlılık için ikinci kopya yok");
        assert_eq!(blob_hits(&srv), 1);
    }

    #[tokio::test]
    async fn reinstalling_a_disabled_mod_leaves_one_copy_and_stays_disabled() {
        let mut cf = Cf::default();
        cf.project(10, 6);
        cf.file(10, 1, "mod-1.jar", b"v1", 1, "2025-01-01T00:00:00Z", "1.21.1", "Fabric", &[]);
        cf.file(10, 2, "mod-2.jar", b"v2", 1, "2026-01-01T00:00:00Z", "1.21.1", "Fabric", &[]);
        let srv = cf.serve().await;
        let e = Env::new();
        let m = e.inst("fabric");
        run(&e, &srv, &m.folder, 10, Some(1)).await.unwrap();
        set_enabled(&e.store, &m.folder, Kind::Mod, "mods/mod-1.jar", false).unwrap();
        // Başka dosya adıyla yeniden kurulum: eski kapalı kopya gider, yenisi kapalı kalır
        run(&e, &srv, &m.folder, 10, Some(2)).await.unwrap();
        assert_eq!(files_in(&e, &m.folder, "mods"), ["mod-2.jar.disabled"]);
        let meta = e.store.get(&m.folder).unwrap();
        assert_eq!((meta.content.len(), meta.content[0].file.as_str(), meta.content[0].version_id.as_str()), (1, "mods/mod-2.jar", "2"));
        // Aynı dosya adıyla yeniden kurulum: yine tek kopya
        run(&e, &srv, &m.folder, 10, Some(2)).await.unwrap();
        assert_eq!(files_in(&e, &m.folder, "mods"), ["mod-2.jar.disabled"]);
        // Açık kopya da tek kalır
        set_enabled(&e.store, &m.folder, Kind::Mod, "mods/mod-2.jar", true).unwrap();
        run(&e, &srv, &m.folder, 10, Some(1)).await.unwrap();
        assert_eq!(files_in(&e, &m.folder, "mods"), ["mod-1.jar"]);
        assert_eq!(e.store.get(&m.folder).unwrap().content.len(), 1);
    }

    #[tokio::test]
    async fn never_overwrites_an_untracked_file_with_different_content() {
        let mut cf = Cf::default();
        cf.project(10, 6);
        cf.project(20, 6);
        cf.simple(10, 100, "ayni-ad.jar", b"curseforge icerigi", &[(20, 3)]);
        cf.simple(20, 200, "dep.jar", b"dep", &[]);
        let srv = cf.serve().await;
        let e = Env::new();
        let m = e.inst("fabric");
        e.put(&m.folder, "mods/ayni-ad.jar", b"elle konan");
        assert!(run(&e, &srv, &m.folder, 10, None).await.is_err());
        assert_eq!(std::fs::read(e.store.path_of(&m.folder).join("mods/ayni-ad.jar")).unwrap(), b"elle konan");
        assert!(e.store.get(&m.folder).unwrap().content.is_empty());
        assert_eq!(blob_hits(&srv), 0, "çakışma indirmeden önce görülür");
        // Kapalı kopya olarak duran farklı dosya da korunur
        std::fs::remove_file(e.store.path_of(&m.folder).join("mods/ayni-ad.jar")).unwrap();
        e.put(&m.folder, "mods/ayni-ad.jar.disabled", b"elle konan");
        assert!(run(&e, &srv, &m.folder, 10, None).await.is_err());
        // Aynı içerik: kayıt alınır, indirilmez, kopya çoğalmaz
        e.put(&m.folder, "mods/ayni-ad.jar.disabled", b"curseforge icerigi");
        let (installed, _) = run(&e, &srv, &m.folder, 10, None).await.unwrap();
        assert!(installed.contains(&"Proje 10".to_string()));
        assert_eq!(files_in(&e, &m.folder, "mods"), ["ayni-ad.jar.disabled", "dep.jar"]);
        assert_eq!(e.store.get(&m.folder).unwrap().content.iter().filter(|c| c.project_id == "10").count(), 1);
    }

    #[tokio::test]
    async fn a_dependency_present_as_an_untracked_jar_is_not_installed_twice() {
        for (existing, body) in [
            ("mods/fabric-api-0.100.0+1.21.1.jar", &b"yerel"[..]),
            ("mods/fabric-api-0.100.0+1.21.1.jar.disabled", &b"yerel"[..]),
            ("mods/baska-ad.jar", &b"lib"[..]), // adı farklı ama içerik (sha1) aynı
        ] {
            let mut cf = Cf::default();
            cf.project(10, 6);
            cf.project(20, 6);
            cf.slug(20, "fabric-api");
            cf.simple(10, 100, "ana.jar", b"ana", &[(20, 3)]);
            cf.simple(20, 200, "fabric-api-1.jar", b"lib", &[]);
            let srv = cf.serve().await;
            let e = Env::new();
            let m = e.inst("fabric");
            e.put(&m.folder, existing, body);
            let (installed, _) = run(&e, &srv, &m.folder, 10, None).await.unwrap();
            assert_eq!(installed, ["Proje 10"], "{existing}");
            let names = files_in(&e, &m.folder, "mods");
            assert_eq!(names.len(), 2, "{existing}: ikinci kopya kurulmamalı: {names:?}");
            assert!(!names.iter().any(|n| n.starts_with("fabric-api-1")), "{names:?}");
            assert_eq!(blob_hits(&srv), 1, "{existing}");
        }
    }

    /// slug `slug` olan bağımlılık için mods/ içinde `existing` varken bağımlılık kuruldu mu?
    async fn dep_installed_with(existing: &str, slug: &str, tracked: bool) -> bool {
        let mut cf = Cf::default();
        cf.project(10, 6);
        cf.project(20, 6);
        cf.slug(20, slug);
        cf.simple(10, 100, "ana.jar", b"ana", &[(20, 3)]);
        cf.simple(20, 200, "dep-yeni.jar", b"dep", &[]);
        let srv = cf.serve().await;
        let e = Env::new();
        let m = e.inst("fabric");
        e.put(&m.folder, &format!("mods/{existing}"), b"baska");
        if tracked {
            let mut meta = e.store.get(&m.folder).unwrap();
            meta.content.push(InstalledContent { source: Some("curseforge".into()), project_id: "99".into(), title: "Diger".into(), file: format!("mods/{existing}"), ..Default::default() });
            e.store.save(&meta).unwrap();
        }
        let (installed, _) = run(&e, &srv, &m.folder, 10, None).await.unwrap();
        installed.contains(&"Proje 20".to_string())
    }

    #[tokio::test]
    async fn slug_prefix_does_not_hide_a_different_mod() {
        // sodium-extra, sodium bağımlılığının yerini tutmaz (kayıtlı da kayıtsız da)
        assert!(dep_installed_with("sodium-extra-1.0.jar", "sodium", true).await);
        assert!(dep_installed_with("sodium-extra-1.0.jar", "sodium", false).await);
        assert!(dep_installed_with("fabric-api-extras-1.0.jar", "fabric-api", false).await);
        // gerçek sürüm adları eşleşir
        assert!(!dep_installed_with("sodium-fabric-0.5.8+mc1.20.1.jar", "sodium", false).await);
        assert!(!dep_installed_with("fabric-api-0.92.0+1.20.1.jar", "fabric-api", false).await);
        assert!(!dep_installed_with("sodium-0.5.8.jar.disabled", "sodium", false).await);
        assert!(!dep_installed_with("sodium.jar", "sodium", false).await);
        // kayıtlı dosya (başka projeye ait) sayılmaz: sürüm adına benzese de
        assert!(dep_installed_with("sodium-0.5.8.jar", "sodium", true).await);
    }

    #[tokio::test]
    async fn a_conflicting_dependency_file_is_skipped_not_overwritten() {
        let mut cf = Cf::default();
        cf.project(10, 6);
        cf.project(20, 6);
        cf.simple(10, 100, "ana.jar", b"ana", &[(20, 3)]);
        cf.simple(20, 200, "lib.jar", b"lib", &[]);
        let srv = cf.serve().await;
        let e = Env::new();
        let m = e.inst("fabric");
        e.put(&m.folder, "mods/lib.jar", b"baska lib");
        let (installed, _) = run(&e, &srv, &m.folder, 10, None).await.unwrap();
        assert_eq!(installed, ["Proje 10"]);
        assert_eq!(std::fs::read(e.store.path_of(&m.folder).join("mods/lib.jar")).unwrap(), b"baska lib");
    }

    #[tokio::test]
    async fn forbidden_and_foreign_downloads_go_to_manual_list() {
        let mut cf = Cf::default();
        for id in [10, 20, 30] {
            cf.project(id, 6);
        }
        cf.simple(10, 100, "ana.jar", b"ana", &[(20, 3), (30, 3)]);
        cf.simple(20, 200, "kapali.jar", b"kapali", &[]);
        cf.simple(30, 300, "kotu.jar", b"kotu", &[]);
        for f in &mut cf.files {
            if f["modId"] == 20 {
                f["downloadUrl"] = serde_json::Value::Null;
            }
            if f["modId"] == 30 {
                f["downloadUrl"] = "https://evil.example/kotu.jar".into();
            }
        }
        let srv = cf.serve().await;
        let e = Env::new();
        let m = e.inst("fabric");
        let (installed, manual) = run(&e, &srv, &m.folder, 10, None).await.unwrap();
        assert_eq!(installed, ["Proje 10"]);
        assert_eq!(manual.iter().map(|x| (x.file_name.as_str(), x.folder.as_str(), x.project_id.as_deref())).collect::<Vec<_>>(), [("kapali.jar", "mods", Some("20")), ("kotu.jar", "mods", Some("30"))]);
        assert_eq!(files_in(&e, &m.folder, "mods"), ["ana.jar"]);
        let meta = e.store.get(&m.folder).unwrap();
        assert_eq!((meta.content.len(), meta.pending_manual.len()), (1, 2));
        // Yinelenen kurulum bekleyeni çoğaltmaz
        run(&e, &srv, &m.folder, 10, None).await.unwrap();
        assert_eq!(e.store.get(&m.folder).unwrap().pending_manual.len(), 2);
    }

    #[tokio::test]
    async fn vanilla_takes_no_mods_but_takes_resource_packs_and_shaders() {
        let mut cf = Cf::default();
        cf.project(10, 6);
        cf.project(11, 12);
        cf.project(12, 6552);
        cf.simple(10, 100, "mod.jar", b"m", &[]);
        cf.file(11, 110, "doku.zip", b"d", 1, "2026-01-01T00:00:00Z", "1.21.1", "", &[]);
        cf.file(12, 120, "golge.zip", b"g", 1, "2026-01-01T00:00:00Z", "1.21.1", "", &[]);
        let srv = cf.serve().await;
        let e = Env::new();
        let m = e.inst("vanilla");
        let err = run(&e, &srv, &m.folder, 10, None).await.unwrap_err();
        assert!(err.to_string().contains("Vanilla"), "{err}");
        assert_eq!(blob_hits(&srv), 0);
        run(&e, &srv, &m.folder, 11, None).await.unwrap();
        run(&e, &srv, &m.folder, 12, None).await.unwrap();
        assert_eq!((files_in(&e, &m.folder, "resourcepacks"), files_in(&e, &m.folder, "shaderpacks")), (vec!["doku.zip".to_string()], vec!["golge.zip".to_string()]));
        let types: Vec<String> = e.store.get(&m.folder).unwrap().content.iter().map(|c| c.r#type.clone()).collect();
        assert_eq!(types, ["resourcepack", "shader"]);
        let q = srv.seen.lock().unwrap().iter().filter(|s| s.path.contains("/files?")).map(|s| s.path.clone()).collect::<Vec<_>>();
        assert!(q.iter().all(|p| !p.contains("modLoaderType")), "{q:?}");
    }

    #[tokio::test]
    async fn quilt_instance_falls_back_to_fabric_files() {
        let mut cf = Cf::default();
        cf.project(10, 6);
        cf.simple(10, 100, "fabric-modu.jar", b"f", &[]);
        let srv = cf.serve().await;
        let e = Env::new();
        let m = e.inst("quilt");
        run(&e, &srv, &m.folder, 10, None).await.unwrap();
        assert_eq!(files_in(&e, &m.folder, "mods"), ["fabric-modu.jar"]);
    }

    #[tokio::test]
    async fn refuses_locked_and_pack_instances_and_non_content_projects() {
        let mut cf = Cf::default();
        cf.project(10, 6);
        cf.project(99, 4471);
        cf.simple(10, 100, "a.jar", b"a", &[]);
        cf.simple(99, 990, "paket.zip", b"p", &[]);
        let srv = cf.serve().await;
        let e = Env::new();
        let m = e.inst("fabric");
        // Modpack bir içerik türü değil
        assert!(run(&e, &srv, &m.folder, 99, None).await.is_err());
        // Paketten gelen aynı proje: değiştirilemez
        e.put(&m.folder, "mods/a.jar", b"paketten");
        e.record(&m.folder, "mods/a.jar", "A", true);
        assert!(run(&e, &srv, &m.folder, 10, None).await.is_err());
        assert_eq!(std::fs::read(e.store.path_of(&m.folder).join("mods/a.jar")).unwrap(), b"paketten");
        // vulu Packs instance'ı
        let mut p = e.store.create("Paket", "1.21.1", "fabric", Some("0.16.9")).unwrap();
        p.shared_pack_id = Some("p1".into());
        e.store.save(&p).unwrap();
        assert!(run(&e, &srv, &p.folder, 10, None).await.is_err());
        assert!(files_in(&e, &p.folder, "mods").is_empty());
        assert!(run(&e, &srv, "yok", 10, None).await.is_err());
    }

    #[tokio::test]
    async fn bad_checksum_installs_nothing() {
        let mut cf = Cf::default();
        cf.project(10, 6);
        cf.simple(10, 100, "a.jar", b"gercek", &[]);
        cf.blobs.insert("/f/100/a.jar".into(), b"bozuk".to_vec());
        let srv = cf.serve().await;
        let e = Env::new();
        let m = e.inst("fabric");
        assert!(run(&e, &srv, &m.folder, 10, None).await.is_err());
        assert!(files_in(&e, &m.folder, "mods").is_empty());
        assert!(e.store.get(&m.folder).unwrap().content.is_empty());
    }

    // --- mod güncelleme ---

    fn track(e: &Env, folder: &str, project: &str, version: &str, file: &str, from_pack: bool) {
        let mut m = e.store.get(folder).unwrap();
        m.content.push(InstalledContent {
            source: Some("curseforge".into()),
            project_id: project.into(),
            version_id: version.into(),
            title: format!("Proje {project}"),
            version_number: format!("v{version}"),
            file: file.into(),
            from_pack,
            ..Default::default()
        });
        e.store.save(&m).unwrap();
    }

    fn two_versions() -> Cf {
        let mut cf = Cf::default();
        cf.project(10, 6);
        cf.file(10, 1, "mod-1.jar", b"v1", 1, "2025-01-01T00:00:00Z", "1.21.1", "Fabric", &[]);
        cf.file(10, 2, "mod-2.jar", b"v2", 1, "2026-01-01T00:00:00Z", "1.21.1", "Fabric", &[]);
        cf
    }

    async fn upd(e: &Env, srv: &Server, folder: &str, project: u32, file: u32) -> Result<(Vec<String>, Vec<ManualDownload>)> {
        let n = net(srv.port);
        let cancel = CancellationToken::new();
        let job = Job { cancel: &cancel, log: &|_, _| {} };
        let ctx = Ctx { net: &n, cdn: Some(format!("http://127.0.0.1:{}", srv.port)) };
        update_in(&ctx, &e.store, folder, project, file, &job).await
    }

    #[tokio::test]
    async fn check_updates_finds_newer_and_skips_locked_current_and_untracked() {
        let mut cf = two_versions();
        cf.project(20, 6);
        cf.file(20, 5, "b-5.jar", b"5", 1, "2025-01-01T00:00:00Z", "1.21.1", "Fabric", &[]);
        cf.file(20, 6, "b-6.jar", b"6", 2, "2026-01-01T00:00:00Z", "1.21.1", "Fabric", &[]);
        cf.project(30, 6);
        cf.file(30, 7, "c-7.jar", b"7", 1, "2025-01-01T00:00:00Z", "1.21.1", "Fabric", &[]);
        cf.project(40, 6);
        cf.file(40, 8, "d-8.jar", b"8", 1, "2025-01-01T00:00:00Z", "1.21.1", "Fabric", &[]);
        cf.file(40, 9, "d-9.jar", b"9", 1, "2026-01-01T00:00:00Z", "1.21.1", "Fabric", &[]);
        let srv = cf.serve().await;
        let e = Env::new();
        let m = e.inst("fabric");
        for (f, body) in [("mods/mod-1.jar.disabled", &b"v1"[..]), ("mods/b-5.jar", b"5"), ("mods/c-7.jar", b"7"), ("mods/d-8.jar", b"8")] {
            e.put(&m.folder, f, body);
        }
        track(&e, &m.folder, "10", "1", "mods/mod-1.jar", false);
        track(&e, &m.folder, "20", "5", "mods/b-5.jar", false);
        track(&e, &m.folder, "30", "7", "mods/c-7.jar", false); // güncel
        track(&e, &m.folder, "40", "8", "mods/d-8.jar", true); // paketten: kilitli
        let found = check_updates(&net(srv.port), &e.store, &m.folder).await.unwrap();
        let view: Vec<(&str, u32, &str, bool)> = found.iter().map(|u| (u.file.as_str(), u.file_id, u.to.as_str(), u.stable)).collect();
        assert_eq!(view, [("mods/mod-1.jar", 2, "mod-2.jar v", true), ("mods/b-5.jar", 6, "b-6.jar v", false)], "kapalı mod da bulunur; yalnız beta varsa kararlı değil");
        assert_eq!((found[0].from.as_str(), found[0].project_id), ("v1", 10));
    }

    #[tokio::test]
    async fn update_keeps_disabled_state_and_rollback_restores_the_old_version() {
        let srv = two_versions().serve().await;
        let e = Env::new();
        let m = e.inst("fabric");
        e.put(&m.folder, "mods/mod-1.jar.disabled", b"v1");
        track(&e, &m.folder, "10", "1", "mods/mod-1.jar", false);
        upd(&e, &srv, &m.folder, 10, 2).await.unwrap();
        assert_eq!(files_in(&e, &m.folder, "mods"), ["mod-2.jar.disabled"], "kapalı mod kapalı kalır");
        let meta = e.store.get(&m.folder).unwrap();
        assert_eq!((meta.content[0].version_id.as_str(), meta.update_history.len()), ("2", 1));
        let rec = &meta.update_history[0];
        assert_eq!((rec.from.as_str(), rec.to.as_str(), rec.backups.len()), ("v1", "mod-2.jar v", 1));
        assert_eq!(files_in(&e, &m.folder, BACKUP_DIR).len(), 1);
        // Geri al: eski dosya (kapalı hâliyle) ve kayıt döner, yenisi gider, yedek tüketilir
        rollback(&e.store, &m.folder, 10).unwrap();
        assert_eq!(files_in(&e, &m.folder, "mods"), ["mod-1.jar.disabled"]);
        assert_eq!(std::fs::read(e.store.path_of(&m.folder).join("mods/mod-1.jar.disabled")).unwrap(), b"v1");
        assert!(files_in(&e, &m.folder, BACKUP_DIR).is_empty());
        let meta = e.store.get(&m.folder).unwrap();
        assert_eq!((meta.content.len(), meta.content[0].version_id.as_str(), meta.update_history.len()), (1, "1", 0));
        assert!(rollback(&e.store, &m.folder, 10).is_err(), "geri alınacak kayıt kalmadı");
    }

    #[tokio::test]
    async fn group_follows_the_mod_through_updates_and_goes_with_it() {
        let srv = two_versions().serve().await;
        let e = Env::new();
        let m = e.inst("fabric");
        e.put(&m.folder, "mods/mod-1.jar", b"v1");
        e.put(&m.folder, "mods/elle.jar", b"x");
        track(&e, &m.folder, "10", "1", "mods/mod-1.jar", false);
        let group = |f: &str| list(&e.store, &m.folder).unwrap().into_iter().find(|i| i.file == f).unwrap().group;
        set_group(&e.store, &m.folder, Kind::Mod, &["mods/mod-1.jar".into(), "mods/elle.jar".into()], Some("Hız")).unwrap();
        upd(&e, &srv, &m.folder, 10, 2).await.unwrap();
        assert_eq!((group("mods/mod-2.jar").as_deref(), group("mods/elle.jar").as_deref()), (Some("Hız"), Some("Hız")));
        set_group(&e.store, &m.folder, Kind::Mod, &["mods/elle.jar".into()], None).unwrap();
        assert!(group("mods/elle.jar").is_none());
        remove(&e.store, &m.folder, Kind::Mod, "mods/mod-2.jar", crate::trash::Remove::Forever).unwrap();
        assert!(e.store.get(&m.folder).unwrap().content_groups.is_empty());
        assert!(set_group(&e.store, &m.folder, Kind::Mod, &["../x.jar".into()], Some("y")).is_err());
    }

    #[test]
    fn update_lock_is_kept_with_the_mod_and_goes_when_it_is_removed() {
        let e = Env::new();
        let m = e.inst("fabric");
        e.put(&m.folder, "mods/mod-1.jar", b"v1");
        track(&e, &m.folder, "10", "1", "mods/mod-1.jar", false);
        let held = || list(&e.store, &m.folder).unwrap()[0].held;
        assert!(!held());
        set_held(&e.store, &m.folder, 10, true).unwrap();
        set_held(&e.store, &m.folder, 10, true).unwrap();
        assert!(held() && e.store.get(&m.folder).unwrap().update_locks.len() == 1);
        set_held(&e.store, &m.folder, 10, false).unwrap();
        assert!(!held());
        set_held(&e.store, &m.folder, 10, true).unwrap();
        remove(&e.store, &m.folder, Kind::Mod, "mods/mod-1.jar", crate::trash::Remove::Forever).unwrap();
        assert!(e.store.get(&m.folder).unwrap().update_locks.is_empty());
    }

    #[tokio::test]
    async fn only_the_latest_update_per_project_is_kept() {
        let mut cf = two_versions();
        cf.file(10, 3, "mod-3.jar", b"v3", 1, "2027-01-01T00:00:00Z", "1.21.1", "Fabric", &[]);
        let srv = cf.serve().await;
        let e = Env::new();
        let m = e.inst("fabric");
        e.put(&m.folder, "mods/mod-1.jar", b"v1");
        track(&e, &m.folder, "10", "1", "mods/mod-1.jar", false);
        upd(&e, &srv, &m.folder, 10, 2).await.unwrap();
        upd(&e, &srv, &m.folder, 10, 3).await.unwrap();
        assert_eq!(e.store.get(&m.folder).unwrap().update_history.len(), 1);
        assert_eq!(files_in(&e, &m.folder, BACKUP_DIR).len(), 1, "önceki yedek silinir");
        rollback(&e.store, &m.folder, 10).unwrap();
        assert_eq!(files_in(&e, &m.folder, "mods"), ["mod-2.jar"], "yalnız son güncelleme geri alınır");
        // modu silmek kaydı ve yedeği de siler
        upd(&e, &srv, &m.folder, 10, 3).await.unwrap();
        remove(&e.store, &m.folder, Kind::Mod, "mods/mod-3.jar", FOREVER).unwrap();
        assert!(e.store.get(&m.folder).unwrap().update_history.is_empty() && files_in(&e, &m.folder, BACKUP_DIR).is_empty());
    }

    #[tokio::test]
    async fn failed_download_keeps_old_files_and_leaves_no_backup() {
        let mut cf = two_versions();
        cf.blobs.remove("/f/2/mod-2.jar"); // CDN 404
        let srv = cf.serve().await;
        let e = Env::new();
        let m = e.inst("fabric");
        e.put(&m.folder, "mods/mod-1.jar", b"v1");
        track(&e, &m.folder, "10", "1", "mods/mod-1.jar", false);
        assert!(upd(&e, &srv, &m.folder, 10, 2).await.is_err());
        assert_eq!(files_in(&e, &m.folder, "mods"), ["mod-1.jar"]);
        assert!(files_in(&e, &m.folder, BACKUP_DIR).is_empty(), "başarısız güncelleme yedeği siler");
        let meta = e.store.get(&m.folder).unwrap();
        assert_eq!((meta.content[0].version_id.as_str(), meta.update_history.len()), ("1", 0));
    }

    #[test]
    fn culprits_are_only_mods_the_user_can_turn_off() {
        use std::io::Write as _;
        let e = Env::new();
        let m = e.inst("fabric");
        for id in ["kotu", "paketten"] {
            let mut z = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
            z.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(format!(r#"{{"id":"{id}","name":"Mod {id}"}}"#).as_bytes()).unwrap();
            e.put(&m.folder, &format!("mods/{id}-1.jar"), &z.finish().unwrap().into_inner());
        }
        e.record(&m.folder, "mods/paketten-1.jar", "P", true);
        let got = culprits(&e.store, &m.folder, &["KOTU".into(), "paketten".into(), "yok".into()]);
        assert_eq!(got, [Culprit { id: "KOTU".into(), name: "Mod kotu".into(), file: "mods/kotu-1.jar".into() }]);
        set_enabled(&e.store, &m.folder, Kind::Mod, &got[0].file, false).unwrap();
        assert!(culprits(&e.store, &m.folder, &["kotu".into()]).is_empty(), "kapalı mod yeniden önerilmez");
    }

    #[tokio::test]
    async fn locked_or_untracked_content_is_not_updated_and_missing_backup_blocks_rollback() {
        let srv = two_versions().serve().await;
        let e = Env::new();
        let m = e.inst("fabric");
        e.put(&m.folder, "mods/mod-1.jar", b"v1");
        track(&e, &m.folder, "10", "1", "mods/mod-1.jar", true);
        assert!(upd(&e, &srv, &m.folder, 10, 2).await.is_err(), "paketten gelen");
        assert!(upd(&e, &srv, &m.folder, 99, 2).await.is_err(), "kayıtsız proje");
        assert_eq!(files_in(&e, &m.folder, "mods"), ["mod-1.jar"]);
        // yedeği silinmiş kayıt geri alınamaz ve kayıt temizlenir
        let m2 = e.inst("fabric");
        e.put(&m2.folder, "mods/mod-1.jar", b"v1");
        track(&e, &m2.folder, "10", "1", "mods/mod-1.jar", false);
        upd(&e, &srv, &m2.folder, 10, 2).await.unwrap();
        for f in files_in(&e, &m2.folder, BACKUP_DIR) {
            std::fs::remove_file(e.store.path_of(&m2.folder).join(BACKUP_DIR).join(f)).unwrap();
        }
        assert!(rollback(&e.store, &m2.folder, 10).is_err());
        assert!(e.store.get(&m2.folder).unwrap().update_history.is_empty());
        assert_eq!(files_in(&e, &m2.folder, "mods"), ["mod-2.jar"], "bozuk geri alma mevcut dosyaya dokunmaz");
    }

    // --- doğrulama ---

    fn sha1_hex(b: &[u8]) -> String {
        sha1(b)
    }

    async fn ver(e: &Env, srv: &Server, folder: &str, pack: Option<&crate::packs::SharedPack>) -> Result<VerifyReport> {
        let n = net(srv.port);
        let cancel = CancellationToken::new();
        let job = Job { cancel: &cancel, log: &|_, _| {} };
        let ctx = Ctx { net: &n, cdn: Some(format!("http://127.0.0.1:{}", srv.port)) };
        verify_in(&ctx, &e.store, folder, pack, &format!("http://127.0.0.1:{}/api", srv.port), &job).await
    }

    #[tokio::test]
    async fn verify_repairs_corrupt_and_missing_recorded_content_and_keeps_user_files() {
        let srv = two_versions().serve().await;
        let e = Env::new();
        let m = e.inst("fabric");
        // 1: bozuk, 2: eksik (kapalı olarak kayıtlı değil), kullanıcı dosyaları yerinde kalır
        e.put(&m.folder, "mods/mod-1.jar", b"BOZUK");
        e.put(&m.folder, "mods/benim.jar", b"kullanici");
        e.put(&m.folder, "config/x.toml", b"cfg");
        track(&e, &m.folder, "10", "1", "mods/mod-1.jar", false);
        track(&e, &m.folder, "10", "2", "mods/mod-2.jar", false);
        let r = ver(&e, &srv, &m.folder, None).await.unwrap();
        assert_eq!((r.checked, r.repaired.len(), r.failed.len(), r.manual.len()), (2, 2, 0, 0), "{r:?}");
        assert_eq!(std::fs::read(e.store.path_of(&m.folder).join("mods/mod-1.jar")).unwrap(), b"v1");
        assert_eq!(std::fs::read(e.store.path_of(&m.folder).join("mods/mod-2.jar")).unwrap(), b"v2");
        assert_eq!(std::fs::read(e.store.path_of(&m.folder).join("mods/benim.jar")).unwrap(), b"kullanici");
        assert_eq!(std::fs::read(e.store.path_of(&m.folder).join("config/x.toml")).unwrap(), b"cfg");
        // sağlam dosyalar bir daha indirilmez
        let hits = blob_hits(&srv);
        let r = ver(&e, &srv, &m.folder, None).await.unwrap();
        assert_eq!((r.checked, r.repaired.len()), (2, 0));
        assert_eq!(blob_hits(&srv), hits);
    }

    #[tokio::test]
    async fn verify_repairs_a_disabled_file_in_place_and_queues_closed_downloads() {
        let mut cf = two_versions();
        cf.project(20, 6);
        cf.file(20, 5, "kapali-dist.jar", b"k", 1, "2026-01-01T00:00:00Z", "1.21.1", "Fabric", &[]);
        let mut srv_cf = cf;
        // dağıtıma kapalı: indirme adresi yok
        srv_cf.files.iter_mut().find(|f| f["id"] == 5).unwrap()["downloadUrl"] = serde_json::Value::Null;
        let srv = srv_cf.serve().await;
        let e = Env::new();
        let m = e.inst("fabric");
        e.put(&m.folder, "mods/mod-1.jar.disabled", b"BOZUK");
        track(&e, &m.folder, "10", "1", "mods/mod-1.jar", false);
        track(&e, &m.folder, "20", "5", "mods/kapali-dist.jar", false);
        let r = ver(&e, &srv, &m.folder, None).await.unwrap();
        assert_eq!((r.repaired.len(), r.manual.len()), (1, 1), "{r:?}");
        assert_eq!(files_in(&e, &m.folder, "mods"), ["mod-1.jar.disabled"], "kapalı dosya kapalı kalarak onarılır");
        assert_eq!(std::fs::read(e.store.path_of(&m.folder).join("mods/mod-1.jar.disabled")).unwrap(), b"v1");
        assert_eq!(e.store.get(&m.folder).unwrap().pending_manual.len(), 1);
    }

    #[tokio::test]
    async fn verify_repairs_pack_files_from_the_mirror_and_reports_unrepairable() {
        let good = b"paket modu";
        let mut cf = Cf::default();
        cf.blobs.insert(format!("/api/packs/blob/{}", sha1_hex(good)), good.to_vec());
        let srv = cf.serve().await;
        let e = Env::new();
        let mut m = e.inst("fabric");
        m.shared_pack_id = Some("p1".into());
        e.store.save(&m).unwrap();
        e.put(&m.folder, "mods/paket.jar", b"BOZUK");
        e.put(&m.folder, "mods/benim.jar", b"kullanici");
        let pm = |file: &str, body: &[u8], mirrored: bool| crate::packs::PackMod {
            project_id: file.into(),
            title: file.into(),
            file: format!("mods/{file}"),
            url: "http://127.0.0.1:1/yok".into(),
            sha1: Some(sha1_hex(body)),
            size: body.len() as u64,
            mirrored,
            ..Default::default()
        };
        let pack = crate::packs::SharedPack { id: "p1".into(), mods: vec![pm("paket.jar", good, true), pm("yok.jar", b"baska", true)], ..Default::default() };
        let r = ver(&e, &srv, &m.folder, Some(&pack)).await.unwrap();
        assert_eq!((r.checked, r.repaired.as_slice()), (2, ["paket.jar".to_string()].as_slice()), "{r:?}");
        assert_eq!(r.failed.len(), 1, "sunucuda olmayan dosya onarılamaz ve bildirilir: {r:?}");
        assert_eq!(std::fs::read(e.store.path_of(&m.folder).join("mods/paket.jar")).unwrap(), good);
        assert_eq!(std::fs::read(e.store.path_of(&m.folder).join("mods/benim.jar")).unwrap(), b"kullanici");
    }

    #[tokio::test]
    async fn failed_dependency_after_main_mod_replaced_still_allows_rollback() {
        let mut cf = two_versions();
        cf.project(20, 6);
        cf.file(20, 5, "dep.jar", b"dep", 1, "2026-01-01T00:00:00Z", "1.21.1", "Fabric", &[]);
        cf.files.iter_mut().find(|f| f["id"] == 2).unwrap()["dependencies"] = serde_json::json!([{"modId": 20, "relationType": 3}]);
        cf.blobs.remove("/f/5/dep.jar");
        let srv = cf.serve().await;
        let e = Env::new();
        let m = e.inst("fabric");
        e.put(&m.folder, "mods/mod-1.jar", b"v1");
        track(&e, &m.folder, "10", "1", "mods/mod-1.jar", false);
        assert!(upd(&e, &srv, &m.folder, 10, 2).await.is_err());
        let meta = e.store.get(&m.folder).unwrap();
        assert_eq!((meta.content.iter().find(|c| c.project_id == "10").unwrap().version_id.as_str(), meta.update_history.len()), ("2", 1));
        rollback(&e.store, &m.folder, 10).unwrap();
        assert_eq!(std::fs::read(e.store.path_of(&m.folder).join("mods/mod-1.jar")).unwrap(), b"v1");
    }

    #[test]
    fn rollback_failing_midway_keeps_new_files_and_record() {
        let e = Env::new();
        let m = e.inst("fabric");
        e.put(&m.folder, "mods/yeni.jar", b"yeni");
        e.put(&m.folder, "mod-yedekleri/a", b"a");
        e.put(&m.folder, "mod-yedekleri/b", b"b");
        std::fs::create_dir_all(e.store.path_of(&m.folder).join("mods/b.jar")).unwrap(); // ikinci hedef bir klasör: kopya başarısız
        track(&e, &m.folder, "10", "2", "mods/yeni.jar", false);
        let mut meta = e.store.get(&m.folder).unwrap();
        meta.update_history.push(crate::instances::ModUpdateRecord {
            project_id: "10".into(),
            backups: vec![
                crate::instances::ModBackupFile { file: "mods/a.jar".into(), backup: "mod-yedekleri/a".into() },
                crate::instances::ModBackupFile { file: "mods/b.jar".into(), backup: "mod-yedekleri/b".into() },
            ],
            ..Default::default()
        });
        e.store.save(&meta).unwrap();
        assert!(rollback(&e.store, &m.folder, 10).is_err());
        assert!(e.has(&m.folder, "mods/yeni.jar") && !e.has(&m.folder, "mods/a.jar"), "yeni dosya yerinde, yarım geri yüklenen silinmiş");
        assert!(e.has(&m.folder, "mod-yedekleri/a") && e.has(&m.folder, "mod-yedekleri/b"));
        let meta = e.store.get(&m.folder).unwrap();
        assert_eq!((meta.update_history.len(), meta.content.len()), (1, 1));
    }
}
