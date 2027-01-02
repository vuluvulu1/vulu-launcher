//! Açılış karelerinin ortak araçları: renk, gürültü, çok çekirdekli doldurma.

use image::RgbImage;
use slint::Rgba8Pixel;

pub type C = [f32; 3];

pub fn mix(a: C, b: C, t: f32) -> C {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

pub fn mul(a: C, k: f32) -> C {
    [a[0] * k, a[1] * k, a[2] * k]
}

/// `a + b * k`
pub fn add(a: C, b: C, k: f32) -> C {
    [a[0] + b[0] * k, a[1] + b[1] * k, a[2] + b[2] * k]
}

pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// `a` → 0, `b` → 1, yumuşak; `a > b` olabilir.
pub fn ss(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Yavaş başlar, yavaş biter.
pub fn ease_io(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    if x < 0.5 { 4.0 * x * x * x } else { 1.0 - (-2.0 * x + 2.0).powi(3) / 2.0 }
}

pub fn ease_out(x: f32) -> f32 {
    1.0 - (1.0 - x.clamp(0.0, 1.0)).powi(3)
}

/// e^-x (x ≥ 0) için çabuk yaklaşım; gölge ve hale içindir.
pub fn fall(x: f32) -> f32 {
    let t = x * 0.125;
    let t = 1.0 / (1.0 + t + 0.5 * t * t);
    let t = t * t;
    let t = t * t;
    t * t
}

fn hash(x: i32, y: i32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x9E37_79B1) ^ (y as u32).wrapping_mul(0x85EB_CA77);
    h = (h ^ (h >> 15)).wrapping_mul(0x2C1B_3C6D);
    h = (h ^ (h >> 12)).wrapping_mul(0x297A_2D39);
    (h ^ (h >> 15)) as f32 / u32::MAX as f32
}

/// Aşağı yuvarlama; `f32::floor` temel x86'da işlev çağrısıdır.
pub fn floor(x: f32) -> i32 {
    let i = x as i32;
    i - i32::from(x < i as f32)
}

/// 0..1 yumuşak gürültü.
pub fn noise(x: f32, y: f32) -> f32 {
    let (i, j) = (floor(x), floor(y));
    let (u, v) = (x - i as f32, y - j as f32);
    let (u, v) = (u * u * (3.0 - 2.0 * u), v * v * (3.0 - 2.0 * v));
    lerp(lerp(hash(i, j), hash(i + 1, j), u), lerp(hash(i, j + 1), hash(i + 1, j + 1), u), v)
}

/// Beş katlı gürültü (ortası ~0,48).
pub fn fbm(mut x: f32, mut y: f32) -> f32 {
    let (mut v, mut a) = (0.0, 0.5);
    for _ in 0..5 {
        v += a * noise(x, y);
        (x, y) = (1.6 * x - 1.2 * y + 3.7, 1.2 * x + 1.6 * y + 3.7);
        a *= 0.5;
    }
    v
}

/// Lamba vurmuş sıcak kâğıt (1. ve 2. açılış); `p`: ortası (0, 0), yüksekliği 1.
pub fn warm_paper(px: f32, py: f32) -> C {
    let (w1, w2) = (fbm(px * 9.0, py * 9.0) * 9.0, fbm(px * 7.0, py * 7.0) * 8.0);
    let fiber = (noise(px * 260.0 + w1, py * 34.0 + w1) + noise(px * 40.0 + w2, py * 300.0 + w2)) * 0.5;
    mul([0.80, 0.655, 0.465], 1.0 + (fiber - 0.5) * 0.13 + (fbm(px * 5.0 + 2.0, py * 5.0 + 2.0) - 0.5) * 0.20)
}

/// Sepya mürekkep.
pub fn sepia(c: C) -> C {
    let g = c[0] * 0.30 + c[1] * 0.59 + c[2] * 0.11;
    mix([0.17, 0.095, 0.055], [0.93, 0.77, 0.54], ss(0.0, 0.85, g * 1.05))
}

/// Kare çizen iş parçacığı sayısı: çekirdeklerin üçte ikisi.
pub fn threads() -> usize {
    std::thread::available_parallelism().map_or(2, |n| n.get() * 2 / 3).clamp(1, 8)
}

/// Satırları çekirdeklere bölüştürür; `row(y, satır)`.
pub fn rows<T: Send>(out: &mut [T], w: usize, row: impl Fn(usize, &mut [T]) + Sync) {
    let n = threads();
    if n == 1 {
        return out.chunks_exact_mut(w).enumerate().for_each(|(y, r)| row(y, r));
    }
    // üst ve alt yarının yükü farklı: satır öbekleri sırayla dağıtılır
    const BLOCK: usize = 8;
    let mut parts: Vec<Vec<(usize, &mut [T])>> = (0..n).map(|_| Vec::new()).collect();
    for (i, part) in out.chunks_mut(w * BLOCK).enumerate() {
        parts[i % n].push((i * BLOCK, part));
    }
    std::thread::scope(|s| {
        for part in parts {
            let row = &row;
            s.spawn(move || {
                for (y0, block) in part {
                    for (y, r) in block.chunks_exact_mut(w).enumerate() {
                        row(y0 + y, r);
                    }
                }
            });
        }
    });
}

/// Her piksel için bir değer (bir kez hesaplanan haritalar).
pub fn map<T: Send + Clone + Default>(w: usize, h: usize, f: impl Fn(usize, usize) -> T + Sync) -> Vec<T> {
    let mut out = vec![T::default(); w * h];
    rows(&mut out, w, |y, r| r.iter_mut().enumerate().for_each(|(x, o)| *o = f(x, y)));
    out
}

/// Renk → piksel; `n`: bant izini kıran kumlama için piksel sırası.
pub fn pixel(c: C, a: f32, n: usize) -> Rgba8Pixel {
    let g = ((n.wrapping_mul(0x9E37_79B1) >> 8) & 255) as f32 / 255.0;
    let q = |v: f32| (v.clamp(0.0, 1.0) * 254.5 + g) as u8;
    Rgba8Pixel { r: q(c[0]), g: q(c[1]), b: q(c[2]), a: (a.clamp(0.0, 1.0) * 255.0 + 0.5) as u8 }
}

/// Örneklenen resim.
#[derive(Clone)]
pub struct Picture {
    pub w: usize,
    pub h: usize,
    pub px: Vec<[u8; 3]>,
}

impl Picture {
    pub fn new(i: &RgbImage) -> Picture {
        Picture { w: i.width() as usize, h: i.height() as usize, px: i.as_raw().as_chunks::<3>().0.to_vec() }
    }

    pub fn at(&self, x: usize, y: usize) -> C {
        let p = self.px[y.min(self.h - 1) * self.w + x.min(self.w - 1)];
        [p[0] as f32 / 255.0, p[1] as f32 / 255.0, p[2] as f32 / 255.0]
    }

    /// Ara değerli; kenar dışı en yakın kenardır. Piksel birimi.
    pub fn smooth(&self, x: f32, y: f32) -> C {
        let (x, y) = ((x - 0.5).clamp(0.0, self.w as f32 - 1.0), (y - 0.5).clamp(0.0, self.h as f32 - 1.0));
        let (i, j) = (x as i32 as usize, y as i32 as usize);
        let (u, v) = (x - i as f32, y - j as f32);
        let (k, right, down) = (j * self.w + i, usize::from(i + 1 < self.w), if j + 1 < self.h { self.w } else { 0 });
        let (a, b, c, d) = (self.px[k], self.px[k + right], self.px[k + down], self.px[k + down + right]);
        let (ka, kb, kc, kd) = ((1.0 - u) * (1.0 - v) / 255.0, u * (1.0 - v) / 255.0, (1.0 - u) * v / 255.0, u * v / 255.0);
        [0, 1, 2].map(|i| a[i] as f32 * ka + b[i] as f32 * kb + c[i] as f32 * kc + d[i] as f32 * kd)
    }
}
