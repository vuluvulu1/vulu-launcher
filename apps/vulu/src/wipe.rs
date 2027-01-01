//! Paket değişiminde arka planın geçişi: vulu temasında yeni sahne kâğıda yayılan mürekkep gibi açılır, Kuantum'da bir
//! ışık demeti sahneyi süpürür. Ekran kartı kullanılmaz; kareler işlemcide çizilir, geçiş bitince hiçbir şey kalmaz.
//! Paket listesi ve alt şerit efekte girmez, yumuşakça değişir.

use std::time::{Duration, Instant};

use slint::{Rgb8Pixel, SharedPixelBuffer};

use crate::scenery::{rnd, smooth};

type Buf = SharedPixelBuffer<Rgb8Pixel>;
type C = [f32; 3];

/// Mürekkep alanının kaç pikselde bir hesaplandığı (arası doğrusal).
const STEP: usize = 6;
const STRANDS: usize = 30;

pub struct Wipe {
    old: Buf,
    new: Buf,
    /// Sahnenin sol kenarı ve alt sınırı (piksel).
    side: usize,
    bar: usize,
    look: Look,
}

enum Look {
    /// Cephenin kaçıncı anda nereye vardığı: `STEP` aralıklı ızgara.
    Ink { field: Vec<f32>, cols: usize },
    Light,
}

fn noise(x: f32, y: f32) -> f32 {
    let (ix, iy) = (x.floor(), y.floor());
    let (fx, fy) = (x - ix, y - iy);
    let (fx, fy) = (fx * fx * (3.0 - 2.0 * fx), fy * fy * (3.0 - 2.0 * fy));
    let at = |a: i64, b: i64| rnd(0x3E77, (iy as i64 + b) * 4099 + ix as i64 + a);
    let (top, low) = (at(0, 0) + (at(1, 0) - at(0, 0)) * fx, at(0, 1) + (at(1, 1) - at(0, 1)) * fx);
    top + (low - top) * fy
}

/// Katmanlı gürültü (0–1).
fn cloud(mut x: f32, mut y: f32) -> f32 {
    let (mut v, mut a) = (0.0, 0.5);
    for _ in 0..5 {
        v += a * noise(x, y);
        (x, y) = (1.6 * x - 1.2 * y + 3.7, 1.2 * x + 1.6 * y + 3.7);
        a *= 0.5;
    }
    v
}

fn ease_out(x: f32) -> f32 {
    1.0 - (1.0 - x.clamp(0.0, 1.0)).powi(3)
}

fn ease_in_out(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    if x < 0.5 { 4.0 * x * x * x } else { 1.0 - (-2.0 * x + 2.0).powi(3) / 2.0 }
}

fn mix(a: u8, b: u8, k: f32) -> f32 {
    f32::from(a) + (f32::from(b) - f32::from(a)) * k
}

fn rgb(p: &Rgb8Pixel) -> [u8; 3] {
    [p.r, p.g, p.b]
}

fn pixel(c: C) -> Rgb8Pixel {
    Rgb8Pixel { r: c[0].clamp(0.0, 255.0) as u8, g: c[1].clamp(0.0, 255.0) as u8, b: c[2].clamp(0.0, 255.0) as u8 }
}

impl Wipe {
    /// İki resim aynı boyda olmalı; değilse geçiş yok.
    pub fn new(old: Buf, new: Buf, side: usize, bar: usize, quantum: bool) -> Option<Wipe> {
        let (w, h) = (new.width() as usize, new.height() as usize);
        if old.size() != new.size() || side >= w || bar == 0 || bar > h {
            return None;
        }
        let look = if quantum {
            Look::Light
        } else {
            let (cols, rows) = (w / STEP + 2, h / STEP + 2);
            let (fw, fh) = (w as f32, h as f32);
            let mut field = Vec::with_capacity(cols * rows);
            for r in 0..rows {
                for c in 0..cols {
                    let (x, y) = (((c * STEP) as f32 - fw / 2.0) / fh, (r * STEP) as f32 / fh - 0.5);
                    let warp = (cloud(x * 3.1, y * 3.1), cloud(x * 3.1 + 7.0, y * 3.1 + 7.0));
                    let far = (((x + 0.30) * 0.8).powi(2) + ((y - 0.08) * 1.2).powi(2)).sqrt();
                    field.push(far + (cloud(x * 3.0 + warp.0 * 1.6, y * 3.0 + warp.1 * 1.6) - 0.5) * 0.55 + 0.25);
                }
            }
            Look::Ink { field, cols }
        };
        Some(Wipe { old, new, side, bar, look })
    }

