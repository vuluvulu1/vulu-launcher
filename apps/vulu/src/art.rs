//! Paket görselleri (kapak, logo, simge): sunucudan iner, küçültülüp `cache/art/`'a PNG olarak yazılır; ana ekran
//! oradan okur. Çevrimdışıyken önbellektekiler gösterilir. Görsel alınamazsa kart baş harfle, sahne loş ışıkla kalır.
//!
//! Küçük görseller (mod simgeleri, paket kartları, CurseForge logoları) aynı klasörde `i-<anahtar özeti>.png` olarak
//! durur. Anahtar kaynağı söyler: `https://…` adres, `/…` sunucu API yolu, `jar:<yol>` yerel mod/kaynak paketi dosyasının
//! içindeki simge.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use vulu_core::instances::InstanceMeta;
use vulu_core::packs::SharedPack;

use crate::InstanceRow;

/// Bir instance'ın önbellekteki görselleri.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ArtPaths {
    pub cover: Option<PathBuf>,
    pub logo: Option<PathBuf>,
    pub icon: Option<PathBuf>,
    /// Kullanıcının seçtikleri (`look.rs`).
    pub own: Vec<Kind>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Cover,
    Logo,
    Icon,
}

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::Cover, Kind::Logo, Kind::Icon];

    fn name(self) -> &'static str {
        match self {
            // "hero": eski sürümün küçük kaydettiği `-cover` dosyaları yeniden insin
            Kind::Cover => "hero",
            Kind::Logo => "logo",
            Kind::Icon => "icon",
        }
    }

    /// Sunucudaki adı (API yolu).
    fn path(self) -> &'static str {
        if self == Kind::Cover { "cover" } else { self.name() }
    }

    /// Paket bilgisindeki bayrak (`hasCover` …).
    fn flag(self) -> &'static str {
        match self {
            Kind::Cover => "hasCover",
            Kind::Logo => "hasLogo",
            Kind::Icon => "hasIcon",
        }
    }

    /// Küçültme sınırı (genişlik, yükseklik): kapak bütün pencereyi doldurur (tam ekranda da net kalsın).
    fn bounds(self) -> (u32, u32) {
        match self {
            Kind::Cover => (1920, 1080),
            Kind::Logo => (600, 150),
            Kind::Icon => (96, 96),
        }
    }
}

/// İnecek bir görsel.
#[derive(Debug, Clone, PartialEq)]
pub struct Want {
    pub kind: Kind,
    /// API yolu (`/packs/<id>/cover?v=3`) ya da tam https adresi.
    pub source: String,
    pub file: PathBuf,
}

pub fn dir(data: &Path) -> PathBuf {
    data.join("cache").join("art")
}

/// Dosya adı için güvenli parça.
fn safe(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).take(64).collect()
}

