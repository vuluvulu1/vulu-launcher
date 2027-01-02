# Açılıştaki el yazısını ve kısa logoyu üretir:
#   apps/vulu/src/signature_paths.rs  harf yolları (açılıştaki yazı, src/opening/word.rs)
#   apps/vulu/ui/wordmark.slint      sol üstteki ve giriş kartındaki el yazısı "vulu" (sitedeki kısa logoyla aynı)
# Kaynak: eski C# launcher'ın Shared/ScriptTitle.Letters.cs dosyası (Great Vibes harfleri, yol olarak).
# Kullanım (repo kökünden):
#   python3 tools/signature/generate.py ~/proje/vulu-launcher-legacy/Shared/ScriptTitle.Letters.cs
import re, sys

src = open(sys.argv[1]).read()
# ilk dört harf: "vulu", sitedeki `Wordmark.jsx` ile aynı kesim
letters = re.findall(r'"(M[^"]+)"', src)[:4]
VX, VY, VW, VH = -3, -650, 1320, 670

rs = ['// Üretildi: tools/signature/generate.py (kaynak: eski launcher Shared/ScriptTitle.Letters.cs). Elle düzenlemeyin.',
      '',
      f'/// Harfler, yazılış sırasıyla (viewBox: x {VX}, y {VY}, {VW} × {VH}).',
      'pub const LETTERS: &[&str] = &[']
rs += [f'    "{d}",' for d in letters]
rs += ['];', '', f'pub const VIEW_X: f32 = {VX}.0;', f'pub const VIEW_Y: f32 = {VY}.0;', f'pub const VIEW_W: f32 = {VW}.0;', '']
open('apps/vulu/src/signature_paths.rs', 'w', encoding='utf-8', newline='\n').write('\n'.join(rs))

# Kısa logo: harfler tek yolda
short = ' '.join(letters)
open('apps/vulu/ui/wordmark.slint', 'w', encoding='utf-8', newline='\n').write(f'''// Üretildi: tools/signature/generate.py (Great Vibes harfleri, sitedeki logoyla aynı). Elle düzenlemeyin.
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