    pub fn duration(&self) -> Duration {
        Duration::from_millis(if matches!(self.look, Look::Light) { 750 } else { 800 })
    }

    /// `t`: 0 eski resim, 1 yeni resim.
    pub fn frame(&self, t: f32) -> Buf {
        let (w, h) = (self.new.width() as usize, self.new.height() as usize);
        let mut out = Buf::new(w as u32, h as u32);
        let threads = std::thread::available_parallelism().map_or(2, |n| n.get()).clamp(1, 4);
        let part = h.div_ceil(threads);
        let plan = match &self.look {
            Look::Light => Plan::Light(self.light_table(t)),
            Look::Ink { .. } => Plan::Ink(t.clamp(0.0, 1.0).powf(1.2) * 1.85),
        };
        let (old, new) = (self.old.as_slice(), self.new.as_slice());
        std::thread::scope(|s| {
            for (i, chunk) in out.make_mut_slice().chunks_mut(part * w).enumerate() {
                let plan = &plan;
                s.spawn(move || {
                    for (j, row) in chunk.chunks_mut(w).enumerate() {
                        let y = i * part + j;
                        let (o, n) = (&old[y * w..][..w], &new[y * w..][..w]);
                        let plain = if y < self.bar { self.side } else { w };
                        let k = ease_out(t * 1.6);
                        for ((d, a), b) in row[..plain].iter_mut().zip(o).zip(n) {
                            let (a, b) = (rgb(a), rgb(b));
                            *d = pixel(std::array::from_fn(|c| mix(a[c], b[c], k) + 0.5));
                        }
                        if plain < w {
                            match plan {
                                Plan::Ink(front) => self.ink_row(y, *front, t, o, n, row),
                                Plan::Light(table) => self.light_row(y, t, table, o, n, row),
                            }
                        }
                    }
                });
            }
        });
        out
    }

    fn ink_row(&self, y: usize, front: f32, t: f32, old: &[Rgb8Pixel], new: &[Rgb8Pixel], row: &mut [Rgb8Pixel]) {
        let Look::Ink { field, cols } = &self.look else { return };
        let (r, fy) = (y / STEP, (y % STEP) as f32 / STEP as f32);
        let glow = 0.16 * 255.0 * (1.0 - smooth(0.7, 1.0, t));
        for x in self.side..row.len() {
            let (c, fx) = (x / STEP, (x % STEP) as f32 / STEP as f32);
            let at = |r: usize| field[r * cols + c] + (field[r * cols + c + 1] - field[r * cols + c]) * fx;
            let (top, low) = (at(r), at(r + 1));
            let g = top + (low - top) * fy - front;
            row[x] = if g < -0.28 {
                new[x]
            } else if g > 0.25 {
                old[x]
            } else {
                // cephenin önünde kâğıt ıslanıp koyulaşır, kenarında kehribar bir parıltı gider
                let (open, wet) = (1.0 - smooth(-0.10, 0.03, g), 0.80 * (1.0 - smooth(0.0, 0.20, g)));
                let edge = glow * (-g.abs() * 30.0).exp();
                let (a, b) = (rgb(&old[x]), rgb(&new[x]));
                pixel(std::array::from_fn(|i| {
                    let under = f32::from(a[i]) * (1.0 - wet) + [8.9, 7.1, 5.6][i] * wet;
                    under + (f32::from(b[i]) - under) * open + edge * [1.0, 0.62, 0.26][i] + 0.5
                }))
            };
        }
    }

