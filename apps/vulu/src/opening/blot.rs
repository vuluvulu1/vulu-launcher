//! 2. açılış, "mürekkep damlası": kâğıda iri bir damla düşer, sıçrar ve dallanarak yayılır; yayıldığı yerde launcher'ın
//! manzarası belirir. "vulu" mürekkep tutmaz, kâğıt renginde kalır.

use slint::Rgba8Pixel;

use super::draw::{self, C, Picture, add, ease_out, fall, fbm, lerp, mix, mul, noise, ss};
use super::word::{Rect, Word};

/// Damlanın kâğıda değdiği an.
const HIT: f32 = 0.34;

/// Mürekkebin bir pikselde hiç değişmeyen özellikleri.
#[derive(Clone, Copy, Default)]
struct Spot {
    paper: C,
    /// Damlanın düştüğü yere uzaklık.
    far: f32,
    /// Sıçrama dikenleri ve dallanma.
    spike: f32,
    branch: f32,
    /// İçteki belirmenin düzensizliği.
    bleed: f32,
    gloss: f32,
    wash: [f32; 2],
}

/// Çevreye saçılan damla: uzaklığı, yeri, yarıçapı.
struct Drop {
    far: f32,
    x: f32,
    y: f32,
    r: f32,
}

pub struct Blot {
    w: usize,
    h: usize,
    spots: Vec<Spot>,
    drops: Vec<Drop>,
    word: Word,
    scene: Option<Picture>,
}

impl Blot {
    pub fn new(w: usize, h: usize) -> Blot {
        let spots = draw::map(w, h, |x, y| {
            let (px, py) = ((x as f32 + 0.5 - w as f32 / 2.0) / h as f32, (y as f32 + 0.5) / h as f32 - 0.5);
            let (lx, ly) = (px + 0.35, py + 0.32);
            let paper = mul(draw::warm_paper(px, py), 0.74 + 0.42 * (-(lx * lx + ly * ly) * 1.4).exp());
            let wash = [fbm(px * 3.2 + 1.0, py * 3.2 + 1.0), fbm(px * 3.2 + 8.0, py * 3.2 + 8.0)];
            let (a, b) = wash.into();
            let branch = (fbm(px * 3.4 + a * 2.2, py * 3.4 + b * 2.2) - 0.5) * 0.62 + (fbm(px * 11.0 + a * 3.0, py * 11.0 + b * 3.0) - 0.5) * 0.16;
            let far = px.hypot(py);
            let (dx, dy) = (px / (far + 1e-4), py / (far + 1e-4));
            let spike = 0.17 * noise(dx * 7.0 + 31.4, dy * 7.0 + 17.6).powi(5) + 0.05 * noise(dx * 15.0 + 40.3, dy * 15.0 + 43.7).powi(4);
            Spot {
                paper,
                far,
                spike,
                branch,
                bleed: (fbm(px * 5.0 + 0.4, py * 5.0 + 0.4) - 0.5) * 0.25,
                gloss: 0.34 * ss(0.36, 0.72, fbm(px * 6.0 + a * 2.0, py * 6.0 + b * 2.0)).powi(3),
                wash,
            }
        });
        let rnd = |i: i32, k: i32| noise(i as f32 * 3.0 + 0.0, k as f32 * 5.0);
        let drops = (0..34)
            .map(|i| {
                let (a, far) = (rnd(i, 3) * std::f32::consts::TAU, 0.16 + 0.62 * rnd(i, 9).powf(1.4));
                let r = (0.004 + 0.016 * rnd(i, 5).powi(2)) * (1.3 - far);
                Drop { far, x: a.cos() * 1.15 * far, y: a.sin() * 0.85 * far, r }
            })
            .collect();
        Blot { w, h, spots, drops, word: Word::new(), scene: None }
    }

    /// Mürekkebin altından çıkan ekran (karenin boyutunda).
    pub fn set_scene(&mut self, p: Picture) {
        self.scene = Some(p);
    }

    pub fn word_at(&self) -> Rect {
        Rect::around(self.w as f32 * 0.5, self.h as f32 * 0.5, self.w as f32 * 0.46 / 1706.7)
    }

