//! Uygulama kipleri: tek dosya hem launcher hem kurucu hem kaldırıcıdır.

use std::path::{Component, Path, PathBuf};
#[cfg(windows)]
use std::time::Duration;

use vulu_core::Paths;
use vulu_update::install::installed_dir;

/// Açılışta seçilen kip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mode {
    /// Kurulu launcher; `updated_from` doluysa kendini güncelleyip yeniden başlamıştır (sağlık işareti için).
    /// `rolled_back`: önceki sürüm sağlıksız çıktığı için eski sürüme dönülmüştür (`--rolled-back <kötü sürüm>`).
    Run { updated_from: Option<String>, rolled_back: Option<String> },
    /// Kurulum penceresi (`quiet`: pencere yok, varsayılan seçeneklerle).
    Install { quiet: bool },
    Uninstall,
    /// Kurulmadan çalışır (geliştirme ve deneme).
    Portable,
    /// `--self-test`: sürümü yazıp çıkar; pencere, günlük, kilit ve geri dönüş mantığından önce.
    SelfTest,
}

/// Çıkışta sağlık işareti konsun mu: pencere göründü ama 10 sn'lik zamanlayıcı henüz işaretlemedi (`pending`) ve
/// ne yeniden başlatma bekliyor ne de bu oturumda yeni sürüm yerine kondu (yoksa o sürümün geri dönüş yedeği silinirdi).
pub fn mark_healthy_on_exit(pending: bool, restart_set: bool, swapped: bool) -> bool {
    pending && !restart_set && !swapped
}

/// Güncelleme sonrası yeni sürümü başlatır; başlatılamazsa (yükleyici/glibc/mimari hatası) yedek hemen geri konur ve
/// eski sürüm `--rolled-back <yeni sürüm>` ile yeniden başlatılır. `spawn(bayrak, değer)` gerçek başlatmadır.
pub fn restart_or_rollback(
    exe: &Path,
    old: &str,
    new: &str,
    spawn: &dyn Fn(&str, &str) -> std::io::Result<()>,
) -> anyhow::Result<()> {
    let Err(e) = spawn("--updated", old) else { return Ok(()) };
    tracing::error!("yeni sürüm başlatılamadı: {e}");
    if !vulu_update::swap::rollback_now(exe, new) {
        return Err(e.into());
    }
    tracing::warn!("yeni sürüm ({new}) başlatılamadı, eski sürüme dönüldü");
    spawn("--rolled-back", new)?;
    Ok(())
}

/// `--finish-uninstall <klasör> [--delete-data] [--parent-pid <n>]`: Windows'ta kaldırıcının geçici kopyası klasörü siler.
/// Hiçbir yol komut satırından silme hedefi olarak alınmaz: veri klasörü `Paths`'ten yeniden hesaplanır.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(windows), allow(dead_code))]
pub struct FinishUninstall {
    pub dir: PathBuf,
    pub delete_data: bool,
    pub parent_pid: Option<u32>,
}

/// exe bir cargo `target/debug|release` klasörü içinde mi (`cargo run`, `cargo test`).
pub fn in_cargo_target(exe: &Path) -> bool {
    let comps: Vec<_> = exe.components().filter_map(|c| match c {
        Component::Normal(s) => s.to_str(),
        _ => None,
    }).collect();
    comps.iter().position(|c| *c == "target").is_some_and(|i| comps[i + 1..].iter().any(|c| matches!(*c, "debug" | "release")))
}

/// Bayraklar ve exe konumundan kip. Bayraksızda: kuruluysa Run; derleme geliştirme ise Portable; değilse Install.
pub fn decide(args: &[String], exe: &Path) -> Mode {
    decide_with(args, exe, cfg!(debug_assertions) || in_cargo_target(exe))
}

/// `decide`; geliştirme derlemesi bilgisi dışarıdan verilir (testlerde).
/// Kısayol değerleri (`--play <ad>`, `--join <adres>` …) bayrak sayılmasın diye atılır.
pub fn mode_args(args: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if matches!(a.as_str(), "--play" | "--join" | "--pack" | "--mc") {
            it.next();
        } else {
            out.push(a.clone());
        }
    }
    out
}

pub fn decide_with(args: &[String], exe: &Path, dev: bool) -> Mode {
    let args = &mode_args(args);
    let has = |f: &str| args.iter().any(|a| a == f);
    // her şeyden önce: güncelleme uygulayıcısı yeni ikiliyi bununla sınar
    if has("--self-test") {
        return Mode::SelfTest;
    }
    if has("--uninstall") {
        return Mode::Uninstall;
    }
    if has("--install") {
        return Mode::Install { quiet: has("--quiet") };
    }
    if has("--portable") {
        return Mode::Portable;
    }
    let value_of = |flag: &str| args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).cloned();
    let (updated_from, rolled_back) = (value_of("--updated"), value_of("--rolled-back"));
    if updated_from.is_some() || rolled_back.is_some() || installed_dir(exe).is_some() {
        return Mode::Run { updated_from, rolled_back };
    }
    if dev { Mode::Portable } else { Mode::Install { quiet: false } }
}