    /// Cepheye uzaklığa (piksel) göre ışığın bir karedeki değerleri; her satırda aynıdır.
    fn light_table(&self, t: f32) -> Vec<Near> {
        let w = (self.new.width() as usize - self.side) as f32;
        let power = smooth(0.0, 0.15, t) * (1.0 - smooth(0.72, 1.0, t)) * 0.85;
        let z = t * 0.75;
        let reach = (w * 0.45) as i32;
        (-reach..=reach)
            .map(|dx| {
                let e = dx as f32 / w * 1.25;
                let bend = (0.060 * (-e.abs() * 11.0).exp() + 0.006 * (e * 70.0 - z * 14.0).sin() * (-e.abs() * 6.0).exp()) * power;
                let split = 0.0085 * (-e * e * 26.0).exp() * power;
                let (core, wide) = ((-e.abs() * 22.0).exp() * 0.20, (-e.abs() * 6.0).exp() * 0.13);
                Near {
                    bend: (bend * 0.8 * w) as i32,
                    split: (split * 0.8 * w).round() as i32,
                    old: 1.0 - 0.55 * (-e.max(0.0) * 5.0).exp() * power,
                    new: 1.0 + 0.8 * (e.min(0.0) * 6.0).exp() * power,
                    side: smooth(-0.012, 0.012, e),
                    glow: std::array::from_fn(|c| (BLUE[c] + 1.0) * 0.5 * core + LILAC[c] * wide),
                    power,
                }
            })
            .collect()
    }

    fn light_row(&self, y: usize, t: f32, table: &[Near], old: &[Rgb8Pixel], new: &[Rgb8Pixel], row: &mut [Rgb8Pixel]) {
        let (w, side) = (row.len(), self.side);
        let (fw, v, z) = ((w - side) as f32, y as f32 / self.new.height() as f32, t * 0.75);
        // cephenin bu satırdaki yeri
        let front = side as f32 + (-0.16 + ease_in_out(t) * 1.5 - 0.05 * (v * 3.0 + 1.0).sin()) * fw;
        let reach = (table.len() / 2) as i32;
        let (from, to) = ((front as i32 - reach).clamp(side as i32, w as i32) as usize, (front as i32 + reach).clamp(side as i32, w as i32) as usize);
        row[side..from].copy_from_slice(&new[side..from]);
        row[to..].copy_from_slice(&old[to..]);
        if from >= to {
            return;
        }
        // demetin telleri
        let mut light = vec![[0.0f32; 3]; to - from];
        let per = 1.25 / fw;
        let u = v * 1.3;
        for i in 0..STRANDS {
            let q = i as f32 / (STRANDS - 1) as f32;
            let sway = 0.10 * (u * 2.0 + q * 5.2 + z * 2.4).sin() * (0.25 + 0.75 * q) + 0.035 * (u * 5.0 - z * 2.6 + q * 3.0).sin();
            let force = 0.0011 * (0.35 + 0.65 * (q * std::f32::consts::PI).sin()) * 0.085;
            let center = front - sway / per - from as f32;
            let span = (0.10 / per) as i32;
            let (a, b) = ((center as i32 - span).clamp(0, light.len() as i32), (center as i32 + span).clamp(0, light.len() as i32));
            let tint: C = std::array::from_fn(|c| BLUE[c] + (LILAC[c] - BLUE[c]) * q);
            for (x, l) in light[a as usize..b as usize].iter_mut().enumerate() {
                let d = ((x as i32 + a) as f32 - center) * per;
                let fade = (1.0 - d.abs() / 0.10).max(0.0);
                let near = |shift: f32| force * fade / ((d + shift).abs() + 0.0016);
                let (m, r, b) = (near(0.0), near(-0.006), near(0.006));
                l[0] += tint[0] * (r + m * 0.25 + b * 0.1);
                l[1] += tint[1] * (m + (r + b) * 0.28);
                l[2] += tint[2] * (b + m * 0.3 + r * 0.1);
            }
        }
        let pick = |src: &[Rgb8Pixel], x: i32| rgb(&src[x.clamp(side as i32, w as i32 - 1) as usize]);
        for x in from..to {
            let n = &table[(x as i32 - front as i32 + reach).clamp(0, table.len() as i32 - 1) as usize];
            let xi = x as i32;
            let shifts = [n.bend + n.split, n.bend, n.bend - n.split];
            let light = &light[x - from];
            let glow: C = std::array::from_fn(|c| (1.0 - (-(light[c] + n.glow[c]) * 1.5).exp()) * 1.15);
            let shade = 1.0 - 0.5 * (glow[0] + glow[1] + glow[2]) * 0.33 * n.power;
            row[x] = pixel(std::array::from_fn(|c| {
                let a = f32::from(pick(old, xi + shifts[c])[c]) * n.old;
                let b = f32::from(pick(new, xi - shifts[c])[c]) * n.new;
                (b + (a - b) * n.side) * shade + glow[c] * n.power * 255.0 + 0.5
            }));
        }
    }
}

