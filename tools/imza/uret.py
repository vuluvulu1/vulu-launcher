# Açılıştaki el yazısını ve kısa logoyu üretir:
#   apps/vulu/src/signature_paths.rs  harf yolları (kalemin izlediği rota, Rust'ta parça parça çizilir)
#   apps/vulu/ui/signature.slint      harflerin mürekkep dolguları, kalem izi ve kalem ucu
#   apps/vulu/ui/wordmark.slint      sol üstteki ve giriş kartındaki el yazısı "vulu" (sitedeki kısa logoyla aynı)
# Kaynak: eski C# launcher'ın Shared/ScriptTitle.Letters.cs dosyası (Great Vibes harfleri, yol olarak).
# Kullanım (repo kökünden):
#   python3 tools/imza/uret.py ~/proje/vulu-launcher-legacy/Shared/ScriptTitle.Letters.cs
import re, sys

src = open(sys.argv[1]).read()
# ilk dört harf: "vulu", sitedeki `Wordmark.jsx` ile aynı kesim
letters = re.findall(r'"(M[^"]+)"', src)[:4]
VX, VY, VW, VH = -3, -650, 1320, 670

rs = ['// Üretildi: tools/imza/uret.py (kaynak: eski launcher Shared/ScriptTitle.Letters.cs). Elle düzenlemeyin.',
      '',
      f'/// Harfler, yazılış sırasıyla (viewBox: x {VX}, y {VY}, {VW} × {VH}).',
      'pub const LETTERS: &[&str] = &[']
rs += [f'    "{d}",' for d in letters]
rs += ['];', '', f'pub const VIEW_X: f32 = {VX}.0;', f'pub const VIEW_Y: f32 = {VY}.0;', f'pub const VIEW_W: f32 = {VW}.0;', '']
open('apps/vulu/src/signature_paths.rs', 'w', encoding='utf-8', newline='\n').write('\n'.join(rs))

box = f'viewbox-x: {VX}; viewbox-y: {VY}; viewbox-width: {VW}; viewbox-height: {VH};'
fills = '\n'.join(
    f'    Path {{ width: root.width; height: root.height; {box}\n'
    f'        fill: root.ink-color; opacity: root.ink[{i}];\n'
    f'        commands: "{d}"; }}'
    for i, d in enumerate(letters))
slint = f'''// Üretildi: tools/imza/uret.py (Great Vibes harfleri, Wordmark ile aynı kutu). Elle düzenlemeyin.
// Kalem harflerin çizgisi boyunca ilerler (rota Rust'ta: src/signature.rs, her karede pen-commands); her harf kalem
// geçtikten sonra mürekkeple dolar (ink[i]).
export component Signature inherits Rectangle {{
    /// kalemin şimdiye kadar çizdiği iz (SVG yol komutları, viewBox birimleri)
    in property <string> pen-commands;
    /// harf başına mürekkep (0–1)
    in property <[float]> ink;
    /// kalem ucu (genişliğin oranı); pen-on false iken gizli
    in property <float> tip-x;
    in property <float> tip-y;
    in property <bool> pen-on;
    in property <color> pen;
    in property <color> ink-color;
    height: self.width * {VH} / {VW};
    accessible-role: image; accessible-label: "vulu";
{fills}
    if root.pen-commands != "": Path {{ width: root.width; height: root.height; {box}
        fill: transparent; stroke: root.pen; stroke-width: 1.4px;
        commands: root.pen-commands; }}
    Rectangle {{
        x: root.tip-x * root.width - 4px; y: root.tip-y * root.width - 4px; width: 8px; height: 8px; border-radius: 4px;
        background: root.pen.brighter(25%);
        drop-shadow-blur: 14px; drop-shadow-color: root.pen;
        opacity: root.pen-on ? 1 : 0;
        animate opacity {{ duration: 200ms; }}
    }}
}}
'''
open('apps/vulu/ui/signature.slint', 'w', encoding='utf-8', newline='\n').write(slint)

# Kısa logo: harfler tek yolda
short = ' '.join(letters)
open('apps/vulu/ui/wordmark.slint', 'w', encoding='utf-8', newline='\n').write(f'''// Üretildi: tools/imza/uret.py (Great Vibes harfleri, sitedeki logoyla aynı). Elle düzenlemeyin.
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
