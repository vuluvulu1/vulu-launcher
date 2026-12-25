// Malikâne koridoru: `.superpowers/brainstorm/paket-gecisi-v3.html` içindeki `fs-J` ve ortak yardımcıların WGSL'e
// satır satır taşınmış hali. Sabitler taslakla aynıdır.
//
// Bağlamalar (Görev 5 aynen kullanır), hepsi group(0):
//   0: Params (tek biçimli arabellek, 48 bayt: res@0, t@8, scale@12, mask_aspect@16, _pad@32)
//   1: t_old    eski kare (RGBA)
//   2: t_new    yeni kare (RGBA)
//   3: t_mask   yazı maskesi (R8, yazı alfası, 1760×1080)
//   4: t_emboss kabartma dokusu (RGBA8, `emboss.rs`): rg = normal xy (n*0,5+0,5),
//               b = küçük bulanıklık (glowText(…, 2.5)), a = geniş hale (glowText(…, 9))
//   5: samp     doğrusal, kenara kenetli
//
// Taslaktan farklar:
// - `glowText` 24 örnek yerine `t_emboss`'tan tek örnekle okunur. Kabartma normali dört glowText farkı yerine
//   `t_emboss.rg`'dir. Yarıçap 5'li gölge en yakın kanal olan `b`'yi (2,5) kullanır.
// - Yazı koordinatı (taslakta ekran uv'si = maske uv'si) `mask_uv` ile maskeye çevrilir: yükseklikte ölçeklenir,
//   yatayda ortalanır; maske dışı 0.
// - Doku orijini wgpu'da da taslaktaki gibi sol üsttür (tuval yüklemesi çevirmesizdi), uv aynen kullanılır.
// - `textureSample` yerine `textureSampleLevel(…, 0)` (dallanma içinde örnekleme için; doku tek seviyeli).
// - GLSL `mod` → `modg` (floor tabanlı), `smoothstep` → `S` (a > b de çalışan açık formül), `pow(x, 2.)` → x*x.

struct Params {
    res: vec2<f32>,      // çizim hedefinin piksel boyutu
    t: f32,              // efekt zamanı (sn), 0 … 3,9
    scale: f32,          // çizim hedefi / pencere çözünürlük oranı (1 | 0,75 | 0,5)
    mask_aspect: f32,    // maskenin en-boy oranı (1760/1080)
    _pad: vec3<f32>,
}

@group(0) @binding(0) var<uniform> u: Params;
@group(0) @binding(1) var t_old: texture_2d<f32>;
@group(0) @binding(2) var t_new: texture_2d<f32>;
@group(0) @binding(3) var t_mask: texture_2d<f32>;
@group(0) @binding(4) var t_emboss: texture_2d<f32>;
@group(0) @binding(5) var samp: sampler;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
}

// tam ekran üçgen (taslaktaki vs-full)
@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> VsOut {
    var p = array<vec2<f32>, 3>(vec2(-1., -1.), vec2(3., -1.), vec2(-1., 3.));
    var o: VsOut;
    o.pos = vec4(p[vi], 0., 1.);
    return o;
}

// ---- ortak yardımcılar ----

fn h21(p0: vec2<f32>) -> f32 {
    var p = fract(p0 * vec2(123.34, 456.21));
    p += dot(p, p + 45.32);
    return fract(p.x * p.y);
}

fn vn(p: vec2<f32>) -> f32 {
    let i = floor(p);
    var f = fract(p);
    f = f * f * (3. - 2. * f);
    return mix(mix(h21(i), h21(i + vec2(1., 0.)), f.x), mix(h21(i + vec2(0., 1.)), h21(i + 1.), f.x), f.y);
}

fn fbm(p0: vec2<f32>) -> f32 {
    var s = 0.;
    var a = .5;
    var p = p0;
    for (var i = 0; i < 5; i++) {
        s += a * vn(p);
        p = p * 2.03 + vec2(1.7, 9.2);
        a *= .5;
    }
    return s;
}

// GLSL smoothstep formülü; a > b iken de tanımlı (WGSL smoothstep'te değil)
fn S(a: f32, b: f32, x: f32) -> f32 {
    let k = clamp((x - a) / (b - a), 0., 1.);
    return k * k * (3. - 2. * k);
}

