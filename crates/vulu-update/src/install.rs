//! Kurulum, onarım ve kaldırma çekirdeği. Platform bütünleşmesi `Integration` ile eklenir.
use crate::feed::Channel;
use crate::{Result, swap};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Kurulu çalıştırılabilir dosyanın adı.
pub const EXE_NAME: &str = if cfg!(windows) { "vulu.exe" } else { "vulu" };
const INFO_NAME: &str = "install.json";

#[derive(Debug, Clone)]
pub struct InstallOptions {
    pub version: String,
    pub channel: Channel,
    pub desktop: bool,
    pub menu: bool,
    pub bin_link: bool,
}

/// `install.json` içeriği.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallInfo {
    pub version: String,
    pub channel: Channel,
    pub desktop: bool,
    pub menu: bool,
    pub bin_link: bool,
}

/// Kısayol, menü kaydı gibi platform işleri (Görev 6).
pub trait Integration {
    fn add(&self, exe: &Path, info: &InstallInfo) -> Result<()>;
    fn remove(&self) -> Result<()>;
}

/// Hiçbir şey yapmaz; testlerde.
pub struct NoopIntegration;

impl Integration for NoopIntegration {
    fn add(&self, _exe: &Path, _info: &InstallInfo) -> Result<()> {
        Ok(())
    }
    fn remove(&self) -> Result<()> {
        Ok(())
    }
}

/// vulu'nun bir kurulum klasöründe kendi bıraktığı bütün dosyalar (exe, install.json, güncelleme artıkları, yarım kopya).
pub fn own_files(dir: &Path) -> Vec<PathBuf> {
    let exe = dir.join(EXE_NAME);
    let mut files = swap::swap_files(&exe);
    files.extend([
        exe,
        dir.join(INFO_NAME),
        dir.join(format!("{EXE_NAME}.kurulum")),
    ]);
    files
}

/// exe bir kurulumun içindeyse (yanında `install.json`) kurulum klasörü.
pub fn installed_dir(exe: &Path) -> Option<PathBuf> {
    let dir = exe.parent()?;
    dir.join(INFO_NAME).is_file().then(|| dir.to_path_buf())
}

/// `dir` altına kurar; var olan kurulumda onarım (exe ve install.json yenilenir, başka dosyaya dokunulmaz).
pub fn install(
    src_exe: &Path,
    dir: &Path,
    opts: &InstallOptions,
    integ: &dyn Integration,
) -> Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let exe = dir.join(EXE_NAME);
    let same = match (std::fs::canonicalize(src_exe), std::fs::canonicalize(&exe)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    };
    if !same {
        // Önce yan dosyaya kopyalayıp yeniden adlandır: yarım exe kalmaz.
        let tmp = dir.join(format!("{EXE_NAME}.kurulum"));
        std::fs::copy(src_exe, &tmp)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755))?;
        }
        if let Err(e) = std::fs::rename(&tmp, &exe) {
            let _ = std::fs::remove_file(&tmp);
            return Err(e.into());
        }
    }
    // Onarımda eski güncelleme artıkları (yedek, deneme işareti...) taze exe'yi geri aldırmasın.
    swap::clear_swap_files(&exe);
    let info = InstallInfo {
        version: opts.version.clone(),
        channel: opts.channel,
        desktop: opts.desktop,
        menu: opts.menu,
        bin_link: opts.bin_link,
    };
    let json = serde_json::to_vec_pretty(&info).map_err(std::io::Error::other)?;
    std::fs::write(dir.join(INFO_NAME), json)?;
    integ.add(&exe, &info)?;
    Ok(exe)
}

fn remove_file_if_exists(p: &Path) -> Result<()> {
    match std::fs::remove_file(p) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

fn canon(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

/// Veri silme yolunun tehlikeli olmadığını doğrular (boş/göreli, kök, ev klasörü, kurulum klasörü ve üstleri).
fn check_data_path(data: &Path, dir: &Path, home: Option<&Path>) -> Result<()> {
    let refuse = |why: &str| {
        Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("veri klasörü silinmez ({why}): {}", data.display()),
        )
        .into())
    };
    if data.as_os_str().is_empty() || data.is_relative() {
        return refuse("boş ya da göreli yol");
    }
    let d = canon(data);
    if d.parent().is_none() {
        return refuse("dosya sistemi kökü");
    }
    if home.is_some_and(|h| canon(h) == d) {
        return refuse("kullanıcı ev klasörü");
    }
    if canon(dir).starts_with(&d) {
        return refuse("kurulum klasörü ya da üst klasörü");
    }
    Ok(())
}

