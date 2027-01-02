//! 1. açılış, "manzara ayağa kalkar": boş kâğıdın altından paketin manzarası kesilmiş kâğıt gibi kat kat yükselir, güneş
//! doğunca renkler güneşten yayılır; imza gökyüzüne yazılır. Kendi resmi olan pakette katlar o resimden kesilir.

use slint::Rgba8Pixel;

use super::draw::{self, C, Picture, add, ease_io, fall, lerp, mix, mul, ss};
use super::word::{Rect, Word};
use crate::scenery::{LAYERS, Land};

/// Manzaranın çizildiği en-boy oranı (`scenery::paint`, 1600×900).
const WIDE: f32 = 16.0 / 9.0;
/// Lif dokusunun kenarı (ikinin kuvveti).
const TILE: usize = 512;
/// Katın sol ve sağdaki payı (sütun): katlar yerine otururken kayar.
const PAD: i32 = 24;

/// Kesilmiş bir kat: blok blok renk; saydam blok boştur.
struct Layer {
    block: f32,
    cols: i32,
    rows: i32,
    cells: Vec<C>,
    solid: Vec<bool>,
}

impl Layer {
    /// Yatay yer → sütun; dışarısı en kenardaki (boş) sütundur.
    fn col(&self, x: f32) -> u32 {
        ((x / self.block).floor() as i32 + PAD).clamp(0, self.cols - 1) as u32
    }

    /// Yükseklik → satırın ilk bloğu; yukarısı en üstteki (boş) satırdır.
    fn row(&self, up: f32) -> usize {
        (((up / self.block).floor() as i32).clamp(0, self.rows - 1) * self.cols) as usize
    }
}

/// Katın bu karedeki yeri.
struct Pose {
    scale: f32,
    side: f32,
    down: f32,
    /// Karenin her sütununda katın sütunu: kendisi, kenar çizgisi için komşusu ve iki gölge örneği.
    cols: Vec<[u32; 4]>,
}

struct Show {
    layers: Vec<Layer>,
    sky: Vec<C>,
    /// Paketin kendi resmi, karenin boyutunda.
    photo: Option<Picture>,
    sun: (f32, f32),
    sun_r: f32,
    light: C,
}

pub struct Hills {
    w: usize,
    h: usize,
    paper: Vec<C>,
    /// Kenarlara doğru koyulma.
    dark: Vec<f32>,
    /// Kâğıt lifi: döşenen küçük doku.
    fiber: Vec<f32>,
    word: Word,
    show: Option<Show>,
}

/// Karedeki noktanın manzaradaki yeri; manzara kareyi ortalanıp doldurur.
fn place(w: usize, h: usize, x: f32, y: f32) -> (f32, f32) {
    let fit = (WIDE / (w as f32 / h as f32)).min(1.0) / h as f32;
    (WIDE / 2.0 + (x - w as f32 / 2.0) * fit, 0.5 - (y - h as f32 / 2.0) * fit)
}

impl Hills {
    pub fn new(w: usize, h: usize) -> Hills {
        let paper = draw::map(w, h, |x, y| {
            let (px, py) = ((x as f32 + 0.5 - w as f32 / 2.0) / h as f32, (y as f32 + 0.5) / h as f32 - 0.5);
            draw::warm_paper(px, py)
        });
        let dark = draw::map(w, h, |x, y| {
            let (px, py) = ((x as f32 + 0.5 - w as f32 / 2.0) / h as f32, (y as f32 + 0.5) / h as f32 - 0.5);
            0.40 * ss(0.45, 1.05, (px * 0.78).hypot(py * 1.05))
        });
        let fiber = draw::map(TILE, TILE, |x, y| 0.92 + 0.16 * draw::noise(x as f32 * 0.47, y as f32 * 0.094));
        Hills { w, h, paper, dark, fiber, word: Word::new(), show: None }
    }

    /// `photo`: paketin kendi resmi (karenin boyutunda); yoksa `key`in çizilen manzarası.
    pub fn set_scene(&mut self, key: &str, photo: Option<Picture>) {
        let (w, h) = (self.w, self.h);
        let land = Land::new(key, WIDE);
        let layers = (0..LAYERS)
            .map(|i| {
                let block = land.block(i);
                let (cols, rows) = ((WIDE / block).ceil() as i32 + 2 * PAD, (0.85 / block) as i32);
                let cells = draw::map(cols as usize, rows as usize, |c, r| {
                    let (x, up) = ((c as i32 - PAD) as f32 * block + block / 2.0, r as f32 * block + block / 2.0);
                    if c == 0 || c as i32 == cols - 1 || r as i32 == rows - 1 {
                        return None;
                    }
                    // resimde tepelerin yalnız çizgisi kullanılır
                    if photo.is_some() { (up <= land.ground(i, x)).then_some([0.0; 3]) } else { land.hill(i, x, up) }
                });
                let solid = cells.iter().map(Option::is_some).collect();
                Layer { block, cols, rows, cells: cells.into_iter().map(Option::unwrap_or_default).collect(), solid }
            })
            .collect();
        let sky = draw::map(w, h, |x, y| match &photo {
            Some(p) => p.at(x, y),
            None => {
                let (x, up) = place(w, h, x as f32 + 0.5, y as f32 + 0.5);
                land.sky(x, up, false)
            }
        });
        let (sun, sun_r, light) = match &photo {
            Some(p) => (brightest(p), 0.0, [1.0, 0.95, 0.84]),
            None => (land.sun, land.sun_r, land.light()),
        };
        self.show = Some(Show { layers, sky, photo, sun, sun_r, light });
    }

