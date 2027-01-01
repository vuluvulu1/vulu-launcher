//! Kuantum temasının çizimleri. Görseli olmayan pakete hidrojen atomunun gerçek dalga fonksiyonlarından biri düşer: her
//! nokta elektronun orada "ölçülmesidir", sık noktalı yer olasılığın yüksek olduğu yerdir. Turuncu ve mavi, dalganın iki
//! işaretidir. Paketin adından türetilir, bir kez çizilir; ekranda dururken hiçbir şey hesaplanmaz.

use std::sync::atomic::{AtomicBool, Ordering};

use image::{Rgb, RgbImage};

use crate::scenery::{hash, rnd, smooth};

static ON: AtomicBool = AtomicBool::new(false);

/// Kuantum teması açık mı.
pub fn on() -> bool {
    ON.load(Ordering::Relaxed)
}

pub fn set(v: bool) {
    ON.store(v, Ordering::Relaxed);
}

type C = [f32; 3];
/// zemin (theme.slint `paper`) ve dalganın iki işareti
const DEEP: C = [7.0, 11.0, 21.0];
const LIFT: C = [13.0, 27.0, 48.0];
pub const PLUS: C = [92.0, 205.0, 255.0];
const MINUS: C = [255.0, 158.0, 84.0];

/// Göze güzel gelen durumlar (n, l, m).
const STATES: [(u32, u32, u32); 10] =
    [(3, 1, 0), (3, 2, 0), (3, 2, 1), (4, 1, 0), (4, 2, 0), (4, 2, 1), (4, 3, 0), (4, 3, 1), (4, 3, 2), (5, 3, 1)];

/// Genelleştirilmiş Laguerre çokterimlisi L_k^a(x).
fn laguerre(k: u32, a: f32, x: f32) -> f32 {
    let (mut p, mut q) = (1.0, 1.0 + a - x);
    if k == 0 {
        return p;
    }
    for i in 1..k {
        let i = i as f32;
        (p, q) = (q, ((2.0 * i + 1.0 + a - x) * q - (i + a) * p) / (i + 1.0));
    }
    q
}

/// Birleşik Legendre P_l^m(c), c = cos θ.
fn legendre(l: u32, m: u32, c: f32) -> f32 {
    let s = (1.0 - c * c).max(0.0).sqrt();
    let mut pmm = (0..m).fold(1.0, |p, i| -p * (2 * i + 1) as f32 * s);
    if l == m {
        return pmm;
    }
    let mut next = c * (2 * m + 1) as f32 * pmm;
    for i in m + 2..=l {
        (pmm, next) = (next, ((2 * i - 1) as f32 * c * next - (i + m - 1) as f32 * pmm) / (i - m) as f32);
    }
    next
}

/// ψ'nin düşey kesitteki değeri (x, z Bohr yarıçapı; ölçeksiz).
fn psi((n, l, m): (u32, u32, u32), x: f32, z: f32) -> f32 {
    let r = (x * x + z * z).sqrt().max(1e-4);
    let rho = 2.0 * r / n as f32;
    let side = if x < 0.0 && m % 2 == 1 { -1.0 } else { 1.0 };
    (-rho / 2.0).exp() * rho.powi(l as i32) * laguerre(n - l - 1, (2 * l + 1) as f32, rho) * legendre(l, m, z / r) * side
}

/// Kesitin en yüksek olasılığı ve bulutun görünen yarıçapı.
fn measure(s: (u32, u32, u32)) -> (f32, f32) {
    let reach = (s.0 * s.0) as f32 * 3.0;
    let at = |i: i32, j: i32| (reach * i as f32 / 90.0, reach * j as f32 / 90.0);
    let grid = || (-90..=90).flat_map(|i| (-90..=90).map(move |j| (i, j)));
    let d = |(i, j)| {
        let (x, z) = at(i, j);
        psi(s, x, z).powi(2)
    };
    let max = grid().map(d).fold(1e-12, f32::max);
    let far = grid().filter(|p| d(*p) > max * 0.02).map(|(i, j)| (at(i, j).0.powi(2) + at(i, j).1.powi(2)).sqrt()).fold(1.0, f32::max);
    (max, far)
}

