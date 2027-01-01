//! Silinen paket ve içerik Windows'ta Geri Dönüşüm Kutusu'na gider. Linux'ta kalıcı silinir.

use std::path::Path;

use crate::{Error, Result};

/// Silme biçimi. Testler `Forever` kullanır (kutu kullanıcınındır).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Remove {
    Bin,
    Forever,
}

/// Dosyayı ya da klasörü siler. `Bin` olmazsa dosya yerinde kalır ve hata döner; sessizce kalıcı silinmez.
pub fn remove(p: &Path, how: Remove) -> Result<()> {
    if how == Remove::Bin && cfg!(windows) {
        return to_bin(p);
    }
    let r = if p.is_dir() { std::fs::remove_dir_all(p) } else { std::fs::remove_file(p) };
    r.map_err(|e| Error::io(p, e))
}

#[cfg(not(windows))]
fn to_bin(_: &Path) -> Result<()> {
    unreachable!("yalnız Windows")
}

#[cfg(windows)]
fn to_bin(p: &Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::*;
    let full = std::path::absolute(p).map_err(|e| Error::io(p, e))?;
    // liste çift sıfırla biter
    let from: Vec<u16> = full.as_os_str().encode_wide().chain([0, 0]).collect();
    // kutuya sığmayan ya da kutusu olmayan disk: Windows kalıcı silmeden önce sorar (FOF_WANTNUKEWARNING)
    let flags = FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI | FOF_WANTNUKEWARNING;
    let mut op = SHFILEOPSTRUCTW { wFunc: FO_DELETE, pFrom: from.as_ptr(), fFlags: flags as u16, ..Default::default() };
    // SAFETY: `from` çağrı boyunca yaşar ve çift sıfırla biter; öteki alanlar boş.
    let code = unsafe { SHFileOperationW(&mut op) };
    if code != 0 || op.fAnyOperationsAborted != 0 || p.exists() {
        return Err(Error::Invalid(format!("Geri Dönüşüm Kutusu'na taşınamadı. İçindeki bir dosya açık olabilir; kapatıp yeniden dene. (kod {code:#x})")));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forever_removes_files_and_folders() {
        let d = tempfile::tempdir().unwrap();
        let (dir, file) = (d.path().join("k"), d.path().join("a.jar"));
        std::fs::create_dir_all(dir.join("ic")).unwrap();
        std::fs::write(&file, b"x").unwrap();
        remove(&dir, Remove::Forever).unwrap();
        remove(&file, Remove::Forever).unwrap();
        assert!(!dir.exists() && !file.exists() && remove(&file, Remove::Forever).is_err());
    }

    /// Gerçek Geri Dönüşüm Kutusu'nu kullanır: elle çalıştırılır.
    #[cfg(windows)]
    #[test]
    #[ignore = "Geri Dönüşüm Kutusu'na dosya bırakır"]
    fn bin_takes_deep_folders_and_keeps_open_files() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("vulu-deneme-sil");
        let deep = (0..6).fold(dir.clone(), |p, i| p.join(format!("{i}{}", "u".repeat(55))));
        std::fs::create_dir_all(format!(r"\\?\{}", deep.display())).unwrap();
        std::fs::write(format!(r"\\?\{}\dosya.txt", deep.display()), b"x").unwrap();
        println!("derin: {:?}", remove(&dir, Remove::Bin));
        assert!(!dir.exists());
        let file = d.path().join("vulu-deneme-sil.jar");
        std::fs::write(&file, b"x").unwrap();
        let open = std::fs::OpenOptions::new().read(true).share_mode(1).open(&file).unwrap();
        assert!(remove(&file, Remove::Bin).is_err() && file.exists(), "açık dosya yerinde kalır");
        drop(open);
        remove(&file, Remove::Bin).unwrap();
        assert!(!file.exists());
    }
}
