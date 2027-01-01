// Kuantum temasının ekran kartı efektleri. Her efekt ayrı bir `mode`dur:
//   1 ışık heykeli (vulu paketi): ekran ışık sütunlarına çözülür, sütunlar boşlukta dönen "vulu exclusive" yazısı olur,
//     yazı yeniden sütunlara açılıp paketin ekranını kurar.
//   2 açılış: karanlıkta gergin ışık çizgisi dalga dalga açılır, cam kutular kenarları ışıkla çizilerek yerlerinde yanar.
//   3 süperpozisyon (Kuantum temasına geçiş): ekran titreşen hayalet kopyalara ayrılır, iki tema aynı anda durur; ölçüm
//     anında hepsi yeni temaya çöker.
//   4 sayfa (vulu temasına geçiş): eski ekran kâğıt gibi köşesinden kıvrılır, altından yeni sayfa çıkar.
//
// Bağlamalar: 0 Params, 1 t_old, 2 t_new, 3 t_mask (RGBA: vulu, exclusive ve ikisinin bulanığı), 4 kullanılmaz, 5 samp.
// t_old: heykelde ve süperpozisyonda eski ekran, açılışta temanın ışığı (yazısız arka plan).

struct Params {
    res: vec2<f32>,
    t: f32,
    scale: f32,
    mask_aspect: f32,
    mode: f32,
    dpi: f32,
    _pad: f32,
    _pad2: vec4<f32>,
}

@group(0) @binding(0) var<uniform> P: Params;
@group(0) @binding(1) var t_old: texture_2d<f32>;
@group(0) @binding(2) var t_new: texture_2d<f32>;
@group(0) @binding(3) var t_mask: texture_2d<f32>;
@group(0) @binding(5) var samp: sampler;

const SKY = vec3<f32>(.55, .85, 1.25);
const LILAC = vec3<f32>(.80, .55, 1.30);

