//! Açılıştaki el yazısı imza: kalem harflerin çizgisi boyunca sabit hızla ilerler (imza atılır gibi), her harf kalem
//! geçince mürekkeple dolar, en sonda kalem harflerin altından kuyruk çeker. Slint'te çizgiyi kısmen çizmenin yolu yok
//! (kesikli çizgi yok); bu yüzden her karede kalemin o ana kadarki izi yol komutu olarak üretilir.

use std::fmt::Write;

use crate::signature_paths::{LETTERS, SCALE, TAIL, VIEW_X, VIEW_Y};

/// Kalemin harflere başladığı an (pencere göründükten sonra).
pub const START_MS: f32 = 120.0;
/// Bütün harflerin yazılması.
pub const LETTERS_MS: f32 = 1350.0;
/// Kuyruğa geçmeden önce kalemin kalkışı.
pub const LIFT_MS: f32 = 90.0;
/// Kuyruğun çekilmesi.
pub const TAIL_MS: f32 = 420.0;
/// Bir harfin, kalem geçtikten sonra mürekkeple dolması.
pub const INK_MS: f32 = 260.0;
/// Her şey bitti: kalem kalktı, son harf doldu.
pub const DONE_MS: f32 = START_MS + LETTERS_MS + LIFT_MS + TAIL_MS;

type P = (f32, f32);

#[derive(Clone, Copy)]
enum Seg {
    Move(P),
    Line(P, P),
    Quad(P, P, P),
    Cubic(P, P, P, P),
}

impl Seg {
    fn point(&self, u: f32) -> P {
        let v = 1.0 - u;
        match *self {
            Seg::Move(p) => p,
            Seg::Line(a, b) => (a.0 + (b.0 - a.0) * u, a.1 + (b.1 - a.1) * u),
            Seg::Quad(a, c, b) => (
                v * v * a.0 + 2.0 * v * u * c.0 + u * u * b.0,
                v * v * a.1 + 2.0 * v * u * c.1 + u * u * b.1,
            ),
            Seg::Cubic(a, c1, c2, b) => (
                v * v * v * a.0 + 3.0 * v * v * u * c1.0 + 3.0 * v * u * u * c2.0 + u * u * u * b.0,
                v * v * v * a.1 + 3.0 * v * v * u * c1.1 + 3.0 * v * u * u * c2.1 + u * u * u * b.1,
            ),
        }
    }

    fn length(&self) -> f32 {
        if let Seg::Move(_) = self {
            return 0.0;
        }
        let mut len = 0.0;
        let mut prev = self.point(0.0);
        for s in 1..=12 {
            let p = self.point(s as f32 / 12.0);
            len += ((p.0 - prev.0).powi(2) + (p.1 - prev.1).powi(2)).sqrt();
            prev = p;
        }
        len
    }

    /// Parçanın başından `u` kadarı (de Casteljau ile bölünür).
    fn head(&self, u: f32) -> Seg {
        let lerp = |a: P, b: P| (a.0 + (b.0 - a.0) * u, a.1 + (b.1 - a.1) * u);
        match *self {
            Seg::Move(p) => Seg::Move(p),
            Seg::Line(a, b) => Seg::Line(a, lerp(a, b)),
            Seg::Quad(a, c, b) => {
                let (ac, cb) = (lerp(a, c), lerp(c, b));
                Seg::Quad(a, ac, lerp(ac, cb))
            }
            Seg::Cubic(a, c1, c2, b) => {
                let (p1, p2, p3) = (lerp(a, c1), lerp(c1, c2), lerp(c2, b));
                let (q1, q2) = (lerp(p1, p2), lerp(p2, p3));
                Seg::Cubic(a, p1, q1, lerp(q1, q2))
            }
        }
    }

    fn write(&self, out: &mut String) {
        let _ = match *self {
            Seg::Move(p) => write!(out, "M{:.1} {:.1}", p.0, p.1),
            Seg::Line(_, b) => write!(out, "L{:.1} {:.1}", b.0, b.1),
            Seg::Quad(_, c, b) => write!(out, "Q{:.1} {:.1} {:.1} {:.1}", c.0, c.1, b.0, b.1),
            Seg::Cubic(_, c1, c2, b) => {
                write!(out, "C{:.1} {:.1} {:.1} {:.1} {:.1} {:.1}", c1.0, c1.1, c2.0, c2.1, b.0, b.1)
            }
        };
    }
}

