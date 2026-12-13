//! Linux masaüstü bütünleşmesi: .desktop girdisi, simge, `~/.local/bin` bağlantısı, masaüstü kısayolu.
use crate::Result;
use crate::install::{InstallInfo, Integration};
use std::path::{Path, PathBuf};

/// Gömülü 256x256 simge.
const ICON_PNG: &[u8] = include_bytes!("../assets/vulu.png");

#[derive(Debug, Clone)]
pub struct LinuxIntegration {
    /// `~/.local/share` (XDG_DATA_HOME).
    pub data_home: PathBuf,
    pub home: PathBuf,
    /// Masaüstü klasörü; `None` ise `xdg-user-dir DESKTOP`, o da yoksa `<home>/Desktop`.
    pub desktop_dir: Option<PathBuf>,
    /// `update-desktop-database` çalıştırılsın mı (testlerde kapalı).
    pub refresh_db: bool,
}

impl LinuxIntegration {
    /// Gerçek kullanıcı klasörleriyle.
    pub fn system() -> Option<Self> {
        let home = PathBuf::from(std::env::var_os("HOME")?);
        let data_home = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| home.join(".local/share"));
        Some(Self { data_home, home, desktop_dir: None, refresh_db: true })
    }

    fn menu_file(&self) -> PathBuf {
        self.data_home.join("applications/vulu.desktop")
    }
    fn icon_file(&self) -> PathBuf {
        self.data_home.join("icons/hicolor/256x256/apps/vulu.png")
    }
    fn bin_link_path(&self) -> PathBuf {
        self.home.join(".local/bin/vulu")
    }
    fn desktop_copy(&self) -> PathBuf {
        let dir = self.desktop_dir.clone().unwrap_or_else(|| {
            xdg_desktop_dir().unwrap_or_else(|| self.home.join("Desktop"))
        });
        dir.join("vulu.desktop")
    }

    fn refresh(&self) {
        if !self.refresh_db {
            return;
        }
        // En iyi çaba: araç yoksa ya da başarısızsa sorun değil.
        let _ = std::process::Command::new("update-desktop-database")
            .arg(self.data_home.join("applications"))
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
}

/// Masaüstü klasörü, varsa.
pub fn xdg_desktop_dir() -> Option<PathBuf> {
    user_dir("DESKTOP")
}

/// XDG kullanıcı klasörü (`DESKTOP`, `DOWNLOAD`…): önce `~/.config/user-dirs.dirs` (araç gerekmez, Türkçe adlar da
/// gelir: "Masaüstü", "İndirilenler"), olmazsa `xdg-user-dir`. Klasör yoksa `None`.
pub fn user_dir(key: &str) -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME")?);
    let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home.join(".config"));
    let from_file = std::fs::read_to_string(config.join("user-dirs.dirs")).ok().and_then(|t| parse_user_dirs(&t, key, &home));
    from_file.filter(|p| p.is_dir()).or_else(|| {
        let out = std::process::Command::new("xdg-user-dir").arg(key).stderr(std::process::Stdio::null()).output().ok()?;
        let p = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
        (out.status.success() && p.is_absolute() && p.is_dir()).then_some(p)
    })
}

/// `user-dirs.dirs` satırı: `XDG_<KEY>_DIR="$HOME/…"` ya da mutlak yol. Ev klasörünün kendisi sayılmaz (kapalı demektir).
pub fn parse_user_dirs(text: &str, key: &str, home: &std::path::Path) -> Option<PathBuf> {
    let name = format!("XDG_{key}_DIR=");
    let line = text.lines().map(str::trim).find(|l| l.starts_with(&name))?;
    let v = line[name.len()..].trim().trim_matches('"');
    let p = match v.strip_prefix("$HOME") {
        Some(rest) => home.join(rest.trim_start_matches('/')),
        None if v.starts_with('/') => PathBuf::from(v),
        None => return None,
    };
    (p != home).then_some(p)
}