// GLSL mod (floor tabanlı; WGSL `%` kesme tabanlı)
fn modg(x: f32, y: f32) -> f32 {
    return x - y * floor(x / y);
}

fn rot(v: vec2<f32>, a: f32) -> vec2<f32> {
    let c = cos(a);
    let s = sin(a);
    return vec2(c * v.x - s * v.y, s * v.x + c * v.y);
}

// ---- yazı maskesi ----

// taslakta yazı uv'si = ekran uv'si (tuval pencereyle aynı boyut). burada maske yükseklikte ölçeklenip yatayda
// ortalanır; geniş pencerede yazı gerilmez
fn mask_uv(tu: vec2<f32>) -> vec2<f32> {
    let asp = u.res.x / u.res.y;
    return vec2((tu.x - .5) * asp / u.mask_aspect + .5, tu.y);
}

fn in_mask(m: vec2<f32>) -> f32 {
    return step(0., m.x) * step(m.x, 1.) * step(0., m.y) * step(m.y, 1.);
}

// texture(uText, tu).a karşılığı; maske dışı 0
fn txt(tu: vec2<f32>) -> f32 {
    let m = mask_uv(tu);
    return textureSampleLevel(t_mask, samp, m, 0.).r * in_mask(m);
}

// kabartma dokusu; maske dışı düz normal, sıfır yükseklik
fn emb(tu: vec2<f32>) -> vec4<f32> {
    let m = mask_uv(tu);
    let e = textureSampleLevel(t_emboss, samp, m, 0.);
    return select(vec4(.5, .5, 0., 0.), e, in_mask(m) > .5);
}

// ---- fs-J ----

fn fireR(x0: f32) -> vec3<f32> {
    let x = clamp(x0, 0., 1.);
    let a = vec3(0.);
    let b = vec3(.5, .07, .01);
    let c = vec3(1., .4, .06);
    let d = vec3(1., .78, .3);
    let e = vec3(1., .97, .85);
    if (x < .25) { return mix(a, b, x / .25); }
    if (x < .5) { return mix(b, c, (x - .25) / .25); }
    if (x < .8) { return mix(c, d, (x - .5) / .3); }
    return mix(d, e, (x - .8) / .2);
}

fn ign(z: f32) -> f32 { return .75 + z * .028; }

fn flick(k: f32, s: f32) -> f32 { return .78 + .22 * vn(vec2(u.t * 11., k * 3.7 + s * 9.)); }

const W: f32 = 1.;
const FL: f32 = -.55;
const CE: f32 = .95;
const ZD: f32 = 21.5;

fn sdSeg(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
    let pa = p - a;
    let ba = b - a;
    let hh = clamp(dot(pa, ba) / dot(ba, ba), 0., 1.);
    return length(pa - ba * hh);
}

