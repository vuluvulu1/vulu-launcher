//! vulu temasının açılışları: üç ayrı sahne, her açılışta rastgele biri. Kareler işlemcide çizilir (ekran kartı açılmaz),
//! yalnız oynayan sahne hazırlanır ve bitince belleği bırakılır. Sahnenin sonunda el yazısı sol üstteki logonun yerine
//! oturur, arayüz kenarlardan yerine kayar.

mod blot;
mod draw;
mod hills;
mod pen;
mod word;

use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use slint::{ComponentHandle as _, Rgba8Pixel, SharedPixelBuffer};

use std::path::PathBuf;

use crate::MainWindow;
use crate::backdrop::{self, Scene};
use draw::{Picture, ease_io, lerp, ss};
use word::Rect;

/// Kare en çok bu kadar piksel çizilir; daha büyük pencerede büyütülür (büyük ekranda da akıcı kalsın).
const MAX_PIXELS: f32 = 1_100_000.0;
/// Az çekirdekli bilgisayarda kare küçülür: bir iş parçacığına düşen en çok piksel.
const THREAD_PIXELS: f32 = 170_000.0;
/// Çekirdek yavaşsa (ağ) en geç bu sürede ekrana geçilir ("Bağlanıyor…").
const MAX_WAIT: Duration = Duration::from_millis(3600);
/// Sahne çekilmeye başladıktan sonra arayüzün yerine kaymaya başlaması.
const ENTER: f32 = 0.26;
/// Logonun yerine süzülmesi ve açılışın kalkması.
const FLY: f32 = 0.80;
const OVER: f32 = 0.93;
/// Tıklanınca sahne bu kadar hızlanır.
const HURRY: f32 = 4.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Hills,
    Blot,
    Pen,
}

const KINDS: [Kind; 3] = [Kind::Hills, Kind::Blot, Kind::Pen];

impl Kind {
    /// Son oynayandan başka biri; `dice` rastgele sayı.
    pub fn pick(last: Option<u8>, dice: u64) -> Kind {
        let rest: Vec<Kind> = KINDS.into_iter().filter(|k| Some(*k as u8) != last).collect();
        rest[(dice % rest.len() as u64) as usize]
    }

    /// Yazı hazır, sahne çekilebilir (saniye).
    fn leave(self) -> f32 {
        match self {
            Kind::Hills => 2.05,
            Kind::Blot => 2.0,
            Kind::Pen => pen::GO,
        }
    }

    /// İlk kare gelene kadar görünen düz zemin.
    fn ground(self) -> slint::Color {
        match self {
            Kind::Hills => slint::Color::from_rgb_u8(190, 155, 110),
            Kind::Blot => slint::Color::from_rgb_u8(196, 160, 114),
            Kind::Pen => slint::Color::from_rgb_u8(66, 42, 25),
        }
    }
}

enum Stage {
    Hills(hills::Hills),
    Blot(blot::Blot),
    Pen(pen::Pen),
}

/// Açılışın altında belirecek ekran: seçili paketin arka planı ve görsellerle paketlerin klasörleri.
pub struct Under {
    pub scene: Scene,
    pub dirs: (PathBuf, PathBuf),
}

impl Stage {
    fn new(kind: Kind, (w, h): (usize, usize), logo: Rect) -> Stage {
        match kind {
            Kind::Hills => Stage::Hills(hills::Hills::new(w, h)),
            Kind::Blot => Stage::Blot(blot::Blot::new(w, h)),
            Kind::Pen => Stage::Pen(pen::Pen::new(w, h, logo)),
        }
    }

    /// Ekranın resmi burada da çizilir: sahne çekirdeği beklemeden başlar ve aynı resme biter.
    fn set_under(&mut self, (w, h): (usize, usize), under: &Under, scale: f32) {
        let size = (w as u32, h as u32);
        match self {
            Stage::Hills(s) => {
                let photo = backdrop::own_picture(&under.scene, &under.dirs.1).map(|i| Picture::new(&backdrop::fit(&i, size)));
                s.set_scene(under.scene.key(), photo);
            }
            Stage::Blot(s) => {
                if let Some(img) = backdrop::picture(&under.scene, &under.dirs, size, scale) {
                    s.set_scene(Picture::new(&img));
                }
            }
            Stage::Pen(_) => {}
        }
    }

