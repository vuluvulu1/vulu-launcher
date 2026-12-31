//! Kullanıcının pakete seçtiği görseller: simge, arka plan ve logo. Eski launcher'ın düzeninde durur
//! (`icons|logos|backgrounds/inst_<klasör>.…`), böylece oradan taşınanlar da görünür. Yeni seçilen resim küçültülüp zaman
//! damgalı adla yazılır: ad değiştiği için ekrandaki eskisi hemen yenilenir. vulu paketlerinin görselleri sunucudan gelir.

use std::path::{Path, PathBuf};

use vulu_core::instances::InstanceMeta;

use crate::art::{self, ArtPaths, Kind};
use crate::messages::{Msg, t};

/// Seçilen dosyanın en büyük boyu.
const MAX_BYTES: u64 = 25 * 1024 * 1024;
/// Seçilebilen ve okunabilen biçimler.
pub const TYPES: [&str; 4] = ["png", "jpg", "jpeg", "webp"];

fn dir(data: &Path, kind: Kind) -> PathBuf {
    data.join(match kind {
        Kind::Cover => "backgrounds",
        Kind::Logo => "logos",
        Kind::Icon => "icons",
    })
}

/// Eski launcher'ın kimliği `inst:<klasör>`; harf, rakam, `-` ve `_` dışındakiler `_` olur.
fn key(folder: &str) -> String {
    let safe: String = folder.chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
    format!("inst_{safe}")
}

/// Paketin bu türdeki dosyaları: (damga, yol). Damgasız olan eski launcher'ındır (0).
fn files(data: &Path, folder: &str, kind: Kind) -> Vec<(u64, PathBuf)> {
    let key = key(folder);
    let Ok(rd) = std::fs::read_dir(dir(data, kind)) else { return vec![] };
    rd.flatten()
        .filter_map(|e| {
            let name = e.file_name().to_str()?.to_string();
            let rest = name.strip_prefix(&key)?.strip_prefix('.')?;
            let (stamp, ext) = rest.rsplit_once('.').map_or((0, rest), |(s, x)| (s.parse().unwrap_or(0), x));
            TYPES.iter().any(|t| t.eq_ignore_ascii_case(ext)).then(|| (stamp, e.path()))
        })
        .collect()
}

/// Kullanıcının seçtiği resim.
pub fn own(data: &Path, folder: &str, kind: Kind) -> Option<PathBuf> {
    files(data, folder, kind).into_iter().max().map(|(_, p)| p)
}

/// Ekranda gösterilecek görseller: önbellektekiler, kendi paketlerinde üstüne kullanıcının seçtikleri.
pub fn paths(meta: &InstanceMeta, data: &Path) -> ArtPaths {
    let mut out = art::cached(meta, &art::dir(data));
    if meta.shared_pack_id.is_none() {
        for (kind, slot) in [(Kind::Cover, &mut out.cover), (Kind::Logo, &mut out.logo), (Kind::Icon, &mut out.icon)] {
            if let Some(p) = own(data, &meta.folder, kind) {
                *slot = Some(p);
                out.own.push(kind);
            }
        }
    }
    out
}

/// Seçilen resmi küçültüp paketin yapar; eskisi silinir.
pub fn set(data: &Path, folder: &str, kind: Kind, from: &Path) -> Result<(), String> {
    let bad = || t(Msg::LookUnreadable).to_string();
    let size = std::fs::metadata(from).map_err(|_| bad())?.len();
    if size > MAX_BYTES {
        return Err(t(Msg::LookTooBig).into());
    }
    set_bytes(data, folder, kind, &std::fs::read(from).map_err(|_| bad())?)
}

/// `set`, resim dosyasının içeriğiyle (içe aktarılan paketin simgesi).
pub fn set_bytes(data: &Path, folder: &str, kind: Kind, bytes: &[u8]) -> Result<(), String> {
    let img = art::decode(bytes).map_err(|_| t(Msg::LookUnreadable).to_string())?;
    if kind == Kind::Cover && (img.width() < 320 || img.height() < 180) {
        return Err(t(Msg::LookTooSmall).into());
    }
    let (w, h) = match kind {
        Kind::Cover => (2560, 1440),
        Kind::Logo => (600, 150),
        // masaüstü kısayolu da bunu kullanır
        Kind::Icon => (256, 256),
    };
    let old = files(data, folder, kind);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
    let stamp = old.iter().map(|(s, _)| s + 1).max().unwrap_or(0).max(now);
    let img = art::shrink(img, (w, h));
    let file = dir(data, kind).join(format!("{}.{stamp}.{}", key(folder), if kind == Kind::Cover { "jpg" } else { "png" }));
    if kind == Kind::Cover { art::store_jpeg(&img.to_rgb8(), &file) } else { art::store_png(&img, &file) }.map_err(|e| e.to_string())?;
    for (_, p) in old {
        let _ = std::fs::remove_file(p);
    }
    Ok(())
}