    /// Yazının yeri (karenin pikseli).
    pub fn word_at(&self) -> Rect {
        let (w, h) = (self.w as f32, self.h as f32);
        Rect::around(w * 0.5 - h * 0.19, h * 0.265, w * 0.42 / 1706.7)
    }

    /// `z` saniyedeki kare; `written`: kalemin yazdığı oran, yazı ayrıca çiziliyorsa `None`.
    pub fn frame(&self, z: f32, written: Option<f32>, out: &mut [Rgba8Pixel]) {
        let (w, h) = (self.w, self.h);
        let size = h as f32;
        let rect = self.word_at();
        let unit = rect.unit();
        let nib = written.filter(|p| *p > 0.0 && *p < 1.0).map(|p| self.word.nib(p));
        let edge_dark = 1.0 - ss(1.8, 2.4, z);
        let near_word = rect.reach();
        let (spin_sin, spin_cos) = (z * 1.6).sin_cos();
        // kat aralıkları: yerlerine otururken kamera hafifçe geri çekilir
        let away = 1.0 - ease_io((z - 0.05) / 2.0);
        let wash = ease_io((z - 0.95) / 1.05);
        let cut = 1.0 - ss(1.7, 2.4, z);
        let fit = (WIDE / (w as f32 / size)).min(1.0) / size;
        let poses: Vec<Option<Pose>> = (0..LAYERS)
            .map(|i| {
                let layer = &self.show.as_ref()?.layers[i];
                let n = i as f32 / (LAYERS - 1) as f32;
                let t = (z - 0.12 - 0.17 * i as f32).max(0.0);
                let up = 1.0 - (-6.2 * t).exp() * ((5.0 * t).cos() + 1.24 * (5.0 * t).sin());
                let (scale, side) = (1.0 / (1.0 + (0.03 + 0.13 * n) * away), (n - 0.3) * 0.16 * away);
                let cols = (0..w).map(|x| {
                    let lx = (x as f32 + 0.5 - w as f32 / 2.0) * fit * scale + WIDE / 2.0 + side;
                    [0.0, -0.0022, 0.0045, 0.0115].map(|d| layer.col(lx + d))
                });
                (t > 0.0).then(|| Pose { scale, side, down: (1.0 - up) * (0.80 - 0.50 * n), cols: cols.collect() })
            })
            .collect();
        let risen = 1.0 - (1.0 - ((z - 0.45) / 1.05).clamp(0.0, 1.0)).powi(3);
        let ray_k = 0.22 * ss(0.45, 0.9, z) * (1.0 - ss(1.7, 2.3, z));
        let photo = self.show.as_ref().is_some_and(|s| s.photo.is_some());
        // resimde ışık yerinde kalmaz: resim kendi hâliyle biter
        let halo = 0.55 * ss(0.45, 0.9, z) * if photo { cut } else { 1.0 };
        draw::rows(out, w, |y, row| {
            let up = 0.5 - (y as f32 + 0.5 - size / 2.0) * fit;
            // katların bu satırdaki yüksekliği ve blok satırları
            let lines: Vec<Option<(f32, [usize; 4])>> = (0..LAYERS)
                .map(|i| {
                    let (p, layer) = (poses[i].as_ref()?, &self.show.as_ref()?.layers[i]);
                    let lu = (up - 0.25) * p.scale + 0.25 + p.down;
                    Some((lu, [0.0, 0.0030, -0.0065, -0.0165].map(|d| layer.row(lu + d))))
                })
                .collect();
            for (x, o) in row.iter_mut().enumerate() {
                let i = y * w + x;
                let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
                let mut c = self.paper[i];
                let mut open = 0.0;
                if let Some(s) = &self.show {
                    let qx = WIDE / 2.0 + (fx - w as f32 / 2.0) * fit;
                    let sun_up = lerp(0.30, s.sun.1, risen);
                    let (dx, dy) = (qx - s.sun.0, up - sun_up);
                    let far = (dx * dx + dy * dy).sqrt();
                    // renk güneşten dışa yayılır
                    open = ss(0.0, 0.45, wash * 2.1 - far + 0.05);
                    // önden arkaya: görünen ilk kat ve önündekilerin ona düşen gölgesi
                    let mut shade = 1.0;
                    let mut hit = None;
                    for l in (0..LAYERS).rev() {
                        let (Some(pose), Some((lu, line))) = (&poses[l], &lines[l]) else { continue };
                        let (solid, cols) = (&s.layers[l].solid, &pose.cols[x]);
                        let cell = line[0] + cols[0] as usize;
                        if solid[cell] {
                            let rim = !solid[line[1] + cols[1] as usize];
                            hit = Some((l, (qx - WIDE / 2.0) * pose.scale + WIDE / 2.0 + pose.side, *lu, cell, rim));
                            break;
                        }
                        if cut > 0.0 {
                            let near = f32::from(solid[line[2] + cols[2] as usize]) + f32::from(solid[line[3] + cols[3] as usize]);
                            shade *= 1.0 - 0.17 * near * cut;
                        }
                    }
                    if let Some((l, lx, lu, cell, rim)) = hit {
                        let full = match &s.photo {
                            // resmin bu kata düşen parçası katla birlikte kayar
                            Some(p) => p.smooth(w as f32 / 2.0 + (lx - WIDE / 2.0) / fit, size / 2.0 - (lu - 0.5) / fit),
                            None => s.layers[l].cells[cell],
                        };
                        let mut ink = full;
                        if open < 1.0 {
                            let (tx, ty) = ((lx * 640.0) as usize % TILE, ((lu + 2.0) * 640.0) as usize % TILE);
                            let fiber = self.fiber[ty * TILE + tx];
                            // resimde katlar birbirinden tonuyla ayrılır
                            let tone = if s.photo.is_some() { 1.12 - 0.11 * l as f32 } else { 1.0 };
                            ink = mix(mul(draw::sepia(full), fiber * tone), full, open);
                        }
                        if cut > 0.0 && rim {
                            // kesik kenarın açık çizgisi
                            ink = add(ink, [0.42, 0.34, 0.24], cut * lerp(1.0, 0.55, open));
                        }
                        c = mul(ink, shade);
                    } else {
                        c = mix(c, s.sky[i], open);
                        c = mix(c, s.light, halo * fall(far / 0.20) * lerp(0.5, 1.0, open));
                        if ray_k > 0.0 && far < 1.4 {
                            // on iki ışın: yönün 12. kuvveti açının on iki katını verir
                            let sq = |(a, b): (f32, f32)| (a * a - b * b, 2.0 * a * b);
                            let n = (dx / (far + 1e-4), dy / (far + 1e-4));
                            let n2 = sq(n);
                            let (c12, s12) = sq(sq((n2.0 * n.0 - n2.1 * n.1, n2.0 * n.1 + n2.1 * n.0)));
                            let a = 0.5 + 0.5 * (s12 * spin_cos + c12 * spin_sin);
                            c = add(c, [1.0, 0.86, 0.55], a * a * a * fall(far * 2.2) * ray_k);
                        }
                        if s.sun_r > 0.0 && z > 0.4 {
                            let inside = ss(0.0035, -0.0005, dx.abs().max(dy.abs()) - s.sun_r) * ss(0.40, 0.55, z);
                            c = mix(c, mix([0.96, 0.55, 0.22], mix(s.light, [1.0; 3], 0.35), open), inside);
                        }
                        c = mul(c, shade);
                    }
                }
                if edge_dark > 0.0 {
                    c = mul(c, 1.0 - edge_dark * self.dark[i]);
                }
                if let Some(pen) = written.filter(|_| near_word.0.contains(&x) && near_word.1.contains(&y)) {
                    let (lx, ly) = rect.letter(fx, fy);
                    if let Some(ink) = self.word.at(lx, ly) {
                        if open > 0.0 {
                            c = mul(c, 1.0 - 0.34 * open * ink.shade(pen, 26.0));
                        }
                        c = mix(c, mix([0.20, 0.10, 0.055], [1.0, 0.97, 0.90], open), ink.amount(pen, unit));
                    }
                    if let Some(n) = nib {
                        let d = (lx - n.0).hypot(ly - n.1) * unit / size;
                        c = add(c, [1.0, 0.72, 0.40], 0.0016 / (d + 0.004) * ss(0.25, 0.02, d));
                    }
                }
                *o = draw::pixel(c, 1.0, i);
            }
        });
    }
}

/// Resmin üst yarısındaki en parlak yer (manzara ölçüsünde): ışık oradan yayılır.
fn brightest(p: &Picture) -> (f32, f32) {
    let mut best = (-1.0, (WIDE * 0.7, 0.72));
    for gy in 1..6 {
        for gx in 2..15 {
            let (cx, cy) = (gx as f32 / 16.0, gy as f32 / 12.0);
            let mut sum = 0.0;
            for s in 0..64 {
                let (ox, oy) = ((s % 8) as f32 / 8.0 - 0.5, (s / 8) as f32 / 8.0 - 0.5);
                let c = p.at(((cx + ox * 0.1) * p.w as f32) as usize, ((cy + oy * 0.14) * p.h as f32) as usize);
                sum += c[0] * 0.30 + c[1] * 0.59 + c[2] * 0.11;
            }
            // eşitlikte sağ: yazı soldadır
            let score = sum / 64.0 + cx * 0.06;
            if score > best.0 {
                best = (score, place(p.w, p.h, cx * p.w as f32, cy * p.h as f32));
            }
        }
    }
    best.1
}
