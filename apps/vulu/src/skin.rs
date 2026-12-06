//! Skin PNG'sinden ön görünüm (baş, gövde, kollar, bacaklar + üst katman), en yakın komşu ×4.

use slint::{Rgba8Pixel, SharedPixelBuffer};

/// Çıktı ölçeği.
pub const SCALE: u32 = 4;
/// Ölçeksiz ön görünüm: 4 + 8 + 4 geniş, 8 + 12 + 12 yüksek.
pub const W: u32 = 16;
pub const H: u32 = 32;

/// 64×64 ya da eski 64×32 skin'den ön görünüm; başka boyut ya da bozuk PNG → `None`. Eski skinlerde sol kol/bacak
/// sağdakinin aynası; ince (Alex) modelde kollar 3 px.
pub fn front_view(png: &[u8], slim: bool) -> Option<SharedPixelBuffer<Rgba8Pixel>> {
    let (w, h, src) = decode(png)?;
    if w != 64 || (h != 64 && h != 32) {
        return None;
    }
    let modern = h == 64;
    let aw = if slim { 3 } else { 4 };
    let mut v = View { px: vec![[0; 4]; (W * H) as usize], src: &src };
    // taban katman
    v.blit(4, 0, 8, 8, 8, 8, false, false); // baş
    v.blit(4, 8, 20, 20, 8, 12, false, false); // gövde
    v.blit(4 - aw, 8, 44, 20, aw, 12, false, false); // sağ kol (izleyicinin solu)
    v.blit(4, 20, 4, 20, 4, 12, false, false); // sağ bacak
    if modern {
        v.blit(12, 8, 36, 52, aw, 12, false, false);
        v.blit(8, 20, 20, 52, 4, 12, false, false);
    } else {
        v.blit(12, 8, 44, 20, aw, 12, true, false);
        v.blit(8, 20, 4, 20, 4, 12, true, false);
    }
    // üst katman
    v.blit(4, 0, 40, 8, 8, 8, false, true); // şapka
    if modern {
        v.blit(4, 8, 20, 36, 8, 12, false, true);
        v.blit(4 - aw, 8, 44, 36, aw, 12, false, true);
        v.blit(12, 8, 52, 52, aw, 12, false, true);
        v.blit(4, 20, 4, 36, 4, 12, false, true);
        v.blit(8, 20, 4, 52, 4, 12, false, true);
    }
    let mut out = SharedPixelBuffer::<Rgba8Pixel>::new(W * SCALE, H * SCALE);
    let ow = (W * SCALE) as usize;
    for (i, p) in out.make_mut_slice().iter_mut().enumerate() {
        let (x, y) = ((i % ow) as u32 / SCALE, (i / ow) as u32 / SCALE);
        let [r, g, b, a] = v.px[(y * W + x) as usize];
        *p = Rgba8Pixel { r, g, b, a };
    }
    Some(out)
}

struct View<'a> {
    px: Vec<[u8; 4]>,
    /// 64 geniş RGBA.
    src: &'a [u8],
}

impl View<'_> {
    /// Kaynaktaki `w×h` dikdörtgeni hedefe kopyalar; `mirror` yatay çevirir, `over` şeffaf pikselleri atlayıp
    /// yarı saydamları karıştırır.
    #[allow(clippy::too_many_arguments)]
    fn blit(&mut self, dx: u32, dy: u32, sx: u32, sy: u32, w: u32, h: u32, mirror: bool, over: bool) {
        for y in 0..h {
            for x in 0..w {
                let cx = if mirror { sx + w - 1 - x } else { sx + x };
                let i = (((sy + y) * 64 + cx) * 4) as usize;
                let s = [self.src[i], self.src[i + 1], self.src[i + 2], self.src[i + 3]];
                let d = &mut self.px[((dy + y) * W + dx + x) as usize];
                if !over || s[3] == 255 {
                    *d = s;
                } else if s[3] > 0 {
                    let a = u32::from(s[3]);
                    for c in 0..3 {
                        d[c] = ((u32::from(s[c]) * a + u32::from(d[c]) * (255 - a)) / 255) as u8;
                    }
                    d[3] = d[3].max(s[3]);
                }
            }
        }
    }
}