/// Desktop Entry `Exec` değeri için yolu tırnaklar: çift tırnak içine alır, `"`, `` ` ``, `$`, `\` kaçışlanır.
pub fn desktop_exec_quote(path: &Path) -> String {
    let mut s = String::from("\"");
    for c in path.to_string_lossy().chars() {
        if matches!(c, '"' | '`' | '$' | '\\') {
            s.push('\\');
        }
        s.push(c);
    }
    s.push('"');
    s
}

/// `vulu.desktop` içeriği.
pub fn desktop_entry(exe: &Path) -> String {
    let q = desktop_exec_quote(exe);
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=vulu Launcher\n\
         Comment=vulu Minecraft sunucusu için oyun başlatıcı\n\
         Exec={q}\n\
         Icon=vulu\n\
         Terminal=false\n\
         Categories=Game;\n\
         StartupWMClass=vulu\n\
         Actions=uninstall;\n\
         \n\
         [Desktop Action uninstall]\n\
         Name=Kaldır\n\
         Exec={q} --uninstall\n"
    )
}

fn write_file(p: &Path, data: &[u8], mode: Option<u32>) -> Result<()> {
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(p, data)?;
    #[cfg(unix)]
    if let Some(m) = mode {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(m))?;
    }
    #[cfg(not(unix))]
    let _ = mode;
    Ok(())
}