/// Kaldırır: entegrasyon, exe, `install.json`, güncelleme artıkları; klasör boşsa kendisi de.
/// `delete_data` verilirse o veri klasörü de silinir.
pub fn uninstall(dir: &Path, delete_data: Option<&Path>, integ: &dyn Integration) -> Result<()> {
    let home =
        std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from);
    uninstall_with_home(dir, delete_data, integ, home.as_deref())
}

/// `uninstall`; kullanıcı ev klasörü dışarıdan verilir (testlerde).
pub fn uninstall_with_home(
    dir: &Path,
    delete_data: Option<&Path>,
    integ: &dyn Integration,
    home: Option<&Path>,
) -> Result<()> {
    if let Some(data) = delete_data {
        check_data_path(data, dir, home)?;
    }
    for p in own_files(dir) {
        remove_file_if_exists(&p)?;
    }
    // Kayıt (kısayol, Uninstall girdisi) dosyalardan sonra: dosyalar silinemezse (Windows'ta exe kilitli) kayıt
    // yerinde kalır ve kaldırma yeniden denenebilir.
    integ.remove()?;
    if std::fs::read_dir(dir).is_ok_and(|mut d| d.next().is_none()) {
        std::fs::remove_dir(dir)?;
    }
    if let Some(data) = delete_data {
        match std::fs::remove_dir_all(data) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts(v: &str) -> InstallOptions {
        InstallOptions {
            version: v.into(),
            channel: Channel::Stable,
            desktop: true,
            menu: true,
            bin_link: false,
        }
    }
    fn fake_src(t: &Path, body: &str) -> PathBuf {
        let p = t.join("kaynak-exe");
        std::fs::write(&p, body).unwrap();
        p
    }

    #[test]
    fn install_writes_exe_and_info() {
        let t = tempfile::tempdir().unwrap();
        let src = fake_src(t.path(), "v1");
        let dir = t.path().join("kur/vulu");
        let exe = install(&src, &dir, &opts("0.1.0"), &NoopIntegration).unwrap();
        assert_eq!(exe, dir.join(EXE_NAME));
        assert_eq!(std::fs::read_to_string(&exe).unwrap(), "v1");
        let info: InstallInfo =
            serde_json::from_slice(&std::fs::read(dir.join("install.json")).unwrap()).unwrap();
        assert_eq!(info.version, "0.1.0");
        assert_eq!(installed_dir(&exe), Some(dir.clone()));
        let raw = std::fs::read_to_string(dir.join("install.json")).unwrap();
        assert!(raw.contains("\"stable\""), "{raw}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&exe).unwrap().permissions().mode() & 0o777,
                0o755
            );
        }
    }

    #[test]
    fn reinstall_keeps_data() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("vulu");
        install(
            &fake_src(t.path(), "v1"),
            &dir,
            &opts("0.1.0"),
            &NoopIntegration,
        )
        .unwrap();
        std::fs::write(dir.join("kullanici.txt"), "benim").unwrap();
        let exe = install(
            &fake_src(t.path(), "v2"),
            &dir,
            &opts("0.2.0"),
            &NoopIntegration,
        )
        .unwrap();
        assert_eq!(std::fs::read_to_string(&exe).unwrap(), "v2");
        assert_eq!(
            std::fs::read_to_string(dir.join("kullanici.txt")).unwrap(),
            "benim"
        );
        let raw = std::fs::read_to_string(dir.join("install.json")).unwrap();
        assert!(raw.contains("0.2.0"));
    }

    #[test]
    fn reinstall_clears_swap_leftovers() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("vulu");
        let exe = install(
            &fake_src(t.path(), "v1"),
            &dir,
            &opts("0.1.0"),
            &NoopIntegration,
        )
        .unwrap();
        for p in swap::swap_files(&exe) {
            std::fs::write(p, "x").unwrap();
        }
        install(&fake_src(t.path(), "v2"), &dir, &opts("0.2.0"), &NoopIntegration).unwrap();
        for p in swap::swap_files(&exe) {
            assert!(!p.exists(), "{p:?} kalmış");
        }
        assert_eq!(swap::on_start(&exe, "0.2.0"), swap::StartState::Normal);
        assert_eq!(std::fs::read_to_string(&exe).unwrap(), "v2");
    }

    #[test]
    fn install_from_itself_skips_copy() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("vulu");
        let exe = install(
            &fake_src(t.path(), "v1"),
            &dir,
            &opts("0.1.0"),
            &NoopIntegration,
        )
        .unwrap();
        install(&exe, &dir, &opts("0.1.1"), &NoopIntegration).unwrap();
        assert_eq!(std::fs::read_to_string(&exe).unwrap(), "v1");
    }

    fn installed(t: &Path) -> (PathBuf, PathBuf) {
        let dir = t.join("vulu");
        let exe = install(&fake_src(t, "v1"), &dir, &opts("0.1.0"), &NoopIntegration).unwrap();
        let mut files = swap::swap_files(&exe);
        files.push(dir.join(format!("{EXE_NAME}.kurulum")));
        for p in files {
            std::fs::write(p, "x").unwrap();
        }
        (dir, exe)
    }

    #[test]
    fn uninstall_keeps_data_by_default() {
        let t = tempfile::tempdir().unwrap();
        let (dir, exe) = installed(t.path());
        let data = t.path().join("veri");
        std::fs::create_dir(&data).unwrap();
        std::fs::write(data.join("dunya"), "d").unwrap();
        uninstall(&dir, None, &NoopIntegration).unwrap();
        assert!(!exe.exists() && !dir.exists());
        assert!(data.join("dunya").exists());
    }

    #[test]
    fn uninstall_keeps_dir_with_foreign_files() {
        let t = tempfile::tempdir().unwrap();
        let (dir, exe) = installed(t.path());
        std::fs::write(dir.join("baska"), "b").unwrap();
        uninstall(&dir, None, &NoopIntegration).unwrap();
        assert!(!exe.exists() && !dir.join("install.json").exists());
        assert!(dir.join("baska").exists());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    }

    #[test]
    fn uninstall_with_data_deletes_data_root() {
        let t = tempfile::tempdir().unwrap();
        let (dir, _) = installed(t.path());
        let data = t.path().join("veri");
        std::fs::create_dir(&data).unwrap();
        std::fs::write(data.join("dunya"), "d").unwrap();
        uninstall(&dir, Some(&data), &NoopIntegration).unwrap();
        assert!(!data.exists() && !dir.exists());
    }

    fn data_dir(t: &Path, name: &str) -> PathBuf {
        let d = t.join(name);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("dunya"), "d").unwrap();
        d
    }

    #[test]
    fn delete_data_refuses_home() {
        let t = tempfile::tempdir().unwrap();
        let (dir, exe) = installed(t.path());
        let home = data_dir(t.path(), "ev");
        let r = uninstall_with_home(&dir, Some(&home), &NoopIntegration, Some(&home));
        assert!(r.is_err());
        assert!(home.join("dunya").exists());
        assert!(exe.exists(), "hata durumunda hiçbir şey silinmemeli");
    }

    #[test]
    fn delete_data_refuses_install_dir_and_ancestors() {
        let t = tempfile::tempdir().unwrap();
        let (dir, _) = installed(t.path());
        let home = t.path().join("baska-ev");
        for bad in [dir.clone(), t.path().to_path_buf(), dir.join("../vulu")] {
            let r = uninstall_with_home(&dir, Some(&bad), &NoopIntegration, Some(&home));
            assert!(r.is_err(), "{bad:?}");
            assert!(dir.join("install.json").exists());
        }
    }

    #[test]
    fn delete_data_refuses_root_empty_and_relative() {
        let t = tempfile::tempdir().unwrap();
        let (dir, _) = installed(t.path());
        let root = if cfg!(windows) {
            Path::new("C:\\")
        } else {
            Path::new("/")
        };
        for bad in [root, Path::new(""), Path::new("veri/goreli")] {
            let r = uninstall_with_home(&dir, Some(bad), &NoopIntegration, None);
            assert!(r.is_err(), "{bad:?}");
            assert!(dir.join("install.json").exists());
        }
    }

    /// Dosyalar silinemezse kayıt (kısayol/Uninstall girdisi) yerinde kalmalı ki kaldırma yeniden denenebilsin.
    #[test]
    fn uninstall_removes_files_before_integration() {
        struct Check(std::path::PathBuf);
        impl Integration for Check {
            fn add(&self, _: &Path, _: &InstallInfo) -> Result<()> {
                Ok(())
            }
            fn remove(&self) -> Result<()> {
                assert!(!self.0.exists(), "kayıt silinirken exe hâlâ duruyor");
                Ok(())
            }
        }
        let t = tempfile::tempdir().unwrap();
        let (dir, exe) = installed(t.path());
        uninstall(&dir, None, &Check(exe)).unwrap();
    }
}
