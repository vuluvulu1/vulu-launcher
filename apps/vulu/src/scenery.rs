//! Görseli olmayan paketler için çizilen manzara: gökyüzü, güneş ya da ay, kat kat bloklu tepeler, sis ve su.
//! Paketin adından türetilir: aynı paket hep aynı manzarayı görür, her paketinki farklıdır. Ağ ve hazır resim gerekmez.

use image::{Rgb, RgbImage};

type C = [f32; 3];

/// Bir saatin renkleri: gökyüzü (üst, orta, ufuk), ışık, uzak ve yakın tepe.
struct Mood {
    top: C,
    mid: C,
    low: C,
    light: C,
    far: C,
    near: C,
    stars: f32,
}

const fn c(hex: u32) -> C {
    [((hex >> 16) & 255) as f32 / 255.0, ((hex >> 8) & 255) as f32 / 255.0, (hex & 255) as f32 / 255.0]
}

const MOODS: [Mood; 6] = [
    // gün batımı
    Mood { top: c(0x2b2350), mid: c(0xa8485a), low: c(0xffb25e), light: c(0xffe2a8), far: c(0xb8606a), near: c(0x1c1428), stars: 0.25 },
    // şafak
    Mood { top: c(0x2c4a7c), mid: c(0x8f86b0), low: c(0xffc9a0), light: c(0xfff0d0), far: c(0x8a80ac), near: c(0x141d33), stars: 0.1 },
    // gece
    Mood { top: c(0x070b1e), mid: c(0x14284e), low: c(0x3f6d92), light: c(0xe4efff), far: c(0x2c4d74), near: c(0x050912), stars: 1.0 },
    // orman sabahı
    Mood { top: c(0x1f5560), mid: c(0x5d9a8c), low: c(0xf0e0a0), light: c(0xfff6cc), far: c(0x6fa08e), near: c(0x0e2322), stars: 0.0 },
    // kızıl alacakaranlık
    Mood { top: c(0x1a0f2a), mid: c(0x7a2540), low: c(0xff7a45), light: c(0xffc080), far: c(0x8c3448), near: c(0x120a16), stars: 0.45 },
    // buz akşamı
    Mood { top: c(0x16244a), mid: c(0x5470a8), low: c(0xd8c8e8), light: c(0xffffff), far: c(0x7488b8), near: c(0x101a30), stars: 0.35 },
];

