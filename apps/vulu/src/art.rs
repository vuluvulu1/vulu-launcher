//! Paket görselleri (kapak, logo, simge): sunucudan iner, küçültülüp `cache/art/`'a PNG olarak yazılır; ana ekran
//! oradan okur. Çevrimdışıyken önbellektekiler gösterilir. Görsel alınamazsa kart baş harfle, sahne loş ışıkla kalır.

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
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Cover,
    Logo,
    Icon,
}

impl Kind {
    const ALL: [Kind; 3] = [Kind::Cover, Kind::Logo, Kind::Icon];

    fn name(self) -> &'static str {
        match self {
            Kind::Cover => "cover",
            Kind::Logo => "logo",
            Kind::Icon => "icon",
        }
    }

    /// Paket bilgisindeki bayrak (`hasCover` …).
    fn flag(self) -> &'static str {
        match self {
            Kind::Cover => "hasCover",
            Kind::Logo => "hasLogo",
            Kind::Icon => "hasIcon",
        }
    }

    /// Küçültme sınırı (genişlik, yükseklik): sabit 880×540 pencerede gösterilen boyutun yaklaşık iki katı.
    fn bounds(self) -> (u32, u32) {
        match self {
            Kind::Cover => (1040, 880),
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
fn fnv(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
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
                source: format!("/packs/{}/{}?v={}", escape(id), k.name(), p.revision),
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

fn escape(s: &str) -> String {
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
            && Kind::ALL.iter().any(|k| k.name() == kind)
            && rev.parse::<u32>().is_ok_and(|r| r != keep_rev)
        {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// İndirilen baytları çözer (PNG/JPEG), sınıra sığacak kadar küçültür ve PNG olarak yazar.
pub fn store(bytes: &[u8], kind: Kind, file: &Path) -> anyhow::Result<()> {
    // bozuk ya da kötü niyetli bir dosya belleği şişirmesin
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    let img = reader.decode()?;
    let (mw, mh) = kind.bounds();
    let img = if img.width() > mw || img.height() > mh { img.resize(mw, mh, image::imageops::FilterType::Triangle) } else { img };
    if let Some(p) = file.parent() {
        std::fs::create_dir_all(p)?;
    }
    let tmp = file.with_extension("tmp");
    img.to_rgba8().save_with_format(&tmp, image::ImageFormat::Png)?;
    std::fs::rename(&tmp, file)?;
    Ok(())
}

// ── arayüz tarafı (olay döngüsü iş parçacığı) ──

#[derive(Default, Clone)]
struct Loaded {
    cover: Option<slint::Image>,
    logo: Option<slint::Image>,
    icon: Option<slint::Image>,
}

thread_local! {
    static LOADED: RefCell<HashMap<String, (ArtPaths, Loaded)>> = RefCell::new(HashMap::new());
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
        let l = Loaded { cover: load(&paths.cover), logo: load(&paths.logo), icon: load(&paths.icon) };
        m.insert(folder.to_string(), (paths, l));
        true
    })
}

/// Karta görselleri koyar (yoksa boş kalır).
pub fn fill(folder: &str, row: &mut InstanceRow) {
    LOADED.with(|m| {
        if let Some((_, l)) = m.borrow().get(folder) {
            if let Some(i) = &l.cover {
                row.cover = i.clone();
                row.has_cover = true;
            }
            if let Some(i) = &l.logo {
                row.logo = i.clone();
                row.has_logo = true;
            }
            if let Some(i) = &l.icon {
                row.icon = i.clone();
                row.has_icon = true;
            }
        }
    });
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
        assert_eq!(w[0].file, Path::new("/c/p-ab_c-7-cover.png"));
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
    fn cached_picks_newest_revision_and_prune_keeps_it() {
        let d = tempfile::tempdir().unwrap();
        for n in ["p-x-3-cover.png", "p-x-12-cover.png", "p-x-12-logo.png", "p-y-20-cover.png", "p-x-9-icon.png"] {
            std::fs::write(d.path().join(n), b"").unwrap();
        }
        let meta = InstanceMeta { shared_pack_id: Some("x".into()), ..Default::default() };
        let c = cached(&meta, d.path());
        assert_eq!(c.cover.unwrap().file_name().unwrap(), "p-x-12-cover.png");
        assert_eq!(c.logo.unwrap().file_name().unwrap(), "p-x-12-logo.png");
        assert_eq!(c.icon.unwrap().file_name().unwrap(), "p-x-9-icon.png");
        prune(d.path(), "x", 12);
        let left: Vec<_> = std::fs::read_dir(d.path()).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        assert_eq!(left.len(), 3, "{left:?}");
        assert!(left.contains(&"p-y-20-cover.png".to_string()));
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
