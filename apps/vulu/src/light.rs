//! Kuantum temasının ışığı: karanlıkta kıvrılan ipek gibi bir ışık demeti, katlandığı yerde rengi ayrılır. Görseli olmayan
//! paketin arka planı ve simgesi budur; paketin adından türetilir, bir kez çizilir, ekranda dururken hiçbir şey hesaplanmaz.

use std::f32::consts::PI;
use std::sync::atomic::{AtomicBool, Ordering};

use image::RgbImage;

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
/// Demetin iki ucundaki renkler (1'in üstü parlaktır).
const PAIRS: [(C, C); 4] = [
    ([0.16, 0.50, 1.25], [0.62, 0.36, 1.25]),
    ([0.10, 0.95, 1.00], [0.30, 0.48, 1.25]),
    ([1.05, 0.34, 0.95], [0.45, 0.42, 1.25]),
    ([0.42, 0.34, 1.30], [1.15, 0.50, 0.62]),
];
/// Demetteki tel sayısı.
const STRANDS: usize = 40;
/// Bir pikselin kaçta birine kadar kayma ayırt edilir.
const PHASES: usize = 16;

/// Demetin ortasından geçen eğri.
fn curve(x: f32, s: f32) -> f32 {
    0.11 * (x * 1.7 + s * 1.7 + 0.2).sin() + 0.26 * (x - 0.15) + 0.06 * (x * 3.3 - s).sin()
}

/// Bir telin dikey ışık kesiti, her alt piksel kayması için hazır: tel çizmek bir dizi toplamaya iner.
struct Profile {
    len: usize,
    thin: Vec<f32>,
    soft: Vec<f32>,
}

impl Profile {
    /// `px`: bir pikselin boyu (resim yüksekliği 1).
    fn new(h: usize, px: f32) -> Self {
        let len = 2 * h + 1;
        let (mut thin, mut soft) = (Vec::with_capacity(len * PHASES), Vec::with_capacity(len * PHASES));
        const CORE: f32 = 0.0009;
        // 1/(d+CORE)'un integrali: ince tel piksel içinde ortalanır, kırık görünmez
        let area = |d: f32| d.signum() * (1.0 + d.abs() / CORE).ln();
        for p in 0..PHASES {
            for i in 0..len {
                let d = (i as f32 - h as f32 - p as f32 / PHASES as f32) * px;
                thin.push(0.0011 * (area(d + px / 2.0) - area(d - px / 2.0)) / px);
                soft.push((-d.abs() * 55.0).exp());
            }
        }
        Self { len, thin, soft }
    }

    /// Ortası `y` pikselinde olan teli `out`'a ekler.
    fn add(&self, out: &mut [f32], y: f32, thin: f32, soft: f32) {
        let h = out.len();
        let y = y.clamp(0.0, h as f32 - 1.0 / PHASES as f32);
        let steps = (y * PHASES as f32) as usize;
        let from = steps % PHASES * self.len + h - steps / PHASES;
        for ((o, a), b) in out.iter_mut().zip(&self.thin[from..from + h]).zip(&self.soft[from..from + h]) {
            *o += a * thin + b * soft;
        }
    }
}