    /// `word`: yazı bu karede çizilsin mi.
    pub fn frame(&self, z: f32, word: bool, out: &mut [Rgba8Pixel]) {
        let (w, h) = (self.w, self.h);
        let size = h as f32;
        // çarpınca kâğıt titrer (tam piksel)
        let since = (z - HIT).max(0.0);
        let jolt = if z >= HIT { 0.006 * size * (-since * 14.0).exp() } else { 0.0 };
        let (jx, jy) = (((z * 90.0).sin() * jolt).round() as i32, ((z * 77.0).cos() * jolt).round() as i32);
        let rect = self.word_at();
        let unit = rect.unit();
        let near_word = rect.reach();
        let wet = z >= HIT && self.scene.is_some();
        let fell = (z / HIT).clamp(0.0, 1.0).powi(2);
        let radius = 0.10 * ease_out(since / 0.10) + 0.20 * ease_out(since / 0.7) + 1.35 * (since / 1.45).clamp(0.0, 1.0).powf(2.1);
        let (spiky, branchy) = (2.0 * ease_out(since / 0.12), (radius * 1.3).min(0.75));
        let clear = ss(1.95, 2.3, z);
        let warm = ss(1.3, 1.9, z);
        let (emboss, shadow) = (ss(0.0, 0.2, z), 0.22 * ss(1.2, 1.8, z));
        draw::rows(out, w, |y, row| {
            let sy = (y as i32 + jy).clamp(0, h as i32 - 1) as usize;
            let py = (sy as f32 + 0.5) / size - 0.5;
            let near: Vec<&Drop> =
                self.drops.iter().filter(|d| wet && since > d.far * 0.22 && (py - d.y).abs() < d.r + 0.03).collect();
            for (x, o) in row.iter_mut().enumerate() {
                let sx = (x as i32 + jx).clamp(0, w as i32 - 1) as usize;
                let s = &self.spots[sy * w + sx];
                let px = (sx as f32 + 0.5 - w as f32 / 2.0) / size;
                let paper = s.paper;
                let mut c = paper;
                let ink = if !near_word.0.contains(&sx) || !near_word.1.contains(&sy) {
                    None
                } else {
                    let (lx, ly) = rect.letter(sx as f32 + 0.5, sy as f32 + 0.5);
                    self.word.at(lx, ly).map(|i| (i, lx, ly))
                };
                // kâğıda önceden bastırılmış iz
                if let Some((_, lx, ly)) = ink
                    && clear < 1.0
                {
                    let soft = |d: f32| self.word.at(lx + d, ly + d * 1.6).map_or(0.0, |i| ss(13.0, -13.0, i.edge));
                    c = mul(c, 1.0 + 0.5 * (soft(4.0) - soft(-4.0)) * emboss);
                }
                if !wet {
                    self.falling(z.min(HIT), fell, px, py, &mut c);
                } else {
                    let g0 = s.far - radius - s.spike * spiky - s.branch * branchy;
                    let mut g = g0;
                    for d in &near {
                        let open = 1.0 - ss(d.far * 0.22, d.far * 0.22 + 0.03, since);
                        g = g.min((px - d.x).hypot(py - d.y) - d.r + open * 9.0);
                    }
                    let small = g < g0;
                    if g0 > 0.0 {
                        c = mul(c, 1.0 - 0.25 * fall(g0 * 26.0));
                    }
                    if small && g > 0.0 {
                        c = mul(c, 1.0 - 0.20 * fall(g * 120.0));
                    }
                    let cover = ss(0.004, -0.004, g);
                    if cover > 0.0 {
                        // ıslak mürekkep: kenarda koyu halka, ışık yansıması
                        let mut m = add([0.055, 0.034, 0.034], [0.20, 0.10, 0.05], s.wash[0] * 0.6);
                        m = add(m, [1.0, 0.72, 0.42], s.gloss);
                        m = mul(m, 1.0 - 0.35 * fall(g.abs() * 60.0));
                        if !small {
                            let t = (g + 0.012) / 0.006;
                            m = add(m, [1.0, 0.80, 0.52], 0.30 * fall(t * t));
                        }
                        let seen = ss(-0.10, -0.42, g + s.bleed);
                        if let Some(scene) = self.scene.as_ref().filter(|_| seen > 0.0) {
                            let full = ss(-0.35, -0.85, g);
                            let wave = 0.05 * (1.0 - full);
                            let mut a = if full >= 1.0 {
                                scene.at(x, y)
                            } else {
                                scene.smooth(
                                    x as f32 + 0.5 + (s.wash[0] - 0.5) * wave * w as f32,
                                    y as f32 + 0.5 + (s.wash[1] - 0.5) * wave * size,
                                )
                            };
                            if full < 1.0 {
                                let b = draw::sepia(a);
                                a = mix([b[0] * 0.72, b[1] * 0.62, b[2] * 0.55], a, full);
                                a = add(a, [1.0, 0.66, 0.34], 0.10 * (1.0 - full));
                            }
                            m = mix(m, a, seen);
                        }
                        c = mix(c, m, cover);
                    }
                    if clear > 0.0
                        && let Some(scene) = &self.scene
                    {
                        c = mix(c, scene.at(x, y), clear);
                    }
                }
                if let Some((i, ..)) = ink.filter(|_| word && wet) {
                    c = mul(c, 1.0 - shadow * i.shade(2.5, 26.0));
                    c = mix(c, mix(paper, [1.0, 0.95, 0.85], warm), i.amount(2.5, unit));
                }
                *o = draw::pixel(c, 1.0, y * w + x);
            }
        });
    }

    /// Damla yukarıdan düşer; gölgesi ona yaklaşır.
    fn falling(&self, z: f32, fell: f32, px: f32, py: f32, c: &mut C) {
        let up = 1.0 - fell;
        let shade = (px - 0.26 * up).hypot(py - 0.22 * up) - 0.03;
        if shade < 0.10 {
            *c = mul(*c, 1.0 - 0.60 * ss(0.10, 0.0, shade) * (0.20 + 0.80 * fell));
        }
        let (dx, dy) = (px + 0.05 * up, py + 0.10 * up);
        let far = dx.hypot(dy);
        if far > 0.22 {
            return;
        }
        let a = dy.atan2(dx);
        let wobble = 1.0 + 0.07 * (a * 2.0 + z * 26.0).sin() * up + 0.03 * (a * 3.0 - z * 19.0).sin();
        let r = lerp(0.17, 0.050, fell) * wobble;
        let (nx, ny) = (dx / r, dy / r);
        let n = nx.hypot(ny);
        // camsı yansıma: sol üstte hilal, sağ altta nokta
        let moon = ss(0.78, 0.70, n) * ss(0.74, 0.86, (nx - 0.16).hypot(ny - 0.18)) * ss(0.2, -0.5, nx + ny);
        let mut d = add([0.050, 0.032, 0.032], [1.0, 0.90, 0.72], moon * 0.85);
        d = add(d, [1.0, 0.93, 0.8], ss(0.10, 0.04, (nx - 0.38).hypot(ny - 0.40)) * 0.35);
        d = add(d, [0.45, 0.24, 0.10], ss(0.55, 1.0, n) * (nx + ny).max(0.0) * 0.40);
        *c = mix(*c, d, ss(0.004, -0.004, far - r));
    }
}
