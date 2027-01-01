//! Koridor shader'ı, yazı maskesi ve kabartma ön geçişi testleri.

use super::emboss::emboss;
use super::{KORIDOR_WGSL, KUANTUM_WGSL, MASK_PNG};

fn parse() -> naga::Module {
    naga::front::wgsl::parse_str(KORIDOR_WGSL).unwrap_or_else(|e| panic!("{}", e.emit_to_string(KORIDOR_WGSL)))
}

#[test]
fn koridor_wgsl_validates() {
    let module = parse();
    naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
        .validate(&module)
        .unwrap_or_else(|e| panic!("{}", e.emit_to_string(KORIDOR_WGSL)));
    let names: Vec<&str> = module.entry_points.iter().map(|e| e.name.as_str()).collect();
    assert!(names.contains(&"vs_main"), "{names:?}");
    assert!(names.contains(&"fs_main"), "{names:?}");
}

#[test]
fn kuantum_wgsl_validates_and_shares_the_params_size() {
    let module = naga::front::wgsl::parse_str(KUANTUM_WGSL).unwrap_or_else(|e| panic!("{}", e.emit_to_string(KUANTUM_WGSL)));
    naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
        .validate(&module)
        .unwrap_or_else(|e| panic!("{}", e.emit_to_string(KUANTUM_WGSL)));
    let params = module.types.iter().find(|(_, t)| t.name.as_deref() == Some("Params")).expect("Params yok").1;
    let naga::TypeInner::Struct { members, span } = &params.inner else { panic!("Params yapı değil") };
    let at = |n: &str| members.iter().find(|m| m.name.as_deref() == Some(n)).map(|m| m.offset);
    assert_eq!((at("t"), at("scale"), at("mode"), at("dpi"), *span), (Some(8), Some(12), Some(20), Some(24), 48));
}

#[test]
fn koridor_params_layout_is_48_bytes() {
    // Görev 5'in tek biçimli arabelleği bu yerleşime uyar:
    // res@0, t@8, scale@12, mask_aspect@16, _pad (vec3, 16 hizalı)@32, boyut 48.
    let module = parse();
    let (members, span) = module
        .types
        .iter()
        .find_map(|(_, ty)| match (&ty.name, &ty.inner) {
            (Some(n), naga::TypeInner::Struct { members, span }) if n == "Params" => Some((members.clone(), *span)),
            _ => None,
        })
        .expect("Params yok");
    let got: Vec<(String, u32)> = members.iter().map(|m| (m.name.clone().unwrap(), m.offset)).collect();
    let want: Vec<(String, u32)> = [("res", 0), ("t", 8), ("scale", 12), ("mask_aspect", 16), ("_pad", 32)]
        .iter()
        .map(|(n, o)| (n.to_string(), *o))
        .collect();
    assert_eq!(got, want);
    assert_eq!(span, 48);
}

#[test]
fn mask_png_is_expected_size() {
    let img = image::load_from_memory(MASK_PNG).expect("maske çözülmedi");
    assert_eq!((img.width(), img.height()), (1760, 1080));
    assert!(
        matches!(img.color(), image::ColorType::L8 | image::ColorType::La8),
        "renk türü {:?}",
        img.color()
    );
    // boş değil: yazı var, zemin siyah
    let l = img.to_luma8();
    let lit = l.pixels().filter(|p| p.0[0] > 128).count();
    assert!(lit > 10_000, "yazı pikseli az: {lit}");
    assert_eq!(l.get_pixel(0, 0).0[0], 0);
}

#[test]
fn emboss_flat_mask_has_up_normal() {
    let (w, h) = (64u32, 40u32);
    let out = emboss(&vec![0u8; (w * h) as usize], w, h);
    assert_eq!(out.len(), (w * h * 4) as usize);
    for px in out.chunks_exact(4) {
        assert!(px[0].abs_diff(128) <= 1 && px[1].abs_diff(128) <= 1, "{px:?}");
        assert_eq!((px[2], px[3]), (0, 0), "{px:?}");
    }
}

#[test]
fn emboss_disk_blurs_and_tilts_outward() {
    // ortada dolu bir disk: b ve a merkezde yüksek, kenarda yumuşak; normal dışa eğilir
    let (w, h) = (128u32, 128u32);
    let mut m = vec![0u8; (w * h) as usize];
    for y in 0..h {
        for x in 0..w {
            let (dx, dy) = (x as f32 - 64.0, y as f32 - 64.0);
            if dx * dx + dy * dy < 20.0 * 20.0 {
                m[(y * w + x) as usize] = 255;
            }
        }
    }
    let out = emboss(&m, w, h);
    let px = |x: u32, y: u32| &out[((y * w + x) * 4) as usize..][..4];
    assert!(px(64, 64)[2] > 250, "merkez b {:?}", px(64, 64));
    assert!(px(64, 64)[3] > 200, "merkez a {:?}", px(64, 64));
    // disk kenarı (r=20): küçük bulanıklık yarıya yakın, geniş hale diskin dışına taşar
    let e = px(84, 64);
    assert!((60..200).contains(&e[2]), "kenar b {e:?}");
    assert!(px(100, 64)[3] > 5, "hale taşmalı {:?}", px(100, 64));
    assert!(px(100, 64)[2] < 3, "küçük bulanıklık taşmamalı {:?}", px(100, 64));
    // sağ kenarda yükseklik sağa düşer: hx < 0 → nx = -hx*5 > 0 (r > 128)
    assert!(e[0] > 160, "sağ kenar normali {e:?}");
    // alt kenarda (uv y aşağı) hy < 0 → ny = hy*5 < 0 (g < 128); taslaktaki işaret
    assert!(px(64, 84)[1] < 96, "alt kenar normali {:?}", px(64, 84));
    // üst kenar tersi
    assert!(px(64, 44)[1] > 160, "üst kenar normali {:?}", px(64, 44));
}