    /// `word`: yazı karede; değilse pencerede ayrıca (logoya giderken) çizilir.
    fn frame(&self, z: f32, word: bool, out: &mut [Rgba8Pixel]) {
        match self {
            Stage::Hills(s) => s.frame(z, word.then(|| writing((z - 0.25) / 1.3)), out),
            Stage::Blot(s) => s.frame(z, word, out),
            Stage::Pen(s) => s.frame(z, word, out),
        }
    }

    /// Yazının `z` anındaki yeri, kare pikseli; `fly`: logoya gidişin oranı.
    fn word_at(&self, z: f32, fly: f32, h: f32, logo: Rect) -> Rect {
        let from = match self {
            Stage::Hills(s) => s.word_at(),
            Stage::Blot(s) => s.word_at(),
            Stage::Pen(s) => return s.word_at(z),
        };
        let arc = 0.035 * h * (fly * std::f32::consts::PI).sin();
        Rect { x: lerp(from.x, logo.x, fly), y: lerp(from.y, logo.y, fly) - arc, w: lerp(from.w, logo.w, fly) }
    }
}

/// El yazısının hızı: yumuşak başlar, yumuşak biter.
fn writing(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x - 0.04 * (x * std::f32::consts::TAU).sin()
}

/// Sahnenin saati: launcher'ın ekranı hazır değilse yazı bitince durup bekler.
fn clock(z: f32, dt: f32, leave: f32, ready: bool, hurry: bool) -> f32 {
    if z >= leave {
        return z + dt;
    }
    let next = z + dt * if hurry { HURRY } else { 1.0 };
    if next < leave { next } else if ready { leave } else { leave - 1e-3 }
}

/// Kareyi pencerenin boyutuna büyütür.
fn enlarge(src: &[Rgba8Pixel], (sw, sh): (usize, usize), out: &mut [Rgba8Pixel], (w, h): (usize, usize)) {
    let (kx, ky) = (sw as f32 / w as f32, sh as f32 / h as f32);
    let split = |v: f32, n: usize| {
        let v = v.clamp(0.0, n as f32 - 1.0);
        let i = (v as usize).min(n.saturating_sub(2));
        (i, ((v - i as f32) * 256.0) as u32)
    };
    let cols: Vec<(usize, u32)> = (0..w).map(|x| split((x as f32 + 0.5) * kx - 0.5, sw)).collect();
    draw::rows(out, w, |y, row| {
        let (j, v) = split((y as f32 + 0.5) * ky - 0.5, sh);
        let (top, low) = (&src[j * sw..(j + 1) * sw], &src[(j + 1) * sw..(j + 2) * sw]);
        for (o, &(i, u)) in row.iter_mut().zip(&cols) {
            let m = |f: fn(&Rgba8Pixel) -> u8| {
                let a = f(&top[i]) as u32 * (256 - u) + f(&top[i + 1]) as u32 * u;
                let b = f(&low[i]) as u32 * (256 - u) + f(&low[i + 1]) as u32 * u;
                ((a * (256 - v) + b * v) >> 16) as u8
            };
            *o = Rgba8Pixel { r: m(|p| p.r), g: m(|p| p.g), b: m(|p| p.b), a: m(|p| p.a) };
        }
    });
}

/// Çizilmiş bir kare ve yazının o andaki yeri (pencerede ayrıca çizilecekse).
struct Shot {
    frame: SharedPixelBuffer<Rgba8Pixel>,
    z: f32,
    word: Option<Rect>,
    cost: Duration,
}

/// İstenen kare; `old`: üstüne çizilecek eski tampon.
struct Ask {
    z: f32,
    home: bool,
    old: Option<SharedPixelBuffer<Rgba8Pixel>>,
}

/// Arka planda çizilenler: önce boş kâğıdın karesi, sonra istenen kareler.
enum Made {
    Still(SharedPixelBuffer<Rgba8Pixel>),
    Ready,
    Shot(Shot),
}

/// Pencerenin ve karenin boyutu.
#[derive(Clone, Copy)]
struct Size {
    window: (usize, usize),
    frame: (usize, usize),
    scale: f32,
}

