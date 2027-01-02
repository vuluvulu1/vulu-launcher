//! El yazısı "vulu": harflerin kenar uzaklığı ve her noktadan kalemin ne zaman geçtiği. Bir kez hesaplanır; her karede
//! mürekkep yalnız bu iki sayıya bakılarak çizilir, yakınlaşınca da keskin kalır.

use super::draw;
use crate::signature_paths::{LETTERS, VIEW_W, VIEW_X, VIEW_Y};

type P = (f32, f32);

/// Yazının ortası (harf birimi).
pub const CENTER: P = (657.0, -300.0);
const X0: f32 = -60.0;
const Y0: f32 = -700.0;
const W: usize = 1440;
const H: usize = 760;
/// Bu uzaklıktan ötesi aynı sayılır.
const FAR: f32 = 48.0;
/// Hesap karoları.
const TILE: usize = 16;

/// Bir `u` harfinin orta çizgisi (x, y, kalınlık); sondaki `u` aynı harfin kaydırılmışı.
const U: [(f32, f32, f32); 22] = [
    (515., -340., 60.), (470., -318., 100.), (432., -240., 104.), (390., -155., 100.), (358., -75., 84.), (368., -22., 66.),
    (402., -10., 50.), (448., -32., 44.), (500., -92., 40.), (540., -165., 40.), (590., -255., 44.), (645., -335., 60.),
    (640., -325., 100.), (605., -245., 104.), (568., -155., 100.), (543., -75., 84.), (553., -22., 66.), (586., -10., 50.),
    (632., -30., 44.), (688., -95., 40.), (710., -140., 38.), (732., -190., 36.),
];
const V: [(f32, f32, f32); 18] = [
    (108., -342., 100.), (121., -295., 100.), (106., -200., 96.), (78., -110., 92.), (66., -50., 84.), (82., -14., 64.),
    (120., -10., 50.), (170., -45., 44.), (215., -105., 44.), (245., -165., 60.), (272., -250., 84.), (300., -342., 90.),
    (268., -318., 70.), (243., -215., 60.), (246., -145., 40.), (290., -104., 36.), (338., -130., 36.), (376., -190., 36.),
];
const L: [(f32, f32, f32); 19] = [
    (732., -190., 36.), (775., -205., 40.), (835., -270., 40.), (890., -348., 40.), (945., -450., 40.), (985., -535., 40.),
    (996., -595., 44.), (968., -612., 60.), (925., -580., 90.), (870., -480., 100.), (820., -370., 100.), (772., -250., 100.),
    (738., -150., 96.), (724., -70., 88.), (742., -16., 66.), (785., -8., 50.), (835., -35., 44.), (885., -95., 40.),
    (945., -190., 36.),
];

/// Kalemin yolundaki nokta: yer, kalınlık, yolun başından uzaklığı; `lift`: kalem buraya kalkarak geldi.
struct Step {
    at: P,
    width: f32,
    dist: f32,
    lift: bool,
}

/// Mürekkebin bir noktadaki hâli.
#[derive(Clone, Copy)]
pub struct Ink {
    /// Harfin kenarına uzaklık (harf birimi), içeride eksi.
    pub edge: f32,
    /// Kalemin geçtiği an, yolun oranı.
    pub when: f32,
}

impl Ink {
    /// Kalem yolun `pen` kadarındayken mürekkep oranı; `k`: bir harf birimi kaç piksel.
    pub fn amount(self, pen: f32, k: f32) -> f32 {
        let a = (0.5 - self.edge * k).clamp(0.0, 1.0);
        if a <= 0.0 { 0.0 } else { a * ((pen * 1.008 - self.when) * 160.0).clamp(0.0, 1.0) }
    }

    /// Yazının yumuşak gölgesi: `r` harf birimi yayılır.
    pub fn shade(self, pen: f32, r: f32) -> f32 {
        if self.edge >= r { 0.0 } else { draw::ss(r, -r, self.edge) * ((pen - self.when) * 30.0).clamp(0.0, 1.0) }
    }
}

pub struct Word {
    px: Vec<[f32; 2]>,
    path: Vec<Step>,
}