/// Seçilen resmi kaldırır; paket kendi görseline döner.
pub fn clear(data: &Path, folder: &str, kind: Kind) {
    for (_, p) in files(data, folder, kind) {
        if let Err(e) = std::fs::remove_file(&p) {
            tracing::warn!("görsel silinemedi ({}): {e}", p.display());
        }
    }
}

/// Silinen paketin görselleri.
pub fn clear_all(data: &Path, folder: &str) {
    Kind::ALL.into_iter().for_each(|k| clear(data, folder, k));
}

/// Kopyalanan paketin görselleri kopyaya da geçer.
pub fn copy(data: &Path, from: &str, to: &str) {
    for kind in Kind::ALL {
        let Some(p) = own(data, from, kind) else { continue };
        let Some(rest) = p.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_prefix(&key(from))) else { continue };
        let _ = std::fs::copy(&p, dir(data, kind).join(format!("{}{rest}", key(to))));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(d: &Path, w: u32, h: u32) -> PathBuf {
        let p = d.join(format!("resim-{w}x{h}.png"));
        image::RgbaImage::from_pixel(w, h, image::Rgba([10, 20, 30, 255])).save(&p).unwrap();
        p
    }

    #[test]
    fn chosen_images_replace_carried_over_ones_and_can_be_removed() {
        let d = tempfile::tempdir().unwrap();
        let data = d.path();
        // eski launcher'dan taşınan
        std::fs::create_dir_all(data.join("icons")).unwrap();
        std::fs::write(data.join("icons/inst_a.webp"), b"x").unwrap();
        std::fs::write(data.join("icons/inst_a-2.png"), b"x").unwrap();
        let mut meta = InstanceMeta { folder: "a".into(), ..Default::default() };
        assert_eq!(paths(&meta, data).icon.unwrap(), data.join("icons/inst_a.webp"));

        set(data, "a", Kind::Icon, &picture(data, 512, 256)).unwrap();
        let first = own(data, "a", Kind::Icon).unwrap();
        assert_eq!(image::image_dimensions(&first).unwrap(), (256, 128));
        set(data, "a", Kind::Icon, &picture(data, 64, 64)).unwrap();
        let second = own(data, "a", Kind::Icon).unwrap();
        assert_ne!(first, second, "ad değişmezse ekrandaki eskisi kalır");
        assert_eq!(files(data, "a", Kind::Icon).len(), 1, "eskiler silinir");
        assert_eq!(paths(&meta, data).own, [Kind::Icon]);

        copy(data, "a", "b");
        clear_all(data, "a");
        assert!(own(data, "a", Kind::Icon).is_none() && own(data, "b", Kind::Icon).is_some());
        assert!(data.join("icons/inst_a-2.png").is_file(), "başka paketinkine dokunulmaz");

        meta.folder = "b".into();
        meta.shared_pack_id = Some("p".into());
        assert_eq!(paths(&meta, data), ArtPaths::default(), "vulu paketinin görselleri sunucudan");
    }

    #[test]
    fn unusable_pictures_are_refused() {
        let d = tempfile::tempdir().unwrap();
        let bad = d.path().join("x.png");
        std::fs::write(&bad, b"bozuk").unwrap();
        assert!(set(d.path(), "a", Kind::Logo, &bad).is_err());
        assert!(set(d.path(), "a", Kind::Cover, &picture(d.path(), 200, 100)).is_err());
        assert!(own(d.path(), "a", Kind::Cover).is_none());
        set(d.path(), "a", Kind::Cover, &picture(d.path(), 400, 200)).unwrap();
        assert_eq!(own(d.path(), "a", Kind::Cover).unwrap().extension().unwrap(), "jpg");
    }
}