/// `key` için `w`×`h` olasılık bulutu. Küçük görselde (simge, kart) nokta yerine bulutun kendisi öne çıkar.
pub fn paint(key: &str, w: u32, h: u32) -> RgbImage {
    let seed = hash(key);
    let state = STATES[(rnd(seed, 1) * STATES.len() as f32) as usize % STATES.len()];
    let (max, far) = measure(state);
    let (fw, fh) = (w as f32, h as f32);
    let small = h < 200;
    // büyük resimde bulut sağda: sol altta paketin adı ve düğmeler var
    let centre = if small { (0.5 * fw, 0.5 * fh) } else { (0.60 * fw, 0.43 * fh) };
    let px = far / (fh * if small { 0.50 } else { 0.52 });
    let (sin, cos) = ((rnd(seed, 2) - 0.5) * 1.5).sin_cos();
    let cell = (h / 450).max(1);

    let threads = std::thread::available_parallelism().map_or(2, |n| n.get()).clamp(1, 4);
    let mut buf = vec![0u8; (w * h * 3) as usize];
    let rows = (h as usize).div_ceil(threads).next_multiple_of(cell as usize);
    std::thread::scope(|s| {
        for (t, part) in buf.chunks_mut(rows * w as usize * 3).enumerate() {
            s.spawn(move || {
                for (i, line) in part.chunks_mut(w as usize * 3).enumerate() {
                    let y = (t * rows + i) as u32;
                    let cy = y / cell;
                    let mut last = (u32::MAX, [0.0; 3]);
                    for (x, o) in line.chunks_exact_mut(3).enumerate() {
                        let cx = x as u32 / cell;
                        if last.0 != cx {
                            let (dx, dy) = (((cx * cell) as f32 - centre.0) * px, (centre.1 - (cy * cell) as f32) * px);
                            let v = psi(state, dx * cos - dy * sin, dx * sin + dy * cos);
                            let p = (v * v / max).min(1.0);
                            let tint = if v >= 0.0 { PLUS } else { MINUS };
                            let at = i64::from(cy) * 100_003 + i64::from(cx);
                            // dış halkalar da görünsün diye olasılık yumuşatılır
                            let soft = p.powf(0.42);
                            let hit = rnd(seed ^ 7, at) < soft * 0.62;
                            let glow = soft * if small { 0.8 } else { 0.13 };
                            let dot = if hit { (0.25 + 0.75 * rnd(seed ^ 8, at).powi(2)) * (0.35 + 0.65 * soft) } else { 0.0 };
                            let lift = smooth(1.0, 0.0, (cy * cell) as f32 / fh) * 0.55;
                            let k = (glow + dot * if small { 0.3 } else { 0.85 }).min(1.0);
                            last = (cx, std::array::from_fn(|c| {
                                let base = DEEP[c] + (LIFT[c] - DEEP[c]) * lift;
                                base + (tint[c] - base) * k
                            }));
                        }
                        // bant izini kıran hafif kumlama
                        let g = rnd(seed ^ 9, i64::from(y) * 8192 + x as i64) - 0.5;
                        for (o, v) in o.iter_mut().zip(last.1) {
                            *o = (v + g * 1.6).clamp(0.0, 255.0) as u8;
                        }
                    }
                }
            });
        }
    });
    RgbImage::from_raw(w, h, buf).unwrap_or_else(|| RgbImage::from_pixel(w, h, Rgb(DEEP.map(|v| v as u8))))
}

/// Çift yarık deseni: sol sütun ve alt şeritteki ışığın payı (0..~0.2).
pub fn fringe(x: f32, y: f32, scale: f32) -> f32 {
    let (x, y) = (x / scale, y / scale);
    let d = |sy: f32| ((x + 70.0).powi(2) + (y - sy).powi(2)).sqrt();
    let wave = ((d(150.0) - d(330.0)) * 0.16).cos();
    let cell = (x / 1.5) as i64 + (y / 1.5) as i64 * 4099;
    if rnd(0x51ED, cell) < 0.30 * wave.max(0.0).powi(2) { 0.04 + 0.12 * rnd(0x51EE, cell).powi(2) } else { 0.0 }
}

/// Paket değişince eski resim yenisine "çöker": noktalar ortadan dışa, rastgele sırayla yeni değerini alır.
pub struct Collapse {
    /// hücre başına sırası (0..1)
    order: Vec<f32>,
    cell: usize,
    cols: usize,
}

impl Collapse {
    /// Kare sayısı ve aralığı: toplam ~0,4 sn.
    pub const FRAMES: u32 = 13;
    pub const EVERY_MS: u64 = 32;

