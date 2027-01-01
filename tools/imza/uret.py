# Açılıştaki el yazısı imzayı üretir:
#   apps/vulu/src/signature_paths.rs  harf yolları + kuyruk (kalemin izlediği rota, Rust'ta parça parça çizilir)
#   apps/vulu/ui/signature.slint      harflerin mürekkep dolguları, kalem izi ve kalem ucu
#   apps/vulu/ui/wordmark.slint      sol üstteki ve giriş kartındaki el yazısı "vulu" (sitedeki kısa logoyla aynı)
# Kaynak: eski C# launcher'ın Shared/ScriptTitle.Letters.cs dosyası (Great Vibes harfleri, yol olarak).
# Kullanım (repo kökünden):
#   python3 tools/imza/uret.py ~/proje/vulu-launcher-legacy/Shared/ScriptTitle.Letters.cs
import re, sys

src = open(sys.argv[1]).read()
letters = re.findall(r'"(M[^"]+)"', src)
VX, VY, VW, VH = -3, -831, 4401, 1182
S = 0.1  # 1 viewBox birimi = 0.1 px → imza 440 px genişliğinde

# Kuyruk: eski launcher'da 560 px genişliğindeki imzanın üstüne çizilen kalem çizgisi ("r"nin ucundan sola).
# 560 px'lik koordinatlar viewBox'a çevrilir.
k = VW / 560
def tv(x, y):
    return f"{x * k + VX:.1f} {y * k + VY:.1f}"
tail = (f"M{tv(548, 112)}C{tv(590, 150)} {tv(330, 126)} {tv(170, 140)}"
        f"C{tv(110, 145)} {tv(60, 150)} {tv(30, 146)}")

rs = ['// Üretildi: tools/imza/uret.py (kaynak: eski launcher Shared/ScriptTitle.Letters.cs). Elle düzenlemeyin.',
      '',
      '/// Harfler, yazılış sırasıyla (viewBox: x -3, y -831, 4401 × 1182).',
      'pub const LETTERS: &[&str] = &[']
rs += [f'    "{d}",' for d in letters]
rs += ['];', '', '/// Harflerin altından sağdan sola çekilen kuyruk (aynı viewBox).', f'pub const TAIL: &str = "{tail}";', '',
       f'pub const VIEW_X: f32 = {VX}.0;', f'pub const VIEW_Y: f32 = {VY}.0;', f'pub const SCALE: f32 = {S};', '']
open('apps/vulu/src/signature_paths.rs', 'w').write('\n'.join(rs))

box = f'viewbox-x: {VX}; viewbox-y: {VY}; viewbox-width: {VW}; viewbox-height: {VH};'
fills = '\n'.join(
    f'    Path {{ width: root.width; height: root.height; {box}\n'
    f'        fill: root.ink-brush; opacity: root.ink[{i}];\n'
    f'        commands: "{d}"; }}'
    for i, d in enumerate(letters))
slint = f'''// Üretildi: tools/imza/uret.py (kaynak: eski launcher Shared/ScriptTitle.Letters.cs, Great Vibes harfleri). Elle düzenlemeyin.
// Kalem harflerin çizgisi boyunca ilerler (rota Rust'ta: src/signature.rs, her karede pen-commands); her harf kalem
// geçtikten sonra mürekkeple dolar (ink[i]); en sonda kalem kuyruğu çeker.
export component Signature inherits Rectangle {{
    /// kalemin şimdiye kadar çizdiği iz (SVG yol komutları, viewBox birimleri)
    in property <string> pen-commands;
    /// harf başına mürekkep (0–1)
    in property <[float]> ink;
    /// kalem ucu (px, bu bileşene göre); pen-on false iken gizli
    in property <length> tip-x;
    in property <length> tip-y;
    in property <bool> pen-on;
    in property <color> pen;
    in property <brush> ink-brush;
    width: {VW * S:.1f}px; height: {VH * S:.1f}px;
{fills}
    Path {{ width: root.width; height: root.height; {box}
        fill: transparent; stroke: root.pen; stroke-width: 1.4px;
        commands: root.pen-commands; }}
    Rectangle {{
        x: root.tip-x - 4px; y: root.tip-y - 4px; width: 8px; height: 8px; border-radius: 4px;
        background: root.pen.brighter(25%);
        drop-shadow-blur: 10px; drop-shadow-color: root.pen;
        opacity: root.pen-on ? 1 : 0;
        animate opacity {{ duration: 200ms; }}
    }}
}}
'''
open('apps/vulu/ui/signature.slint', 'w').write(slint)

# Kısa logo: ilk dört harf tek yolda, sitedeki `Wordmark.jsx` ile aynı kesim
short = ' '.join(letters[:4])
open('apps/vulu/ui/wordmark.slint', 'w').write(f'''// Üretildi: tools/imza/uret.py (Great Vibes harfleri, sitedeki logoyla aynı). Elle düzenlemeyin.
/// El yazısı "vulu". Genişlik verilir, yükseklik orandan gelir; rengi tema verir.
export component Wordmark inherits Rectangle {{
    in property <brush> ink;
    height: self.width * 670 / 1320;
    accessible-role: image; accessible-label: "vulu";
    Path {{ width: root.width; height: root.height; viewbox-x: -3; viewbox-y: -650; viewbox-width: 1320; viewbox-height: 670;
        fill: root.ink;
        commands: "{short}"; }}
}}
''')
