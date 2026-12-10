//! Uygulama kipleri: tek dosya hem launcher hem kurucu hem kaldırıcıdır.

use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use vulu_update::install::installed_dir;

/// Açılışta seçilen kip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mode {
    /// Kurulu launcher; `updated_from` doluysa kendini güncelleyip yeniden başlamıştır (sağlık işareti için).
    Run { updated_from: Option<String> },
    /// Kurulum penceresi (`quiet`: pencere yok, varsayılan seçeneklerle).
    Install { quiet: bool },
    Uninstall,
    /// Kurulmadan çalışır (geliştirme ve deneme).
    Portable,
}

/// `--finish-uninstall <klasör> [--delete-data <klasör>]`: Windows'ta kaldırıcının geçici kopyası klasörü siler.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FinishUninstall {
    pub dir: PathBuf,
    pub data: Option<PathBuf>,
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
pub fn decide_with(args: &[String], exe: &Path, dev: bool) -> Mode {
    let has = |f: &str| args.iter().any(|a| a == f);
    if has("--uninstall") {
        return Mode::Uninstall;
    }
    if has("--install") {
        return Mode::Install { quiet: has("--quiet") };
    }
    if has("--portable") {
        return Mode::Portable;
    }
    let updated_from = args.iter().position(|a| a == "--updated").and_then(|i| args.get(i + 1)).cloned();
    if updated_from.is_some() || installed_dir(exe).is_some() {
        return Mode::Run { updated_from };
    }
    if dev { Mode::Portable } else { Mode::Install { quiet: false } }
}

/// `--finish-uninstall` bayrağı varsa çözülür.
pub fn parse_finish_uninstall(args: &[String]) -> Option<FinishUninstall> {
    let i = args.iter().position(|a| a == "--finish-uninstall")?;
    let dir = PathBuf::from(args.get(i + 1)?);
    let data = args.iter().position(|a| a == "--delete-data").and_then(|j| args.get(j + 1)).map(PathBuf::from);
    Some(FinishUninstall { dir, data })
}

/// Kaldırmayı bitirir: asıl kaldırıcının kapanması beklenir, sonra klasör (ve istenirse veri) silinir.
pub fn run_finish_uninstall(f: &FinishUninstall) -> anyhow::Result<()> {
    std::thread::sleep(Duration::from_secs(2));
    let integ = crate::setup::integration();
    vulu_update::install::uninstall(&f.dir, f.data.as_deref(), integ.as_ref())?;
    Ok(())
}

/// Windows: çalışan exe kendini silemez; `%TEMP%`'e kopyalanıp `--finish-uninstall` ile başlatılır.
#[cfg(windows)]
pub fn spawn_finish_uninstall(exe: &Path, dir: &Path, data: Option<&Path>) -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    let copy = std::env::temp_dir().join(format!("vulu-kaldir-{}.exe", std::process::id()));
    std::fs::copy(exe, &copy)?;
    let mut cmd = std::process::Command::new(&copy);
    cmd.arg("--finish-uninstall").arg(dir);
    if let Some(d) = data {
        cmd.arg("--delete-data").arg(d);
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
        assert_eq!(decide_with(&a(&["--updated", "0.3.0"]), &inst, false), Mode::Run { updated_from: Some("0.3.0".into()) });
        // bayraksız: kurulu → Run, kurulu değil → Install
        assert_eq!(decide_with(&[], &inst, false), Mode::Run { updated_from: None });
        assert_eq!(decide_with(&[], &loose, false), Mode::Install { quiet: false });
        // geliştirme derlemesi kurulmadan çalışır; kurulu olsa da Run
        assert_eq!(decide_with(&[], &loose, true), Mode::Portable);
        assert_eq!(decide_with(&[], &inst, true), Mode::Run { updated_from: None });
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
            Some(FinishUninstall { dir: "C:\\vulu".into(), data: None })
        );
        assert_eq!(
            parse_finish_uninstall(&a(&["--finish-uninstall", "/k", "--delete-data", "/v"])),
            Some(FinishUninstall { dir: "/k".into(), data: Some("/v".into()) })
        );
    }
}
