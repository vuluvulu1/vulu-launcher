//! Instance ve sunucu kısayolları: masaüstüne launcher'ı `--play <instance>` / `--join <adres>` ile açan
//! bir kısayol yazar (Linux'ta `.desktop`, Windows'ta `.lnk`). Simge paket görseli (en çok 256 px PNG) ya da launcher simgesi.

use crate::Result;
use std::path::{Path, PathBuf};

/// Gömülü launcher simgesi (256x256 PNG).
pub const LAUNCHER_PNG: &[u8] = include_bytes!("../assets/vulu.png");

pub struct Shortcut<'a> {
    /// Görünen ad (dosya adı da bundan türer).
    pub name: &'a str,
    /// Launcher'a verilecek argümanlar.
    pub args: &'a [String],
    /// Paket görseli (PNG); yoksa ya da uygun değilse launcher simgesi.
    pub icon_png: Option<&'a [u8]>,
}

/// PNG ise genişlik ve yükseklik.
pub fn png_size(b: &[u8]) -> Option<(u32, u32)> {
    if b.len() < 24 || &b[..8] != b"\x89PNG\r\n\x1a\n" || &b[12..16] != b"IHDR" {
        return None;
    }
    let w = u32::from_be_bytes(b[16..20].try_into().ok()?);
    let h = u32::from_be_bytes(b[20..24].try_into().ok()?);
    Some((w, h))
}

/// Simge olarak kullanılabilir PNG mi (en çok 256 px).
pub fn usable_icon(b: &[u8]) -> bool {
    png_size(b).is_some_and(|(w, h)| (1..=256).contains(&w) && (1..=256).contains(&h))
}

/// Tek PNG'li `.ico` (Vista'dan beri PNG gömülü ICO desteklenir).
pub fn png_to_ico(png: &[u8]) -> Option<Vec<u8>> {
    let (w, h) = png_size(png).filter(|_| usable_icon(png))?;
    let dim = |v: u32| if v >= 256 { 0u8 } else { v as u8 };
    let mut out = Vec::with_capacity(22 + png.len());
    out.extend_from_slice(&[0, 0, 1, 0, 1, 0]);
    out.extend_from_slice(&[dim(w), dim(h), 0, 0]);
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&(png.len() as u32).to_le_bytes());
    out.extend_from_slice(&22u32.to_le_bytes());
    out.extend_from_slice(png);
    Some(out)
}

/// Dosya adı: harf, rakam, boşluk, `-`, `_`; en çok 60 karakter. "vulu" ile başlamıyorsa başına "vulu " eklenir: kullanıcının
/// kendi kısayolunun (ör. "Firefox") üstüne yazılmaz, Windows'un ayrılmış adları (CON, NUL…) da oluşmaz.
/// Launcher'ın kendi kısayol adları: paket kısayolu bunların üstüne yazmasın (silinirken de götürmesin).
const RESERVED: &[&str] = &["vulu", "vulu launcher", "vulu-launcher"];

pub fn file_stem(name: &str) -> String {
    let s: String = name
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'))
        .take(60)
        .collect();
    let s = s.trim().to_string();
    if s.is_empty() {
        "vulu".into()
    } else if s.to_lowercase().starts_with("vulu") && !RESERVED.contains(&s.to_lowercase().as_str()) {
        s
    } else {
        format!("vulu {s}")
    }
}

/// Kullanıcının masaüstü klasörü.
pub fn desktop_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        crate::integ_windows::desktop_dir()
    }
    #[cfg(unix)]
    {
        let home = PathBuf::from(std::env::var_os("HOME")?);
        Some(crate::integ_linux::xdg_desktop_dir().unwrap_or_else(|| home.join("Desktop")))
    }
}

/// Linux uygulama menüsü klasörü (`~/.local/share/applications`): kısayol menüde de çıksın (masaüstünde simge
/// göstermeyen ortamlar için). Windows'ta yok.
pub fn menu_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        None
    }
    #[cfg(unix)]
    {
        crate::integ_linux::LinuxIntegration::system().map(|l| l.data_home.join("applications"))
    }
}

