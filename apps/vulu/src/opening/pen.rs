//! 3. açılış, "kalemin peşinde": tek bir kamera hareketi. Kamera dolma kalemin ucunda başlar, çizgiyle koşar, geri
//! çekilince yazı görünür; çekilmeye devam edince kâğıdın kendisi küçülüp logonun yerine oturur, altından launcher çıkar.

use slint::Rgba8Pixel;

use super::draw::{self, C, Picture, add, ease_io, fall, fbm, lerp, mix, mul, noise, ss};
use super::word::{CENTER, Rect, Word};

/// Kâğıt yaprağının yarı boyu (harf birimi).
const SHEET: (f32, f32) = (1990.0, 1235.0);
/// Dokunun bir pikseli kaç harf birimi.
const TEXEL: f32 = 2.0;
/// Yaprağın köşeye gitmeye başladığı ve oturduğu an.
pub const GO: f32 = 2.02;
pub const GONE: f32 = 2.80;
/// Kalem ucunun boyu ve sapının sonu (harf birimi).
const NECK: f32 = 200.0;
const TAIL: f32 = 1092.0;

/// Kameranın bir anı: odak (harf birimi), yakınlık (piksel/harf birimi), odağın karedeki yeri.
struct Camera {
    at: (f32, f32),
    zoom: f32,
    on: (f32, f32),
}

pub struct Pen {
    w: usize,
    h: usize,
    paper: Picture,
    /// Uzaktan bakınca kullanılan dörtte bir boy.
    small: Picture,
    word: Word,
    /// Kalem ucunun yarı genişliği, boyunca.
    nib: [f32; 101],
    /// Logonun karedeki yeri.
    logo: Rect,
}

/// Kalemin `z` anında yazdığı oran: girerken ve çıkarken yavaş.
pub fn written(z: f32) -> f32 {
    let x = ((z - 0.14) / 1.36).clamp(0.0, 1.0);
    x - 0.045 * (x * std::f32::consts::TAU).sin()
}

/// Dolma kalem ucunun yandan çizgisi: iki eğri.
fn nib_shape() -> [f32; 101] {
    let mut out = [0.0; 101];
    let curves = [[(0.0, 0.0), (8.0, 22.0), (34.0, 70.0), (34.0, 120.0)], [(34.0, 120.0), (34.0, 150.0), (24.0, 170.0), (22.0, 200.0)]];
    for c in curves {
        for s in 0..=400 {
            let u = s as f32 / 400.0;
            let v = 1.0 - u;
            let b = [v * v * v, 3.0 * v * v * u, 3.0 * v * u * u, u * u * u];
            let (x, y) = c.iter().zip(b).fold((0.0, 0.0), |a, (p, k)| (a.0 + p.0 * k, a.1 + p.1 * k));
            out[((y / 2.0f32).round() as usize).min(100)] = x;
        }
    }
    out
}

impl Pen {
    /// `logo`: yazının biteceği yer (karenin pikseli).
    pub fn new(w: usize, h: usize, logo: Rect) -> Pen {
        let (tw, th) = ((SHEET.0 * 2.0 / TEXEL) as usize, (SHEET.1 * 2.0 / TEXEL) as usize);
        // leke ve lif yönü yavaş değişir: seyrek hesaplanıp aralanır
        const STEP: usize = 8;
        let (cw, ch) = (tw / STEP + 2, th / STEP + 2);
        let at = |x: f32, y: f32| ((x * TEXEL - SHEET.0 + CENTER.0) * 0.0019, (y * TEXEL - SHEET.1 + CENTER.1) * 0.0019);
        let coarse = draw::map(cw, ch, |x, y| {
            let (x, y) = at((x * STEP) as f32, (y * STEP) as f32);
            let bend = fbm(x * 0.6, y * 0.6) * 1.5;
            [fbm(x * 0.62 + 3.0 + bend, y * 0.62 + 1.0 + bend), fbm(x * 4.0, y * 4.0) * 6.0, fbm(x * 3.0, y * 3.0) * 5.0]
        });
        let px = draw::map(tw, th, |x, y| {
            let (i, j) = (x / STEP, y / STEP);
            let (u, v) = ((x % STEP) as f32 / STEP as f32, (y % STEP) as f32 / STEP as f32);
            let k = j * cw + i;
            let [stain, w1, w2] = mix(mix(coarse[k], coarse[k + 1], u), mix(coarse[k + cw], coarse[k + cw + 1], u), v);
            let (fx, fy) = at(x as f32, y as f32);
            let fiber = (noise(fx * 90.0 + w1, fy * 13.0 + w1) + noise(fx * 16.0 + w2, fy * 110.0 + w2)) * 0.5;
            let c = mix([0.20, 0.125, 0.074], [0.35, 0.222, 0.124], ss(0.25, 0.75, stain));
            let c = mul(c, (1.0 + (fiber - 0.5) * 0.34) * (1.0 - 0.14 * fall((stain - 0.5).abs() * 70.0)));
            c.map(|v| (v * 255.0 + 0.5) as u8)
        });
        let paper = Picture { w: tw, h: th, px };
        let (sw, sh) = (tw / 4, th / 4);
        let small = draw::map(sw, sh, |x, y| {
            let mut sum = [0u32; 3];
            for k in 0..16 {
                let p = paper.px[(y * 4 + k / 4) * tw + x * 4 + k % 4];
                (0..3).for_each(|i| sum[i] += p[i] as u32);
            }
            sum.map(|v| (v / 16) as u8)
        });
        Pen { w, h, paper, small: Picture { w: sw, h: sh, px: small }, word: Word::new(), nib: nib_shape(), logo }
    }