/// FNV-1a: adresten kısa, kararlı dosya adı.
pub(crate) fn fnv(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

/// CurseForge modpack'inin proje numarası.
pub fn cf_project(meta: &InstanceMeta) -> Option<u32> {
    if meta.shared_pack_id.is_some() {
        return None;
    }
    meta.modpack_project_id.as_deref()?.strip_prefix("curseforge:")?.parse().ok()
}

/// CurseForge modpack'inin kapağı: proje sayfasındaki ilk yatay ekran görüntüsü.
pub fn cf_cover_file(dir: &Path, project: u32) -> PathBuf {
    dir.join(format!("c-{project}-hero.png"))
}

/// "Projenin uygun görüntüsü yok" işareti; bir hafta geçerli (sonradan eklenmiş olabilir).
pub fn cf_no_cover_file(dir: &Path, project: u32) -> PathBuf {
    dir.join(format!("c-{project}-hero.none"))
}

/// Kapağı aranacak CurseForge modpack'leri: önbellekte kapağı ya da taze "yok" işareti olmayanlar.
pub fn cf_covers_missing(list: &[InstanceMeta], dir: &Path) -> Vec<u32> {
    let fresh = |f: PathBuf| {
        let age = std::fs::metadata(f).and_then(|m| m.modified()).ok().and_then(|m| m.elapsed().ok());
        age.is_some_and(|a| a < std::time::Duration::from_secs(7 * 86_400))
    };
    let mut out: Vec<u32> = list.iter().filter(|m| !crate::menu_art::file(m, dir, Kind::Cover).is_file()).filter_map(cf_project).filter(|p| !cf_cover_file(dir, *p).is_file() && !fresh(cf_no_cover_file(dir, *p))).collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// Arka plan olabilecek resim: yatay ve pencereyi dolduracak kadar büyük.
pub fn fits_cover(img: &image::DynamicImage) -> bool {
    img.width() >= 800 && img.height() >= 400 && img.width() * 10 >= img.height() * 13
}

/// Bu instance için hangi görseller gerekli ve önbellekte nerede durur. `pack`: sunucudaki paket bilgisi (çevrimiçiyse).
pub fn wants(meta: &InstanceMeta, pack: Option<&SharedPack>, dir: &Path) -> Vec<Want> {
    if let Some(id) = meta.shared_pack_id.as_deref() {
        let Some(p) = pack else { return vec![] };
        return Kind::ALL
            .into_iter()
            .filter(|k| p.extra.get(k.flag()).and_then(|v| v.as_bool()) == Some(true))
            .map(|k| Want {
                kind: k,
                source: format!("/packs/{}/{}?v={}", escape(id), k.path(), p.revision),
                file: dir.join(format!("p-{}-{}-{}.png", safe(id), p.revision, k.name())),
            })
            .collect();
    }
    match meta.icon_url.as_deref() {
        Some(u) if u.starts_with("https://") => {
            vec![Want { kind: Kind::Icon, source: u.to_string(), file: dir.join(format!("u-{:016x}-icon.png", fnv(u))) }]
        }
        _ => vec![],
    }
}

pub(crate) fn escape(s: &str) -> String {
    s.bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect()
}

/// Önbellekte duranlar: paket görsellerinde en yüksek revizyon (çevrimdışı açılışta da görünsün diye).
pub fn cached(meta: &InstanceMeta, dir: &Path) -> ArtPaths {
    let mut out = ArtPaths::default();
    if let Some(id) = meta.shared_pack_id.as_deref() {
        let prefix = format!("p-{}-", safe(id));
        let Ok(rd) = std::fs::read_dir(dir) else { return out };
        let mut best: [Option<(u32, PathBuf)>; 3] = Default::default();
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let Some(rest) = name.strip_prefix(&prefix).and_then(|r| r.strip_suffix(".png")) else { continue };
            let Some((rev, kind)) = rest.split_once('-') else { continue };
            let Ok(rev) = rev.parse::<u32>() else { continue };
            if let Some(i) = Kind::ALL.iter().position(|k| k.name() == kind)
                && best[i].as_ref().is_none_or(|(r, _)| rev > *r)
            {
                best[i] = Some((rev, e.path()));
            }
        }
        let [c, l, i] = best;
        out.cover = c.map(|x| x.1);
        out.logo = l.map(|x| x.1);
        out.icon = i.map(|x| x.1);
    } else if let Some(u) = meta.icon_url.as_deref() {
        let f = dir.join(format!("u-{:016x}-icon.png", fnv(u)));
        out.icon = f.is_file().then_some(f);
    }
    if let Some(p) = cf_project(meta) {
        out.cover = Some(cf_cover_file(dir, p)).filter(|f| f.is_file());
    }
    // paketin kendi menü görseli ekran görüntüsünden önce gelir
    if meta.shared_pack_id.is_none() {
        let own = |k| Some(crate::menu_art::file(meta, dir, k)).filter(|f| f.is_file());
        out.cover = own(Kind::Cover).or(out.cover);
        out.logo = own(Kind::Logo).or(out.logo);
    }
    out
}

/// Aynı paketin eski revizyon dosyalarını siler (yeni revizyon indiğinde).
pub fn prune(dir: &Path, pack_id: &str, keep_rev: u32) {
    let prefix = format!("p-{}-", safe(pack_id));
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        // `p-<id>-<rev>-<tür>.png` tam olarak: başka bir paketin (`<id>-5` gibi) dosyası silinmesin
        if let Some(rest) = name.strip_prefix(&prefix).and_then(|r| r.strip_suffix(".png"))
            && let Some((rev, kind)) = rest.split_once('-')
            && (kind == "cover" || Kind::ALL.iter().any(|k| k.name() == kind))
            && rev.parse::<u32>().is_ok_and(|r| r != keep_rev || kind == "cover")
        {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Pakete özel çizilen manzaranın önbellek dosyası (çizim değişince sayı artar).
pub fn scenery_file(dir: &Path, key: &str) -> PathBuf {
    dir.join(format!("s1-{:016x}.jpg", fnv(key)))
}

/// Resmi JPEG olarak yazar (geçici dosya + yeniden adlandırma).
pub fn store_jpeg(img: &image::RgbImage, file: &Path) -> anyhow::Result<()> {
    if let Some(p) = file.parent() {
        std::fs::create_dir_all(p)?;
    }
    let tmp = file.with_extension(format!("tmp{}", std::process::id()));
    let mut out = std::io::BufWriter::new(std::fs::File::create(&tmp)?);
    img.write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 92))?;
    std::io::Write::flush(&mut out)?;
    drop(out);
    vulu_net::place::rename(&tmp, file)?;
    Ok(())
}

/// Resmi olmayan paketin küçük görseli: aynı manzaranın küçüğü (bir kez çizilir).
pub fn scenery_image(key: &str, w: u32, h: u32) -> slint::Image {
    let quantum = crate::orbital::on();
    let k = format!("{}:{w}x{h}:{key}", if quantum { "orb" } else { "scn" });
    if let Some(i) = ICONS.with(|m| m.borrow().get(&k).cloned().flatten()) {
        return i;
    }
    let p = if quantum { crate::orbital::paint(key, w, h) } else { crate::scenery::paint(key, w, h) };
    let img = slint::Image::from_rgb8(slint::SharedPixelBuffer::clone_from_slice(p.as_raw(), w, h));
    ICONS.with(|m| m.borrow_mut().insert(k, Some(img.clone())));
    img
}

/// Instance'ın kapak dosyası (arka plan için; bellekte tutulmaz).
pub fn cover_path(folder: &str) -> Option<PathBuf> {
    LOADED.with(|m| m.borrow().get(folder).and_then(|(p, _)| p.cover.clone()))
}

/// İndirilen baytları çözer (PNG/JPEG), sınıra sığacak kadar küçültür ve PNG olarak yazar.
pub fn store(bytes: &[u8], kind: Kind, file: &Path) -> anyhow::Result<()> {
    store_sized(bytes, kind.bounds(), file)
}

/// İstenen küçük görsel: anahtar ve küçültme sınırı.
#[derive(Debug, Clone, PartialEq)]
pub struct IconReq {
    pub key: String,
    pub bounds: (u32, u32),
}

impl IconReq {
    pub fn new(key: impl Into<String>, w: u32, h: u32) -> Self {
        IconReq { key: key.into(), bounds: (w, h) }
    }
}

/// Anahtarın önbellek dosyası.
pub fn icon_file(dir: &Path, key: &str) -> PathBuf {
    dir.join(format!("i-{:016x}.png", fnv(key)))
}

/// "Bu anahtarın görseli yok" işareti (simgesiz jar, çözülemeyen biçim): her açılışta yeniden denenmesin.
pub fn no_icon_file(dir: &Path, key: &str) -> PathBuf {
    dir.join(format!("i-{:016x}.none", fnv(key)))
}

/// `jar:` anahtarı: yerel dosyanın yolu ve boyutu (dosya değişince anahtar da değişir).
pub fn jar_key(path: &Path, size: u64) -> String {
    format!("jar:{}#{size}", path.display())
}

/// Yerel mod/kaynak paketi dosyasının içindeki simge: fabric/quilt `icon`, (neo)forge `logoFile`, yoksa `pack.png`.
/// Kapalı (`.disabled`) dosyaya da bakılır.
pub fn jar_icon(key: &str) -> Option<Vec<u8>> {
    use std::io::Read;
    let path = key.strip_prefix("jar:")?.rsplit_once('#')?.0;
    let path = Path::new(path);
    let file = std::fs::File::open(path).or_else(|_| std::fs::File::open(format!("{}.disabled", path.display()))).ok()?;
    let mut zip = zip::ZipArchive::new(file).ok()?;
    // zip'in bildirdiği boyuta güvenilmez: okunan bayt da sınırlanır
    fn read_capped(r: impl Read, cap: u64) -> Option<Vec<u8>> {
        let mut b = Vec::new();
        r.take(cap + 1).read_to_end(&mut b).ok()?;
        (b.len() as u64 <= cap).then_some(b)
    }
    let mut text = |name: &str| -> Option<String> {
        let e = zip.by_name(name).ok()?;
        String::from_utf8(read_capped(e, 256 * 1024)?).ok()
    };
    let mut names = Vec::new();
    for meta in ["fabric.mod.json", "quilt.mod.json"] {
        if let Some(j) = text(meta).and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()) {
            let icon = if meta == "quilt.mod.json" { &j["quilt_loader"]["metadata"]["icon"] } else { &j["icon"] };
            match icon {
                serde_json::Value::String(s) => names.push(s.clone()),
                // boyuta göre liste: en büyüğü
                serde_json::Value::Object(m) => {
                    if let Some((_, v)) = m.iter().max_by_key(|(k, _)| k.parse::<u32>().unwrap_or(0)) {
                        names.extend(v.as_str().map(str::to_string));
                    }
                }
                _ => {}
            }
        }
    }
    for meta in ["META-INF/neoforge.mods.toml", "META-INF/mods.toml"] {
        if let Some(t) = text(meta) {
            for line in t.lines() {
                let l = line.trim();
                if let Some(v) = l.strip_prefix("logoFile").map(str::trim).and_then(|v| v.strip_prefix('=')) {
                    names.push(v.trim().trim_matches('"').to_string());
                }
            }
        }
    }
    names.push("pack.png".into());
    for n in names {
        let n = n.trim_start_matches('/');
        if n.is_empty() || n.contains("..") {
            continue;
        }
        if let Some(b) = zip.by_name(n).ok().and_then(|e| read_capped(e, 4 * 1024 * 1024)) {
            return Some(b);
        }
    }
    None
}