/// Yolu düz parçalara ayırır (M, L, H, V, Q, Z; mutlak).
fn flatten(d: &str) -> Vec<(P, P)> {
    let mut out = Vec::new();
    let (mut cur, mut start) = ((0.0, 0.0), (0.0, 0.0));
    let mut rest = d;
    while let Some(cmd) = rest.bytes().next() {
        let end = rest[1..].find(|c: char| c.is_ascii_alphabetic()).map_or(rest.len(), |i| i + 1);
        let args = rest[1..end].replace('-', " -");
        let n: Vec<f32> = args.split([' ', ',']).filter(|s| !s.is_empty()).filter_map(|s| s.parse().ok()).collect();
        rest = &rest[end..];
        let mut line = |to: P| {
            out.push((cur, to));
            cur = to;
        };
        match cmd {
            b'M' => {
                cur = (n[0], n[1]);
                start = cur;
            }
            b'L' => n.as_chunks::<2>().0.iter().for_each(|&[x, y]| line((x, y))),
            b'H' => n.iter().for_each(|&x| {
                let y = cur.1;
                out.push((cur, (x, y)));
                cur = (x, y);
            }),
            b'V' => n.iter().for_each(|&y| {
                let x = cur.0;
                out.push((cur, (x, y)));
                cur = (x, y);
            }),
            b'Q' => n.as_chunks::<4>().0.iter().for_each(|q| {
                let a = cur;
                for s in 1..=6 {
                    let u = s as f32 / 6.0;
                    let v = 1.0 - u;
                    let to = (v * v * a.0 + 2.0 * v * u * q[0] + u * u * q[2], v * v * a.1 + 2.0 * v * u * q[1] + u * u * q[3]);
                    out.push((cur, to));
                    cur = to;
                }
            }),
            _ => line(start),
        }
    }
    out
}

/// Noktanın parçaya uzaklığının karesi.
fn dist2((x, y): P, &(a, b): &(P, P)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let t = (((x - a.0) * dx + (y - a.1) * dy) / (dx * dx + dy * dy).max(1e-9)).clamp(0.0, 1.0);
    (x - a.0 - dx * t).powi(2) + (y - a.1 - dy * t).powi(2)
}

/// Kalemin yolu: noktalardan geçen yumuşak eğri.
fn path() -> Vec<Step> {
    let last: Vec<_> = U.iter().map(|&(x, y, w)| (x + 569.0, y, w)).collect();
    let mut out: Vec<Step> = Vec::new();
    let mut dist = 0.0;
    for v in [&V[..], &U, &L, &last] {
        let p = |j: isize| v[j.clamp(0, v.len() as isize - 1) as usize];
        for i in 0..v.len() as isize - 1 {
            let (a, b, c, d) = (p(i - 1), p(i), p(i + 1), p(i + 2));
            for q in 0..14 {
                let f = q as f32 / 14.0;
                let cr = |a: f32, b: f32, c: f32, d: f32| {
                    0.5 * (2.0 * b + (c - a) * f + (2.0 * a - 5.0 * b + 4.0 * c - d) * f * f + (3.0 * b - a - 3.0 * c + d) * f * f * f)
                };
                let at = (cr(a.0, b.0, c.0, d.0), cr(a.1, b.1, c.1, d.1));
                let lift = i == 0 && q == 0;
                if let Some(s) = out.last() {
                    dist += (at.0 - s.at.0).hypot(at.1 - s.at.1) * if lift { 0.35 } else { 1.0 };
                }
                out.push(Step { at, width: draw::lerp(b.2, c.2, f), dist, lift });
            }
        }
    }
    for s in &mut out {
        s.dist /= dist;
    }
    out
}