/// Desktop Entry `Exec` için bir argüman: çift tırnak içinde `"`, `` ` ``, `$`, `\` kaçışlanır; değer ayrıca dizgi olarak
/// okunduğundan (önce `\\` → `\`) kaçış ters bölüsü iki kez yazılır. `%` alan kodu sanılmasın diye `%%` olur.
fn exec_arg(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' | '`' | '$' => {
                out.push_str("\\\\");
                out.push(c);
            }
            '\\' => out.push_str("\\\\\\\\"),
            '%' => out.push_str("%%"),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Linux `.desktop` içeriği.
pub fn desktop_entry(exe: &Path, name: &str, args: &[String], icon: &Path) -> String {
    let mut exec = exec_arg(&exe.to_string_lossy());
    for a in args {
        exec.push(' ');
        exec.push_str(&exec_arg(a));
    }
    // dizgi değeri: ters bölü kaçışlanır, satır sonu boşluk olur
    let one_line = |s: &str| s.replace('\\', "\\\\").replace(['\n', '\r'], " ");
    format!(
        "[Desktop Entry]\nType=Application\nName={}\nExec={exec}\nIcon={}\nTerminal=false\nCategories=Game;\n",
        one_line(name),
        one_line(&icon.to_string_lossy())
    )
}

/// Windows komut satırı argümanı (adlarda `"` olamaz; sunucu adresi önceden denetlenir).
pub fn win_args(args: &[String]) -> String {
    args.iter()
        .map(|a| {
            let a = a.replace('"', "");
            // sondaki ters bölüler kapanış tırnağını kaçışlamasın
            let tail = a.len() - a.trim_end_matches('\\').len();
            format!("\"{a}{}\"", "\\".repeat(tail))
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Kısayolu `dir`'e yazar; simgeler `icons` klasöründe tutulur. Yazılan dosyanın yolunu döndürür.
pub fn create(dir: &Path, icons: &Path, exe: &Path, sc: &Shortcut) -> Result<PathBuf> {
    let stem = file_stem(sc.name);
    std::fs::create_dir_all(dir)?;
    std::fs::create_dir_all(icons)?;
    let png = sc.icon_png.filter(|b| usable_icon(b));
    if cfg!(windows) {
        let icon = match png.and_then(png_to_ico) {
            Some(ico) => {
                let p = icons.join(format!("{stem}.ico"));
                std::fs::write(&p, ico)?;
                Some(p)
            }
            None => None,
        };
        let lnk = dir.join(format!("{stem}.lnk"));
        write_lnk(&lnk, exe, sc, icon.as_deref())?;
        Ok(lnk)
    } else {
        let icon = match png {
            Some(b) => {
                let p = icons.join(format!("{stem}.png"));
                std::fs::write(&p, b)?;
                p
            }
            None => {
                let p = icons.join("vulu.png");
                std::fs::write(&p, LAUNCHER_PNG)?;
                p
            }
        };
        let file = dir.join(format!("{stem}.desktop"));
        std::fs::write(&file, desktop_entry(exe, sc.name, sc.args, &icon))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755))?;
        }
        Ok(file)
    }
}

/// Paketin `--play <klasör>` kısayolunu `dir`'den siler (paket silinince). Yalnız bu klasörü açan kısayol silinir:
/// aynı adlı başka bir paketin kısayoluna dokunulmaz. Silindiyse `true`.
pub fn remove_play(dir: &Path, name: &str, folder: &str) -> bool {
    let stem = file_stem(name);
    let mut removed = false;
    for ext in ["desktop", "lnk"] {
        let f = dir.join(format!("{stem}.{ext}"));
        let Ok(bytes) = std::fs::read(&f) else { continue };
        let ours = if ext == "desktop" {
            String::from_utf8_lossy(&bytes).contains(&format!("\"--play\" {}", exec_arg(folder)))
        } else {
            // .lnk argümanları UTF-16 olarak saklar
            let needle: Vec<u8> = format!("\"--play\" \"{folder}\"").encode_utf16().flat_map(u16::to_le_bytes).collect();
            bytes.windows(needle.len()).any(|w| w == needle.as_slice())
        };
        if ours && std::fs::remove_file(&f).is_ok() {
            removed = true;
        }
    }
    removed
}

#[cfg(windows)]
fn write_lnk(lnk: &Path, exe: &Path, sc: &Shortcut, icon: Option<&Path>) -> Result<()> {
    let mut sl = mslnk::ShellLink::new(exe).map_err(std::io::Error::other)?;
    sl.set_name(Some(sc.name.to_string()));
    sl.set_arguments(Some(win_args(sc.args)));
    if let Some(dir) = exe.parent() {
        sl.set_working_dir(Some(dir.display().to_string()));
    }
    sl.set_icon_location(Some(icon.unwrap_or(exe).display().to_string()));
    sl.create_lnk(lnk).map_err(std::io::Error::other)?;
    Ok(())
}

#[cfg(not(windows))]
fn write_lnk(_lnk: &Path, _exe: &Path, _sc: &Shortcut, _icon: Option<&Path>) -> Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pack_never_takes_the_launchers_own_name() {
        assert_eq!(file_stem("vulu"), "vulu vulu");
        assert_eq!(file_stem("vulu Launcher"), "vulu vulu Launcher");
        assert_eq!(file_stem("vulu resmi"), "vulu resmi");
    }

    #[test]
    fn removes_only_the_shortcut_of_that_pack() {
        let d = tempfile::tempdir().unwrap();
        let (desk, icons) = (d.path().join("desk"), d.path().join("icons"));
        let exe = &d.path().join("vulu.exe");
        std::fs::write(exe, b"x").unwrap();
        let args = ["--play".to_string(), "benim-paket".to_string()];
        let f = create(&desk, &icons, exe, &Shortcut { name: "Benim paket", args: &args, icon_png: None }).unwrap();
        assert!(!remove_play(&desk, "Benim paket", "baska-klasor"), "başka paketin kısayolu");
        assert!(f.exists());
        assert!(remove_play(&desk, "Benim paket", "benim-paket"));
        assert!(!f.exists());
    }

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        b.extend_from_slice(&w.to_be_bytes());
        b.extend_from_slice(&h.to_be_bytes());
        b.extend_from_slice(&[8, 6, 0, 0, 0]);
        b
    }

    #[test]
    fn icon_checks_and_ico_header() {
        assert_eq!(png_size(&png(64, 32)), Some((64, 32)));
        assert!(usable_icon(&png(256, 256)) && !usable_icon(&png(512, 512)) && !usable_icon(b"GIF89a"));
        let ico = png_to_ico(&png(256, 128)).unwrap();
        assert_eq!(&ico[..8], &[0, 0, 1, 0, 1, 0, 0, 128]);
        assert_eq!(u32::from_le_bytes(ico[18..22].try_into().unwrap()), 22);
        assert!(png_to_ico(&png(300, 300)).is_none());
    }

    #[test]
    fn stem_and_args_are_safe() {
        assert_eq!(file_stem("vulu SMP: 1.21/../x"), "vulu SMP 121x");
        assert_eq!(file_stem("///"), "vulu");
        assert_eq!(file_stem("CON"), "vulu CON");
        assert_eq!(win_args(&["--play".into(), "Benim \"paket\"".into()]), r#""--play" "Benim paket""#);
        assert_eq!(win_args(&[r"C:\x\".into()]), r#""C:\x\\""#);
    }

    #[cfg(unix)]
    #[test]
    fn linux_desktop_file_with_icon_and_quoted_args() {
        let dir = tempfile::tempdir().unwrap();
        let (desk, icons) = (dir.path().join("Masaüstü"), dir.path().join("icons"));
        let args = vec!["--play".to_string(), "Benim $paket %f a\\b".to_string()];
        let icon = png(32, 32);
        let f = create(&desk, &icons, Path::new("/opt/vulu/vulu"), &Shortcut { name: "Benim paket", args: &args, icon_png: Some(&icon) })
            .unwrap();
        assert_eq!(f, desk.join("vulu Benim paket.desktop"));
        let s = std::fs::read_to_string(&f).unwrap();
        // Desktop Entry: dizgi kaçışı (\\ → \) sonra tırnak kaçışı; GLib bu biçimi okur
        assert!(s.contains(r#"Exec="/opt/vulu/vulu" "--play" "Benim \\$paket %%f a\\\\b""#), "{s}");
        assert!(s.contains(&format!("Icon={}", icons.join("vulu Benim paket.png").display())));
        assert_eq!(std::fs::read(icons.join("vulu Benim paket.png")).unwrap(), icon);
        // uygun olmayan görsel: launcher simgesi
        let big = png(1024, 1024);
        let f = create(&desk, &icons, Path::new("/x"), &Shortcut { name: "b", args: &[], icon_png: Some(&big) }).unwrap();
        assert!(std::fs::read_to_string(f).unwrap().contains("vulu.png"));
    }
}