/// `--finish-uninstall` bayrağı varsa çözülür.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn parse_finish_uninstall(args: &[String]) -> Option<FinishUninstall> {
    let args = &mode_args(args);
    let i = args.iter().position(|a| a == "--finish-uninstall")?;
    let dir = PathBuf::from(args.get(i + 1)?);
    let parent_pid = args.iter().position(|a| a == "--parent-pid").and_then(|j| args.get(j + 1)).and_then(|v| v.parse().ok());
    Some(FinishUninstall { dir, delete_data: args.iter().any(|a| a == "--delete-data"), parent_pid })
}

/// Silme yalnız gerçek bir vulu kurulumu için: `dir` içinde `install.json` olmalı.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn validate_finish(f: &FinishUninstall) -> Result<&Path, String> {
    if f.dir.join("install.json").is_file() {
        Ok(&f.dir)
    } else {
        Err(format!("vulu kurulumu değil (install.json yok): {}", f.dir.display()))
    }
}

/// Silinecek veri klasörü: yalnız bayrak varsa ve yol her zaman `Paths`'ten (komut satırından asla).
#[cfg_attr(not(windows), allow(dead_code))]
pub fn finish_data_path(f: &FinishUninstall, paths: &Paths) -> Option<PathBuf> {
    f.delete_data.then(|| paths.data.clone())
}

/// Kaldırmayı bitirir (Windows, asıl kaldırıcının geçici kopyası): kurulum doğrulanır, asıl süreç kapanana dek
/// beklenir, silme birkaç kez denenir (dosyalar önce, kayıt en son; başarısızlıkta kayıt yerinde kalır), sonunda
/// bu geçici kopya kendini sildirir.
#[cfg(windows)]
pub fn run_finish_uninstall(f: &FinishUninstall, paths: &Paths) -> anyhow::Result<()> {
    let dir = validate_finish(f).map_err(anyhow::Error::msg)?;
    if let Some(pid) = f.parent_pid {
        wait_for_exit(pid, Duration::from_secs(30));
    }
    let data = finish_data_path(f, paths);
    let integ = crate::setup::integration();
    let mut last = None;
    for _ in 0..10 {
        match vulu_update::install::uninstall(dir, data.as_deref(), integ.as_ref()) {
            Ok(()) => {
                last = None;
                break;
            }
            Err(e) => {
                last = Some(e);
                std::thread::sleep(Duration::from_secs(1));
            }
        }
    }
    delete_self_later();
    last.map_or(Ok(()), |e| Err(e.into()))
}

/// Süreç bitene kadar (en çok `timeout`) bekler.
#[cfg(windows)]
fn wait_for_exit(pid: u32, timeout: Duration) {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenProcess, WaitForSingleObject};
    const SYNCHRONIZE: u32 = 0x0010_0000;
    // SAFETY: tutamak yalnız bu blokta açılıp kapatılır; geçersiz pid'de OpenProcess null döner.
    unsafe {
        let h = OpenProcess(SYNCHRONIZE, 0, pid);
        if !h.is_null() {
            WaitForSingleObject(h, timeout.as_millis() as u32);
            CloseHandle(h);
        }
    }
}

/// Çalışan geçici kopya kendini silemez: biz çıkınca silecek gizli bir `cmd` başlatılır.
#[cfg(windows)]
fn delete_self_later() {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let Ok(me) = std::env::current_exe() else { return };
    let _ = std::process::Command::new("cmd")
        .raw_arg(format!("/c ping -n 3 127.0.0.1 >nul & del /f /q \"{}\"", me.display()))
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
}

