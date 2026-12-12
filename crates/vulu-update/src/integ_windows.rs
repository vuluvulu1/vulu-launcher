//! Windows bütünleşmesi: kaldırma kaydı (HKCU) ve .lnk kısayolları.
//! Saf yardımcılar (`uninstall_string`, `display_icon`) her platformda derlenir ve sınanır.
use std::path::Path;

/// Kaldırma kaydındaki `UninstallString`: `"<exe>" --uninstall`.
pub fn uninstall_string(exe: &Path) -> String {
    format!("\"{}\" --uninstall", exe.display())
}

/// Kaldırma kaydındaki `DisplayIcon`: `"<exe>",0`.
pub fn display_icon(exe: &Path) -> String {
    format!("\"{}\",0", exe.display())
}

#[cfg(windows)]
pub use imp::WindowsIntegration;

/// Masaüstü klasörü (bilinen klasör, olmazsa `%USERPROFILE%\Desktop`).
#[cfg(windows)]
pub fn desktop_dir() -> Option<std::path::PathBuf> {
    imp::known_desktop().or_else(|| std::env::var_os("USERPROFILE").map(|u| std::path::PathBuf::from(u).join("Desktop")))
}

#[cfg(windows)]
mod imp {
    use super::{display_icon, uninstall_string};
    use crate::Result;
    use crate::install::{InstallInfo, Integration};
    use std::path::{Path, PathBuf};
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, KEY_READ};

    const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\vulu";
    const LNK_NAME: &str = "vulu Launcher.lnk";

    #[derive(Debug, Clone, Default)]
    pub struct WindowsIntegration {
        /// Başlat menüsü Programs klasörü (`None` ise `%APPDATA%\Microsoft\Windows\Start Menu\Programs`).
        pub start_menu_dir: Option<PathBuf>,
        /// Masaüstü klasörü (`None` ise bilinen klasör, olmazsa `%USERPROFILE%\Desktop`).
        pub desktop_dir: Option<PathBuf>,
    }

    impl WindowsIntegration {
        fn menu_lnk(&self) -> Option<PathBuf> {
            let dir = self.start_menu_dir.clone().or_else(|| {
                std::env::var_os("APPDATA")
                    .map(|a| PathBuf::from(a).join(r"Microsoft\Windows\Start Menu\Programs"))
            })?;
            Some(dir.join(LNK_NAME))
        }
        fn desktop_lnk(&self) -> Option<PathBuf> {
            let dir = self.desktop_dir.clone().or_else(known_desktop).or_else(|| {
                std::env::var_os("USERPROFILE").map(|u| PathBuf::from(u).join("Desktop"))
            })?;
            Some(dir.join(LNK_NAME))
        }
    }

    /// `FOLDERID_Desktop` (OneDrive'a taşınmış masaüstünü de bulur).
    pub(super) fn known_desktop() -> Option<PathBuf> {
        use std::os::windows::ffi::OsStringExt;
        use windows_sys::Win32::System::Com::CoTaskMemFree;
        use windows_sys::Win32::UI::Shell::{FOLDERID_Desktop, SHGetKnownFolderPath};
        let mut ptr: *mut u16 = std::ptr::null_mut();
        // SAFETY: başarıda `ptr` CoTaskMem ile ayrılmış, NUL ile biten bir dizgiyi gösterir; okuyup serbest bırakıyoruz.
        unsafe {
            let hr = SHGetKnownFolderPath(&FOLDERID_Desktop, 0, std::ptr::null_mut(), &mut ptr);
            if hr != 0 || ptr.is_null() {
                if !ptr.is_null() {
                    CoTaskMemFree(ptr.cast());
                }
                return None;
            }
            let mut len = 0;
            while *ptr.add(len) != 0 {
                len += 1;
            }
            let s = std::ffi::OsString::from_wide(std::slice::from_raw_parts(ptr, len));
            CoTaskMemFree(ptr.cast());
            Some(PathBuf::from(s))
        }
    }

    fn make_lnk(lnk: &Path, exe: &Path) -> Result<()> {
        if let Some(dir) = lnk.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut sl = mslnk::ShellLink::new(exe).map_err(std::io::Error::other)?;
        sl.set_name(Some("vulu Launcher".to_string()));
        if let Some(dir) = exe.parent() {
            sl.set_working_dir(Some(dir.display().to_string()));
        }
        sl.set_icon_location(Some(exe.display().to_string()));
        sl.create_lnk(lnk).map_err(std::io::Error::other)?;
        Ok(())
    }

    fn remove_if_exists(p: &Path) -> Result<()> {
        match std::fs::remove_file(p) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.into()),
        }
    }

    impl Integration for WindowsIntegration {
        fn add(&self, exe: &Path, info: &InstallInfo) -> Result<()> {
            let hkcu = RegKey::predef(HKEY_CURRENT_USER);
            let (key, _) = hkcu.create_subkey(KEY)?;
            key.set_value("DisplayName", &"vulu Launcher")?;
            key.set_value("DisplayVersion", &info.version)?;
            key.set_value("Publisher", &"vulu")?;
            key.set_value("DisplayIcon", &display_icon(exe))?;
            let loc = exe.parent().map(|d| d.display().to_string()).unwrap_or_default();
            key.set_value("InstallLocation", &loc)?;
            key.set_value("UninstallString", &uninstall_string(exe))?;
            key.set_value("NoModify", &1u32)?;
            key.set_value("NoRepair", &1u32)?;
            let kb = std::fs::metadata(exe).map(|m| m.len().div_ceil(1024)).unwrap_or(0);
            key.set_value("EstimatedSize", &(kb.min(u32::MAX as u64) as u32))?;

            if info.menu {
                if let Some(l) = self.menu_lnk() {
                    make_lnk(&l, exe)?;
                }
            }
            if info.desktop {
                if let Some(l) = self.desktop_lnk() {
                    make_lnk(&l, exe)?;
                }
            }
            Ok(())
        }

        fn remove(&self) -> Result<()> {
            let hkcu = RegKey::predef(HKEY_CURRENT_USER);
            // Anahtar yoksa sorun değil.
            if hkcu.open_subkey_with_flags(KEY, KEY_READ).is_ok() {
                hkcu.delete_subkey_all(KEY)?;
            }
            if let Some(l) = self.menu_lnk() {
                remove_if_exists(&l)?;
            }
            if let Some(l) = self.desktop_lnk() {
                remove_if_exists(&l)?;
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uninstall_string_is_quoted() {
        let p = Path::new(r"C:\Users\Ğ Ş\Programs\vulu\vulu.exe");
        assert_eq!(uninstall_string(p), r#""C:\Users\Ğ Ş\Programs\vulu\vulu.exe" --uninstall"#);
    }

    #[test]
    fn display_icon_is_quoted_with_index() {
        assert_eq!(display_icon(Path::new(r"C:\a b\vulu.exe")), r#""C:\a b\vulu.exe",0"#);
    }
}
