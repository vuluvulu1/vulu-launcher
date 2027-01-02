//! Java başlatıcısı ve JVM yolları Windows'un eski kod sayfasıyla açar: kullanıcı adı ya da paket klasörü o sayfada olmayan
//! harfler taşıyorsa ("Иван", "日本") oyun hiç açılmaz. Kısa (8.3) ad yetmez, JVM onu uzun hâline geri çevirir. Böyle
//! klasörler ve sınıf yolunu bozan işaretler (`;` ayırır, `!` jar adresini keser) için `%ProgramData%\vulu\baglar` altında düz harfli bir bağ (junction) açılır ve Java'ya o verilir.

use std::path::{Path, PathBuf};

/// Java'ya verilebilecek yol; gerekmiyorsa ya da bağ kurulamazsa yol olduğu gibi kalır. Klasör var olmalıdır.
#[cfg(not(windows))]
pub fn safe(path: &Path, _core: &Path) -> PathBuf {
    path.to_path_buf()
}

#[cfg(windows)]
pub fn safe(path: &Path, core: &Path) -> PathBuf {
    if plain(path) {
        return path.to_path_buf();
    }
    let base = std::env::var_os("ProgramData").map(|p| PathBuf::from(p).join("vulu").join("baglar"));
    base.filter(|b| plain(b)).and_then(|b| link(path, &b, core).ok()).unwrap_or_else(|| path.to_path_buf())
}

/// `base` altında `path`'i gösteren bağ; varsa ve doğru yeri gösteriyorsa yeniden kullanılır.
#[cfg(windows)]
fn link(path: &Path, base: &Path, core: &Path) -> std::io::Result<PathBuf> {
    use sha1::{Digest, Sha1};
    // ad tahmin edilemesin: bu bilgisayardaki başka bir hesap bağı önceden kendi klasörüne açamasın
    let key_file = core.join("baglar.key");
    let key = match std::fs::read_to_string(&key_file) {
        Ok(k) if k.len() >= 16 => k,
        _ => {
            use std::hash::{BuildHasher, Hasher};
            let r = || std::collections::hash_map::RandomState::new().build_hasher().finish();
            let k = format!("{:016x}{:016x}", r(), r());
            std::fs::write(&key_file, &k)?;
            k
        }
    };
    let hash = hex::encode(Sha1::new().chain_update(&key).chain_update(path.as_os_str().as_encoded_bytes()).finalize());
    let at = base.join(&hash[..20]);
    if junction::get_target(&at).is_ok_and(|t| t == path) {
        return Ok(at);
    }
    std::fs::create_dir_all(base)?;
    // yalnız bağın kendisi silinir; dolu bir klasör silinmez, hata verir
    let _ = std::fs::remove_dir(&at);
    junction::create(path, &at)?;
    Ok(at)
}

#[cfg(windows)]
fn plain(path: &Path) -> bool {
    !path.as_os_str().as_encoded_bytes().iter().any(|b| b"!;#%".contains(b)) && fits(path.as_os_str())
}

/// Metnin bütün harfleri etkin kod sayfasında var mı.
#[cfg(windows)]
fn fits(s: &std::ffi::OsStr) -> bool {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Globalization::{CP_ACP, GetACP, WC_NO_BEST_FIT_CHARS, WideCharToMultiByte};
    let wide: Vec<u16> = s.encode_wide().collect();
    // SAFETY: parametresiz sorgu
    if wide.iter().all(|c| *c < 128) || unsafe { GetACP() } == 65001 {
        return true;
    }
    let mut lost = 0;
    let mut out = vec![0u8; wide.len() * 4];
    // SAFETY: uzunluklar tamponlarınkidir, `lost` yazılabilir
    let n = unsafe {
        WideCharToMultiByte(CP_ACP, WC_NO_BEST_FIT_CHARS, wide.as_ptr(), wide.len() as i32, out.as_mut_ptr(), out.len() as i32, std::ptr::null(), &mut lost)
    };
    n > 0 && lost == 0
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn foreign_letters_get_a_plain_link() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(safe(d.path(), d.path()), d.path(), "düz yola dokunulmaz");
        // hiçbir ANSI kod sayfasında birlikte bulunmayan harfler
        let p = d.path().join("Иван 日本 ğ");
        std::fs::create_dir(&p).unwrap();
        assert!(!plain(&p) && !plain(Path::new("C:/Ali!/a")) && !plain(Path::new("C:/a;b")) && plain(Path::new("C:/Ali Can/a")));
        let base = d.path().join("b");
        let l = link(&p, &base, d.path()).unwrap();
        assert!(plain(&l));
        std::fs::write(l.join("a"), "x").unwrap();
        assert!(p.join("a").exists(), "aynı klasör");
        assert_eq!(link(&p, &base, d.path()).unwrap(), l, "bağ yeniden kullanılır");
        // başka yeri gösteren bağ düzeltilir, gösterdiği klasör silinmez
        let other = d.path().join("baska");
        std::fs::create_dir(&other).unwrap();
        std::fs::write(other.join("kalsin"), "").unwrap();
        std::fs::remove_dir(&l).unwrap();
        junction::create(&other, &l).unwrap();
        assert_eq!(link(&p, &base, d.path()).unwrap(), l);
        assert!(l.join("a").exists() && other.join("kalsin").exists());
    }
}