/// Yol komutlarını parçalara ayırır (M, L, H, V, Q, C, Z; mutlak). Z, alt yolun başına dönen bir çizgidir.
fn parse(d: &str) -> Vec<Seg> {
    let mut nums = Vec::new();
    let mut cmds = Vec::new();
    let b = d.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c.is_ascii_alphabetic() {
            cmds.push((c, nums.len()));
            i += 1;
        } else if c == b'-' || c == b'.' || c.is_ascii_digit() {
            let start = i;
            i += 1;
            while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'.') {
                i += 1;
            }
            nums.push(d[start..i].parse::<f32>().unwrap_or(0.0));
        } else {
            i += 1;
        }
    }
    let mut segs = Vec::new();
    let (mut cur, mut start) = ((0.0, 0.0), (0.0, 0.0));
    for (k, &(c, from)) in cmds.iter().enumerate() {
        let to = cmds.get(k + 1).map_or(nums.len(), |n| n.1);
        let n = &nums[from..to];
        match c {
            b'M' => {
                for (j, &[x, y]) in n.as_chunks::<2>().0.iter().enumerate() {
                    let p = (x, y);
                    segs.push(if j == 0 { Seg::Move(p) } else { Seg::Line(cur, p) });
                    if j == 0 {
                        start = p;
                    }
                    cur = p;
                }
            }
            b'L' => n.as_chunks::<2>().0.iter().for_each(|&[x, y]| {
                segs.push(Seg::Line(cur, (x, y)));
                cur = (x, y);
            }),
            b'H' => n.iter().for_each(|&x| {
                segs.push(Seg::Line(cur, (x, cur.1)));
                cur = (x, cur.1);
            }),
            b'V' => n.iter().for_each(|&y| {
                segs.push(Seg::Line(cur, (cur.0, y)));
                cur = (cur.0, y);
            }),
            b'Q' => n.as_chunks::<4>().0.iter().for_each(|q| {
                let (c1, e) = ((q[0], q[1]), (q[2], q[3]));
                segs.push(Seg::Quad(cur, c1, e));
                cur = e;
            }),
            b'C' => n.as_chunks::<6>().0.iter().for_each(|q| {
                let (c1, c2, e) = ((q[0], q[1]), (q[2], q[3]), (q[4], q[5]));
                segs.push(Seg::Cubic(cur, c1, c2, e));
                cur = e;
            }),
            b'Z' | b'z' => {
                segs.push(Seg::Line(cur, start));
                cur = start;
            }
            _ => {}
        }
    }
    segs
}

/// Bir yolun parçaları ve uzunlukları.
struct Route {
    segs: Vec<(Seg, f32)>,
    total: f32,
}

impl Route {
    fn new(d: &str) -> Route {
        let segs: Vec<_> = parse(d).into_iter().map(|s| (s, s.length())).collect();
        let total = segs.iter().map(|s| s.1).sum();
        Route { segs, total }
    }

    /// Rotanın baştan `dist` kadarını komut olarak yazar; kalemin ucunu döndürür.
    fn draw(&self, dist: f32, out: &mut String) -> P {
        let mut left = dist;
        let mut tip = (0.0, 0.0);
        for (seg, len) in &self.segs {
            if left >= *len {
                seg.write(out);
                tip = seg.point(1.0);
                left -= len;
                continue;
            }
            if *len > 0.0 && left > 0.0 {
                let part = seg.head(left / len);
                part.write(out);
                tip = part.point(1.0);
            }
            break;
        }
        tip
    }
}

/// Bir anın görüntüsü.
pub struct Frame {
    /// Kalemin izi (viewBox birimleri).
    pub pen: String,
    /// Kalem ucu, imzaya göre px; kalem kalkıksa `None`.
    pub tip: Option<(f32, f32)>,
    /// Harf başına mürekkep (0–1).
    pub ink: Vec<f32>,
}

pub struct Signature {
    letters: Vec<Route>,
    /// Her harfin kalem rotasında başladığı uzaklık.
    offsets: Vec<f32>,
    letters_total: f32,
    tail: Route,
}

impl Default for Signature {
    fn default() -> Self {
        Self::new()
    }
}