impl Size {
    fn new(w: u32, h: u32, scale: f32) -> Size {
        let most = MAX_PIXELS.min(THREAD_PIXELS * draw::threads() as f32);
        let k = (most / (w as f32 * h as f32)).sqrt().min(1.0);
        let small = |v: u32| ((v as f32 * k).round() as usize).max(2);
        Size { window: (w as usize, h as usize), frame: (small(w), small(h)), scale }
    }

    /// Bir kare pikseli kaç mantıksal piksel.
    fn logical(&self) -> f32 {
        self.window.0 as f32 / self.frame.0 as f32 / self.scale
    }

    /// Logonun yeri (home.slint'teki `Wordmark`), kare pikseli.
    fn logo(&self) -> Rect {
        let k = 1.0 / self.logical();
        Rect { x: 16.0 * k, y: 11.0 * k, w: 64.0 * k }
    }

    fn paint(&self, out: &mut [Rgba8Pixel], spare: &mut Vec<Rgba8Pixel>, draw: impl FnOnce(&mut [Rgba8Pixel])) {
        if self.frame == self.window {
            return draw(out);
        }
        spare.resize(self.frame.0 * self.frame.1, Rgba8Pixel::default());
        draw(spare);
        enlarge(spare, self.frame, out, self.window);
    }
}

/// Sahneyi hazırlar, sonra istenen kareleri çizer: arayüz bu sırada beklemez.
fn work(kind: Kind, size: Size, under: &Under, asks: Receiver<Ask>, made: Sender<Made>) {
    let t = Instant::now();
    let mut spare = Vec::new();
    let blank = || SharedPixelBuffer::new(size.window.0 as u32, size.window.1 as u32);
    let mut stage = Stage::new(kind, size.frame, size.logo());
    let mut still = blank();
    size.paint(still.make_mut_slice(), &mut spare, |out| stage.frame(0.0, true, out));
    let paper = t.elapsed();
    let _ = made.send(Made::Still(still));
    stage.set_under(size.frame, under, size.scale);
    tracing::info!(?kind, paper = paper.as_millis() as u64, all = t.elapsed().as_millis() as u64, "açılış hazır");
    let _ = made.send(Made::Ready);
    for Ask { z, home, old } in asks {
        let t = Instant::now();
        let mut frame = old.filter(|b| (b.width() as usize, b.height() as usize) == size.window).unwrap_or_else(blank);
        size.paint(frame.make_mut_slice(), &mut spare, |out| stage.frame(z, !home, out));
        let word = home.then(|| stage.word_at(z, ease_io((z - kind.leave()) / FLY), size.frame.1 as f32, size.logo()));
        if made.send(Made::Shot(Shot { frame, z, word, cost: t.elapsed() })).is_err() {
            return;
        }
    }
}