const BLUE: C = [0.55, 0.85, 1.25];
const LILAC: C = [0.80, 0.55, 1.30];

enum Plan {
    Ink(f32),
    Light(Vec<Near>),
}

/// Işık cephesinin yakınında bir sütun: görüntü ne kadar kırılır, iki resim ne kadar parlar, ne kadar ışık eklenir.
struct Near {
    bend: i32,
    split: i32,
    old: f32,
    new: f32,
    side: f32,
    glow: C,
    power: f32,
}

/// Geçişi oynatır: her karede `show`, bitince yeni resimle bir kez daha. `alive` yanlış dönünce bırakılır.
pub fn play(wipe: Wipe, alive: impl Fn() -> bool + 'static, show: impl Fn(Buf) + 'static) {
    thread_local!(static TIMER: slint::Timer = slint::Timer::default());
    let started = Instant::now();
    let mut count = 0u32;
    TIMER.with(|t| {
        t.start(slint::TimerMode::Repeated, Duration::from_millis(16), move || {
            let t = started.elapsed().as_secs_f32() / wipe.duration().as_secs_f32();
            let live = alive();
            if live && t < 1.0 {
                count += 1;
                show(wipe.frame(t));
                return;
            }
            if live {
                show(wipe.new.clone());
            }
            tracing::debug!(kare = count, "arka plan geçişi bitti");
            TIMER.with(|t| t.stop());
            // zamanlayıcının tuttuğu resimler bırakılsın
            slint::Timer::single_shot(Duration::ZERO, || TIMER.with(|t| {
                if !t.running() {
                    t.start(slint::TimerMode::SingleShot, Duration::ZERO, || {});
                }
            }));
        })
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(c: [u8; 3]) -> Buf {
        let mut b = Buf::new(520, 320);
        b.make_mut_slice().fill(Rgb8Pixel { r: c[0], g: c[1], b: c[2] });
        b
    }

    #[test]
    fn starts_on_the_old_picture_and_ends_on_the_new_one() {
        for quantum in [false, true] {
            let w = Wipe::new(flat([200, 0, 0]), flat([0, 0, 200]), 110, 295, quantum).unwrap();
            let reds = |b: &Buf| b.as_slice().iter().filter(|p| p.r > 150 && p.b < 60).count() as f32 / b.as_slice().len() as f32;
            let blues = |b: &Buf| b.as_slice().iter().filter(|p| p.b > 150 && p.r < 60).count() as f32 / b.as_slice().len() as f32;
            assert!(reds(&w.frame(0.0)) > 0.95, "{quantum}: {}", reds(&w.frame(0.0)));
            let mid = w.frame(0.5);
            assert!(blues(&mid) > 0.1 && blues(&mid) < 0.95, "{quantum}: {}", blues(&mid));
            assert!(blues(&w.frame(1.0)) > 0.97, "{quantum}: {}", blues(&w.frame(1.0)));
        }
    }

    #[test]
    fn different_sizes_do_not_mix() {
        assert!(Wipe::new(Buf::new(10, 10), flat([0; 3]), 1, 5, true).is_none());
    }

    /// `cargo test -p vulu wipe -- --ignored --nocapture`: kareleri ve süreyi yazar.
    #[test]
    #[ignore = "resim yazar"]
    fn write_samples() {
        let dir = std::env::var("VULU_SAMPLES").expect("VULU_SAMPLES");
        let load = |n: &str| {
            let i = image::open(format!("{dir}/{n}.png")).unwrap().to_rgb8();
            Buf::clone_from_slice(i.as_raw(), i.width(), i.height())
        };
        for (quantum, a, b) in [(false, "v0", "v1"), (true, "q0", "q1")] {
            let w = Wipe::new(load(a), load(b), 220, 590, quantum).unwrap();
            for t in [20, 35, 50, 65, 80] {
                let s = Instant::now();
                let f = w.frame(t as f32 / 100.0);
                println!("{quantum} {t}: {:.1} ms", s.elapsed().as_secs_f32() * 1000.0);
                image::save_buffer(format!("{dir}/w{}{t}.png", b.chars().next().unwrap()), f.as_bytes(), f.width(), f.height(), image::ColorType::Rgb8).unwrap();
            }
        }
    }
}