/// `key` için `w`×`h` ışık. Küçük görselde (simge, kart) demetin parlak yerine yaklaşılır.
pub fn paint(key: &str, w: u32, h: u32) -> RgbImage {
    let seed = rnd(hash(key), 1) * 2.0 * PI;
    let (cols, rows) = (w as usize, h as usize);
    let (fw, fh) = (w as f32, h as f32);
    let (zoom, cx, cy) = if h < 200 { (0.62, 0.52, 0.47) } else { (1.0, 0.60, 0.40) };
    let px = zoom / fh;
    let profile = Profile::new(rows, px);
    let pair = PAIRS[(seed / (2.0 * PI) * 4.0) as usize % 4];
    let tint = |u: f32, c: usize| pair.0[c] + (pair.1[c] - pair.0[c]) * u.clamp(0.0, 1.0);

    let threads = std::thread::available_parallelism().map_or(2, |n| n.get()).clamp(1, 4);
    // sütun sütun çizilir (teller sütunda tek noktadan geçer), sonda satırlara çevrilir
    let mut by_col = vec![[0u8; 3]; cols * rows];
    let part = cols.div_ceil(threads);
    std::thread::scope(|scope| {
        for (t, chunk) in by_col.chunks_mut(part * rows).enumerate() {
            let (profile, tint) = (&profile, &tint);
            scope.spawn(move || {
                let mut acc = vec![vec![0.0f32; rows]; 6];
                for (i, col) in chunk.chunks_mut(rows).enumerate() {
                    let ix = t * part + i;
                    let x = (ix as f32 - cx * fw) * px;
                    acc.iter_mut().for_each(|a| a.fill(0.0));
                    for (layer, shifts) in [[0.13, 0.0, -0.15], [0.10, 0.0, -0.12]].into_iter().enumerate() {
                        let k = layer as f32;
                        let s = seed + 0.35 * k;
                        let mid = curve(x, s) + k * 0.05 * (x * 2.0 + s).sin();
                        let fold = (x * 1.15 + s * 0.9 + 0.7 + k).sin().abs().powf(1.3);
                        let wide = (0.13 + 0.20 * fold) * (1.0 + k * 0.5);
                        let phase = x * (2.6 - k * 0.7) + s * 2.1 + k * 1.9;
                        for (c, shift) in shifts.into_iter().enumerate() {
                            for n in 0..STRANDS {
                                let q = n as f32 / (STRANDS - 1) as f32;
                                let y = mid - wide * (phase + q * 2.7 + shift * (0.6 + q)).sin() * (0.35 + 0.65 * q);
                                let thin = (1.0 - k) * (0.3 + 0.7 * (q * PI).sin());
                                profile.add(&mut acc[layer * 3 + c], y / px + cy * fh, thin * 0.062, (0.55 + k * 0.35) * 0.062);
                            }
                        }
                    }
                    let at = curve(x, seed);
                    let source = curve(-0.10, seed) - 0.055;
                    for (iy, out) in col.iter_mut().enumerate() {
                        let y = (iy as f32 - cy * fh) * px;
                        let (u, v) = (ix as f32 / fw, iy as f32 / fh);
                        let haze = (-((y - at).abs() / 0.34).powf(1.4)).exp() * 0.13;
                        let lit = 0.55 + 0.75 * smooth(-0.9, 0.7, x);
                        let hot = ((acc[0][iy] + acc[1][iy] + acc[2][iy]) / 3.0 - 0.62).max(0.0);
                        let hot = (hot * hot * 1.6).min(2.0);
                        // kaynak: demetin üstünde tek parlama ve yatay ışık çizgisi
                        let (ox, oy) = (x + 0.10, y - source);
                        let flare = 0.018 / ((ox * ox * 0.64 + oy * oy).sqrt() + 0.02)
                            + 0.0016 / (oy.abs() + 0.0022) * (-ox.abs() * 3.2).exp();
                        // yazıların durduğu sol alt ve kenarlar loş
                        let corner = (((u - 0.33) * 1.15).powi(2) + ((v - 0.74) * 1.5).powi(2)).sqrt();
                        let edge = ((u - 0.58).powi(2) + (v - 0.45).powi(2)).sqrt() * 1.15;
                        let dim = if h < 200 { 1.0 } else { (1.0 - 0.76 * (1.0 - smooth(0.0, 0.56, corner))) * (1.0 - 0.55 * smooth(0.5, 1.05, edge)) };
                        // bant izini kıran hafif kumlama
                        let grain = rnd(0x51ED, iy as i64 * 8192 + ix as i64) - 0.5;
                        *out = std::array::from_fn(|c| {
                            let main = tint(x * 0.75 + 0.5 + y * 0.5, c);
                            let base = [0.010, 0.012, 0.020][c] + haze * main;
                            let strands = acc[c][iy] * main * lit + acc[3 + c][iy] * tint(0.5 - x * 0.9, c) * 0.45;
                            let white = [1.0, 0.97, 0.93][c] * hot + flare * (1.0 + (main - 1.0) * 0.45);
                            let v = 1.0 - (-(base + strands + white) * dim * 1.5).exp();
                            (v * 255.0 + 0.5 + grain).clamp(0.0, 255.0) as u8
                        });
                    }
                }
            });
        }
    });
    RgbImage::from_fn(w, h, |x, y| image::Rgb(by_col[x as usize * rows + y as usize]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_pack_same_light_and_different_packs_differ() {
        let a = paint("vulu-resmi", 161, 90);
        assert_eq!(a.dimensions(), (161, 90));
        assert_eq!(a, paint("vulu-resmi", 161, 90));
        assert_ne!(a, paint("kendi-paketim", 161, 90));
    }

    #[test]
    fn light_is_bright_in_the_middle_and_dark_where_the_text_sits() {
        for i in 0..6 {
            let p = paint(&format!("paket-{i}"), 800, 450);
            let mean = |x0: u32, x1: u32, y0: u32, y1: u32| {
                let n = (x1 - x0) * (y1 - y0) * 3;
                (y0..y1).flat_map(|y| (x0..x1).map(move |x| (x, y))).map(|(x, y)| p.get_pixel(x, y).0.iter().map(|v| u32::from(*v)).sum::<u32>()).sum::<u32>() / n
            };
            let (light, text) = (mean(360, 700, 60, 300), mean(180, 420, 300, 400));
            assert!(light > text + 10, "paket-{i}: ışık {light}, yazı yeri {text}");
            assert!(text < 90, "paket-{i}: yazı yeri {text}");
        }
    }

    /// Göz denetimi: `VULU_SCENERY_OUT=<klasör> cargo test -p vulu light -- --ignored`
    #[test]
    #[ignore = "resim yazar"]
    fn write_samples() {
        let out = std::path::PathBuf::from(std::env::var("VULU_SCENERY_OUT").unwrap());
        let (w, h) = (520u32, 292u32);
        let mut sheet = RgbImage::new(w * 4, h * 3 + 72);
        for i in 0..12 {
            let key = format!("paket-{i}");
            let p = image::imageops::resize(&paint(&key, 1600, 900), w, h, image::imageops::FilterType::Triangle);
            image::imageops::replace(&mut sheet, &p, i64::from(i % 4 * w), i64::from(i / 4 * h));
            image::imageops::replace(&mut sheet, &paint(&key, 72, 72), i64::from(i * 80), i64::from(h * 3));
        }
        sheet.save(out.join("light.png")).unwrap();
        let t = std::time::Instant::now();
        paint("sure", 1600, 900);
        println!("1600x900: {} ms", t.elapsed().as_millis());
    }
}