/// Açılışı oynatır; `opening` açık olmalı. `ready`: launcher'ın ekranı gösterilebilir mi;
/// `calm`: sistemde animasyonlar kapalı, sahne yalnız solar.
pub fn play(ui: &MainWindow, timer: &slint::Timer, kind: Kind, under: Under, calm: bool, ready: impl Fn(&MainWindow) -> bool + 'static) {
    ui.set_opening_ground(kind.ground());
    ui.set_opening_shown(1.0);
    let hurry = std::rc::Rc::new(std::cell::Cell::new(false));
    ui.on_skip_opening({
        let hurry = hurry.clone();
        move || hurry.set(true)
    });
    let (weak, shown, leave) = (ui.as_weak(), Instant::now(), kind.leave());
    let (ask, asks) = channel();
    let (made_tx, made) = channel();
    let mut start = Some((under, asks, made_tx));
    let mut ask = Some(ask);
    let mut size = None;
    // ekrandaki kare; yenisi gelince üstüne çizilmek üzere geri verilir
    let mut on_screen: Option<SharedPixelBuffer<Rgba8Pixel>> = None;
    let (mut playing, mut drawing) = (false, false);
    let (mut z, mut last, mut home) = (if calm { leave - 1e-3 } else { 0.0 }, Instant::now(), false);
    let (mut count, mut total, mut worst) = (0u32, Duration::ZERO, Duration::ZERO);
    timer.start(slint::TimerMode::Repeated, Duration::from_millis(8), move || {
        let Some(ui) = weak.upgrade().filter(|_| ask.is_some()) else { return };
        let size = *size.get_or_insert_with(|| {
            let px = ui.window().size();
            Size::new(px.width.max(2), px.height.max(2), ui.window().scale_factor())
        });
        if let Some((under, asks, made)) = start.take()
            && let Err(e) = std::thread::Builder::new().name("acilis".into()).spawn(move || work(kind, size, &under, asks, made))
        {
            tracing::warn!("açılış hazırlanamadı: {e}");
        }
        let screen = ready(&ui);
        for m in made.try_iter() {
            match m {
                Made::Still(b) => ui.set_opening_frame(slint::Image::from_rgba8_premultiplied(b)),
                Made::Ready => {
                    playing = true;
                    last = Instant::now();
                }
                Made::Shot(s) => {
                    drawing = false;
                    (count, total, worst) = (count + 1, total + s.cost, worst.max(s.cost));
                    ui.set_opening_frame(slint::Image::from_rgba8_premultiplied(s.frame.clone()));
                    on_screen = Some(s.frame);
                    // giriş ekranına geçerken sahne durur, saat solma için yürür
                    let gone = if s.word.is_some() { s.z } else { z } - leave;
                    // kalemin kâğıdı küçülerek gider, ötekiler solar
                    ui.set_opening_shown(if s.word.is_some() && kind == Kind::Pen { 1.0 } else { 1.0 - ss(0.0, 0.55, gone) });
                    if let Some(r) = s.word {
                        let k = size.logical();
                        ui.set_opening_fly(ease_io(gone / FLY));
                        ui.set_opening_word_x(r.x * k);
                        ui.set_opening_word_y(r.y * k);
                        ui.set_opening_word_width(r.w * k);
                        ui.set_opening_word(true);
                    }
                }
            }
        }
        let late = shown.elapsed() > MAX_WAIT;
        if !playing {
            // sahne hazırlanamadıysa launcher bekletilmez
            if late {
                ask = None;
                finish(&ui);
            }
            return;
        }
        if drawing {
            return;
        }
        let dt = last.elapsed().as_secs_f32().min(0.05);
        last = Instant::now();
        let before = z;
        z = clock(z, dt, leave, screen || late, hurry.get());
        let gone = z - leave;
        if gone >= 0.0 && before < leave {
            // yazının gideceği logo var mı (giriş ekranında yok: yazı sahneyle söner)
            home = ui.get_screen() == 2 && !ui.get_ask_theme() && !ui.get_ask_reports() && !calm;
            tracing::info!(ms = shown.elapsed().as_millis() as u64, "vulu açılışı");
        }
        if gone >= if home { ENTER } else { 0.0 } && !ui.get_entered() {
            ui.set_entered(true);
        }
        if gone >= OVER {
            ask = None;
            finish(&ui);
            tracing::info!(count, avg_ms = (total / count.max(1)).as_secs_f32() * 1000.0, max_ms = worst.as_secs_f32() * 1000.0, "açılış kareleri");
            return;
        }
        // giriş ekranına geçerken sahne durur, yalnız solar
        let at = if home { z } else { z.min(leave) };
        drawing = ask.as_ref().is_some_and(|a| a.send(Ask { z: at, home, old: on_screen.take() }).is_ok());
    });
}