/// Bir karonun kenar uzaklıkları ve kalem zamanları.
fn tile(tx: usize, ty: usize, letters: &[Vec<(P, P)>], path: &[Step], out: &mut [[f32; 2]]) {
    let half = TILE as f32 * std::f32::consts::FRAC_1_SQRT_2;
    let mid = (X0 + (tx * TILE) as f32 + TILE as f32 / 2.0, Y0 + (ty * TILE) as f32 + TILE as f32 / 2.0);
    let near: Vec<Vec<(P, P)>> = letters
        .iter()
        .map(|l| {
            let d = l.iter().map(|s| dist2(mid, s)).fold(f32::MAX, f32::min).sqrt();
            let reach = (d + 2.0 * half).powi(2);
            l.iter().filter(|s| dist2(mid, s) <= reach).copied().collect()
        })
        .collect();
    // ışın sayımına girebilecek kenarlar: karonun satırlarından geçen ve solunda kalmayanlar
    let (x0, y0, y1) = (mid.0 - TILE as f32 / 2.0, mid.1 - TILE as f32 / 2.0, mid.1 + TILE as f32 / 2.0);
    let rows: Vec<Vec<(P, P)>> = letters
        .iter()
        .map(|l| l.iter().filter(|(a, b)| a.1.min(b.1) <= y1 && a.1.max(b.1) >= y0 && a.0.max(b.0) >= x0).copied().collect())
        .collect();
    let strokes: Vec<(&Step, &Step)> = path
        .windows(2)
        .filter(|s| !s[1].lift && dist2(mid, &(s[0].at, s[1].at)).sqrt() <= s[0].width * 0.53 + half + 24.0)
        .map(|s| (&s[0], &s[1]))
        .collect();
    // yazıdan uzak karo
    let close = letters.iter().flatten().any(|s| dist2(mid, s) < (FAR + half).powi(2));
    if !close {
        return out.fill([FAR, 2.0]);
    }
    for (i, o) in out.iter_mut().enumerate() {
        let p = (X0 + (tx * TILE + i % TILE) as f32 + 0.5, Y0 + (ty * TILE + i / TILE) as f32 + 0.5);
        let mut edge = FAR;
        for (l, near) in rows.iter().zip(&near) {
            let d = near.iter().map(|s| dist2(p, s)).fold(f32::MAX, f32::min).sqrt();
            if d >= FAR {
                continue;
            }
            // harfin içinde mi: sağa giden ışının kestiği kenarların yönlü sayısı
            let mut wind = 0;
            for &(a, b) in l {
                if (a.1 <= p.1) != (b.1 <= p.1) && a.0 + (p.1 - a.1) / (b.1 - a.1) * (b.0 - a.0) > p.0 {
                    wind += if b.1 > a.1 { 1 } else { -1 };
                }
            }
            edge = edge.min(if wind != 0 { -d } else { d });
        }
        if edge > 30.0 {
            *o = [edge, 2.0];
            continue;
        }
        // kalemin bu noktayı ilk örttüğü an; hiç örtmüyorsa en yakın geçtiği an
        let (mut when, mut best) = (2.0, f32::MAX);
        for (a, b) in &strokes {
            let d = dist2(p, &(a.at, b.at)).sqrt() - a.width * 0.53;
            if d <= 0.0 {
                let (dx, dy) = (b.at.0 - a.at.0, b.at.1 - a.at.1);
                let (ex, ey) = (a.at.0 - p.0, a.at.1 - p.1);
                let (qa, qb) = (dx * dx + dy * dy, ex * dx + ey * dy);
                let qc = ex * ex + ey * ey - (a.width * 0.53).powi(2);
                let t = if qc <= 0.0 { 0.0 } else { ((-qb - (qb * qb - qa * qc).max(0.0).sqrt()) / qa.max(1e-9)).clamp(0.0, 1.0) };
                when = draw::lerp(a.dist, b.dist, t);
                break;
            }
            if d < best {
                let (dx, dy) = (b.at.0 - a.at.0, b.at.1 - a.at.1);
                let t = ((p.0 - a.at.0) * dx + (p.1 - a.at.1) * dy) / (dx * dx + dy * dy).max(1e-9);
                (best, when) = (d, draw::lerp(a.dist, b.dist, t.clamp(0.0, 1.0)));
            }
        }
        *o = [edge, when];
    }
}

impl Word {
    pub fn new() -> Word {
        let letters: Vec<_> = LETTERS.iter().map(|d| flatten(d)).collect();
        let path = path();
        // karolar birer "satır": çekirdeklere bölüşülür, sonra yerine konur
        let (cols, n) = (W / TILE, TILE * TILE);
        let mut tiles = vec![[0.0f32; 2]; W * H.next_multiple_of(TILE)];
        draw::rows(&mut tiles, n, |i, out| tile(i % cols, i / cols, &letters, &path, out));
        let mut px = vec![[0.0f32; 2]; W * H];
        for (y, row) in px.chunks_exact_mut(W).enumerate() {
            for (x, o) in row.iter_mut().enumerate() {
                *o = tiles[((y / TILE) * cols + x / TILE) * n + (y % TILE) * TILE + x % TILE];
            }
        }
        Word { px, path }
    }

