//! Modpack'in kendi görselleri: oyun içi ana menüsünün arka planı ve logosu. Yapımcılar bunları FancyMenu ya da
//! (eski sürümlerde) CustomMainMenu ayarlarına koyar. Bulunan resim küçültülüp `cache/art/m-…png` olarak saklanır.

use std::path::{Component, Path, PathBuf};
use std::time::UNIX_EPOCH;

use vulu_core::instances::InstanceMeta;

use crate::art::{self, Kind};

/// Pakette adı geçen resimler, denenecek sırayla.
#[derive(Debug, Default, PartialEq)]
struct Found {
    cover: Vec<PathBuf>,
    logo: Vec<PathBuf>,
}

/// Paket klasörünün içinde kalan, var olan resim.
fn inside(dir: &Path, rel: &str) -> Option<PathBuf> {
    let rel = Path::new(rel.trim_start_matches(['/', '\\']));
    let ext = rel.extension()?.to_str()?;
    let safe = rel.components().all(|c| matches!(c, Component::Normal(_)));
    let p = dir.join(rel);
    (safe && crate::look::TYPES.iter().any(|t| t.eq_ignore_ascii_case(ext)) && p.is_file()).then_some(p)
}

/// FancyMenu 3: `ad {` … `}` blokları, içinde `anahtar = değer`.
fn fancymenu(dir: &Path, out: &mut Found) {
    let Ok(rd) = std::fs::read_dir(dir.join("config/fancymenu/customization")) else { return };
    let mut files: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "txt")).collect();
    files.sort();
    for f in files {
        let Ok(text) = std::fs::read_to_string(f) else { continue };
        let mut blocks: Vec<(String, Vec<(&str, &str)>)> = vec![];
        for line in text.lines().map(str::trim) {
            if let Some(name) = line.strip_suffix('{') {
                blocks.push((name.trim().to_string(), vec![]));
            } else if let (Some((k, v)), Some(b)) = (line.split_once(" = "), blocks.last_mut()) {
                b.1.push((k, v));
            }
        }
        let is = |b: &[(&str, &str)], k: &str, v: &str| b.iter().any(|x| *x == (k, v));
        let title = |b: &(String, Vec<(&str, &str)>)| b.0 == "layout-meta" && is(&b.1, "identifier", "title_screen") && is(&b.1, "is_enabled", "true");
        if !blocks.iter().any(title) {
            continue;
        }
        let local = |b: &[(&str, &str)], k: &str| {
            let v = b.iter().find(|x| x.0 == k)?.1;
            inside(dir, v.strip_prefix("[source:local]")?)
        };
        for (name, b) in &blocks {
            if name == "menu_background" && is(b, "background_type", "image") && is(b, "show_background", "true") {
                out.cover.extend(local(b, "image_path"));
            } else if let Some(p) = local(b, "source") {
                let stem = p.file_stem().unwrap_or_default().to_string_lossy().to_lowercase();
                if ["logo", "title", "header"].iter().any(|w| stem.contains(w)) {
                    out.logo.push(p);
                }
            }
        }
    }
}

/// CustomMainMenu: `mainmenu:textures/bg.png` biçiminde kaynaklar; dosyaları kaynak yükleyen modların klasöründe durur.
fn custom_main_menu(dir: &Path, out: &mut Found) {
    let Ok(text) = std::fs::read_to_string(dir.join("config/CustomMainMenu/mainmenu.json")) else { return };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(text.trim_start_matches('\u{feff}')) else { return };
    let find = |res: Option<&serde_json::Value>| {
        let (ns, path) = res?.as_str()?.split_once(':')?;
        ["config/txloader/forceload", "config/txloader/load", "resources", "kubejs/assets"].iter().find_map(|r| inside(dir, &format!("{r}/{ns}/{path}")))
    };
    out.cover.extend(find(v.pointer("/other/background/image")));
    // ilk birkaçı yeter
    let slides = v.pointer("/other/background/slideshow/images").and_then(|i| i.as_array());
    out.cover.extend(slides.into_iter().flatten().take(4).filter_map(|i| find(Some(i))));
    for (name, i) in v.get("images").and_then(|i| i.as_object()).into_iter().flatten() {
        if ["logo", "title"].iter().any(|w| name.to_lowercase().contains(w)) {
            out.logo.extend(find(i.get("image")));
        }
    }
}

/// Önbellek dosyası. Kuruluş zamanı da anahtarda: aynı adla kurulan başka paket eskisinin resmini almaz.
pub fn file(meta: &InstanceMeta, art_dir: &Path, kind: Kind) -> PathBuf {
    let kind = if kind == Kind::Cover { "hero" } else { "logo" };
    art_dir.join(format!("m-{:016x}-{kind}.png", art::fnv(&format!("{}\n{}", meta.folder, meta.created_at))))
}

/// Bu görsel paketin kendi menüsünden mi alındı.
pub fn is_menu_art(p: &Path) -> bool {
    p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("m-"))
}

/// Resimlerin yolu, boyutu ve tarihi: paket güncellenince değişir.
fn signature(files: &[PathBuf]) -> String {
    let one = |p: &PathBuf| {
        let md = std::fs::metadata(p).ok();
        let time = md.as_ref().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
        format!("{}|{}|{time}\n", p.display(), md.map_or(0, |m| m.len()))
    };
    files.iter().map(one).collect()
}