fn finish(ui: &MainWindow) {
    ui.set_entered(true);
    ui.set_opening(false);
    ui.set_opening_word(false);
    ui.set_opening_frame(slint::Image::default());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn never_the_same_opening_twice_and_all_come_up() {
        for last in 0..3u8 {
            let seen: std::collections::HashSet<u8> = (0..20).map(|d| Kind::pick(Some(last), d) as u8).collect();
            assert!(!seen.contains(&last) && seen.len() == 2);
        }
        let all: std::collections::HashSet<u8> = (0..20).map(|d| Kind::pick(None, d) as u8).collect();
        assert_eq!(all.len(), 3);
        // dosyada anlamsız sayı
        assert_eq!(Kind::pick(Some(99), 1), Kind::Blot);
    }

    #[test]
    fn the_scene_waits_for_the_screen_and_clicks_speed_it_up() {
        let (leave, dt) = (2.0, 0.016);
        assert!((clock(1.0, dt, leave, false, false) - 1.016).abs() < 1e-5);
        assert!((clock(1.0, dt, leave, false, true) - 1.064).abs() < 1e-5);
        // ekran hazır değil: yazı bitince durur; hazır olunca geçer
        assert!(clock(1.999, dt, leave, false, true) < leave);
        assert_eq!(clock(1.999, dt, leave, true, false), leave);
        // çekilirken tıklama hızlandırmaz
        assert!((clock(2.1, dt, leave, true, true) - 2.116).abs() < 1e-5);
    }

    #[test]
    fn big_windows_draw_smaller_and_end_on_the_logo() {
        let s = Size::new(1040, 640, 1.0);
        assert!(s.frame.0 <= 1040 && s.frame.1 <= 640);
        let big = Size::new(3840, 2160, 2.0);
        assert!(big.frame.0 * big.frame.1 <= 1_110_000);
        for s in [s, big] {
            let (r, k) = (s.logo(), s.logical());
            assert!((r.x * k - 16.0).abs() < 0.01 && (r.w * k - 64.0).abs() < 0.01);
            let stage = Stage::new(Kind::Pen, s.frame, r);
            let end = stage.word_at(pen::GONE, 1.0, s.frame.1 as f32, r);
            assert!((end.x - r.x).abs() < 0.1 && (end.y - r.y).abs() < 0.1 && (end.w - r.w).abs() < 0.1, "{end:?} {r:?}");
        }
    }

    #[test]
    fn enlarging_keeps_flat_colour() {
        let p = Rgba8Pixel { r: 200, g: 100, b: 50, a: 255 };
        let mut out = vec![Rgba8Pixel::default(); 70];
        enlarge(&[p; 12], (4, 3), &mut out, (10, 7));
        assert!(out.iter().all(|o| *o == p));
    }

    /// Göz denetimi ve süre: `VULU_OPENING_OUT=<klasör> cargo test -p vulu opening -- --ignored --nocapture`
    #[test]
    #[ignore = "resim yazar"]
    fn write_frames() {
        let out = std::path::PathBuf::from(std::env::var("VULU_OPENING_OUT").unwrap());
        let photo = std::env::var_os("VULU_OPENING_PHOTO").map(std::path::PathBuf::from);
        let (w, h) = (1040usize, 640usize);
        let size = Size::new(w as u32, h as u32, 1.0);
        for (name, kind, photo) in [("manzara", Kind::Hills, None), ("damla", Kind::Blot, None), ("kalem", Kind::Pen, None), ("resim", Kind::Hills, photo)] {
            let t = Instant::now();
            word::Word::new();
            println!("yazı {:?}", t.elapsed());
            let t = Instant::now();
            let mut s = Stage::new(kind, size.frame, size.logo());
            let first = t.elapsed();
            let under = Under { scene: Scene::Pack { folder: "survival".into(), cover: photo }, dirs: (out.clone(), out.clone()) };
            s.set_under(size.frame, &under, 1.0);
            let ready = t.elapsed();
            let times = [0.1, 0.2, 0.32, 0.4, 0.55, 0.7, 0.85, 1.0, 1.15, 1.3, 1.5, 1.7, 1.9, 2.04, 2.3, 2.5];
            let mut sheet = image::RgbaImage::new(520 * 4, 320 * 4);
            let mut px = vec![Rgba8Pixel::default(); w * h];
            let mut cost = Vec::new();
            for (i, z) in times.into_iter().enumerate() {
                let t = Instant::now();
                s.frame(z, z < kind.leave(), &mut px);
                cost.push(t.elapsed().as_secs_f32() * 1000.0);
                let img = image::RgbaImage::from_fn(520, 320, |x, y| {
                    let p = px[(y * 2) as usize * w + (x * 2) as usize];
                    image::Rgba([p.r, p.g, p.b, p.a])
                });
                image::imageops::replace(&mut sheet, &img, (i % 4) as i64 * 520, (i / 4) as i64 * 320);
            }
            println!("{name}: hazırlık {first:?} / {ready:?}, kareler {cost:.1?} ms");
            sheet.save(out.join(format!("{name}.png"))).unwrap();
        }
    }
}