struct V {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> V {
    var p = array<vec2<f32>, 3>(vec2(-1., -1.), vec2(3., -1.), vec2(-1., 3.));
    var o: V;
    o.pos = vec4(p[vi], 0., 1.);
    o.uv = vec2(p[vi].x * .5 + .5, .5 - p[vi].y * .5);
    return o;
}

fn hash(a: vec2<f32>) -> f32 {
    var p = fract(a * vec2(123.34, 456.21));
    p += dot(p, p + 45.32);
    return fract(p.x * p.y);
}
fn in_out(a: f32) -> f32 {
    let x = clamp(a, 0., 1.);
    return select(1. - pow(2. - 2. * x, 3.) / 2., 4. * x * x * x, x < .5);
}
fn out3(a: f32) -> f32 {
    return 1. - pow(1. - clamp(a, 0., 1.), 3.);
}
/// Azalan yumuşak geçiş: x <= a iken 1, x >= b iken 0.
fn fall(a: f32, b: f32, x: f32) -> f32 {
    return 1. - smoothstep(a, b, x);
}
fn was(u: vec2<f32>) -> vec3<f32> {
    return textureSampleLevel(t_old, samp, clamp(u, vec2(.001), vec2(.999)), 0.).rgb;
}
fn next(u: vec2<f32>) -> vec3<f32> {
    return textureSampleLevel(t_new, samp, clamp(u, vec2(.001), vec2(.999)), 0.).rgb;
}

// ---- 1: ışık heykeli ----

fn sculpture(uv: vec2<f32>, p: vec2<f32>, asp: f32, z: f32) -> vec3<f32> {
    const BUILD = 3.05;
    var c = vec3(.006, .008, .016);
    // çözülme: her sütun kendi rengine uzar, ortaya çekilip söner
    if z < 1.35 {
        let melt = in_out(z / 1.05);
        let r = hash(vec2(floor(uv.x * 150.), 3.));
        let k = clamp(melt * 1.5 - r * .5, 0., 1.);
        let x = .5 + (uv.x - .5) / (1. - .86 * k * k * k);
        let y = mix(uv.y, .30 + .4 * r, k * .97);
        let far = abs(uv.y - .5) / mix(.5, .16 + .5 * r, k * k);
        var e = vec3(was(vec2(x + .004 * k, y)).r, was(vec2(x, y)).g, was(vec2(x - .004 * k, y)).b);
        let line = .6 + .9 * pow(.5 + .5 * sin(uv.x * 420. + r * 9.), 4.);
        e *= mix(1., line * 1.25, k);
        e += SKY * k * (1. - k) * .5 * line * dot(e, vec3(.4));
        c += e * step(abs(x - .5), .5) * (1. - smoothstep(.55, 1.15, far) * k) * fall(.85, 1.35, z);
    }
    let life = smoothstep(.75, 1.25, z) * fall(BUILD + .1, BUILD + .5, z);
    if life > 0. {
        // heykel: derinliğe dizilmiş yazı katmanları, kendi ekseninde döner
        let turn = mix(-1.52, .62, 1. - pow(1. - clamp((z - .80) / 2.6, 0., 1.), 1.7));
        let sn = sin(turn);
        let cs = cos(turn);
        let wide = .66 * asp;
        let ground = .212;
        // "exclusive" bir vuruş sonra soldan sağa yazılır
        let pen = smoothstep(1.55, 2.25, z);
        let nib = mix(.15, .95, pen);
        for (var side = 0; side < 2; side++) {
            var q = p;
            var gain = 1.;
            if side == 1 {
                if p.y < ground { break; }
                q.y = 2. * ground - p.y;
                q.x += .006 * sin(p.y * 130. + z * 5.) * smoothstep(ground, .5, p.y);
                gain = .34 * exp(-(p.y - ground) * 6.5);
            }
            var sum = vec3(0.);
            for (var i = 0; i < 18; i++) {
                let d = f32(i) / 17.;
                let zi = (d - .5) * .13;
                const PERSP = .42;
                let x = (q.x * (1. - PERSP * zi * cs) + zi * sn) / (cs + PERSP * q.x * sn + .001);
                let depth = 1. - PERSP * (zi * cs + x * sn);
                let u = vec2(x, q.y * depth + .012) / vec2(wide, wide * .5) + .5;
                if any(u < vec2(0.)) || any(u > vec2(1.)) { continue; }
                let m = textureSampleLevel(t_mask, samp, u, 0.);
                let shown = fall(-.06, .02, u.x - nib) * step(.001, pen);
                let n = (u.x - nib) / .03;
                let ink = m.r + m.g * (shown + 4. * exp(-n * n) * step(.001, pen) * step(pen, .999));
                let glow = m.b + m.a * shown * 1.2;
                let wave = .5 + .5 * sin(u.x * 9. - z * 5. + d * 3.);
                sum += mix(LILAC, SKY, d) * (ink * (.050 + .055 * wave) + glow * .018);
                if i == 17 { sum += ink * vec3(.55, .62, .70); }
            }
            c += sum * gain * life * (1. + .8 * fall(.8, 1.5, z));
        }
        // yazının üstünden yükselen huzme
        var beam = 0.;
        for (var i = 1; i < 9; i++) {
            let f = f32(i) / 8.;
            let u = vec2(p.x / max(abs(cs), .04), p.y + f * .42 + .012) / vec2(wide, wide * .5) + .5;
            beam += textureSampleLevel(t_mask, samp, clamp(u, vec2(0.), vec2(1.)), 0.).b * (1. - f) * .125;
        }
        c += beam * SKY * .55 * life * (.7 + .3 * sin(p.x * 190.));
        c += SKY * .0012 / (abs(p.y - ground) + .003) * exp(-abs(p.x) * 3.2) * life * .55;
        c += vec3(1.) * exp(-abs(p.x) * 85.) * exp(-abs(p.y) * 3.) * fall(1., 1.45, z) * life;
    }
    if z > BUILD {
        // kurulma: ortadan iki yana sütun sütun iner
        let r = hash(vec2(floor(uv.x * 120.), 8.));
        let k = clamp((z - BUILD) / .62 - abs(uv.x - .5) * 1.24 - r * .18, 0., 1.);
        let e = out3(k);
        var y = next(vec2(uv.x, mix(.25 + .5 * r, uv.y, e)));
        let tall = smoothstep(0., .10, e * 1.25 - abs(uv.y - .5) * 2. + .12);
        y *= 1. + 2.2 * (1. - e) * (.5 + .5 * sin(uv.x * 420.));
        y += SKY * (1. - e) * .35;
        c = mix(c, y, tall * step(.0001, k));
        c = mix(c, next(uv), smoothstep(4.05, 4.25, z));
    }
    return c;
}

// ---- 2: açılış ----

/// Cam kutular (mantıksal piksel: x0, y0, x1, y1) ve yandıkları an. Kenarı ışıkla çizilenlerin `w`si 1'dir.
struct Piece {
    lo: vec2<f32>,
    hi: vec2<f32>,
    at: f32,
    edge: f32,
}

fn opening(uv: vec2<f32>, p: vec2<f32>, asp: f32, z: f32) -> vec3<f32> {
    const MID = .42;
    let on = smoothstep(0., .55, z);
    let open = in_out((z - .55) / 1.35);
    let tight = 1. - open;
    let a = mix(.012, 1., open * open * (3. - 2. * open));
    let quiver = tight * .006 * sin(uv.x * 38. - z * 30.) * sin(uv.x * 3.14159) * smoothstep(.15, .6, z);
    let off = uv.y - MID + quiver;
    var w = vec2(uv.x, MID + off / a);
    // açılırken dalga boyunca savrulur
    w.y += tight * open * .55 * sin(uv.x * 5.5 + z * 3.2);
    let reach = mix(-.1, 1.35, out3(z / .95));
    // çizgi incecikken bir piksele çok satır düşer: birkaç örneğin ortalaması
    let dy = min(1. / (a * P.res.y), .2) / 4.;
    var light = vec3(0.);
    for (var i = 0; i < 4; i++) {
        let y = w.y + (f32(i) - 1.5) * dy;
        light += was(vec2(w.x, y)) * exp(-max(abs(y - .5) - .5, 0.) * 9.) * .25;
    }
    light *= fall(reach - .18, reach + .02, ((uv.x - .6) * asp + 1.1) / 2.3);
    let near = exp(-abs(uv.y - MID) * tight * 16.);
    var c = mix(vec3(.006, .008, .014), light, near * on) * (1. + 1.6 * tight * on);
    c += SKY * tight * on * (.0016 / (abs(off) + .0022)) * exp(-abs(uv.x - min(reach, .5)) * 1.6) * .8;
    let burst = (z - .98) / .16;
    c += mix(SKY, vec3(1.), .4) * exp(-burst * burst) * exp(-abs(uv.y - MID) * 5.) * .34;

    // pencerenin mantıksal boyutu: kutular kenarlara bağlıdır
    let s = P.dpi;
    let size = P.res / max(s * P.scale, .001);
    let px = uv * size;
    let W = size.x;
    let H = size.y;
    let box_w = select(272., 240., W < 960.);
    let gap = select(20., 16., W < 960.);
    let left = W - box_w - gap;
    var K = array<Piece, 6>(
        Piece(vec2(0.), vec2(220., H), 1.15, 1.),
        Piece(vec2(220., 0.), vec2(W, 52.), 1.55, 0.),
        Piece(vec2(220., H - 300.), vec2(left - 8., H - 190.), 1.50, 0.),
        Piece(vec2(220., H - 190.), vec2(left - 8., H - 50.), 1.72, 0.),
        Piece(vec2(left, 52.), vec2(W, H - 50.), 1.80, 0.),
        Piece(vec2(220., H - 50.), vec2(W, H), 2.05, 1.),
    );
    let full = next(uv);
    var seen = 0.;
    for (var i = 0; i < 6; i++) {
        let k = K[i];
        let t = (z - k.at) / .62;
        if t <= 0. { continue; }
        let m = (k.lo + k.hi) * .5;
        let h = (k.hi - k.lo) * .5;
        let d2 = abs(px - m) - h;
        let d = length(max(d2, vec2(0.))) + min(max(d2.x, d2.y), 0.);
        let fill = smoothstep(.15, .9, t + .25 * (1. - (px.x - k.lo.x) / (k.hi.x - k.lo.x)) - .12);
        seen = max(seen, fall(-.5, .5, d) * fill);
        if k.edge > 0. {
            // kenar boyunca koşan ışık
            let run = fract(atan2(px.y - m.y, (px.x - m.x) * h.y / h.x) / 6.28318 - t * .9 + .1 * f32(i));
            c += (SKY * .9 + .25) * exp(-abs(d) * .55) * smoothstep(.55, 1., run) * smoothstep(0., .15, t) * fall(.8, 1.25, t) * 1.5;
        }
    }
    c = mix(c, full, seen);
    return mix(c, full, smoothstep(2.45, 2.95, z));
}

// ---- 3: süperpozisyon ----

fn superposition(uv: vec2<f32>, p: vec2<f32>, asp: f32, z: f32) -> vec3<f32> {
    // ölçüm anı; yeni ekranın görüntüsü 0,7. saniyede gelir, o zamana dek kopyalar eski ekrandır
    const MEASURE = 1.85;
    let apart = smoothstep(0., .75, z) * (1. - out3((z - MEASURE) / .34));
    let done = smoothstep(MEASURE - .02, MEASURE + .10, z);
    let mixed = smoothstep(.76, 1.10, z);
    let size = vec2(asp, 1.);
    var sum = vec3(0.);
    var total = 0.;
    for (var i = 0; i < 9; i++) {
        let n = f32(i) - 4.;
        let a = n / 4.;
        let shift = vec2(a * .27 + .012 * sin(z * 7. + n * 2.), .035 * sin(z * 3.1 + n * 1.3) * a) * apart;
        let u = (p - shift) / (1. - .16 * abs(a) * apart) / size + .5;
        let d2 = abs(u - .5) * size - size * .5;
        let d = max(d2.x, d2.y);
        // kopya ne kadar yeni tema
        let state = smoothstep(.25, .75, max(mixed * (.5 + .5 * sin(z * 8.5 + n * 2.4)), done));
        var w = 1.;
        var tint = vec3(1.);
        if i != 4 {
            w = apart * exp(-a * a * 1.3) * (.55 + .45 * cos(n * 2.1 - z * 10.));
            tint = mix(vec3(.45, .95, 1.5), vec3(1.25, .60, 1.55), .5 + .5 * a);
            // kopyanın ışıklı kenarı
            sum += tint * w * .55 * (.0016 / (abs(d) + .0016)) * step(d, .02);
        }
        sum += mix(was(u), next(u), state) * tint * w * fall(-.004, .002, d);
        total += w;
    }
    var c = sum / mix(1., total * .74, apart);
    // olasılık dalgası: kopyaların üstünden geçen ince girişim ışığı
    c *= 1. + .38 * apart * cos(p.x * 46. + sin(p.y * 5. + z * 2.) * 1.5 - z * 9.) * cos(p.x * 41. + z * 7.);
    let t = z - MEASURE;
    c += mix(SKY, vec3(1.), .6) * (.0035 / (abs(p.x) + .003) * exp(-abs(p.y) * 1.2) * exp(-t * t * 190.) * 1.3 + .20 * exp(-t * t * 120.));
    return mix(c, next(uv), smoothstep(MEASURE + .40, MEASURE + .58, z));
}

// ---- 4: sayfa ----

fn noise(a: vec2<f32>) -> f32 {
    let i = floor(a);
    let f = fract(a) * fract(a) * (3. - 2. * fract(a));
    return mix(mix(hash(i), hash(i + vec2(1., 0.)), f.x), mix(hash(i + vec2(0., 1.)), hash(i + vec2(1., 1.)), f.x), f.y);
}
fn inside(u: vec2<f32>) -> bool {
    return all(u > vec2(0.)) && all(u < vec2(1.));
}

fn page(uv: vec2<f32>, p: vec2<f32>, asp: f32, z: f32) -> vec3<f32> {
    const PI = 3.14159265;
    const R = .15;
    // yeni ekranın görüntüsü gelene dek yalnız köşe kalkar
    let t = max(smoothstep(0., 1.35, z - .35), .11 * smoothstep(0., .45, z));
    let size = vec2(asp, 1.);
    let dir = normalize(vec2(1., .62));
    let reach = dot(size * .5, dir);
    let edge = mix(reach + .02, -reach - PI * R - .05, t);
    let x = dot(p, dir) - edge;
    let base = p - dir * dot(p, dir);
    // yeni sayfa; kıvrımın gölgesi üstüne düşer
    var c = next(uv) * (1. - .62 * exp(-max(x - R, 0.) * 9.) * step(0., x));
    if x < R {
        let th = asin(clamp(x / R, -1., 1.));
        let back = (base + dir * (edge + select(PI * R - x, R * (PI - th), x > 0.))) / size + .5;
        if inside(back) {
            // kâğıdın sırtı
            let q = (back - .5) * size;
            var paper = vec3(.80, .70, .56) * (.95 + .07 * noise(q * vec2(70., 55.))) * (.97 + .06 * noise(q * vec2(9., 140.)));
            paper = mix(paper, paper * (.55 + .5 * was(back)), .16);
            let lit = select(1. - .22 * exp(x * 9.), mix(.42, 1., pow(max(cos(th), 0.), .6)), x > 0.);
            let g = (x - R * .45) / (R * .28);
            c = paper * lit * .86 + vec3(1., .9, .72) * exp(-g * g) * .20;
        } else if x > 0. {
            let front = (base + dir * (edge + R * th)) / size + .5;
            if inside(front) {
                c = was(front) * mix(.55, 1., cos(th));
            }
        } else {
            let k = p + dir * .035;
            let kx = dot(k, dir) - edge;
            let over = (k - dir * dot(k, dir) + dir * (edge + select(PI * R - kx, 0., kx > 0.))) / size + .5;
            c = was(uv) * (1. - .45 * f32(inside(over)));
        }
    }
    return mix(c, next(uv), smoothstep(1.66, 1.70, z));
}

@fragment
fn fs_main(v: V) -> @location(0) vec4<f32> {
    let asp = P.res.x / P.res.y;
    let p = (v.uv - .5) * vec2(asp, 1.);
    var c: vec3<f32>;
    if P.mode < 1.5 {
        c = sculpture(v.uv, p, asp, P.t);
    } else if P.mode > 3.5 {
        c = page(v.uv, p, asp, P.t);
    } else if P.mode > 2.5 {
        c = superposition(v.uv, p, asp, P.t);
    } else {
        c = opening(v.uv, p, asp, P.t);
    }
    // bant izini kıran hafif kumlama
    return vec4(c + (hash(v.pos.xy + P.t) - .5) / 255., 1.);
}