fn remove_if_exists(p: &Path) -> Result<()> {
    match std::fs::remove_file(p) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

#[cfg(unix)]
fn link_bin(link: &Path, exe: &Path) -> Result<()> {
    if let Some(dir) = link.parent() {
        std::fs::create_dir_all(dir)?;
    }
    match std::fs::symlink_metadata(link) {
        Ok(m) if m.file_type().is_symlink() => std::fs::remove_file(link)?,
        Ok(_) => {
            return Err(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                format!("{} zaten var ve bağlantı değil; üzerine yazılmadı", link.display()),
            )
            .into());
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    std::os::unix::fs::symlink(exe, link)?;
    Ok(())
}

#[cfg(not(unix))]
fn link_bin(_link: &Path, _exe: &Path) -> Result<()> {
    Ok(())
}

impl Integration for LinuxIntegration {
    fn add(&self, exe: &Path, info: &InstallInfo) -> Result<()> {
        let entry = desktop_entry(exe);
        if info.menu {
            write_file(&self.menu_file(), entry.as_bytes(), None)?;
        }
        if info.menu || info.desktop {
            write_file(&self.icon_file(), ICON_PNG, None)?;
        }
        if info.desktop {
            write_file(&self.desktop_copy(), entry.as_bytes(), Some(0o755))?;
        }
        if info.bin_link {
            link_bin(&self.bin_link_path(), exe)?;
        }
        self.refresh();
        Ok(())
    }

    fn remove(&self) -> Result<()> {
        remove_if_exists(&self.menu_file())?;
        remove_if_exists(&self.icon_file())?;
        remove_if_exists(&self.desktop_copy())?;
        let link = self.bin_link_path();
        if std::fs::symlink_metadata(&link).is_ok_and(|m| m.file_type().is_symlink()) {
            remove_if_exists(&link)?;
        }
        self.refresh();
        Ok(())
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn reads_user_dirs_file() {
        let home = std::path::Path::new("/home/ali");
        let t = "# yorum\nXDG_DESKTOP_DIR=\"$HOME/Masaüstü\"\nXDG_DOWNLOAD_DIR=\"/mnt/veri/İndirilenler\"\nXDG_PROJECTS_DIR=\"$HOME/\"\n";
        assert_eq!(super::parse_user_dirs(t, "DESKTOP", home), Some(home.join("Masaüstü")));
        assert_eq!(super::parse_user_dirs(t, "DOWNLOAD", home), Some(PathBuf::from("/mnt/veri/İndirilenler")));
        assert_eq!(super::parse_user_dirs(t, "PROJECTS", home), None, "ev klasörü kapalı demek");
        assert_eq!(super::parse_user_dirs(t, "MUSIC", home), None);
    }

    use super::*;
    use crate::feed::Channel;

    fn info(desktop: bool, menu: bool, bin_link: bool) -> InstallInfo {
        InstallInfo { version: "1.0.0".into(), channel: Channel::Stable, desktop, menu, bin_link }
    }

    fn integ(root: &Path) -> LinuxIntegration {
        LinuxIntegration {
            data_home: root.join("data"),
            home: root.join("home"),
            desktop_dir: Some(root.join("masaustu")),
            refresh_db: false,
        }
    }

    #[test]
    fn desktop_file_quotes_turkish_space_path() {
        let s = desktop_entry(Path::new("/home/a/Oyun Ğ/vulu"));
        assert!(s.contains("Exec=\"/home/a/Oyun Ğ/vulu\"\n"), "{s}");
        assert!(s.contains("Icon=vulu\n"));
    }

    #[test]
    fn exec_quote_escapes_specials() {
        let q = desktop_exec_quote(Path::new("/a\"b`c$d\\e"));
        assert_eq!(q, "\"/a\\\"b\\`c\\$d\\\\e\"");
    }

    #[test]
    fn desktop_has_uninstall_action() {
        let s = desktop_entry(Path::new("/x/vulu"));
        assert!(s.contains("Actions=uninstall;\n"));
        assert!(s.contains("[Desktop Action uninstall]\nName=Kaldır\nExec=\"/x/vulu\" --uninstall\n"));
    }

    #[test]
    fn add_writes_flagged_files_only() {
        let t = tempfile::tempdir().unwrap();
        let i = integ(t.path());
        let exe = t.path().join("inst/vulu");
        i.add(&exe, &info(false, true, false)).unwrap();
        assert!(i.menu_file().is_file());
        assert!(i.icon_file().is_file());
        assert!(!i.desktop_copy().exists());
        assert!(std::fs::symlink_metadata(i.bin_link_path()).is_err());
    }

    #[test]
    fn add_all_flags_and_remove_cleans_all_linux_files() {
        let t = tempfile::tempdir().unwrap();
        let i = integ(t.path());
        let exe = t.path().join("inst/vulu");
        i.add(&exe, &info(true, true, true)).unwrap();
        assert!(i.menu_file().is_file());
        assert!(i.icon_file().is_file());
        assert!(i.desktop_copy().is_file());
        assert_eq!(std::fs::read_link(i.bin_link_path()).unwrap(), exe);
        {
            use std::os::unix::fs::PermissionsExt;
            let m = std::fs::metadata(i.desktop_copy()).unwrap().permissions().mode();
            assert_eq!(m & 0o777, 0o755);
        }
        i.remove().unwrap();
        assert!(!i.menu_file().exists());
        assert!(!i.icon_file().exists());
        assert!(!i.desktop_copy().exists());
        assert!(std::fs::symlink_metadata(i.bin_link_path()).is_err());
        // ikinci kez kaldırmak da sorun değil
        i.remove().unwrap();
    }

    #[test]
    fn bin_link_replaces_existing_symlink() {
        let t = tempfile::tempdir().unwrap();
        let i = integ(t.path());
        let link = i.bin_link_path();
        std::fs::create_dir_all(link.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink("/eski/vulu", &link).unwrap();
        let exe = t.path().join("inst/vulu");
        i.add(&exe, &info(false, false, true)).unwrap();
        assert_eq!(std::fs::read_link(&link).unwrap(), exe);
    }

    #[test]
    fn bin_link_never_replaces_regular_file() {
        let t = tempfile::tempdir().unwrap();
        let i = integ(t.path());
        let link = i.bin_link_path();
        std::fs::create_dir_all(link.parent().unwrap()).unwrap();
        std::fs::write(&link, "benim").unwrap();
        let exe = t.path().join("inst/vulu");
        assert!(i.add(&exe, &info(false, false, true)).is_err());
        assert_eq!(std::fs::read_to_string(&link).unwrap(), "benim");
        // kaldırma da düz dosyaya dokunmaz
        i.remove().unwrap();
        assert_eq!(std::fs::read_to_string(&link).unwrap(), "benim");
    }
}