    /// Harf birimindeki noktada mürekkep; yazının uzağında `None`.
    pub fn at(&self, x: f32, y: f32) -> Option<Ink> {
        let (x, y) = (x - X0 - 0.5, y - Y0 - 0.5);
        if !(0.0..W as f32 - 1.0).contains(&x) || !(0.0..H as f32 - 1.0).contains(&y) {
            return None;
        }
        let (i, j) = (x as i32 as usize, y as i32 as usize);
        let (u, v) = (x - i as f32, y - j as f32);
        let k = j * W + i;
        let (a, b, c, d) = (self.px[k], self.px[k + 1], self.px[k + W], self.px[k + W + 1]);
        let edge = draw::lerp(draw::lerp(a[0], b[0], u), draw::lerp(c[0], d[0], u), v);
        (edge < FAR - 1.0).then(|| Ink { edge, when: draw::lerp(draw::lerp(a[1], b[1], u), draw::lerp(c[1], d[1], u), v) })
    }

    /// Kalemin ucu, yolun `t` (0–1) kadarında.
    pub fn nib(&self, t: f32) -> P {
        let t = t.clamp(0.0, 1.0);
        let i = self.path.partition_point(|s| s.dist < t).clamp(1, self.path.len() - 1);
        let (a, b) = (&self.path[i - 1], &self.path[i]);
        let f = ((t - a.dist) / (b.dist - a.dist).max(1e-6)).clamp(0.0, 1.0);
        (draw::lerp(a.at.0, b.at.0, f), draw::lerp(a.at.1, b.at.1, f))
    }
}

/// Yazının ekrandaki yeri: sol üst köşe ve genişlik (piksel); logodaki `Wordmark` ile aynı kutu.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
}

impl Rect {
    /// Ortası `(x, y)` pikselinde olan, harf birimi `k` piksel yazı.
    pub fn around(x: f32, y: f32, k: f32) -> Rect {
        Rect { x: x - (CENTER.0 - VIEW_X) * k, y: y - (CENTER.1 - VIEW_Y) * k, w: VIEW_W * k }
    }

    /// Bir harf birimi kaç piksel.
    pub fn unit(self) -> f32 {
        self.w / VIEW_W
    }

    /// Yazının gölgesiyle kapladığı pikseller: sütunlar ve satırlar.
    pub fn reach(self) -> (std::ops::Range<usize>, std::ops::Range<usize>) {
        let (k, px) = (self.unit(), |v: f32| v.max(0.0) as usize);
        let (x, y) = (self.x - VIEW_X * k, self.y - VIEW_Y * k);
        (px(x + X0 * k)..px(x + (X0 + W as f32) * k), px(y + Y0 * k)..px(y + (Y0 + H as f32) * k))
    }

    /// Pikselin harf birimi karşılığı.
    pub fn letter(self, x: f32, y: f32) -> P {
        ((x - self.x) / self.unit() + VIEW_X, (y - self.y) / self.unit() + VIEW_Y)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pen_covers_every_letter_in_order() {
        let w = Word::new();
        let (mut full, mut inked) = (0, 0);
        for (i, p) in w.px.iter().enumerate() {
            let ink = Ink { edge: p[0], when: p[1] };
            if ink.edge < -1.0 {
                full += 1;
                assert!(ink.amount(0.0, 1.0) < 0.9, "kalem başlamadan dolu: {},{}", i % W, i / W);
                inked += usize::from(ink.amount(1.0, 1.0) > 0.99);
            } else if ink.edge > 1.0 {
                assert_eq!(ink.amount(1.0, 1.0), 0.0);
            }
        }
        assert!(full > 50_000, "harfler yok: {full}");
        assert_eq!(full, inked, "yazı bitince boş yer kalıyor");
        // baştaki v ilk, sondaki u son yazılır
        let when = |x, y| w.at(x, y).unwrap().when;
        assert!(when(120.0, -300.0) < 0.1 && when(440.0, -240.0) > when(66.0, -50.0));
        assert!(when(1170.0, -240.0) > when(870.0, -480.0) && when(1170.0, -240.0) > 0.75);
        // 'l' harfinin gözü boş
        assert!(w.at(960.0, -530.0).unwrap().edge > 0.0);
    }

    #[test]
    fn rect_matches_the_logo_box() {
        let r = Rect { x: 16.0, y: 11.0, w: 64.0 };
        let (x, y) = r.letter(16.0, 11.0);
        assert!((x - VIEW_X).abs() < 1e-3 && (y - VIEW_Y).abs() < 1e-3);
        let c = Rect::around(100.0, 50.0, 0.5).letter(100.0, 50.0);
        assert!((c.0 - CENTER.0).abs() < 1e-2 && (c.1 - CENTER.1).abs() < 1e-2);
    }
}