@fragment
fn fs_main(@builtin(position) fc: vec4<f32>) -> @location(0) vec4<f32> {
    // wgpu'da fragman konumu sol üstten; taslaktaki UV() de y'yi çevirip sol üst orijin veriyordu
    let uv0 = fc.xy / u.res;
    let t = u.t;
    let asp = u.res.x / u.res.y;
    // piksel ölçekli ayrıntılar (toz, gren) pencere pikseline göre
    let wres = u.res / max(u.scale, .01);
    const T1 = 1.62;   // "vulu" çarpar
    const T2 = 1.92;   // bir vuruş sonra "exclusive" girer
    let slam = exp(-max(t - T1, 0.) * 8.) * step(T1, t);
    let slam2 = exp(-max(t - T2, 0.) * 10.) * step(T2, t);
    let flare = 1. + 1.4 * slam;
    var uv = uv0 + (vec2(h21(vec2(floor(t * 60.), 2.)), h21(vec2(floor(t * 60.), 6.))) - .5) * (.034 * slam + .012 * slam2);
    { // şok dalgası: çarpmada koridor yazının merkezinden halka halinde bükülür
        let sq = (uv - vec2(.5, .47)) * vec2(asp, 1.);
        let sr = length(sq);
        let st = t - T1;
        let ring = exp(-abs(sr - st * 2.4) * 12.) * S(0., .05, st) * (1. - S(.25, .7, st));
        uv -= sq / (sr + 1e-4) / vec2(asp, 1.) * ring * .045;
    }
    let camZ = 1.5 * t + 14. * S(.6, 3., t) + 3. * S(3., 3.8, t);
    let calm = 1. - S(2.9, 3.4, t);
    var p = (uv - .5) * vec2(asp, 1.);
    p.y = -p.y;
    let ro = vec3(sin(t * 1.3) * .05 * calm, sin(t * 7.) * .006 * S(.6, 1.2, t) * calm, 0.);
    let rd = normalize(vec3(p, 1.1));
    // rd.x == 0'da taslak -inf verirdi (tek piksellik bozuk sütun); >= ile +inf olur, duvar seçilmez
    let tW = select((-W - ro.x) / rd.x, (W - ro.x) / rd.x, rd.x >= 0.);
    let tF = select(1e9, (FL - ro.y) / rd.y, rd.y < 0.);
    let tC = select(1e9, (CE - ro.y) / rd.y, rd.y > 0.);
    let tE = (ZD - camZ) / rd.z;
    let tt = min(min(tW, tF), min(tC, tE));
    let h = ro + rd * tt;
    let z = h.z + camZ;
    let open = S(2.95, 3.35, t);
    var alb = vec3(0.);
    var nrm = vec3(0.);
    var col: vec3<f32>;
    var emit = false;
    var gloss = 0.;
    var ao = 1.;
    let isFloor = tt == tF;
    var em = vec3(0.);
    let gold = vec3(.78, .56, .26);
    if (tt == tE) { // koridorun sonu: büyük çift kapı
        nrm = vec3(0., 0., -1.);
        let inDoor = abs(h.x) < .75 && abs(h.y) < .46;
        let frame = abs(h.x) < .83 && abs(h.y) < .53 && !inDoor;
        if (inDoor) {
            let lw = .75 * (1. - open);
            if (h.x < -.75 + lw || h.x > .75 - lw) {
                let lx = select((.75 - h.x) / max(lw, .001), (h.x + .75) / max(lw, .001), h.x < 0.);
                let pf = abs(fract(vec2(lx * 2., (h.y + .46) / .92 * 3.)) - .5);
                alb = vec3(.15, .07, .035) + gold * .55 * max(S(.4, .44, pf.x), S(.4, .44, pf.y));
                alb += gold * S(.06, .03, length(vec2(lx - .92, h.y) * vec2(1., 1.))) * 1.2;
            } else {
                emit = true;
                em = textureSampleLevel(t_new, samp, vec2((h.x + .75) / 1.5, .5 - h.y / .92), 0.).rgb + vec3(1., .86, .62) * (1. - open) * 1.5;
            }
        } else if (frame) {
            alb = gold * .8;
        } else {
            alb = vec3(.3, .05, .07);
        }
    } else if (tt == tW) { // duvar
        let side = sign(h.x);
        nrm = vec3(-side, 0., 0.);
        let fb = fract(z / 3.);
        if (abs(fb - .5) > .45) {
            alb = vec3(.36, .3, .23) * (.85 + .15 * S(0., .2, abs(sin(z * 60.))));          // pilaster
        } else if (h.y < -.12) { // ahşap lambri
            let pp = abs(vec2(fract(z * 1.5), (h.y - FL) / (-.12 - FL)) - .5);
            alb = (vec3(.17, .085, .04) + (fbm(vec2(z * 26., h.y * 2.5)) - .5) * .09) * (1. - .45 * max(S(.4, .45, pp.x), S(.36, .44, pp.y)));
        } else { // kırmızı damask, altın motif
            let m = S(.09, 0., abs(sin(z * 9.) * cos(h.y * 9.) - .5 * sin((z + h.y) * 4.5)));
            alb = mix(vec3(.33, .05, .07), gold, m * .5);
            alb *= .86 + .14 * vn(vec2(z, h.y) * 420.);
            let bay = floor(z / 3.);
            let bx = (fb - .5) / .17;
            let bottom = .02 - (1. - abs(bx)) * .15;
            if (modg(bay, 2.) > .5) { // vulu armalı flama: kraliyet moru ya da zümrüt, dalgalanır
                if (abs(bx) < 1. && h.y < .86 && h.y > bottom) {
                    let wave = .5 + .5 * sin(h.y * 10. - t * 4. + bay * 1.7 + bx * 2.);
                    let base = select(vec3(.09, .44, .26), vec3(.4, .11, .46), modg(bay, 4.) > 2.5);
                    let e = vec2(bx, (h.y - .45) / .17);
                    let emv = S(.16, .06, min(sdSeg(e, vec2(-.55, .6), vec2(0., -.6)), sdSeg(e, vec2(.55, .6), vec2(0., -.6))));
                    let brd = max(S(.8, .86, abs(bx)), S(.045, .02, h.y - bottom));
                    alb = mix(base * (.7 + .45 * wave), gold * (.8 + .3 * wave), max(emv, brd));
                }
            } else if (abs(fb - .5) < .3 && h.y > .06 && h.y < .64) { // tablo
                let inner = abs(fb - .5) < .26 && h.y > .1 && h.y < .6;
                alb = select(gold * .85, vec3(.1, .08, .06) + vec3(.12, .1, .06) * fbm(vec2(z * 3., h.y * 4.)) + vec3(.05, .07, .09) * S(.35, .6, h.y), inner);
            }
        }
        if (abs(h.y + .12) < .018 || h.y > .86) { alb = gold * .85; }
        ao = .45 + .55 * S(0., .2, min(h.y - FL, CE - h.y));
    } else if (tt == tF) { // zemin: mermer dama, ortada halı
        nrm = vec3(0., 1., 0.);
        if (abs(h.x) < .36) {
            alb = vec3(.42, .05, .07);
            if (abs(abs(h.x) - .31) < .02) { alb = gold * .8; }
            alb += gold * .25 * S(.05, 0., abs(abs(fract(z * 2.) - .5) + abs(h.x) * 1.5 - .3));
            alb *= .82 + .18 * vn(vec2(h.x, z) * 300.);
        } else {
            let ck = modg(floor(z * 1.25) + floor(h.x * 1.25), 2.);
            alb = mix(vec3(.05, .045, .045), vec3(.66, .6, .5), ck) + (fbm(vec2(h.x, z) * 6.) - .5) * .06;
            let vf = abs(fbm(vec2(h.x, z) * 2.2 + ck * 5.) - .5);
            alb += select(gold * .45, -vec3(.22, .2, .17), ck > .5) * (1. - S(0., .035, vf));
            gloss = 1.;
        }
        ao = .45 + .55 * S(0., .2, W - abs(h.x));
    } else { // tavan: kasetli ahşap
        nrm = vec3(0., -1., 0.);
        let cc = abs(fract(vec2(h.x * 1.5, z)) - .5);
        alb = select(vec3(.09, .05, .03), gold * .6, max(cc.x, cc.y) > .44);
        ao = .45 + .55 * S(0., .2, W - abs(h.x));
    }
    let metal = step(.45, alb.r) * step(alb.b, alb.r * .45);
    if (emit) {
        col = em;
    } else {
        var L = vec3(.05, .035, .03);
        var Sp = vec3(0.);
        let hw = vec3(h.x, h.y, z);
        let k0 = floor(camZ / 3.) - 1.;
        for (var i = 0; i < 10; i++) {
            let k = k0 + f32(i);
            let zk = k * 3.;
            let on = S(ign(zk), ign(zk) + .12, t);
            if (on <= 0. || zk > ZD) { continue; }
            for (var s = 0; s < 2; s++) {
                let sx = select(1., -1., s == 0);
                let dl = vec3(sx * (W - .12), .4, zk) - hw;
                let dd = dot(dl, dl);
                let ln = normalize(dl);
                let df = max(dot(nrm, ln), 0.);
                let lc = vec3(1., .62, .34) * on * flick(k, f32(s)) * flare / (1. + dd * 2.);
                L += lc * df * 1.4;
                Sp += lc * pow(max(dot(nrm, normalize(ln - rd)), 0.), mix(40., 110., gloss)) * df;
            }
        }
        let dl = vec3(0., 0., ZD) - hw;
        L += vec3(1., .85, .62) * max(open, .06) * 1.8 * max(dot(nrm, normalize(dl)), 0.) / (1. + dot(dl, dl) * .06);
        col = (alb * L * 2.3 + Sp * (metal * 2.6 + gloss * 1.8)) * ao;
    }
    col = mix(col, vec3(.045, .022, .014), (1. - exp(-tt * .085)) * select(1., .3, emit));
    // meşale alevleri
    let k0f = floor(camZ / 3.);
    for (var i = 0; i < 8; i++) {
        let k = k0f + f32(i);
        let zk = k * 3.;
        let rel = zk - camZ;
        if (rel < .3 || zk > ZD - .2) { continue; }
        let on = S(ign(zk), ign(zk) + .12, t);
        for (var s = 0; s < 2; s++) {
            let sx = select(1., -1., s == 0);
            let pos = vec3(sx * (W - .12) - ro.x, .47 - ro.y, rel);
            let sp = pos.xy / pos.z * 1.1;
            let sz = .085 / pos.z * 1.1;
            let q = (p - sp) / sz;
            if (abs(q.x) < .45 && q.y < -.25 && q.y > -1.3) { col = mix(col, gold * (.15 + .6 * on), .9); }   // aplik
            if (on <= 0.) { continue; }
            let fk = flick(k, f32(s)) * flare;
            col += vec3(1., .5, .15) * on * fk * exp(-length(q) * .8) * .22;
            let ia = t - ign(zk);
            if (ia > 0. && ia < .7) { // tutuşma: parlama ve kıvılcım püskürmesi
                col += vec3(1., .6, .2) * exp(-length(q) * .35) * exp(-ia * 9.) * 1.2;
                for (var j = 0; j < 10; j++) {
                    let hs = h21(vec2(f32(j), k * 7. + f32(s)));
                    let hv = h21(vec2(f32(j) + 20., k * 3. + f32(s)));
                    let ac = hs * 6.2832;
                    let sp2 = vec2(cos(ac), sin(ac) * .7 + .6) * (4. + hv * 8.) * ia + vec2(0., -ia * ia * 18.);
                    col += vec3(1., .78, .4) * S(.32, 0., length(q - sp2)) * (1. - ia / .7) * 1.6;
                }
            }
            if (abs(q.x) > 3. || q.y < -1. || q.y > 4.) { continue; }
            let w = q + vec2((fbm(q * 1.4 + vec2(k * 3., -t * 7.)) - .5) * .9 * max(q.y, 0.) * .6, 0.);
            let d = length(vec2(w.x * (1.7 + max(w.y, 0.) * 1.1), (w.y - .6) * .55));
            let fi = S(.78, .05, d) * on * fk;
            col += fireR(fi * 1.1) * fi * 1.7;
            if (isFloor && gloss > 0.) { // alevin cilalı mermerdeki yansıması
                var qr = (p - vec2(pos.x, 2. * FL - .47 - ro.y) / pos.z * 1.1) / sz;
                qr.y = -qr.y * .55;
                qr.x += (vn(vec2(p.y * 90., t * 3.)) - .5) * .7;
                let dr = length(vec2(qr.x * (1.7 + max(qr.y, 0.) * 1.1), (qr.y - .6) * .55));
                let fr = S(.9, .05, dr) * on * fk;
                col += fireR(fr) * fr * .55 + vec3(1., .5, .15) * on * exp(-length(qr * vec2(1., .5)) * .7) * .12;
            }
        }
    }
    // gül yaprakları: koridorda kameraya doğru savrulur
    let pa = S(1., 1.3, t) * (1. - S(3.2, 3.5, t));
    if (pa > 0.) {
        for (var i = 0; i < 36; i++) {
            let fi = f32(i);
            let r1 = h21(vec2(fi, 1.));
            let r2 = h21(vec2(fi, 2.));
            let r3 = h21(vec2(fi, 3.));
            let pz = modg(r1 * 10. - t * (5. + r3 * 3.), 10.) + .25;
            let pp = vec3(r2 * 1.8 - .9 + sin(t * 2. + fi) * .12, r3 * 1.3 - .5 + sin(t * 3. + fi * 1.7) * .06, pz);
            let sp = (pp.xy - ro.xy) / pp.z * 1.1;
            let sz = .024 / pp.z * 1.1;
            var q = rot((p - sp) / sz, t * 3. + fi);
            q.x *= 1. + .6 * sin(t * 6. + fi);
            let e = S(1., .55, length(q * vec2(1., 1.8)));
            col = mix(col, mix(vec3(.5, .02, .07), vec3(.92, .24, .3), r1) * (.55 + .45 * sin(t * 6. + fi)), e * pa * S(10., 7., pz));
        }
    }
    // kapı aralanınca içeri dolan ışık hüzmeleri
    let Dd = max(ZD - camZ, .6);
    let rv = p - vec2(-ro.x, -ro.y) / Dd * 1.1;
    let ang = atan2(rv.y, rv.x);
    let rl = length(rv);
    let rays = pow(vn(vec2(ang * 9., t * .7)), 2.5) * (.6 + .4 * vn(vec2(ang * 23., t)));
    let rI = open + S(2.35, 2.95, t) * (1. - open) * .35;
    col += vec3(1., .86, .62) * (rays * exp(-rl * 1.1) * 1.5 + exp(-rl * 3.) * .5) * rI;
    // ışıkta uçuşan toz
    col += vec3(1., .75, .4) * step(.9985, h21(floor((uv0 + vec2(sin(uv0.y * 9. + t) * .004, t * .015)) * wres / 2.))) * .7 * S(.8, 1.2, t) * calm;
    col = col * (2.51 * col + .03) / (col * (2.43 * col + .59) + .14);   // film benzeri ton eşleme
    col += (h21(uv0 * wres + fract(t) * 91.) - .5) * .035 * calm;
    // yazı: "vulu" derinlikten hızlanarak gelir ve çarpar; "exclusive" bir vuruş sonra sağdan altın kesikle girer
    let c = vec2(.5, .47);
    let st1 = max(t - T1, 0.);
    var sv = mix(.03, 1., pow(S(1.2, T1, t), 3.));
    sv *= 1. + step(T1, t) * .16 * exp(-st1 * 9.) * cos(st1 * 34.);       // çarpınca esneyip oturur
    let thru = pow(S(2.62, 2.95, t), 2.);                                   // sonunda içinden geçilir
    sv *= 1. + 5. * thru;
    let tA = step(1.2, t) * (1. - S(2.75, 2.95, t));
    let ex = S(T2 - .2, T2, t);
    let exOff = (1. - ex) * (1. - ex) * .7;
    let exOn = step(T2 - .2, t);
    let tuV = (uv - c) / sv + c;
    let tuE = (uv - vec2(exOff, 0.) - c) / (1. + 5. * thru) + c;
    let mV = txt(tuV) * step(tuV.y, .505);
    var mE = 0.;
    for (var i = 0; i < 5; i++) {
        let q2 = tuE + vec2(f32(i) * .02 * (1. - ex), 0.);
        mE += txt(q2) * step(.505, q2.y);
    }
    mE *= exOn / 5.;
    let m = max(mV, mE) * tA;
    // kabartmalı metal: bulanık maskenin eğiminden yüzey normali (önceden hesaplı, t_emboss.rg)
    let tuM = select(tuE, tuV, mV > mE);
    let nxy = (emb(tuM).rg * 255. - 127.5) / 127.5;
    let tn = vec3(nxy, sqrt(max(1. - dot(nxy, nxy), 0.)));
    let kl = normalize(vec3(-.5, .6, .7));
    let kd = max(dot(tn, kl), 0.);
    let ks = pow(max(dot(reflect(-kl, tn), vec3(0., 0., 1.)), 0.), 30.);
    let fl = .92 + .08 * vn(vec2(t * 10., 3.));
    let sw1 = (uv.x + uv.y * .4) - (-.3 + (t - T1 - .12) * 1.8);
    let sw2 = (uv.x + uv.y * .4) - (-.3 + (t - T1 - .85) * 1.8);
    let sweep = exp(-sw1 * sw1 * 70.) + .6 * exp(-sw2 * sw2 * 70.);
    let metalc = mix(vec3(.42, .2, .05), vec3(.95, .66, .26), kd) * (.75 + .35 * vn(mask_uv(tuM) * 50.)) + vec3(1., .93, .8) * ks * 1.5 + vec3(1., .95, .85) * (sweep * .9 + slam * .6);
    // gölge ve koyu hale: yazı zeminden kopar (glowText r=5 → en yakın kanal b)
    let shd = emb(tuV - vec2(.006, -.012)).b * step(tuV.y, .53) + emb(tuE - vec2(.006, -.012)).b * step(.48, tuE.y) * exOn;
    col = mix(col, col * .1, clamp(shd * 2.3, 0., 1.) * tA * .88);
    // turuncu parıltı (glowText r=9 → a)
    let g = emb(tuV).a * step(tuV.y, .53) + emb(tuE).a * step(.48, tuE.y) * exOn * .8;
    col += vec3(1., .5, .15) * g * (1. + 1.6 * slam + .6 * slam2) * tA * (1. - m) * fl;
    // çarpmada renk kayması
    let ca = .007 * slam;
    let mr = txt((uv + vec2(ca, 0.) - c) / sv + c);
    let mb = txt((uv - vec2(ca, 0.) - c) / sv + c);
    col += vec3(mr - mV, 0., mb - mV) * step(tuV.y, .505) * 1.3 * tA;
    col = mix(col, metalc * fl, m);
    // "exclusive" girerken yatay altın kesik, çarpma anında ekran parlaması
    col += vec3(1., .86, .55) * exp(-abs(uv.y - .585) * 55.) * S(T2 - .2, T2, t) * (1. - S(T2, T2 + .3, t)) * 1.2;
    col += vec3(1., .92, .78) * exp(-st1 * 14.) * step(T1, t) * .55;
    // yazı çarpınca altın kıvılcım yağmuru
    let sa = t - T1;
    if (sa > 0. && sa < .9) {
        for (var j = 0; j < 48; j++) {
            let hs = h21(vec2(f32(j), 41.));
            let hv = h21(vec2(f32(j), 57.));
            let ac = hs * 6.2832;
            let sp3 = c + vec2(cos(ac) / asp, sin(ac) * .8 - .25) * (.5 + hv * .9) * sa + vec2(0., sa * sa * .9);
            let dsp = length((uv0 - sp3) * vec2(asp, 1.));
            col += mix(vec3(1., .7, .3), vec3(1., .95, .8), hv) * S(.006, 0., dsp) * (1. - sa / .9) * 1.8;
        }
    }
    // başlangıç: eski pencere çift kapı gibi kameraya doğru açılır
    let a = pow(S(0., .7, t), 1.1) * 1.5;
    if (a < 1.49) {
        let wl = .5 * cos(a);
        if (uv0.x < wl || uv0.x > 1. - wl) {
            let left = uv0.x < wl;
            let uu = select((1. - uv0.x) / wl, uv0.x / wl, left);
            let sc = 1. + sin(a) * uu * .9;
            let vy = .5 + (uv0.y - .5) / sc;
            if (vy > 0. && vy < 1.) {
                let oc = textureSampleLevel(t_old, samp, vec2(select(1. - uu * .5, uu * .5, left), vy), 0.).rgb * (1. - .55 * sin(a));
                col = oc + vec3(1., .6, .25) * S(.97, 1., uu) * sin(a) * .4;
            }
        }
    }
    // kapıdan geçiş
    let D = ZD - camZ;
    col = mix(col, textureSampleLevel(t_new, samp, uv0, 0.).rgb, S(1.12, .98, D));
    col += vec3(1., .9, .72) * exp(-abs(D - 1.) * 4.) * open * .35;
    col += vec3(1., .85, .65) * slam * .15;
    return vec4(col, 1.);
}