    pub fn new(w: u32, h: u32, scale: f32) -> Self {
        let cell = ((3.0 * scale).round() as usize).max(2);
        let (cols, rows) = ((w as usize).div_ceil(cell), (h as usize).div_ceil(cell));
        let (ox, oy) = (cols as f32 * 0.60, rows as f32 * 0.43);
        let far = (ox * ox + (rows as f32 - oy).powi(2)).sqrt().max(1.0);
        let order = (0..cols * rows)
            .map(|i| {
                let (dx, dy) = ((i % cols) as f32 - ox, (i / cols) as f32 - oy);
                0.5 * (dx * dx + dy * dy).sqrt() / far + 0.5 * rnd(0xC0, i as i64)
            })
            .collect();
        Self { order, cell, cols }
    }

    /// `n`. kare (1..=FRAMES); son kare `new` ile aynıdır.
    pub fn frame(&self, old: &[u8], new: &[u8], w: u32, n: u32) -> Vec<u8> {
        let p = n as f32 / Self::FRAMES as f32;
        let mut out = new.to_vec();
        if n >= Self::FRAMES {
            return out;
        }
        for (y, line) in out.chunks_exact_mut(w as usize * 3).enumerate() {
            let row = &self.order[y / self.cell * self.cols..];
            let base = y * w as usize * 3;
            for (c, px) in line.chunks_mut(self.cell * 3).enumerate() {
                let late = row[c] - p;
                if late > 0.0 {
                    let from = base + c * self.cell * 3;
                    px.copy_from_slice(&old[from..from + px.len()]);
                } else if late > -0.07 {
                    // ölçüm anı: nokta kısa süre parlar
                    for (i, v) in px.iter_mut().enumerate() {
                        *v = (f32::from(*v) * 0.72 + PLUS[i % 3] * 0.28) as u8;
                    }
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wave_functions_match_known_shapes() {
        // 3p (m=0): yatay düzlemde sıfır, üst ve alt lob ters işaretli
        assert!(psi((3, 1, 0), 4.0, 0.0).abs() < 1e-4);
        assert!(psi((3, 1, 0), 0.0, 3.0) * psi((3, 1, 0), 0.0, -3.0) < 0.0);
        // n=3, l=1 dalganın yarıçapta tek düğümü r = 6'dadır
        assert!(psi((3, 1, 0), 0.0, 5.0) * psi((3, 1, 0), 0.0, 7.0) < 0.0);
        // m=1: eksenin iki yanı ters işaretli
        assert!(psi((3, 2, 1), 3.0, 3.0) * psi((3, 2, 1), -3.0, 3.0) < 0.0);
    }

    #[test]
    fn same_pack_same_cloud_and_different_packs_differ() {
        let a = paint("vulu-resmi", 161, 90);
        assert_eq!(a.dimensions(), (161, 90));
        assert_eq!(a, paint("vulu-resmi", 161, 90));
        assert_ne!(a, paint("kendi-paketim", 161, 90));
    }

    #[test]
    fn collapse_starts_from_old_and_ends_on_new() {
        for (w, h) in [(40u32, 30u32), (41, 31)] {
            let n = (w * h * 3) as usize;
            let (old, new) = (vec![10u8; n], vec![200u8; n]);
            let c = Collapse::new(w, h, 1.0);
            let left = |f: u32| c.frame(&old, &new, w, f).iter().filter(|v| **v == 10).count();
            let counts: Vec<usize> = (1..=Collapse::FRAMES).map(left).collect();
            assert!(counts.is_sorted_by(|a, b| a >= b), "{counts:?}");
            assert!(counts[0] > n / 2);
            assert_eq!(c.frame(&old, &new, w, Collapse::FRAMES), new);
        }
    }

    /// Göz denetimi: `VULU_SCENERY_OUT=<klasör> cargo test -p vulu orbital -- --ignored`
    #[test]
    #[ignore = "resim yazar"]
    fn write_samples() {
        let out = std::path::PathBuf::from(std::env::var("VULU_SCENERY_OUT").unwrap());
        let (w, h) = (640u32, 360u32);
        let mut sheet = RgbImage::new(w * 2, h * 3);
        for i in 0..6 {
            let p = image::imageops::resize(&paint(&format!("paket-{i}"), 1600, 900), w, h, image::imageops::FilterType::Triangle);
            image::imageops::replace(&mut sheet, &p, i64::from(i % 2 * w), i64::from(i / 2 * h));
        }
        sheet.save(out.join("orbital.png")).unwrap();
        let (a, b) = (paint("paket-2", 1040, 640), paint("paket-1", 1040, 640));
        let half = Collapse::new(1040, 640, 1.0).frame(&a, &b, 1040, 6);
        RgbImage::from_raw(1040, 640, half).unwrap().save(out.join("collapse.png")).unwrap();
        let t = std::time::Instant::now();
        paint("sure", 1600, 900);
        println!("1600x900: {} ms", t.elapsed().as_millis());
    }
}