    fn camera(&self, z: f32) -> Camera {
        let (w, h) = (self.w as f32, self.h as f32);
        let px = (w / 1560.0).min(h / 960.0);
        let pen = written(z);
        // odak kalemin yumuşatılmış yolu: harfin iniş çıkışını değil gidişini izler
        let (mut fx, mut fy, mut n) = (0.0, 0.0, 0.0);
        for i in -6..=6i32 {
            let (a, b) = self.word.nib(pen + 0.01 + i as f32 * 0.016);
            let k = (7 - i.abs()) as f32;
            (fx, fy, n) = (fx + a * k, fy + b * k, n + k);
        }
        let back = ease_io((z - 1.12) / 0.82);
        let away = ease_io((z - GO) / (GONE - GO));
        let close = 3.1 - ss(0.0, 1.0, z / 1.2);
        let whole = ((close * px).ln() * (1.0 - back) + (0.4205 * px).ln() * back).exp();
        let end = self.logo.unit();
        let to = (self.logo.x + self.logo.w * 0.5, self.logo.y + self.logo.unit() * (CENTER.1 - crate::signature_paths::VIEW_Y));
        Camera {
            at: (lerp(fx / n, CENTER.0, back), lerp(fy / n, CENTER.1, back)),
            zoom: (whole.ln() * (1.0 - away) + end.ln() * away).exp(),
            on: (lerp(w * 0.5, to.0, away), lerp(h * (0.5 - 0.01 * back), to.1, away) - 0.035 * h * (away * std::f32::consts::PI).sin()),
        }
    }

    /// Yazının `z` anındaki yeri (karenin pikseli).
    pub fn word_at(&self, z: f32) -> Rect {
        let c = self.camera(z);
        Rect::around(c.on.0 + (CENTER.0 - c.at.0) * c.zoom, c.on.1 + (CENTER.1 - c.at.1) * c.zoom, c.zoom)
    }

    /// Kalem gövdesinin noktası (kalem ucundan, kalem boyunca): kenara uzaklığı ve parlaklığı.
    fn body(&self, x: f32, y: f32) -> Option<(f32, f32)> {
        if !(-12.0..TAIL).contains(&y) || x.abs() > 48.0 {
            return None;
        }
        if y >= NECK - 8.0 {
            let n = x / 30.0;
            let shine = 0.30 * (1.0 - ((n + 0.35) / 0.5).abs()).max(0.0) + 0.05;
            return Some((x.abs() - 30.0, shine * 0.9));
        }
        let t = y.max(0.0) / 2.0;
        let i = (t as usize).min(99);
        let half = lerp(self.nib[i], self.nib[i + 1], t - i as f32);
        let edge = x.abs() - half + (-y).max(0.0);
        let n = (x / half.max(1.0)).clamp(-1.0, 1.0);
        let mut shine = if n < 0.0 { lerp(1.0, 0.2, ((n + 0.4) / 0.6).abs().min(1.0)) } else { lerp(0.72, 0.12, n) };
        // yarık ve ortasındaki delik
        if y < 112.0 {
            shine *= ss(0.4, 1.6, x.abs());
        }
        shine *= ss(5.5, 8.0, x.hypot(y - 112.0));
        Some((edge, shine))
    }