pub(crate) fn hash(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

/// 0..1, tam sayı konumdan kararlı rastgele.
pub(crate) fn rnd(seed: u64, i: i64) -> f32 {
    let mut x = seed ^ (i as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    ((x ^ (x >> 31)) >> 40) as f32 / (1u64 << 24) as f32
}

pub(crate) fn smooth(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn mix(a: C, b: C, t: f32) -> C {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

fn noise(seed: u64, x: f32) -> f32 {
    let i = x.floor();
    let (a, b) = (rnd(seed, i as i64), rnd(seed, i as i64 + 1));
    a + (b - a) * smooth(0.0, 1.0, x - i)
}

pub(crate) const LAYERS: usize = 5;

/// Tepelerin sütun yükseklikleri (alttan, 0..1) ve üstündeki ağaçlar; bloklar uzaktan yakına büyür.
struct Hill {
    block: f32,
    base: f32,
    amp: f32,
    freq: f32,
    seed: u64,
}

impl Hill {
    fn ground(&self, col: i64) -> f32 {
        let x = col as f32 * self.block * self.freq;
        let h = noise(self.seed, x) * 0.62 + noise(self.seed ^ 77, x * 2.3) * 0.27 + noise(self.seed ^ 991, x * 5.1) * 0.11;
        ((self.base + self.amp * h) / self.block).round() * self.block
    }

    /// Bu noktada tepe ya da ağaç var mı; varsa en üst bloktan kaç blok aşağıda.
    fn hit(&self, x: f32, up: f32) -> Option<f32> {
        let col = (x / self.block).floor() as i64;
        let g = self.ground(col);
        if up <= g {
            return Some((g - up) / self.block);
        }
        // iğne yapraklı ağaçlar: gövde sütunu ve daralan katlar
        for d in -2i64..=2 {
            let at = col + d;
            if rnd(self.seed ^ 5, at) > 0.13 || (1..=3).any(|k| rnd(self.seed ^ 5, at - k) <= 0.13) {
                continue;
            }
            let tall = 5.0 + (rnd(self.seed ^ 6, at) * 4.0).floor();
            let k = ((up - self.ground(at)) / self.block).floor();
            if k < 0.0 || k >= tall {
                continue;
            }
            let from_top = tall - 1.0 - k;
            let reach = if k == 0.0 || from_top == 0.0 { 0.0 } else if from_top as i64 % 2 == 1 { 1.0 } else if from_top >= 3.0 { 2.0 } else { 1.0 };
            if (d.unsigned_abs() as f32) <= reach {
                return Some(from_top * 0.35);
            }
        }
        None
    }
}

/// Bir paketin manzarası: `x` 0..en-boy oranı, `up` alttan yükseklik (0..1).
pub(crate) struct Land {
    seed: u64,
    mood: &'static Mood,
    pub sun: (f32, f32),
    pub sun_r: f32,
    hills: Vec<Hill>,
}

impl Land {
    pub fn new(key: &str, aspect: f32) -> Land {
        let seed = hash(key);
        // güneş yazının (sol alt) karşısında: sağda
        let hills = (0..LAYERS)
            .map(|i| {
                let n = i as f32 / (LAYERS - 1) as f32;
                Hill {
                    block: 0.0075 + 0.0085 * n,
                    base: 0.40 - 0.31 * n,
                    amp: 0.30 - 0.13 * n,
                    freq: 1.5 + 0.9 * n,
                    seed: seed.wrapping_add(1000 * (i as u64 + 1)),
                }
            })
            .collect();
        Land {
            seed,
            mood: &MOODS[(seed % MOODS.len() as u64) as usize],
            sun: (aspect * (0.56 + 0.26 * rnd(seed, 1)), 0.64 + 0.09 * rnd(seed, 2)),
            sun_r: 0.052 + 0.022 * rnd(seed, 3),
            hills,
        }
    }

    pub fn light(&self) -> C {
        self.mood.light
    }

    /// `i`. tepenin blok boyu (0 en uzak).
    pub fn block(&self, i: usize) -> f32 {
        self.hills[i].block
    }

    /// `i`. tepenin bu sütundaki yüksekliği, ağaçsız.
    pub fn ground(&self, i: usize, x: f32) -> f32 {
        self.hills[i].ground((x / self.hills[i].block).floor() as i64)
    }

    /// `i`. tepenin bu noktadaki rengi; tepe ya da ağaç yoksa `None`.
    pub fn hill(&self, i: usize, x: f32, up: f32) -> Option<C> {
        let (m, hill) = (self.mood, &self.hills[i]);
        let depth = hill.hit(x, up)?;
        let n = i as f32 / (LAYERS - 1) as f32;
        let mut col = mix(m.far, m.near, n.powf(0.8));
        // üst blok ışık alır; güneşe yakın sütunlar daha çok
        let near_sun = (-((x - self.sun.0) / 0.55).powi(2)).exp();
        if depth < 1.0 {
            col = mix(col, m.light, (0.10 + 0.26 * near_sun) * (1.0 - 0.45 * n));
        }
        // blok dokusu
        let cell = rnd(hill.seed ^ 13, (x / hill.block).floor() as i64 * 4099 + (up / hill.block).floor() as i64);
        let k = 1.0 + (cell - 0.5) * 0.10;
        col = [col[0] * k, col[1] * k, col[2] * k];
        // katlar arasında sis: tepenin eteği açılır
        let fog = smooth(hill.base + hill.amp * 0.75, hill.base - 0.06, up) * (0.62 - 0.50 * n);
        Some(mix(col, mix(m.low, m.mid, 0.35), fog))
    }

    /// Gökyüzü; `sun`: güneş ve halesi de.
    pub fn sky(&self, x: f32, up: f32, sun: bool) -> C {
        let (m, seed) = (self.mood, self.seed);
        let mut col = if up > 0.68 { mix(m.mid, m.top, smooth(0.68, 1.0, up)) } else { mix(m.low, m.mid, smooth(0.34, 0.70, up)) };
        // yıldızlar
        if m.stars > 0.0 {
            let (sx, sy) = ((x * 210.0).floor(), (up * 210.0).floor());
            let r = rnd(seed ^ 4242, sx as i64 * 7919 + sy as i64);
            if r > 0.9955 {
                col = mix(col, [1.0; 3], m.stars * smooth(0.52, 0.85, up) * (0.35 + 0.65 * (r - 0.9955) / 0.0045));
            }
        }
        // ince, bloklu bulut şeritleri
        let (cx, cy) = ((x * 46.0).floor() / 46.0, (up * 92.0).floor() / 92.0);
        let cloud = noise(seed ^ 31, cx * 3.0 + cy * 9.0) * 0.6 + noise(seed ^ 32, cx * 8.0 - cy * 21.0) * 0.4;
        let band = smooth(0.52, 0.66, cy) * smooth(0.94, 0.78, cy);
        col = mix(col, mix(m.low, m.light, 0.45), smooth(0.60, 0.74, cloud) * band * 0.34);
        if !sun {
            return col;
        }
        // kare güneş/ay ve halesi
        let (dx, dy) = ((x - self.sun.0).abs(), (up - self.sun.1).abs());
        let d = (dx * dx + dy * dy).sqrt();
        col = mix(col, m.light, 0.55 * (-(d / 0.20)).exp());
        if dx < self.sun_r && dy < self.sun_r {
            col = mix(m.light, [1.0; 3], 0.35);
        }
        col
    }

    fn scene(&self, x: f32, up: f32) -> C {
        (0..LAYERS).rev().find_map(|i| self.hill(i, x, up)).unwrap_or_else(|| self.sky(x, up, true))
    }
}

/// `key` için `w`×`h` manzara.
pub fn paint(key: &str, w: u32, h: u32) -> RgbImage {
    let land = Land::new(key, w as f32 / h as f32);
    let (seed, m, sun) = (land.seed, land.mood, land.sun);
    let water = 0.115;
    let scene = |x: f32, up: f32| land.scene(x, up);

    let threads = std::thread::available_parallelism().map_or(2, |n| n.get()).clamp(1, 4);
    let mut buf = vec![0u8; (w * h * 3) as usize];
    let rows = (h as usize).div_ceil(threads);
    std::thread::scope(|s| {
        for (t, part) in buf.chunks_mut(rows * w as usize * 3).enumerate() {
            let scene = &scene;
            s.spawn(move || {
                for (i, px) in part.chunks_exact_mut(3).enumerate() {
                    let (px_x, px_y) = ((i % w as usize) as f32 + 0.5, (t * rows + i / w as usize) as f32 + 0.5);
                    let (x, up) = (px_x / h as f32, 1.0 - px_y / h as f32);
                    let mut col = if up < water {
                        // su: tepenin yansıması, bloklu dalga kaymasıyla
                        let row = ((water - up) * 170.0).floor();
                        let shift = (rnd(seed ^ 61, row as i64 * 31 + (x * 9.0) as i64) - 0.5) * 0.02 * (1.0 + row * 0.2);
                        let refl = scene(x + shift, water + (water - up) * 2.4 + 0.02);
                        let glint = if rnd(seed ^ 62, row as i64 * 977 + (x * 60.0) as i64) > 0.93 { 0.22 } else { 0.0 };
                        let near = (-((x - sun.0) / 0.22).powi(2)).exp();
                        mix(mix(refl, m.near, 0.42), m.light, (glint + 0.10) * near)
                    } else {
                        scene(x, up)
                    };
                    // bant izini kıran çok hafif kumlama
                    let g = (rnd(seed ^ 9, i as i64 + (t * 1_000_003) as i64) - 0.5) / 180.0;
                    for (o, v) in px.iter_mut().zip(col.iter_mut()) {
                        *o = ((*v + g).clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                    }
                }
            });
        }
    });
    RgbImage::from_raw(w, h, buf).unwrap_or_else(|| RgbImage::from_pixel(w, h, Rgb([20, 20, 20])))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_pack_same_picture_and_different_packs_differ() {
        let a = paint("vulu-resmi", 160, 90);
        assert_eq!(a.dimensions(), (160, 90));
        assert_eq!(a, paint("vulu-resmi", 160, 90));
        assert_ne!(a, paint("kendi-paketim", 160, 90));
    }

    /// Göz denetimi: `VULU_SCENERY_OUT=<klasör> cargo test -p vulu scenery -- --ignored`
    #[test]
    #[ignore = "resim yazar"]
    fn write_samples() {
        let out = std::path::PathBuf::from(std::env::var("VULU_SCENERY_OUT").unwrap());
        let (w, h) = (640u32, 360u32);
        let mut sheet = RgbImage::new(w * 2, h * 3);
        let mut seen = std::collections::HashSet::new();
        for i in 0.. {
            let key = format!("paket-{i}");
            let mood = hash(&key) % 6;
            if !seen.insert(mood) {
                continue;
            }
            let n = seen.len() as u32 - 1;
            image::imageops::replace(&mut sheet, &paint(&key, w, h), i64::from(n % 2 * w), i64::from(n / 2 * h));
            if seen.len() == 6 {
                break;
            }
        }
        sheet.save(out.join("scenery.png")).unwrap();
        let t = std::time::Instant::now();
        paint("sure", 1600, 900);
        println!("1600x900: {} ms", t.elapsed().as_millis());
    }
}