/// Baytları çözer; bozuk ya da kötü niyetli bir dosya belleği şişirmesin diye boyut sınırlıdır.
pub fn decode(bytes: &[u8]) -> anyhow::Result<image::DynamicImage> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    Ok(reader.decode()?)
}

/// Sınıra sığacak kadar küçültür (büyütmez).
pub fn shrink(img: image::DynamicImage, (mw, mh): (u32, u32)) -> image::DynamicImage {
    if img.width() > mw || img.height() > mh { img.resize(mw, mh, image::imageops::FilterType::Triangle) } else { img }
}

/// Baytları çözer, sınıra sığdırır ve PNG olarak yazar.
pub fn store_sized(bytes: &[u8], bounds: (u32, u32), file: &Path) -> anyhow::Result<()> {
    store_png(&shrink(decode(bytes)?, bounds), file)
}

/// PNG olarak yazar (geçici dosya + yeniden adlandırma).
pub fn store_png(img: &image::DynamicImage, file: &Path) -> anyhow::Result<()> {
    if let Some(p) = file.parent() {
        std::fs::create_dir_all(p)?;
    }
    // eşzamanlı iki yazım aynı geçici dosyayı paylaşmasın
    static SEQ: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let tmp = file.with_extension(format!("tmp{}-{}", std::process::id(), SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    img.to_rgba8().save_with_format(&tmp, image::ImageFormat::Png)?;
    vulu_net::place::rename(&tmp, file)?;
    Ok(())
}

// ── arayüz tarafı (olay döngüsü iş parçacığı) ──

#[derive(Default, Clone)]
struct Loaded {
    logo: Option<slint::Image>,
    icon: Option<slint::Image>,
}

thread_local! {
    static LOADED: RefCell<HashMap<String, (ArtPaths, Loaded)>> = RefCell::new(HashMap::new());
    /// küçük görseller: anahtar → resim (okunamadıysa None, tekrar denenmez)
    static ICONS: RefCell<HashMap<String, Option<slint::Image>>> = RefCell::new(HashMap::new());
}

/// Önbelleğe inmiş küçük görselleri yükler; yeni bir şey geldiyse true.
pub fn set_icons(list: Vec<(String, PathBuf)>) -> bool {
    ICONS.with(|m| {
        let mut m = m.borrow_mut();
        let mut changed = false;
        for (k, p) in list {
            if m.get(&k).is_some_and(Option::is_some) {
                continue;
            }
            let img = slint::Image::load_from_path(&p).ok();
            changed |= img.is_some();
            m.insert(k, img);
        }
        changed
    })
}

/// Anahtarın resmi (henüz inmediyse yok).
pub fn icon(key: &str) -> Option<slint::Image> {
    if key.is_empty() {
        return None;
    }
    ICONS.with(|m| m.borrow().get(key).cloned().flatten())
}

/// Sunucunun ping cevabındaki simge (`data:image/png;base64,…`): bir kez çözülür, sonra hazır.
pub fn favicon(data: &str) -> Option<slint::Image> {
    use base64::Engine;
    let b64 = data.strip_prefix("data:image/png;base64,")?;
    let key = format!("fav:{:016x}", fnv(b64));
    if let Some(i) = ICONS.with(|m| m.borrow().get(&key).cloned()) {
        return i;
    }
    // satır sonlu base64 de olur; boyut başlıktan sınırlanır (çözmeden önce)
    let clean: String = b64.chars().filter(|c| !c.is_whitespace()).collect();
    let img = base64::engine::general_purpose::STANDARD
        .decode(clean)
        .ok()
        .and_then(|b| {
            let mut r = image::ImageReader::with_format(std::io::Cursor::new(b), image::ImageFormat::Png);
            let mut l = image::Limits::default();
            l.max_image_width = Some(256);
            l.max_image_height = Some(256);
            l.max_alloc = Some(4 * 1024 * 1024);
            r.limits(l);
            r.decode().ok()
        })
        .map(|i| {
            let i = i.to_rgba8();
            let buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(i.as_raw(), i.width(), i.height());
            slint::Image::from_rgba8(buf)
        });
    ICONS.with(|m| {
        let mut m = m.borrow_mut();
        // simgesini sık değiştiren sunucu haritayı şişirmesin
        if m.len() > 2000 {
            m.retain(|k, _| !k.starts_with("fav:"));
        }
        m.insert(key, img.clone());
    });
    img
}

/// Bağlı paketin simgesi (sunucu satırları için): o pakete bağlı ilk instance'ınki.
pub fn pack_icon_of(folders: &[String]) -> Option<slint::Image> {
    LOADED.with(|m| {
        let m = m.borrow();
        folders.iter().find_map(|f| m.get(f).and_then(|(_, l)| l.icon.clone()))
    })
}

fn load(p: &Option<PathBuf>) -> Option<slint::Image> {
    p.as_ref().and_then(|p| slint::Image::load_from_path(p).ok())
}

/// Instance'ın görsellerini yerleştirir; aynı dosyalar tekrar okunmaz.
/// Görselleri yükler; değiştiyse true (arayüz yeniden çizilir).
pub fn set(folder: &str, paths: ArtPaths) -> bool {
    LOADED.with(|m| {
        let mut m = m.borrow_mut();
        if m.get(folder).is_some_and(|(p, _)| *p == paths) || (paths == ArtPaths::default() && !m.contains_key(folder)) {
            return false;
        }
        let l = Loaded { logo: load(&paths.logo), icon: load(&paths.icon) };
        m.insert(folder.to_string(), (paths, l));
        true
    })
}

/// Karta görselleri koyar (yoksa boş kalır).
pub fn fill(folder: &str, row: &mut InstanceRow) {
    LOADED.with(|m| {
        if let Some((p, l)) = m.borrow().get(folder) {
            let own = |k| p.own.contains(&k);
            (row.own_cover, row.own_logo, row.own_icon) = (own(Kind::Cover), own(Kind::Logo), own(Kind::Icon));
            if let Some(i) = &l.logo {
                row.logo = i.clone();
                // sunucudan gelen kapakta ad resmin içinde de yazılıdır: logo yinelenmez, ad sade yazılır.
                // Paketin menüsünden alınan logonun arka planında yazı yoktur
                row.has_logo = p.cover.is_none() || own(Kind::Logo) || p.logo.as_deref().is_some_and(crate::menu_art::is_menu_art);
            }
            if let Some(i) = &l.icon {
                row.icon = i.clone();
                row.has_icon = true;
            }
        }
    });
    if !row.has_icon {
        row.icon = scenery_image(folder, 72, 72);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pack(flags: &[&str]) -> SharedPack {
        let mut p = SharedPack { id: "ab/c".into(), revision: 7, ..Default::default() };
        for f in flags {
            p.extra.insert((*f).into(), serde_json::Value::Bool(true));
        }
        p
    }

    #[test]
    fn pack_wants_follow_flags() {
        let meta = InstanceMeta { shared_pack_id: Some("ab/c".into()), ..Default::default() };
        let w = wants(&meta, Some(&pack(&["hasCover", "hasIcon"])), Path::new("/c"));
        assert_eq!(w.len(), 2);
        assert_eq!(w[0].source, "/packs/ab%2Fc/cover?v=7");
        assert_eq!(w[0].file, Path::new("/c/p-ab_c-7-hero.png"));
        assert_eq!(w[1].kind, Kind::Icon);
        // paket bilgisi yoksa (çevrimdışı) inecek bir şey yok
        assert!(wants(&meta, None, Path::new("/c")).is_empty());
    }

    #[test]
    fn modpack_icon_needs_https() {
        let mut meta = InstanceMeta { icon_url: Some("http://x/a.png".into()), ..Default::default() };
        assert!(wants(&meta, None, Path::new("/c")).is_empty());
        meta.icon_url = Some("https://media.forgecdn.net/a.png".into());
        let w = wants(&meta, None, Path::new("/c"));
        assert_eq!((w.len(), w[0].kind), (1, Kind::Icon));
    }

    #[test]
    fn curseforge_cover_comes_from_cache_until_missing_mark_expires() {
        let d = tempfile::tempdir().unwrap();
        let meta = InstanceMeta { modpack_project_id: Some("curseforge:7".into()), ..Default::default() };
        let list = [meta.clone(), meta.clone(), InstanceMeta::default()];
        assert_eq!(cf_covers_missing(&list, d.path()), [7]);
        assert!(cached(&meta, d.path()).cover.is_none());

        let none = cf_no_cover_file(d.path(), 7);
        std::fs::write(&none, b"").unwrap();
        assert!(cf_covers_missing(&list, d.path()).is_empty());
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(8 * 86_400);
        std::fs::File::options().write(true).open(&none).unwrap().set_modified(old).unwrap();
        assert_eq!(cf_covers_missing(&list, d.path()), [7], "bir hafta sonra yeniden bakılır");

        std::fs::write(cf_cover_file(d.path(), 7), b"").unwrap();
        assert!(cf_covers_missing(&list, d.path()).is_empty());
        assert_eq!(cached(&meta, d.path()).cover, Some(cf_cover_file(d.path(), 7)));
        // vulu paketinin görseli sunucudan
        assert_eq!(cf_project(&InstanceMeta { shared_pack_id: Some("x".into()), ..meta }), None);
    }

    #[test]
    fn cover_must_be_wide_and_large() {
        let ok = |w, h| fits_cover(&image::DynamicImage::new_rgb8(w, h));
        assert!(ok(1920, 1080) && ok(854, 480));
        assert!(!ok(400, 225) && !ok(1000, 1000) && !ok(600, 1200));
    }

    #[test]
    fn cached_picks_newest_revision_and_prune_keeps_it() {
        let d = tempfile::tempdir().unwrap();
        for n in ["p-x-3-hero.png", "p-x-12-hero.png", "p-x-12-cover.png", "p-x-12-logo.png", "p-y-20-hero.png", "p-x-9-icon.png"] {
            std::fs::write(d.path().join(n), b"").unwrap();
        }
        let meta = InstanceMeta { shared_pack_id: Some("x".into()), ..Default::default() };
        let c = cached(&meta, d.path());
        assert_eq!(c.cover.unwrap().file_name().unwrap(), "p-x-12-hero.png");
        assert_eq!(c.logo.unwrap().file_name().unwrap(), "p-x-12-logo.png");
        assert_eq!(c.icon.unwrap().file_name().unwrap(), "p-x-9-icon.png");
        prune(d.path(), "x", 12);
        let left: Vec<_> = std::fs::read_dir(d.path()).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        assert_eq!(left.len(), 3, "{left:?}");
        assert!(left.contains(&"p-y-20-hero.png".to_string()));
    }

    #[test]
    fn prune_leaves_packs_with_longer_ids_alone() {
        let d = tempfile::tempdir().unwrap();
        // "x-5" paketinin 3. revizyonu; "x" paketi temizlenirken silinmemeli
        for n in ["p-x-5-3-cover.png", "p-x-2-cover.png"] {
            std::fs::write(d.path().join(n), b"").unwrap();
        }
        prune(d.path(), "x", 7);
        let left: Vec<_> = std::fs::read_dir(d.path()).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        assert_eq!(left, ["p-x-5-3-cover.png"]);
    }

    #[test]
    fn jar_icon_follows_mod_metadata() {
        use std::io::Write;
        let d = tempfile::tempdir().unwrap();
        let jar = |name: &str, files: &[(&str, &[u8])]| {
            let p = d.path().join(name);
            let mut z = zip::ZipWriter::new(std::fs::File::create(&p).unwrap());
            for (n, b) in files {
                z.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
                z.write_all(b).unwrap();
            }
            z.finish().unwrap();
            p
        };
        let fabric = jar("a.jar", &[("fabric.mod.json", br#"{"icon":{"16":"s.png","128":"assets/a/big.png"}}"#), ("assets/a/big.png", b"BIG"), ("s.png", b"S")]);
        assert_eq!(jar_icon(&jar_key(&fabric, 1)).as_deref(), Some(&b"BIG"[..]));
        let forge = jar("b.jar", &[("META-INF/mods.toml", b"[[mods]]\nlogoFile = \"logo.png\"\n"), ("logo.png", b"L")]);
        assert_eq!(jar_icon(&jar_key(&forge, 1)).as_deref(), Some(&b"L"[..]));
        // kapalı dosya da okunur; kaynak paketi pack.png
        let rp = jar("c.zip.disabled", &[("pack.png", b"P")]);
        assert_eq!(jar_icon(&jar_key(&d.path().join("c.zip"), 1)).as_deref(), Some(&b"P"[..]));
        let none = jar("d.jar", &[("fabric.mod.json", br#"{"icon":"../x.png"}"#)]);
        assert_eq!(jar_icon(&jar_key(&none, 1)), None);
        let _ = rp;
    }

    #[test]
    fn store_shrinks_to_bounds() {
        let d = tempfile::tempdir().unwrap();
        let mut png = Vec::new();
        image::RgbaImage::from_pixel(400, 100, image::Rgba([10, 20, 30, 255]))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let f = d.path().join("a").join("i.png");
        store(&png, Kind::Icon, &f).unwrap();
        let back = image::open(&f).unwrap();
        assert_eq!((back.width(), back.height()), (96, 24));
        assert!(store(b"bozuk", Kind::Icon, &d.path().join("b.png")).is_err());
    }
}