    /// `word`: yazı bu karede çizilsin mi. Yaprağın dışı saydamdır (önden çarpılmış alfa).
    pub fn frame(&self, z: f32, word: bool, out: &mut [Rgba8Pixel]) {
        let (w, h) = (self.w, self.h);
        let size = h as f32;
        let cam = self.camera(z);
        let px = (w as f32 / 1560.0).min(size / 960.0);
        let close = cam.zoom / px;
        let pen = written(z);
        let tip = self.word.nib(pen);
        let lift = ss(0.0, 1.0, (z - 1.50) / 0.35);
        let tip = (tip.0 + lift * 420.0, tip.1 + lift * 260.0);
        let show_pen = z < 1.95;
        let (sin, cos) = (-0.62f32).sin_cos();
        let grow = 1.0 / (1.0 + lift * 0.5);
        let away = ease_io((z - GO) / (GONE - GO));
        let gone = 1.0 - ss(0.70, 1.0, away);
        let wet = ss(0.5, 1.6, close);
        let tex = if cam.zoom < 0.22 { (&self.small, TEXEL * 4.0) } else { (&self.paper, TEXEL) };
        draw::rows(out, w, |y, row| {
            let fy = y as f32 + 0.5;
            let wy = (fy - cam.on.1) / cam.zoom + cam.at.1;
            for (x, o) in row.iter_mut().enumerate() {
                let fx = x as f32 + 0.5;
                let wx = (fx - cam.on.0) / cam.zoom + cam.at.0;
                let out_by = ((wx - CENTER.0).abs() - SHEET.0).max((wy - CENTER.1).abs() - SHEET.1) * cam.zoom;
                let sheet = ss(1.5, -0.5, out_by) * gone;
                if sheet <= 0.0 {
                    // yaprağın launcher'a düşen gölgesi
                    let a = 0.50 * fall(out_by.max(0.0) * 0.022) * (1.0 - away);
                    *o = Rgba8Pixel { r: 0, g: 0, b: 0, a: (a * 255.0) as u8 };
                    continue;
                }
                let mut c: C = tex.0.smooth((wx - CENTER.0 + SHEET.0) / tex.1, (wy - CENTER.1 + SHEET.1) / tex.1);
                let (lx, ly) = ((fx - w as f32 * 0.5) / size + 0.30, fy / size - 0.5 + 0.28);
                c = mul(c, 0.72 + 1.0 * fall((lx * lx + ly * ly) * 2.0));
                let ink = if word { self.word.at(wx, wy) } else { None };
                if word {
                    if let Some(s) = self.word.at(wx - 9.0, wy - 14.0) {
                        c = mul(c, 1.0 - 0.45 * s.shade(pen, 16.0) * ss(0.1, 0.5, close));
                    }
                    if let Some(i) = ink {
                        let a = i.amount(pen, cam.zoom);
                        if a > 0.0 {
                            c = mix(c, self.ink(wx, wy, i.edge, wet), a);
                        }
                    }
                }
                if out_by > -12.0 && away > 0.0 {
                    c = add(c, [0.25, 0.17, 0.09], fall(out_by.abs() * 0.5) * ss(0.0, 0.05, away));
                }
                if show_pen {
                    let local = |dx: f32, dy: f32| {
                        let (ex, ey) = ((wx - tip.0 - dx) * grow, (wy - tip.1 - dy) * grow);
                        (ex * cos + ey * sin, ey * cos - ex * sin)
                    };
                    let (bx, by) = local(16.0 + 26.0 * lift, 24.0 + 30.0 * lift);
                    if let Some((edge, _)) = self.body(bx, by) {
                        c = mul(c, 1.0 - 0.45 * ss(11.0, -11.0, edge));
                    }
                    let (bx, by) = local(0.0, 0.0);
                    if let Some((edge, shine)) = self.body(bx, by) {
                        c = mix(c, mix([0.30, 0.18, 0.07], [1.0, 0.86, 0.56], shine), (0.5 - edge / grow * cam.zoom).clamp(0.0, 1.0));
                    }
                }
                *o = draw::pixel(mul(c, sheet), sheet, y * w + x);
            }
        });
    }

    /// Islak mürekkebin rengi: harfin kenarı yuvarlak, ışık sol üstten.
    fn ink(&self, x: f32, y: f32, edge: f32, wet: f32) -> C {
        const FLAT: C = [0.98, 0.94, 0.86];
        if wet <= 0.0 {
            return FLAT;
        }
        let e = |dx: f32, dy: f32| self.word.at(x + dx, y + dy).map_or(edge, |i| i.edge);
        let (gx, gy) = ((e(1.5, 0.0) - e(-1.5, 0.0)) / 3.0, (e(0.0, 1.5) - e(0.0, -1.5)) / 3.0);
        // kenardan içeri doğru düzleşir
        let steep = (1.0 - (-edge / 20.0).clamp(0.0, 1.0)).powi(2) * 1.5 * wet;
        let (nx, ny) = (gx * steep, gy * steep);
        let k = 1.0 / (nx * nx + ny * ny + 1.0).sqrt();
        let (nx, ny, nz) = (nx * k, ny * k, k);
        const LIGHT: C = [-0.523, -0.618, 0.589];
        let lit = nx * LIGHT[0] + ny * LIGHT[1] + nz * LIGHT[2];
        let gloss = (2.0 * lit * nz - LIGHT[2]).max(0.0).powi(16);
        let c = mix(FLAT, mul([0.95, 0.72, 0.40], 0.50 + 0.55 * lit.max(0.0)), wet * 0.75);
        add(c, [1.0, 0.95, 0.85], gloss * wet * 0.9)
    }
}
