//! Pencerenin arka plan resmi: seçili paketin kapağı, yoksa oyundan son ekran görüntüsü, o da yoksa pakete özel çizilen
//! manzara (`scenery`). Resim pencerenin gerçek piksel boyutuna burada küçültülür; yazıların okunacağı yerler (sol sütun,
//! alt şerit, sol alt) de burada karartılır. Çizici her karede tek düz resim basar: ölçekleme ve saydam katman yok.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use image::RgbImage;
use image::imageops::{self, FilterType};
use slint::{ComponentHandle as _, Rgb8Pixel, SharedPixelBuffer};

use crate::MainWindow;

/// home.slint'teki ölçüler (mantıksal piksel).
const SIDE: f32 = 220.0;
const BAR: f32 = 50.0;

/// Neyin arka planı.
#[derive(Clone, Debug, PartialEq)]
pub enum Scene {
    /// Giriş ve bağlanma ekranı.
    Door,
    Pack { folder: String, cover: Option<PathBuf> },
}

/// Giriş ekranındaki manzaranın adı.
pub const DOOR: &str = "vulu-giris-1";

impl Scene {
    /// Çizilen manzaranın türetildiği ad.
    pub fn key(&self) -> &str {
        match self {
            Scene::Door => DOOR,
            Scene::Pack { folder, .. } => folder,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Key {
    scene: Scene,
    quantum: bool,
    size: (u32, u32),
}

thread_local! {
    static LAST: RefCell<Option<Key>> = const { RefCell::new(None) };
    /// Ekrandaki resmin sahnesi.
    static SHOWN: std::cell::Cell<Option<Scene>> = const { std::cell::Cell::new(None) };
}
/// En son istek; geç kalan iş sonucunu bırakır.
static SEQ: AtomicU64 = AtomicU64::new(0);

/// Sahne ya da pencere boyutu değiştiyse resmi arka planda hazırlatır; hazır olunca eskisinin üstünde belirir.
pub fn sync(ui: &MainWindow, scene: Scene, art_dir: PathBuf, instances: PathBuf) {
    let px = ui.window().size();
    // pencere daha gösterilmediyse ya da simge durumundaysa: görünce yeniden istenir
    if px.width < 200 || px.height < 200 {
        return;
    }
    let key = Key { scene, quantum: crate::light::on(), size: (px.width, px.height) };
    let same_scene = LAST.with(|l| {
        let mut l = l.borrow_mut();
        if l.as_ref() == Some(&key) {
            return None;
        }
        let same = l.as_ref().is_some_and(|k| k.scene == key.scene && k.quantum == key.quantum);
        *l = Some(key.clone());
        Some(same)
    });
    let Some(same_scene) = same_scene else { return };
    let seq = SEQ.fetch_add(1, Ordering::AcqRel) + 1;
    let (weak, scale) = (ui.as_weak(), ui.window().scale_factor());
    let run = move || {
        // boyut sürüklenirken her ara boyut için çalışmasın
        if same_scene {
            std::thread::sleep(Duration::from_millis(50));
        }
        if SEQ.load(Ordering::Acquire) != seq {
            return;
        }
        let t = std::time::Instant::now();
        let Some(img) = source(&key.scene, &art_dir, &instances, key.quantum) else { return };
        let out = compose(&img, key.size, scale, key.scene == Scene::Door, key.quantum);
        drop(img);
        tracing::debug!(ms = t.elapsed().as_millis() as u64, "arka plan hazır");
        if SEQ.load(Ordering::Acquire) != seq {
            return;
        }
        let (w, h) = out.dimensions();
        let buf = SharedPixelBuffer::<Rgb8Pixel>::clone_from_slice(out.as_raw(), w, h);
        let _ = weak.upgrade_in_event_loop(move |ui| {
            if SEQ.load(Ordering::Acquire) != seq {
                return;
            }
            // önceki belirme sürüyorsa ekranda o an görünen karışımdan başlanır: hızlı geçişte sıçrama olmaz
            let old = showing(&ui.get_backdrop_old(), ui.get_backdrop(), ui.get_bg_fade());
            ui.set_backdrop(slint::Image::from_rgb8(buf));
            SHOWN.set(Some(key.scene));
            crate::fx::trigger::screen_changed(&ui);
            // efekt oynuyorken resim altta hemen değişir
            if !same_scene && !crate::fx::trigger::busy() {
                ui.set_backdrop_old(old);
                ui.set_backdrop_tick(ui.get_backdrop_tick().wrapping_add(1));
                // belirme bitince eski resmin belleği bırakılır
                let weak = ui.as_weak();
                slint::Timer::single_shot(Duration::from_millis(700), move || {
                    if SEQ.load(Ordering::Acquire) == seq
                        && let Some(ui) = weak.upgrade()
                    {
                        ui.set_backdrop_old(slint::Image::default());
                    }
                });
            }
        });
    };
    if let Err(e) = std::thread::Builder::new().name("arka-plan".into()).spawn(run) {
        tracing::warn!("arka plan hazırlanamadı: {e}");
    }
}

/// Belirme `k` oranındayken ekranda görünen resim: `old` üstüne `new`.
fn showing(old: &slint::Image, new: slint::Image, k: f32) -> slint::Image {
    if k >= 1.0 {
        return new;
    }
    let (Some(a), Some(b)) = (old.to_rgb8(), new.to_rgb8()) else { return new };
    if (a.width(), a.height()) != (b.width(), b.height()) {
        return new;
    }
    let k = (k.max(0.0) * 256.0) as u32;
    let mix = |a: u8, b: u8| ((a as u32 * (256 - k) + b as u32 * k) >> 8) as u8;
    let mut out = b;
    for (o, a) in out.make_mut_slice().iter_mut().zip(a.as_slice()) {
        *o = Rgb8Pixel { r: mix(a.r, o.r), g: mix(a.g, o.g), b: mix(a.b, o.b) };
    }
    slint::Image::from_rgb8(out)
}

/// Sınırlı çözücü: bozuk ya da dev bir dosya belleği şişirmesin.
pub(crate) fn open(path: &Path) -> Option<RgbImage> {
    let mut r = image::ImageReader::open(path).ok()?.with_guessed_format().ok()?;
    let mut l = image::Limits::default();
    l.max_image_width = Some(8192);
    l.max_image_height = Some(8192);
    l.max_alloc = Some(256 * 1024 * 1024);
    r.limits(l);
    let img = r.decode().ok()?;
    (img.width() >= 320 && img.height() >= 180).then(|| img.to_rgb8())
}

/// Instance'ın en yeni ekran görüntüsü.
fn newest_shot(dir: &Path) -> Option<PathBuf> {
    std::fs::read_dir(dir.join("screenshots"))
        .ok()?
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("png")))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .max_by_key(|(t, _)| *t)
        .map(|(_, p)| p)
}

/// Paketin kendi resmi: kapağı, yoksa oyundan son ekran görüntüsü.
pub fn own_picture(scene: &Scene, instances: &Path) -> Option<RgbImage> {
    let Scene::Pack { folder, cover } = scene else { return None };
    cover.as_deref().and_then(open).or_else(|| open(&newest_shot(&instances.join(folder))?))
}

fn source(scene: &Scene, art: &Path, instances: &Path, quantum: bool) -> Option<RgbImage> {
    if let Some(img) = own_picture(scene, instances) {
        return Some(img);
    }
    let key = scene.key();
    // ışık çabuk çizilir: diskte yer tutmaz
    if quantum {
        return Some(crate::light::paint(key, 1600, 900));
    }
    let file = crate::art::scenery_file(art, key);
    if let Some(img) = open(&file) {
        return Some(img);
    }
    let img = crate::scenery::paint(key, 1600, 900);
    if let Err(e) = crate::art::store_jpeg(&img, &file) {
        tracing::debug!("manzara yazılamadı: {e}");
    }
    Some(img)
}

fn smooth(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Kaynağın `w`×`h` oranındaki orta parçası.
fn cover(src: &RgbImage, (w, h): (u32, u32)) -> RgbImage {
    let (sw, sh) = src.dimensions();
    let k = (sw as f32 / w as f32).min(sh as f32 / h as f32);
    let (cw, ch) = (((w as f32 * k) as u32).clamp(1, sw), ((h as f32 * k) as u32).clamp(1, sh));
    imageops::crop_imm(src, (sw - cw) / 2, (sh - ch) / 2, cw, ch).to_image()
}

/// Kaynağın `size`ı dolduran, ortadan kırpılmış hâli.
pub fn fit(src: &RgbImage, size: (u32, u32)) -> RgbImage {
    imageops::resize(&cover(src, size), size.0, size.1, FilterType::Triangle)
}

/// vulu temasında sahnenin arka planı, ekrandaki karartmalarıyla (`sync` ile aynı resim).
pub fn picture(scene: &Scene, (art, instances): &(PathBuf, PathBuf), size: (u32, u32), scale: f32) -> Option<RgbImage> {
    Some(compose(&source(scene, art, instances, false)?, size, scale, *scene == Scene::Door, false))
}

/// Ekrandaki arka plan istenen sahnenin: hazırlanmakta olan başka bir resim yok.
pub fn settled(pack: bool) -> bool {
    let shown = SHOWN.take();
    let last = LAST.with(|l| l.borrow().as_ref().map(|k| k.scene.clone()));
    let ok = shown.is_some() && shown == last && (!pack || matches!(shown, Some(Scene::Pack { .. })));
    SHOWN.set(shown);
    ok
}

/// Kuantum açılışındaki ışık: seçili paketin arka planındaki demet, pencerenin oranında, karartmasız.
pub fn opening_light(key: &str, size: (u32, u32)) -> SharedPixelBuffer<slint::Rgba8Pixel> {
    let img = image::DynamicImage::ImageRgb8(cover(&crate::light::paint(key, 1600, 900), size)).to_rgba8();
    SharedPixelBuffer::clone_from_slice(img.as_raw(), img.width(), img.height())
}

/// Kaynağı `w`×`h`'yi dolduracak biçimde ortadan kırpar, küçültür ve karartmaları işler.
fn compose(src: &RgbImage, (w, h): (u32, u32), scale: f32, door: bool, quantum: bool) -> RgbImage {
    let crop = cover(src, (w, h));
    // buzlu cam: çok küçültülüp geri büyütülen kopya (sol sütun ve alt şerit)
    let tiny = imageops::resize(&crop, (w / 28).max(2), (h / 28).max(2), FilterType::Triangle);
    let frost = imageops::resize(&tiny, w, h, FilterType::Triangle);
    let mut out = imageops::resize(&crop, w, h, FilterType::Triangle);
    let (side, bar) = (SIDE * scale, h as f32 - BAR * scale);
    let ink: [f32; 3] = if quantum { [6.0, 8.0, 14.0] } else { [11.0, 11.0, 13.0] };
    for (y, row) in out.enumerate_rows_mut() {
        let ny = y as f32 / h as f32;
        let (bottom, top) = (0.74 * smooth(0.42, 0.95, ny), 0.42 * (1.0 - smooth(0.0, 0.15, ny)));
        for (x, _, p) in row {
            let fx = x as f32;
            let (from, dark) = if door {
                let (dx, dy) = (fx / w as f32 - 0.5, ny - 0.5);
                (*p, 0.22 + 0.55 * smooth(0.15, 0.75, (dx * dx + dy * dy).sqrt()))
            } else if fx < side || y as f32 >= bar {
                (*frost.get_pixel(x, y), 0.74)
            } else {
                let left = 0.58 * (1.0 - smooth(0.0, 0.62, (fx - side) / (w as f32 - side)));
                (*p, 1.0 - (1.0 - left) * (1.0 - bottom) * (1.0 - top))
            };
            for i in 0..3 {
                p.0[i] = (f32::from(from.0[i]) * (1.0 - dark) + ink[i] * dark) as u8;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_interrupted_fade_continues_from_what_is_on_screen() {
        let flat = |v: u8, w: u32| {
            let mut b = SharedPixelBuffer::<Rgb8Pixel>::new(w, 2);
            b.make_mut_slice().fill(Rgb8Pixel { r: v, g: 0, b: 255 - v });
            slint::Image::from_rgb8(b)
        };
        let at = |old, k| showing(&old, flat(200, 4), k).to_rgb8().unwrap().as_slice()[0].r;
        assert_eq!(at(flat(0, 4), 0.0), 0);
        assert_eq!(at(flat(0, 4), 0.5), 100);
        assert_eq!(at(flat(0, 4), 1.0), 200);
        // eski resim bırakılmış ya da pencere boyutu değişmiş: yenisi olduğu gibi
        assert_eq!(at(slint::Image::default(), 0.5), 200);
        assert_eq!(at(flat(0, 8), 0.5), 200);
    }

    #[test]
    fn compose_fills_any_shape_and_darkens_the_sidebar() {
        let src = RgbImage::from_pixel(1600, 900, image::Rgb([200, 200, 200]));
        for (size, quantum) in [((880, 540), false), ((540, 880), true), ((2560, 1080), true)] {
            let out = compose(&src, size, 1.0, false, quantum);
            assert_eq!(out.dimensions(), size);
            let (side, open) = (out.get_pixel(20, size.1 / 3).0[0], out.get_pixel(size.0 - 20, size.1 / 3).0[0]);
            assert!(side < 80 && open > 150, "{size:?}: {side} {open}");
        }
    }

    #[test]
    fn cover_then_newest_screenshot_then_scenery() {
        let d = tempfile::tempdir().unwrap();
        let (art, inst) = (d.path().join("art"), d.path().join("inst"));
        std::fs::create_dir_all(inst.join("p/screenshots")).unwrap();
        let scene = |cover: Option<PathBuf>| Scene::Pack { folder: "p".into(), cover };
        let first = source(&scene(None), &art, &inst, false).unwrap();
        assert_eq!(first.dimensions(), (1600, 900));
        assert!(crate::art::scenery_file(&art, "p").is_file(), "ikinci açılışta yeniden çizilmez");
        RgbImage::from_pixel(640, 360, image::Rgb([1, 2, 3])).save(inst.join("p/screenshots/a.png")).unwrap();
        assert_eq!(source(&scene(None), &art, &inst, false).unwrap().dimensions(), (640, 360));
        let cover = d.path().join("c.png");
        RgbImage::from_pixel(800, 450, image::Rgb([9, 9, 9])).save(&cover).unwrap();
        assert_eq!(source(&scene(Some(cover.clone())), &art, &inst, false).unwrap().dimensions(), (800, 450));
        // bozuk kapak ekranı boş bırakmaz
        std::fs::write(&cover, "bozuk").unwrap();
        assert_eq!(source(&scene(Some(cover)), &art, &inst, false).unwrap().dimensions(), (640, 360));
    }
}