/// Windows: çalışan exe kendini silemez; `%TEMP%`'e kopyalanıp `--finish-uninstall` ile başlatılır.
#[cfg(windows)]
pub fn spawn_finish_uninstall(exe: &Path, dir: &Path, delete_data: bool) -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    let copy = std::env::temp_dir().join(format!("vulu-kaldir-{}.exe", std::process::id()));
    std::fs::copy(exe, &copy)?;
    let mut cmd = std::process::Command::new(&copy);
    cmd.arg("--finish-uninstall").arg(dir).arg("--parent-pid").arg(std::process::id().to_string());
    if delete_data {
        cmd.arg("--delete-data");
    }
    cmd.creation_flags(DETACHED_PROCESS).spawn().map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    /// Yanında install.json olan sahte kurulu exe.
    fn installed() -> (tempfile::TempDir, PathBuf) {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("install.json"), "{}").unwrap();
        let exe = d.path().join("vulu");
        (d, exe)
    }

    #[test]
    fn decide_modes() {
        let (_d, inst) = installed();
        let loose = PathBuf::from("/tmp/indirilenler/vulu");
        // bayraklar her yerde geçerli
        assert_eq!(decide_with(&a(&["--install"]), &loose, false), Mode::Install { quiet: false });
        assert_eq!(decide_with(&a(&["--install", "--quiet"]), &loose, false), Mode::Install { quiet: true });
        assert_eq!(decide_with(&a(&["--uninstall"]), &inst, false), Mode::Uninstall);
        assert_eq!(decide_with(&a(&["--portable"]), &loose, false), Mode::Portable);
        assert_eq!(decide_with(&a(&["--join", "--uninstall"]), &inst, false), Mode::Run { updated_from: None, rolled_back: None }, "kısayol değeri bayrak değil");
        assert_eq!(decide_with(&a(&["--updated", "0.3.0"]), &inst, false), Mode::Run { updated_from: Some("0.3.0".into()), rolled_back: None });
        // bayraksız: kurulu → Run, kurulu değil → Install
        assert_eq!(decide_with(&[], &inst, false), Mode::Run { updated_from: None, rolled_back: None });
        assert_eq!(decide_with(&[], &loose, false), Mode::Install { quiet: false });
        // geliştirme derlemesi kurulmadan çalışır; kurulu olsa da Run
        assert_eq!(decide_with(&[], &loose, true), Mode::Portable);
        assert_eq!(decide_with(&[], &inst, true), Mode::Run { updated_from: None, rolled_back: None });
    }

    #[test]
    fn self_test_flag_wins_over_everything() {
        let (_d, inst) = installed();
        let loose = PathBuf::from("/tmp/indirilenler/vulu");
        for exe in [&inst, &loose] {
            assert_eq!(decide_with(&a(&["--self-test"]), exe, false), Mode::SelfTest);
            assert_eq!(decide_with(&a(&["--self-test"]), exe, true), Mode::SelfTest);
        }
        assert_eq!(decide_with(&a(&["--install", "--self-test"]), &loose, false), Mode::SelfTest);
        assert_eq!(decide_with(&a(&["--uninstall", "--self-test"]), &inst, false), Mode::SelfTest);
    }

    #[test]
    fn failed_restart_rolls_back_and_relaunches_old() {
        use std::cell::RefCell;
        use vulu_update::swap;
        let d = tempfile::tempdir().unwrap();
        let exe = d.path().join("vulu");
        std::fs::write(&exe, "V1").unwrap();
        std::fs::write(swap::stage_path(&exe), "V2").unwrap();
        swap::apply(&exe, &swap::stage_path(&exe)).unwrap();
        let calls = RefCell::new(Vec::new());
        let spawn = |flag: &str, val: &str| {
            calls.borrow_mut().push((flag.to_string(), val.to_string()));
            if flag == "--updated" { Err(std::io::Error::other("yükleyici yok")) } else { Ok(()) }
        };
        restart_or_rollback(&exe, "1.0.0", "2.0.0", &spawn).unwrap();
        assert_eq!(std::fs::read_to_string(&exe).unwrap(), "V1", "eski sürüm geri konmalı");
        assert_eq!(swap::skipped_version(&exe).as_deref(), Some("2.0.0"));
        assert_eq!(
            *calls.borrow(),
            vec![("--updated".to_string(), "1.0.0".to_string()), ("--rolled-back".to_string(), "2.0.0".to_string())]
        );
    }

    #[test]
    fn successful_restart_leaves_swap_alone() {
        use vulu_update::swap;
        let d = tempfile::tempdir().unwrap();
        let exe = d.path().join("vulu");
        std::fs::write(&exe, "V1").unwrap();
        std::fs::write(swap::stage_path(&exe), "V2").unwrap();
        swap::apply(&exe, &swap::stage_path(&exe)).unwrap();
        restart_or_rollback(&exe, "1.0.0", "2.0.0", &|_, _| Ok(())).unwrap();
        assert_eq!(std::fs::read_to_string(&exe).unwrap(), "V2");
        // yedek de yoksa hata olduğu gibi döner
        std::fs::remove_file(swap::old_path(&exe)).unwrap();
        assert!(restart_or_rollback(&exe, "1.0.0", "2.0.0", &|_, _| Err(std::io::Error::other("x"))).is_err());
    }

    #[test]
    fn rolled_back_flag_reaches_run_mode() {
        let (_d, inst) = installed();
        assert_eq!(
            decide_with(&a(&["--rolled-back", "0.4.0"]), &inst, false),
            Mode::Run { updated_from: None, rolled_back: Some("0.4.0".into()) }
        );
        // kurulu olmasa da (geri dönülen exe yine kurulu yoldadır) bayrak Run kipini seçer
        let loose = PathBuf::from("/tmp/indirilenler/vulu");
        assert_eq!(
            decide_with(&a(&["--rolled-back", "0.4.0"]), &loose, false),
            Mode::Run { updated_from: None, rolled_back: Some("0.4.0".into()) }
        );
        // değeri olmayan bayrak yok sayılır
        assert_eq!(decide_with(&a(&["--rolled-back"]), &inst, false), Mode::Run { updated_from: None, rolled_back: None });
    }

    #[test]
    fn cargo_target_dir_is_dev() {
        assert!(in_cargo_target(Path::new("/home/u/proje/vulu-launcher/target/release/vulu")));
        assert!(in_cargo_target(Path::new("/x/target/debug/deps/vulu-abc")));
        assert!(!in_cargo_target(Path::new("/home/u/.local/share/vulu/vulu")));
        assert!(!in_cargo_target(Path::new("/home/u/target/vulu")));
    }

    #[test]
    fn finish_uninstall_args() {
        assert_eq!(parse_finish_uninstall(&a(&["--install"])), None);
        assert_eq!(parse_finish_uninstall(&a(&["--finish-uninstall"])), None);
        assert_eq!(
            parse_finish_uninstall(&a(&["--finish-uninstall", "C:\\vulu"])),
            Some(FinishUninstall { dir: "C:\\vulu".into(), delete_data: false, parent_pid: None })
        );
        // --delete-data bayraktır; arkasından gelen şey yol olarak alınmaz
        assert_eq!(
            parse_finish_uninstall(&a(&["--finish-uninstall", "/k", "--delete-data", "--parent-pid", "4242"])),
            Some(FinishUninstall { dir: "/k".into(), delete_data: true, parent_pid: Some(4242) })
        );
        let f = parse_finish_uninstall(&a(&["--finish-uninstall", "/k", "--delete-data", "/home/u/Belgeler"])).unwrap();
        assert!(f.delete_data);
        assert_eq!(finish_data_path(&f, &Paths::under(Path::new("/veri"))), Some(PathBuf::from("/veri")));
    }

    #[test]
    fn finish_refuses_dir_without_install_json() {
        let d = tempfile::tempdir().unwrap();
        let f = FinishUninstall { dir: d.path().to_path_buf(), delete_data: true, parent_pid: None };
        assert!(validate_finish(&f).is_err());
        std::fs::write(d.path().join("install.json"), "{}").unwrap();
        // install.json var ama exe yok: yine de kurulum klasörü sayılır (yarım kaldırma devam edebilsin)
        assert_eq!(validate_finish(&f).unwrap(), d.path());
        let missing = FinishUninstall { dir: d.path().join("yok"), delete_data: false, parent_pid: None };
        assert!(validate_finish(&missing).is_err());
    }

    #[test]
    fn finish_data_path_only_with_flag_and_from_paths() {
        let paths = Paths::under(Path::new("/veri"));
        let f = |delete_data| FinishUninstall { dir: "/k".into(), delete_data, parent_pid: None };
        assert_eq!(finish_data_path(&f(false), &paths), None);
        assert_eq!(finish_data_path(&f(true), &paths), Some(PathBuf::from("/veri")));
    }

    #[test]
    fn exit_health_mark_rules() {
        // pencere göründü, çabuk çıkış: işaretlenir
        assert!(mark_healthy_on_exit(true, false, false));
        // sağlık zamanlayıcısı zaten işaretledi / hiç beklemiyordu
        assert!(!mark_healthy_on_exit(false, false, false));
        // yeniden başlatma bekliyor ya da bu oturumda yeni sürüm yerine kondu: yedek korunur
        assert!(!mark_healthy_on_exit(true, true, false));
        assert!(!mark_healthy_on_exit(true, false, true));
    }

    #[test]
    fn chained_update_keeps_backup_on_exit() {
        use vulu_update::swap;
        let d = tempfile::tempdir().unwrap();
        let exe = d.path().join("vulu");
        std::fs::write(&exe, "V2").unwrap();
        std::fs::write(swap::stage_path(&exe), "V3").unwrap();
        swap::apply(&exe, &swap::stage_path(&exe)).unwrap();
        // v2 bu oturumda sağlıklı işaretlenmişti (HEALTH_PENDING=false); v3 yerine kondu
        if mark_healthy_on_exit(false, true, true) {
            swap::mark_healthy(&exe);
        }
        assert!(swap::old_path(&exe).exists(), "v3 sağlıksız çıkarsa dönülecek yedek silinmemeli");
        // çabuk çıkış (v2 hâlâ beklemede, güncelleme yok): yedek silinir
        std::fs::write(&exe, "V2").unwrap();
        if mark_healthy_on_exit(true, false, false) {
            swap::mark_healthy(&exe);
        }
        assert!(!swap::old_path(&exe).exists());
    }
}
