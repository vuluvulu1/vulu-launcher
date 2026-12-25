//! Yazı maskesinden kabartma dokusu (işlemcide, ısıtma sırasında bir kez).
//!
//! Taslaktaki `glowText(uv, r)` her pikselde 24 maske örneği alır: 16'sı `r`, 8'i `r/2` yarıçaplı halkada. Bunun
//! dağılımının eksen başına varyansı `(16/24)·r²/2 + (8/24)·(r/2)²/2 = 0,375·r²`, yani σ ≈ 0,612·r. Burada aynı
//! σ'lı ayrılabilir Gauss bulanıklığı kullanılır. Taslakta `r` 880 px genişliğe göre; maske 1760 px olduğu için
//! piksel değerleri 2 katıdır.
//!
//! Çıktı RGBA8, maskeyle aynı boyut:
//! - `rg`: kabartma normalinin xy'si (`n*0,5+0,5`), taslaktaki
//!   `normalize(vec3(-hx*5, hy*5, 1))`; `hx`, `hy` küçük bulanıklığın ±1,5 px (maskede ±3 px) merkezi farkı.
//!   y aşağı doğru artar (doku uv'si gibi).
//! - `b`: küçük bulanıklık, `glowText(…, 2.5)` karşılığı.
//! - `a`: geniş hale, `glowText(…, 9)` karşılığı (fs-J'deki en büyük yarıçap).

/// Taslak tuvali 880 px; maske 1760 px → piksel ölçüsü 2 kat.
const MASK_SCALE: f32 = 2.0;
/// `glowText` halkasının eşdeğer Gauss σ'sı / yarıçap.
const RING_SIGMA: f32 = 0.612_372_4; // sqrt(0.375)
/// Küçük bulanıklık yarıçapı (taslak px).
const R_SMALL: f32 = 2.5;
/// Geniş hale yarıçapı (taslak px).
const R_WIDE: f32 = 9.0;
/// Normal için merkezi fark adımı: taslakta 1,5 px → maskede 3 px.
const NORMAL_STEP: i64 = 3;
/// Taslaktaki eğim çarpanı.
const NORMAL_GAIN: f32 = 5.0;

pub fn emboss(mask: &[u8], w: u32, h: u32) -> Vec<u8> {
    let (wu, hu) = (w as usize, h as usize);
    assert_eq!(mask.len(), wu * hu, "maske boyutu");
    let height: Vec<f32> = mask.iter().map(|&v| v as f32 / 255.0).collect();
    let small = blur(&height, wu, hu, R_SMALL * RING_SIGMA * MASK_SCALE);
    let wide = blur(&height, wu, hu, R_WIDE * RING_SIGMA * MASK_SCALE);

    // kenara kenetli örnek (taslaktaki doku da kenara kenetli)
    let at = |x: i64, y: i64| {
        let x = x.clamp(0, wu as i64 - 1) as usize;
        let y = y.clamp(0, hu as i64 - 1) as usize;
        small[y * wu + x]
    };
    let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;

    let mut out = vec![0u8; wu * hu * 4];
    for y in 0..hu {
        for x in 0..wu {
            let (xi, yi) = (x as i64, y as i64);
            let hx = at(xi + NORMAL_STEP, yi) - at(xi - NORMAL_STEP, yi);
            let hy = at(xi, yi + NORMAL_STEP) - at(xi, yi - NORMAL_STEP);
            let (nx, ny, nz) = (-hx * NORMAL_GAIN, hy * NORMAL_GAIN, 1.0f32);
            let len = (nx * nx + ny * ny + nz * nz).sqrt();
            let i = (y * wu + x) * 4;
            out[i] = q(nx / len * 0.5 + 0.5);
            out[i + 1] = q(ny / len * 0.5 + 0.5);
            out[i + 2] = q(small[y * wu + x]);
            out[i + 3] = q(wide[y * wu + x]);
        }
    }
    out
}

/// Ayrılabilir Gauss bulanıklığı; maske dışı 0 sayılır.
fn blur(src: &[f32], w: usize, h: usize, sigma: f32) -> Vec<f32> {
    let r = (sigma * 3.0).ceil() as usize;
    let mut k: Vec<f32> = (0..=2 * r)
        .map(|i| {
            let d = i as f32 - r as f32;
            (-d * d / (2.0 * sigma * sigma)).exp()
        })
        .collect();
    let sum: f32 = k.iter().sum();
    k.iter_mut().for_each(|v| *v /= sum);

    // yatay geçiş
    let mut tmp = vec![0f32; w * h];
    for y in 0..h {
        let row = &src[y * w..(y + 1) * w];
        let dst = &mut tmp[y * w..(y + 1) * w];
        for (x, d) in dst.iter_mut().enumerate() {
            let lo = x.saturating_sub(r);
            let hi = (x + r).min(w - 1);
            let mut s = 0.0;
            for sx in lo..=hi {
                s += row[sx] * k[sx + r - x];
            }
            *d = s;
        }
    }
    // dikey geçiş (satır satır, önbellek dostu)
    let mut out = vec![0f32; w * h];
    for y in 0..h {
        let lo = y.saturating_sub(r);
        let hi = (y + r).min(h - 1);
        let dst = &mut out[y * w..(y + 1) * w];
        for sy in lo..=hi {
            let kv = k[sy + r - y];
            let row = &tmp[sy * w..(sy + 1) * w];
            for (d, s) in dst.iter_mut().zip(row) {
                *d += s * kv;
            }
        }
    }
    out
}
