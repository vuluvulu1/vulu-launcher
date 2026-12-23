//! Tek dosyalı kendini değiştirme: yeniden adlandır-değiştir, sağlık işareti ve geri dönüş.
//! Saf dosya sistemi mantığı; exe yolu parametre olarak verilir.
use crate::Result;
use std::path::{Path, PathBuf};

/// Başlangıçta uygulamanın içinde bulunduğu durum.
#[derive(Debug, PartialEq, Eq)]
pub enum StartState {
    /// Bekleyen güncelleme yok.
    Normal,
    /// Yeni sürüm sağlıksız kaldı, eski sürüm geri konuldu; çağıran yeniden başlatmalı.
    RolledBack { from: String },
    /// Yeni sürümün ilk başlatması; ana pencere açılınca `mark_healthy` çağrılmalı.
    PendingHealth,
}

/// exe'nin adından `<ad>.<son>[.uzantı]` biçiminde kardeş dosya yolu üretir.
fn sibling(exe: &Path, suffix: &str, keep_ext: bool) -> PathBuf {
    let stem = exe.file_stem().and_then(|s| s.to_str()).unwrap_or("vulu");
    let mut name = format!("{stem}.{suffix}");
    if keep_ext && let Some(ext) = exe.extension().and_then(|e| e.to_str()) {
        name.push('.');
        name.push_str(ext);
    }
    exe.with_file_name(name)
}

/// İndirilen yeni sürümün konulacağı yer (`vulu.new` / `vulu.new.exe`).
pub fn stage_path(exe: &Path) -> PathBuf {
    sibling(exe, "new", true)
}
/// Önceki sürümün yedeği (`vulu.old` / `vulu.old.exe`).
pub fn old_path(exe: &Path) -> PathBuf {
    sibling(exe, "old", true)
}
/// Geri alınan kötü sürüm (`vulu.bad` / `vulu.bad.exe`).
pub fn bad_path(exe: &Path) -> PathBuf {
    sibling(exe, "bad", true)
}
/// Deneme işareti (`vulu.health-try`); içinde denenen sürüm yazar.
pub fn try_path(exe: &Path) -> PathBuf {
    sibling(exe, "health-try", false)
}

/// Yarım indirme dosyası (`vulu.new.part` / `vulu.new.exe.part`).
pub fn part_path(exe: &Path) -> PathBuf {
    let stage = stage_path(exe);
    let mut name = stage.file_name().unwrap_or_default().to_os_string();
    name.push(".part");
    stage.with_file_name(name)
}
/// Geri dönülen kötü sürüm işareti (`vulu.skip`); içinde sürüm yazar.
pub fn skip_path(exe: &Path) -> PathBuf {
    sibling(exe, "skip", false)
}

/// Güncellemenin exe yanında bıraktığı bütün yan dosyalar (tek liste: başlangıç temizliği, kurulum, kaldırma).
pub fn swap_files(exe: &Path) -> Vec<PathBuf> {
    vec![
        stage_path(exe),
        part_path(exe),
        old_path(exe),
        bad_path(exe),
        try_path(exe),
        skip_path(exe),
    ]
}

/// Kurulum/onarımda eski güncelleme artıklarını siler.
pub fn clear_swap_files(exe: &Path) {
    for p in swap_files(exe) {
        remove_if_exists(&p);
    }
}

fn remove_if_exists(p: &Path) {
    let _ = std::fs::remove_file(p);
}