/// Paketin menü görsellerini önbelleğe alır; bir şey değiştiyse `true`. Diskte çalışır: arka planda çağrılır.
pub fn refresh(meta: &InstanceMeta, dir: &Path, art_dir: &Path) -> bool {
    // vulu paketlerinin görselleri sunucudan gelir
    if meta.shared_pack_id.is_some() {
        return false;
    }
    let mut found = Found::default();
    fancymenu(dir, &mut found);
    custom_main_menu(dir, &mut found);
    let mut changed = false;
    for (kind, files) in [(Kind::Cover, found.cover), (Kind::Logo, found.logo)] {
        let out = file(meta, art_dir, kind);
        let mark = out.with_extension("src");
        if files.is_empty() {
            changed |= std::fs::remove_file(&out).is_ok();
            let _ = std::fs::remove_file(&mark);
            continue;
        }
        let sign = signature(&files);
        if std::fs::read_to_string(&mark).is_ok_and(|s| s == sign) {
            continue;
        }
        let fits = |i: &image::DynamicImage| match kind {
            Kind::Cover => art::fits_cover(i),
            // yatay bir yazı; düğme ya da simge değil
            _ => i.height() >= 48 && i.width() * 2 >= i.height() * 3,
        };
        let made = files.iter().any(|p| {
            let Ok(bytes) = std::fs::read(p) else { return false };
            art::decode(&bytes).is_ok_and(|i| fits(&i)) && art::store(&bytes, kind, &out).is_ok()
        });
        if !made {
            let _ = std::fs::remove_file(&out);
        }
        let _ = std::fs::create_dir_all(art_dir);
        let _ = std::fs::write(&mark, sign);
        changed = true;
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(p: PathBuf, w: u32, h: u32) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        image::RgbImage::new(w, h).save(p).unwrap();
    }

    fn write(p: PathBuf, s: &str) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, s).unwrap();
    }

    const LAYOUT: &str = "type = fancymenu_layout\n\nlayout-meta {\n  identifier = title_screen\n  is_enabled = true\n}\n
menu_background {\n  background_type = image\n  show_background = true\n  image_path = [source:local]/config/fancymenu/assets/menu.png\n}\n
element {\n  source = [source:local]/config/fancymenu/assets/pack_header.png\n}\nelement {\n  source = [source:local]/config/fancymenu/assets/button.png\n}\n";

    #[test]
    fn fancymenu_title_screen_gives_cover_and_logo() {
        let d = tempfile::tempdir().unwrap();
        let (pack, art) = (d.path().join("p"), d.path().join("art"));
        let assets = pack.join("config/fancymenu/assets");
        picture(assets.join("menu.png"), 2048, 1080);
        picture(assets.join("pack_header.png"), 900, 200);
        picture(assets.join("button.png"), 900, 200);
        let layout = pack.join("config/fancymenu/customization/a.txt");
        write(layout.clone(), LAYOUT);
        let meta = InstanceMeta { folder: "p".into(), ..Default::default() };
        assert!(refresh(&meta, &pack, &art));
        assert_eq!(image::image_dimensions(file(&meta, &art, Kind::Cover)).unwrap(), (1920, 1013));
        assert_eq!(image::image_dimensions(file(&meta, &art, Kind::Logo)).unwrap(), (600, 133));
        assert!(!refresh(&meta, &pack, &art), "değişmediyse yeniden üretilmez");

        // menü kapatılınca paketin görseli de kalkar
        write(layout, &LAYOUT.replace("is_enabled = true", "is_enabled = false"));
        assert!(refresh(&meta, &pack, &art));
        assert!(!file(&meta, &art, Kind::Cover).exists() && !file(&meta, &art, Kind::Logo).exists());
    }

    #[test]
    fn custom_main_menu_uses_first_fitting_slide() {
        let d = tempfile::tempdir().unwrap();
        let (pack, art) = (d.path().join("p"), d.path().join("art"));
        let res = pack.join("config/txloader/forceload/m/t");
        picture(res.join("small.png"), 100, 60);
        picture(res.join("big.png"), 1000, 600);
        picture(res.join("title.png"), 239, 100);
        write(
            pack.join("config/CustomMainMenu/mainmenu.json"),
            r#"{"images":{"title":{"image":"m:t/title.png"}},"other":{"background":{"image":"","slideshow":{"images":["m:t/yok.png","m:t/small.png","m:t/big.png"]}}}}"#,
        );
        let meta = InstanceMeta { folder: "p".into(), ..Default::default() };
        assert!(refresh(&meta, &pack, &art));
        assert_eq!(image::image_dimensions(file(&meta, &art, Kind::Cover)).unwrap(), (1000, 600));
        assert_eq!(image::image_dimensions(file(&meta, &art, Kind::Logo)).unwrap(), (239, 100));
    }

    #[test]
    fn paths_stay_inside_the_pack() {
        let d = tempfile::tempdir().unwrap();
        picture(d.path().join("x.png"), 10, 10);
        let pack = d.path().join("p");
        std::fs::create_dir_all(&pack).unwrap();
        assert!(inside(&pack, "/../x.png").is_none());
        assert!(inside(d.path(), "/x.png").is_some());
    }
}