/// PNG → (genişlik, yükseklik, RGBA8).
fn decode(png: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let mut dec = png::Decoder::new(std::io::Cursor::new(png));
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut r = dec.read_info().ok()?;
    let mut buf = vec![0; r.output_buffer_size()?];
    let info = r.next_frame(&mut buf).ok()?;
    let src = &buf[..info.buffer_size()];
    let rgba = match info.color_type {
        png::ColorType::Rgba => src.to_vec(),
        png::ColorType::Rgb => src.as_chunks::<3>().0.iter().flat_map(|c| [c[0], c[1], c[2], 255]).collect(),
        png::ColorType::GrayscaleAlpha => src.as_chunks::<2>().0.iter().flat_map(|c| [c[0], c[0], c[0], c[1]]).collect(),
        png::ColorType::Grayscale => src.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::Indexed => return None,
    };
    (rgba.len() == (info.width * info.height * 4) as usize).then_some((info.width, info.height, rgba))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Tek renkli (ya da `f(x, y)` ile boyanmış) RGBA PNG.
    pub(crate) fn png(w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut out, w, h);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut wr = enc.write_header().unwrap();
            let mut data = Vec::with_capacity((w * h * 4) as usize);
            for y in 0..h {
                for x in 0..w {
                    data.extend_from_slice(&f(x, y));
                }
            }
            wr.write_image_data(&data).unwrap();
        }
        out
    }

    fn px(b: &SharedPixelBuffer<Rgba8Pixel>, x: u32, y: u32) -> [u8; 4] {
        let p = b.as_slice()[(y * b.width() + x) as usize];
        [p.r, p.g, p.b, p.a]
    }

    /// Ölçeksiz koordinattaki pikseli (×4 bloğun sol üstü) okur.
    fn at(b: &SharedPixelBuffer<Rgba8Pixel>, x: u32, y: u32) -> [u8; 4] {
        px(b, x * SCALE, y * SCALE)
    }

    const RED: [u8; 4] = [200, 0, 0, 255];
    const CLEAR: [u8; 4] = [0, 0, 0, 0];

    /// Taban katmanı (ikinci katman alanları hariç) opak kırmızı.
    fn base_only(x: u32, y: u32, h: u32) -> [u8; 4] {
        let hat = (32..64).contains(&x) && y < 16;
        let layer2 = h == 64 && ((32..48).contains(&y) || (y >= 48 && !(16..48).contains(&x)));
        if hat || layer2 { CLEAR } else { RED }
    }

    #[test]
    fn front_view_classic_and_slim_dimensions() {
        let skin = png(64, 64, |x, y| base_only(x, y, 64));
        let classic = front_view(&skin, false).unwrap();
        assert_eq!((classic.width(), classic.height()), (64, 128));
        // klasik kol 4 px: sol kenardaki sütun opak
        assert_eq!(at(&classic, 0, 10), RED);
        assert_eq!(at(&classic, 15, 10), RED);
        let slim = front_view(&skin, true).unwrap();
        assert_eq!((slim.width(), slim.height()), (64, 128));
        // ince kol 3 px: en dış sütun boş, içteki 3 sütun dolu
        assert_eq!(at(&slim, 0, 10)[3], 0);
        assert_eq!(at(&slim, 1, 10), RED);
        assert_eq!(at(&slim, 15, 10)[3], 0);
        assert_eq!(at(&slim, 14, 10), RED);
        // bacak ve baş
        assert_eq!(at(&slim, 4, 0), RED);
        assert_eq!(at(&slim, 7, 31), RED);
        // başın yanları boş
        assert_eq!(at(&classic, 0, 0)[3], 0);
    }

    #[test]
    fn front_view_legacy_64x32_mirrors() {
        // sağ kolun ön yüzünün (44..48, 20..32) yalnız en sol sütunu mavi, kalanı kırmızı
        let blue = [0, 0, 200, 255];
        let skin = png(64, 32, |x, y| {
            if (32..64).contains(&x) && y < 16 {
                CLEAR
            } else if x == 44 && (20..32).contains(&y) {
                blue
            } else {
                RED
            }
        });
        let v = front_view(&skin, false).unwrap();
        assert_eq!((v.width(), v.height()), (64, 128));
        // izleyicinin solundaki kol (oyuncunun sağ kolu) aynen: x=0 mavi
        assert_eq!(at(&v, 0, 10), blue);
        assert_eq!(at(&v, 3, 10), RED);
        // diğer kol aynalı: en dış sütun (x=15) mavi
        assert_eq!(at(&v, 15, 10), blue);
        assert_eq!(at(&v, 12, 10), RED);
    }

    #[test]
    fn hat_layer_overlays_opaque_pixels() {
        let green = [0, 180, 0, 255];
        // şapkanın ön yüzü (40..48, 8..16): sol yarısı opak yeşil, sağ yarısı şeffaf
        let skin = png(64, 64, |x, y| {
            if (40..44).contains(&x) && (8..16).contains(&y) {
                green
            } else {
                base_only(x, y, 64)
            }
        });
        let v = front_view(&skin, false).unwrap();
        assert_eq!(at(&v, 4, 0), green, "opak şapka pikseli başın üstüne");
        assert_eq!(at(&v, 11, 0), RED, "şeffaf şapka pikseli başı göstermeli");
    }

    #[test]
    fn rejects_non_skin_sizes() {
        assert!(front_view(&png(32, 32, |_, _| RED), false).is_none());
        assert!(front_view(b"not a png", false).is_none());
    }
}