/// exe → old, staged → exe. İkinci adım düşerse exe geri konur.
pub fn apply(exe: &Path, staged: &Path) -> Result<()> {
    let old = old_path(exe);
    remove_if_exists(&old);
    vulu_net::place::rename(exe, &old)?;
    if let Err(e) = vulu_net::place::rename(staged, exe) {
        let _ = vulu_net::place::rename(&old, exe);
        return Err(e.into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Err(e) = std::fs::set_permissions(exe, std::fs::Permissions::from_mode(0o755)) {
            // Çalıştırılamayan sürüm bırakma: eskiyi geri koy.
            let _ = std::fs::rename(exe, staged);
            let _ = std::fs::rename(&old, exe);
            return Err(e.into());
        }
    }
    remove_if_exists(&try_path(exe));
    Ok(())
}

/// Açılışta çağrılır; artıkları siler ve sağlık/geri dönüş durumunu belirler.
pub fn on_start(exe: &Path, running_version: &str) -> StartState {
    remove_if_exists(&stage_path(exe));
    remove_if_exists(&part_path(exe));
    remove_if_exists(&bad_path(exe));
    let old = old_path(exe);
    if !old.exists() {
        return StartState::Normal;
    }
    let marker = try_path(exe);
    if !marker.exists() {
        let _ = std::fs::write(&marker, running_version);
        return StartState::PendingHealth;
    }
    // Önceki başlatma sağlıklı olamadı: geri dön.
    let from = std::fs::read_to_string(&marker)
        .unwrap_or_default()
        .trim()
        .to_string();
    let _ = std::fs::rename(exe, bad_path(exe));
    if std::fs::rename(&old, exe).is_err() {
        // Geri dönülemedi; kötü sürümü yerine koy.
        let _ = std::fs::rename(bad_path(exe), exe);
        return StartState::Normal;
    }
    remove_if_exists(&marker);
    // Kötü sürümü kaydet: besleme aynı sürümü yeniden sunarsa atlanır.
    let _ = std::fs::write(skip_path(exe), &from);
    StartState::RolledBack { from }
}

/// Yeni sürüm başlatılamadıysa (yeniden başlatma hatası) hemen geri al: exe → bad, old → exe.
/// Geri alınacak yedek yoksa `false`.
pub fn rollback_now(exe: &Path, bad_version: &str) -> bool {
    let old = old_path(exe);
    if !old.exists() {
        return false;
    }
    let _ = std::fs::rename(exe, bad_path(exe));
    if std::fs::rename(&old, exe).is_err() {
        let _ = std::fs::rename(bad_path(exe), exe);
        return false;
    }
    remove_if_exists(&try_path(exe));
    let _ = std::fs::write(skip_path(exe), bad_version);
    true
}

/// Geri dönülmüş kötü sürüm (varsa).
pub fn skipped_version(exe: &Path) -> Option<String> {
    let v = std::fs::read_to_string(skip_path(exe)).ok()?;
    let v = v.trim();
    (!v.is_empty()).then(|| v.to_string())
}

/// Atlama işaretini siler (daha yeni sürüm sunulduğunda/uygulandığında).
pub fn clear_skipped(exe: &Path) {
    remove_if_exists(&skip_path(exe));
}

/// Ana pencere açıldı: yedek ve deneme işareti silinir.
pub fn mark_healthy(exe: &Path) {
    remove_if_exists(&old_path(exe));
    remove_if_exists(&try_path(exe));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let exe = d.path().join("vulu");
        let staged = stage_path(&exe);
        std::fs::write(&exe, "V1").unwrap();
        std::fs::write(&staged, "V2").unwrap();
        (d, exe, staged)
    }
    fn read(p: &Path) -> String {
        std::fs::read_to_string(p).unwrap()
    }

    #[test]
    fn names_follow_exe_name() {
        let e = Path::new("/x/vulu.exe");
        assert_eq!(stage_path(e), Path::new("/x/vulu.new.exe"));
        assert_eq!(old_path(e), Path::new("/x/vulu.old.exe"));
        assert_eq!(bad_path(e), Path::new("/x/vulu.bad.exe"));
        assert_eq!(try_path(e), Path::new("/x/vulu.health-try"));
        assert_eq!(stage_path(Path::new("/x/vulu")), Path::new("/x/vulu.new"));
    }

    #[test]
    fn apply_swaps_and_keeps_old() {
        let (_d, exe, staged) = setup();
        apply(&exe, &staged).unwrap();
        assert_eq!(read(&exe), "V2");
        assert_eq!(read(&old_path(&exe)), "V1");
        assert!(!staged.exists());
    }

    #[test]
    fn apply_failure_restores_original() {
        let (_d, exe, staged) = setup();
        std::fs::remove_file(&staged).unwrap();
        assert!(apply(&exe, &staged).is_err());
        assert_eq!(read(&exe), "V1");
        assert!(!old_path(&exe).exists());
    }

    #[test]
    fn start_without_health_rolls_back_once() {
        let (_d, exe, staged) = setup();
        apply(&exe, &staged).unwrap();
        assert_eq!(on_start(&exe, "2.0.0"), StartState::PendingHealth);
        assert_eq!(
            on_start(&exe, "2.0.0"),
            StartState::RolledBack {
                from: "2.0.0".into()
            }
        );
        assert_eq!(read(&exe), "V1");
        assert_eq!(on_start(&exe, "1.0.0"), StartState::Normal);
    }

    #[test]
    fn healthy_start_removes_old() {
        let (_d, exe, staged) = setup();
        apply(&exe, &staged).unwrap();
        assert_eq!(on_start(&exe, "2.0.0"), StartState::PendingHealth);
        mark_healthy(&exe);
        assert!(!old_path(&exe).exists());
        assert!(!try_path(&exe).exists());
        assert_eq!(on_start(&exe, "2.0.0"), StartState::Normal);
        assert_eq!(read(&exe), "V2");
        mark_healthy(&exe); // eksik dosyalar sorun değil
    }

    #[test]
    fn leftover_new_is_removed() {
        let (_d, exe, staged) = setup();
        assert_eq!(on_start(&exe, "1.0.0"), StartState::Normal);
        assert!(!staged.exists());
        assert_eq!(read(&exe), "V1");
    }

    #[test]
    fn rollback_leftover_bad_is_removed() {
        let (_d, exe, staged) = setup();
        apply(&exe, &staged).unwrap();
        on_start(&exe, "2.0.0");
        on_start(&exe, "2.0.0"); // geri döner, vulu.bad oluşur
        assert!(bad_path(&exe).exists());
        assert_eq!(on_start(&exe, "1.0.0"), StartState::Normal);
        assert!(!bad_path(&exe).exists());
    }

    #[test]
    fn leftover_part_is_removed() {
        let (_d, exe, _staged) = setup();
        let part = part_path(&exe);
        assert_eq!(part, exe.with_file_name("vulu.new.part"));
        assert_eq!(
            part_path(Path::new("/x/vulu.exe")),
            Path::new("/x/vulu.new.exe.part")
        );
        std::fs::write(&part, "yarim").unwrap();
        assert_eq!(on_start(&exe, "1.0.0"), StartState::Normal);
        assert!(!part.exists());
    }

    #[test]
    fn rollback_records_skip_version() {
        let (_d, exe, staged) = setup();
        apply(&exe, &staged).unwrap();
        on_start(&exe, "2.0.0");
        on_start(&exe, "2.0.0");
        assert_eq!(skipped_version(&exe).as_deref(), Some("2.0.0"));
        clear_skipped(&exe);
        assert_eq!(skipped_version(&exe), None);
    }

    #[test]
    fn rollback_now_restores_old_and_marks_skip() {
        let (_d, exe, staged) = setup();
        assert!(!rollback_now(&exe, "2.0.0"), "yedek yokken geri alınamaz");
        apply(&exe, &staged).unwrap();
        assert!(rollback_now(&exe, "2.0.0"));
        assert_eq!(read(&exe), "V1");
        assert_eq!(skipped_version(&exe).as_deref(), Some("2.0.0"));
        assert!(!old_path(&exe).exists());
    }

    #[cfg(unix)]
    #[test]
    fn unix_mode_is_executable() {
        use std::os::unix::fs::PermissionsExt;
        let (_d, exe, staged) = setup();
        std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o600)).unwrap();
        apply(&exe, &staged).unwrap();
        let mode = std::fs::metadata(&exe).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o755);
    }
}