impl Signature {
    pub fn new() -> Signature {
        let letters: Vec<Route> = LETTERS.iter().map(|d| Route::new(d)).collect();
        let mut offsets = Vec::with_capacity(letters.len());
        let mut sum = 0.0;
        for l in &letters {
            offsets.push(sum);
            sum += l.total;
        }
        Signature { letters, offsets, letters_total: sum, tail: Route::new(TAIL) }
    }

    /// `ms`: kalemin başlangıcından (pencere göründükten) bu yana geçen süre.
    pub fn frame(&self, ms: f32) -> Frame {
        let ease = |x: f32| {
            let x = x.clamp(0.0, 1.0);
            // yumuşak başlayıp yumuşak biten hız: imzanın başı ve sonu yavaş
            x * x * (3.0 - 2.0 * x) * 0.35 + x * 0.65
        };
        let p = ease((ms - START_MS) / LETTERS_MS);
        let dist = p * self.letters_total;
        let mut pen = String::with_capacity(16 * 1024);
        let mut tip = None;
        let mut ink = Vec::with_capacity(self.letters.len());
        for (i, l) in self.letters.iter().enumerate() {
            let into = dist - self.offsets[i];
            if into > 0.0 {
                let t = l.draw(into, &mut pen);
                if into < l.total {
                    tip = Some(t);
                }
            }
            // harf, kalem onu bitirdiği anda dolmaya başlar
            let done_at = self.letter_done_ms(i);
            let k = ((ms - done_at) / INK_MS).clamp(0.0, 1.0);
            ink.push(1.0 - (1.0 - k) * (1.0 - k));
        }
        let tail_start = START_MS + LETTERS_MS + LIFT_MS;
        if ms > tail_start {
            let q = ((ms - tail_start) / TAIL_MS).clamp(0.0, 1.0);
            let q = 1.0 - (1.0 - q).powi(2);
            let t = self.tail.draw(q * self.tail.total, &mut pen);
            if q < 1.0 {
                tip = Some(t);
            }
        }
        let tip = tip.map(|(x, y)| ((x - VIEW_X) * SCALE, (y - VIEW_Y) * SCALE));
        Frame { pen, tip, ink }
    }

    /// Kalemin `i`. harfi bitirdiği an.
    fn letter_done_ms(&self, i: usize) -> f32 {
        let target = (self.offsets[i] + self.letters[i].total) / self.letters_total;
        // ease tersine: ikiye bölerek bul (ease tekdüze artan)
        let (mut lo, mut hi) = (0.0f32, 1.0f32);
        for _ in 0..24 {
            let mid = (lo + hi) / 2.0;
            let x = mid;
            let e = x * x * (3.0 - 2.0 * x) * 0.35 + x * 0.65;
            if e < target { lo = mid } else { hi = mid }
        }
        START_MS + hi * LETTERS_MS
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pen_writes_then_lifts() {
        let s = Signature::new();
        let before = s.frame(0.0);
        assert!(before.pen.is_empty() && before.tip.is_none());
        assert!(before.ink.iter().all(|&k| k == 0.0));

        // yazarken: iz uzar, kalem ucu görünür, ilk harf dolmaya başlamış, sonuncusu boş
        let mid = s.frame(START_MS + LETTERS_MS * 0.5);
        assert!(!mid.pen.is_empty() && mid.tip.is_some());
        assert!(mid.ink[0] > 0.0 && *mid.ink.last().unwrap() == 0.0);
        assert!(s.frame(START_MS + LETTERS_MS * 0.6).pen.len() > mid.pen.len());

        // bitti: bütün harfler dolu, kalem kalktı, kuyruk çizildi
        let end = s.frame(DONE_MS + INK_MS);
        assert!(end.tip.is_none());
        assert!(end.ink.iter().all(|&k| (k - 1.0).abs() < 1e-4));
        assert!(end.pen.contains('C'), "kuyruk (kübik eğri) izde yok");
    }

    #[test]
    fn tip_stays_on_the_signature() {
        let s = Signature::new();
        for step in 0..60 {
            let f = s.frame(START_MS + step as f32 * (DONE_MS - START_MS) / 60.0);
            if let Some((x, y)) = f.tip {
                assert!((-5.0..=445.0).contains(&x) && (-5.0..=124.0).contains(&y), "uç dışarıda: {x},{y}");
            }
        }
    }
}
