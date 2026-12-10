//! C# launcher verisini Rust düzenine devralma. Taşıma yerinde yeniden adlandırma ile yapılır (farklı dosya
//! sisteminde kopyala+doğrula+sil); her biten adım `migrate.journal`'a yazılır, yarıda kalırsa kalan yerden sürer.
//! Hedefte aynı ad varsa asla ezilmez. Anahtar kapalıdır (`MIGRATION_ENABLED`).

use std::path::{Path, PathBuf};

use crate::{Error, Paths, Result};

/// Devralma anahtarı. 0.31 köprü sürümüyle (F8) açılır; o zamana dek uygulama gerçek veriye dokunmaz,
/// yalnız `VULU_MIGRATE_FROM` + `VULU_DATA_ROOT` ile kopya üzerinde denenir.
pub const MIGRATION_ENABLED: bool = false;

/// C# verisinin yeri. Linux'ta `data == game`; Windows'ta `game` C# kurulum klasörüdür.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub data: PathBuf,
    pub game: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    MoveDir { from: PathBuf, to: PathBuf },
    MoveFile { from: PathBuf, to: PathBuf },
    /// `credentials.json`: oturum zaten anahtarlıktaysa silinir, yoksa yerinde bırakılır.
    Credentials { from: PathBuf },
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub moved: Vec<PathBuf>,
    /// Taşınmayan her şey ve nedeni.
    pub skipped: Vec<String>,
}

/// Oyun klasörleri: hedefte `Paths::base` altına gider (Linux'ta `base == data`).
const GAME_DIRS: [&str; 4] = ["instances", "java", "minecraft_core", "authlib-injector"];

/// Taşınmayanlar: C# programının kendisi, kurulum işareti, günlükler, önbellekler; `microsoft.json` yerinde kalır,
/// `credentials.json`'u kendi adımı yönetir.
const EXCLUDED: [&str; 7] = ["launcher", "install-location", "logs", "cache", "shot-cache", "microsoft.json", "credentials.json"];

const JOURNAL: &str = "migrate.journal";

impl Source {
    /// Gerçek C# veri kökü (yalnız okunur). Windows'ta oyun klasörü kaldırma kaydındaki `InstallLocation`.
    pub fn detect_legacy() -> Option<Source> {
        let data = Paths::legacy()?.data;
        if !data.is_dir() {
            return None;
        }
        let game = install_location().filter(|g| g.is_dir()).unwrap_or_else(|| data.clone());
        Some(Source { data, game })
    }
}

#[cfg(windows)]
fn install_location() -> Option<PathBuf> {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, KEY_READ};
    let key = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\vuluLauncher", KEY_READ)
        .ok()?;
    let v: String = key.get_value("InstallLocation").ok()?;
    let v = v.trim().trim_matches('"').to_string();
    (!v.is_empty()).then(|| PathBuf::from(v))
}

#[cfg(not(windows))]
fn install_location() -> Option<PathBuf> {
    None
}

fn same_place(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    }
}

fn exists(p: &Path) -> bool {
    p.symlink_metadata().is_ok()
}

fn move_step(from: PathBuf, to: PathBuf) -> Step {
    if from.symlink_metadata().map(|m| m.is_dir()).unwrap_or(false) {
        Step::MoveDir { from, to }
    } else {
        Step::MoveFile { from, to }
    }
}

/// Kaynak düzeninden adım listesi çıkarır (dosya sistemini yalnız okur). Ad sırasıyla, kimlik bilgisi adımı sonda.
/// Okunamayan kök ya da girdi hata sayılır; UTF-8 olmayan adlar da taşınır.
pub fn plan(src: &Source, dst: &Paths) -> Result<Vec<Step>> {
    let mut steps = Vec::new();
    let mut names: Vec<std::ffi::OsString> = Vec::new();
    for e in std::fs::read_dir(&src.data).map_err(|e| Error::io(&src.data, e))? {
        names.push(e.map_err(|e| Error::io(&src.data, e))?.file_name());
    }
    names.retain(|n| {
        let t = n.to_string_lossy();
        !EXCLUDED.contains(&t.as_ref()) && t != JOURNAL && !t.ends_with(".migrating")
    });
    names.sort();
    for n in names {
        let to = if GAME_DIRS.iter().any(|g| n == *g) { dst.base.join(&n) } else { dst.data.join(&n) };
        let from = src.data.join(&n);
        if !same_place(&from, &to) {
            steps.push(move_step(from, to));
        }
    }
    // Windows: C# kurulum klasöründen yalnız oyun klasörleri
    if !same_place(&src.game, &src.data) {
        for n in GAME_DIRS {
            let from = src.game.join(n);
            let to = dst.base.join(n);
            if exists(&from) && !same_place(&from, &to) {
                steps.push(move_step(from, to));
            }
        }
    }
    let cred = src.data.join("credentials.json");
    if exists(&cred) && !same_place(&src.data, &dst.data) {
        steps.push(Step::Credentials { from: cred });
    }
    Ok(steps)
}

fn step_key(s: &Step) -> String {
    match s {
        Step::MoveDir { from, to } | Step::MoveFile { from, to } => format!("{} -> {}", from.display(), to.display()),
        Step::Credentials { from } => format!("credentials {}", from.display()),
    }
}

/// Günlük: `done\t<anahtar>` biten adım; `staging\t<anahtar>` kopya yerine adlandırılmak üzere (niyet); `copied\t<anahtar>` kopya hedefe yerleşti ama kaynak henüz silinmedi.
#[derive(Default)]
struct Journal {
    done: std::collections::HashSet<String>,
    copied: std::collections::HashSet<String>,
    staging: std::collections::HashSet<String>,
}

fn read_journal(path: &Path) -> Journal {
    let mut j = Journal::default();
    for line in std::fs::read_to_string(path).unwrap_or_default().lines() {
        match line.split_once('\t') {
            Some(("done", k)) => {
                j.done.insert(k.to_string());
            }
            Some(("staging", k)) => {
                j.staging.insert(k.to_string());
            }
            Some(("copied", k)) => {
                j.copied.insert(k.to_string());
            }
            _ => {}
        }
    }
    j
}

fn append_journal(path: &Path, kind: &str, key: &str) -> Result<()> {
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(path).map_err(|e| Error::io(path, e))?;
    writeln!(f, "{kind}\t{key}").and_then(|_| f.sync_all()).map_err(|e| Error::io(path, e))
}

/// Adımları uygular. `has_session`: vulu oturumu zaten anahtarlıkta mı (kimlik bilgisi dosyası ancak o zaman silinir).
pub fn run(steps: &[Step], dst: &Paths, has_session: &mut dyn FnMut() -> bool) -> Result<Report> {
    std::fs::create_dir_all(&dst.data).map_err(|e| Error::io(&dst.data, e))?;
    let jpath = dst.data.join(JOURNAL);
    let journal = read_journal(&jpath);
    let mut report = Report::default();
    for step in steps {
        let key = step_key(step);
        if journal.done.contains(&key) {
            continue;
        }
        match step {
            Step::Credentials { from } => {
                if !exists(from) {
                    continue;
                }
                if has_session() {
                    std::fs::remove_file(from).map_err(|e| Error::io(from, e))?;
                    append_journal(&jpath, "done", &key)?;
                    report.moved.push(from.clone());
                } else {
                    report.skipped.push(format!("{}: vulu oturumu yok, dosya yerinde bırakıldı (bir kez giriş yapılacak)", from.display()));
                }
            }
            Step::MoveDir { from, to } | Step::MoveFile { from, to } => {
                // kopya yerleşmiş, kaynağı silmek kalmıştı; "staging" niyeti varsa hedef ancak kaynakla
                // aynı büyüklükteyse bizimdir
                let ours = exists(to)
                    && (journal.copied.contains(&key)
                        || (journal.staging.contains(&key) && (!exists(from) || tree_size(from)? == tree_size(to)?)));
                if ours {
                    append_journal(&jpath, "copied", &key)?;
                    remove_any(from)?;
                    append_journal(&jpath, "done", &key)?;
                    report.moved.push(to.clone());
                    continue;
                }
                if !exists(from) {
                    continue;
                }
                if exists(to) {
                    report.skipped.push(format!("{}: hedefte zaten var, ezilmedi", from.display()));
                    continue;
                }
                relocate(from, to, false, &mut |stage| append_journal(&jpath, stage, &key))?;
                append_journal(&jpath, "done", &key)?;
                report.moved.push(to.clone());
            }
        }
    }
    Ok(report)
}

fn remove_any(p: &Path) -> Result<()> {
    match p.symlink_metadata() {
        Ok(m) if m.is_dir() => std::fs::remove_dir_all(p),
        Ok(_) => std::fs::remove_file(p),
        Err(_) => Ok(()),
    }
    .map_err(|e| Error::io(p, e))
}

/// `force_copy`: rename denemeden doğrudan kopyala+doğrula+sil (testler için).
#[cfg(test)]
fn move_dir(from: &Path, to: &Path, force_copy: bool) -> Result<()> {
    relocate(from, to, force_copy, &mut |_| Ok(()))
}

/// Önce rename; farklı dosya sistemindeyse `<to>.migrating`e kopyala, girdi sayısı + bayt toplamını doğrula, yerine
/// adlandır, kaynağı sil. `mark("staging")` yer değiştirmeden önce, `mark("copied")` sonra çağrılır.
fn relocate(from: &Path, to: &Path, force_copy: bool, mark: &mut dyn FnMut(&str) -> Result<()>) -> Result<()> {
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent).map_err(|e| Error::io(parent, e))?;
    }
    let mut staging = to.as_os_str().to_owned();
    staging.push(".migrating");
    let staging = PathBuf::from(staging);
    remove_any(&staging)?; // yarım kalmış önceki kopya (rename yolunda da artık kalmasın)
    if !force_copy {
        match std::fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::CrossesDevices => {}
            Err(e) => return Err(Error::io(from, e)),
        }
    }
    copy_tree(from, &staging)?;
    let (a, b) = (tree_size(from)?, tree_size(&staging)?);
    if a != b {
        let _ = remove_any(&staging);
        return Err(Error::Invalid(format!("kopya doğrulanamadı ({}): {a:?} != {b:?}", from.display())));
    }
    mark("staging")?;
    std::fs::rename(&staging, to).map_err(|e| Error::io(to, e))?;
    if let Some(parent) = to.parent() {
        sync_path(parent)?; // yeni ad diske işlensin, sonra kaynak silinir
    }
    mark("copied")?;
    remove_any(from)
}

#[cfg(test)]
thread_local!(static SYNCED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) });

/// Dosya/klasörü diske yazılmış sayar (fsync). Unix'te klasörler de; Windows'ta yalnız dosyalar, en iyi çabayla.
fn sync_path(p: &Path) -> Result<()> {
    #[cfg(test)]
    SYNCED.with(|c| c.set(c.get() + 1));
    #[cfg(unix)]
    {
        std::fs::File::open(p).and_then(|f| f.sync_all()).map_err(|e| Error::io(p, e))
    }
    #[cfg(not(unix))]
    {
        if p.is_file() {
            let _ = std::fs::OpenOptions::new().write(true).open(p).and_then(|f| f.sync_all());
        }
        Ok(())
    }
}

fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    let meta = from.symlink_metadata().map_err(|e| Error::io(from, e))?;
    if meta.is_dir() {
        std::fs::create_dir_all(to).map_err(|e| Error::io(to, e))?;
        for e in std::fs::read_dir(from).map_err(|e| Error::io(from, e))? {
            let e = e.map_err(|e| Error::io(from, e))?;
            copy_tree(&e.path(), &to.join(e.file_name()))?;
        }
        sync_path(to)
    } else if meta.file_type().is_symlink() {
        copy_symlink(from, to)
    } else {
        std::fs::copy(from, to).map_err(|e| Error::io(from, e))?;
        sync_path(to)
    }
}

#[cfg(unix)]
fn copy_symlink(from: &Path, to: &Path) -> Result<()> {
    let target = std::fs::read_link(from).map_err(|e| Error::io(from, e))?;
    std::os::unix::fs::symlink(target, to).map_err(|e| Error::io(to, e))
}

#[cfg(not(unix))]
fn copy_symlink(from: &Path, to: &Path) -> Result<()> {
    std::fs::copy(from, to).map(|_| ()).map_err(|e| Error::io(from, e))
}

/// (girdi sayısı, toplam dosya baytı)
fn tree_size(p: &Path) -> Result<(u64, u64)> {
    let meta = p.symlink_metadata().map_err(|e| Error::io(p, e))?;
    if !meta.is_dir() {
        return Ok((1, if meta.file_type().is_symlink() { 0 } else { meta.len() }));
    }
    let (mut n, mut bytes) = (1, 0);
    for e in std::fs::read_dir(p).map_err(|e| Error::io(p, e))? {
        let (c, b) = tree_size(&e.map_err(|e| Error::io(p, e))?.path())?;
        n += c;
        bytes += b;
    }
    Ok((n, bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn put(p: &Path, text: &str) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }

    /// C# düzeninde sahte kaynak: dönüş (geçici klasör, kaynak, hedef).
    fn fixture() -> (tempfile::TempDir, Source, Paths) {
        let t = tempfile::tempdir().unwrap();
        let s = t.path().join("src");
        put(&s.join("settings.json"), "{\"ram\":4}");
        put(&s.join("ui-state.json"), "{}");
        put(&s.join("server-address.txt"), "x");
        put(&s.join("instances/a/options.txt"), "o");
        put(&s.join("java/17/bin/java"), "j");
        put(&s.join("minecraft_core/versions/1/1.json"), "{}");
        put(&s.join("authlib-injector/a.jar"), "z");
        put(&s.join("credentials.json"), "SECRET");
        put(&s.join("microsoft.json"), "ms");
        put(&s.join("logs/l.txt"), "log");
        put(&s.join("launcher/vulu.exe"), "exe");
        let src = Source { data: s.clone(), game: s };
        let dst = Paths::under(&t.path().join("dst"));
        (t, src, dst)
    }

    fn no_session() -> impl FnMut() -> bool {
        || false
    }

    #[test]
    fn plan_lists_csharp_layout() {
        let (_t, src, dst) = fixture();
        let steps = plan(&src, &dst).unwrap();
        let has = |name: &str, dir: bool| {
            steps.iter().any(|s| match s {
                Step::MoveDir { from, to } => dir && from == &src.data.join(name) && to == &dst.data.join(name),
                Step::MoveFile { from, to } => !dir && from == &src.data.join(name) && to == &dst.data.join(name),
                _ => false,
            })
        };
        for f in ["settings.json", "ui-state.json", "server-address.txt"] {
            assert!(has(f, false), "{f}");
        }
        for d in ["instances", "java", "minecraft_core", "authlib-injector"] {
            assert!(has(d, true), "{d}");
        }
        assert!(steps.contains(&Step::Credentials { from: src.data.join("credentials.json") }));
        assert_eq!(steps.len(), 8);
    }

    #[test]
    fn run_moves_and_journals() {
        let (_t, src, dst) = fixture();
        let steps = plan(&src, &dst).unwrap();
        let r = run(&steps, &dst, &mut no_session()).unwrap();
        assert_eq!(fs::read_to_string(dst.settings()).unwrap(), "{\"ram\":4}");
        assert!(dst.instances().join("a/options.txt").is_file());
        assert!(dst.java().join("17/bin/java").is_file());
        assert!(!src.data.join("settings.json").exists());
        assert!(!src.data.join("instances").exists());
        assert_eq!(r.moved.len(), 7);
        let j = fs::read_to_string(dst.data.join("migrate.journal")).unwrap();
        assert!(j.lines().count() >= 7);
    }

    #[test]
    fn rerun_after_crash_resumes() {
        let (_t, src, dst) = fixture();
        let steps = plan(&src, &dst).unwrap();
        // ilk iki adım yapıldı, sonra "çöktü"
        run(&steps[..2], &dst, &mut no_session()).unwrap();
        let first = fs::read_to_string(dst.data.join("migrate.journal")).unwrap();
        assert_eq!(first.lines().count(), 2);
        let r = run(&steps, &dst, &mut no_session()).unwrap();
        assert_eq!(r.moved.len(), 5, "yalnız kalanlar: {:?}", r.moved);
        assert!(dst.java().join("17/bin/java").is_file());
        assert!(dst.ui_state().is_file());
    }

    #[test]
    fn half_done_copy_is_redone() {
        let (t, _src, dst) = fixture();
        // çapraz-aygıt kopyası yarıda kalmış: .migrating artığı var
        let from = t.path().join("src/instances");
        let to = dst.data.join("instances");
        put(&dst.data.join("instances.migrating/junk"), "yarim");
        move_dir(&from, &to, true).unwrap();
        assert!(to.join("a/options.txt").is_file());
        assert!(!to.join("junk").exists());
        assert!(!from.exists());
        assert!(!dst.data.join("instances.migrating").exists());
    }

    #[test]
    fn existing_target_is_not_overwritten() {
        let (_t, src, dst) = fixture();
        put(&dst.settings(), "YENI");
        put(&dst.instances().join("b/x"), "b");
        let r = run(&plan(&src, &dst).unwrap(), &dst, &mut no_session()).unwrap();
        assert_eq!(fs::read_to_string(dst.settings()).unwrap(), "YENI");
        assert!(src.data.join("settings.json").is_file(), "kaynak yerinde kalır");
        assert!(src.data.join("instances/a/options.txt").is_file());
        assert!(!dst.instances().join("a").exists());
        assert!(r.skipped.iter().any(|s| s.contains("settings.json")));
        assert!(r.skipped.iter().any(|s| s.contains("instances")));
    }

    #[test]
    fn credentials_removed_only_with_session() {
        let (_t, src, dst) = fixture();
        let r = run(&plan(&src, &dst).unwrap(), &dst, &mut || true).unwrap();
        assert!(!src.data.join("credentials.json").exists());
        assert!(!dst.data.join("credentials.json").exists());
        assert!(!r.skipped.iter().any(|s| s.contains("credentials")));
    }

    #[test]
    fn credentials_kept_without_session() {
        let (_t, src, dst) = fixture();
        let r = run(&plan(&src, &dst).unwrap(), &dst, &mut no_session()).unwrap();
        assert_eq!(fs::read_to_string(src.data.join("credentials.json")).unwrap(), "SECRET");
        assert!(!dst.data.join("credentials.json").exists());
        assert!(r.skipped.iter().any(|s| s.contains("credentials.json")));
    }

    #[test]
    fn microsoft_json_untouched() {
        let (_t, src, dst) = fixture();
        run(&plan(&src, &dst).unwrap(), &dst, &mut no_session()).unwrap();
        assert_eq!(fs::read_to_string(src.data.join("microsoft.json")).unwrap(), "ms");
        assert!(!dst.data.join("microsoft.json").exists());
    }

    #[test]
    fn unknown_entries_are_moved() {
        let (_t, src, dst) = fixture();
        put(&src.data.join("dm-keys.json"), "KEY");
        put(&src.data.join("playtime.json"), "{}");
        put(&src.data.join("backgrounds/b.png"), "png");
        run(&plan(&src, &dst).unwrap(), &dst, &mut no_session()).unwrap();
        assert_eq!(fs::read_to_string(dst.data.join("dm-keys.json")).unwrap(), "KEY");
        assert!(dst.data.join("playtime.json").is_file());
        assert!(dst.data.join("backgrounds/b.png").is_file());
        assert!(!src.data.join("dm-keys.json").exists());
    }

    #[test]
    fn excluded_entries_stay() {
        let (_t, src, dst) = fixture();
        for n in ["cache", "shot-cache", "install-location"] {
            put(&src.data.join(n), "x");
        }
        run(&plan(&src, &dst).unwrap(), &dst, &mut no_session()).unwrap();
        for n in ["launcher/vulu.exe", "logs/l.txt", "microsoft.json", "cache", "shot-cache", "install-location"] {
            assert!(src.data.join(n).exists(), "{n} yerinde kalmalı");
            assert!(!dst.data.join(n).exists(), "{n} taşınmamalı");
        }
    }

    #[test]
    fn same_directory_is_noop() {
        let (_t, src, _dst) = fixture();
        let same = Paths::under(&src.data);
        let steps = plan(&src, &same).unwrap();
        assert!(steps.is_empty(), "{steps:?}");
        assert!(src.data.join("settings.json").is_file());
    }

    #[test]
    fn windows_style_game_dirs_come_from_game_root() {
        let t = tempfile::tempdir().unwrap();
        let data = t.path().join("data");
        let game = t.path().join("game");
        put(&data.join("settings.json"), "{}");
        put(&game.join("instances/a/x"), "x");
        put(&game.join("vulu.exe"), "exe");
        put(&game.join("unrelated.txt"), "u");
        let src = Source { data: data.clone(), game: game.clone() };
        let dst = Paths { data: t.path().join("d"), base: t.path().join("b") };
        run(&plan(&src, &dst).unwrap(), &dst, &mut no_session()).unwrap();
        assert!(dst.data.join("settings.json").is_file());
        assert!(dst.base.join("instances/a/x").is_file());
        assert!(game.join("vulu.exe").is_file() && game.join("unrelated.txt").is_file());
        assert!(!dst.base.join("vulu.exe").exists());
    }

    #[test]
    fn copied_but_source_left_is_cleaned() {
        let (_t, src, dst) = fixture();
        let steps = plan(&src, &dst).unwrap();
        // kopya yerleşti, kaynak silinmeden çöktü: hedef var, günlükte "copied"
        let Step::MoveDir { from, to } = steps.iter().find(|s| matches!(s, Step::MoveDir { from, .. } if from.ends_with("java"))).unwrap().clone() else {
            panic!()
        };
        move_dir(&from, &to, true).unwrap();
        put(&from.join("kalinti"), "k");
        let key = step_key(&steps.iter().find(|s| matches!(s, Step::MoveDir { from, .. } if from.ends_with("java"))).unwrap().clone());
        put(&dst.data.join("migrate.journal"), &format!("copied\t{key}\n"));
        run(&steps, &dst, &mut no_session()).unwrap();
        assert!(!from.exists());
        assert!(to.join("17/bin/java").is_file());
    }

    #[test]
    fn staging_intent_finishes_after_crash() {
        let (_t, src, dst) = fixture();
        let steps = plan(&src, &dst).unwrap();
        let st = steps.iter().find(|s| matches!(s, Step::MoveDir { from, .. } if from.ends_with("java"))).unwrap().clone();
        let Step::MoveDir { from, to } = st.clone() else { panic!() };
        // rename yapıldı, "copied" satırı yazılamadan çöktü
        copy_tree(&from, &to).unwrap();
        put(&dst.data.join("migrate.journal"), &format!("staging\t{}\n", step_key(&st)));
        let r = run(&steps, &dst, &mut no_session()).unwrap();
        assert!(!from.exists(), "kaynak temizlenmeli");
        assert!(to.join("17/bin/java").is_file());
        assert!(!r.skipped.iter().any(|s| s.contains("java")), "{:?}", r.skipped);
    }

    #[test]
    fn staging_intent_with_different_target_is_not_adopted() {
        let (_t, src, dst) = fixture();
        let steps = plan(&src, &dst).unwrap();
        let st = steps.iter().find(|s| matches!(s, Step::MoveDir { from, .. } if from.ends_with("java"))).unwrap().clone();
        let Step::MoveDir { from, to } = st.clone() else { panic!() };
        put(&to.join("baska"), "kullanicinin");
        put(&dst.data.join("migrate.journal"), &format!("staging\t{}\n", step_key(&st)));
        let r = run(&steps, &dst, &mut no_session()).unwrap();
        assert!(from.join("17/bin/java").is_file(), "kaynak silinmemeli");
        assert!(r.skipped.iter().any(|s| s.contains("java")));
    }

    #[test]
    fn cross_device_copy_syncs_files_and_dirs() {
        let (t, _src, dst) = fixture();
        SYNCED.with(|c| c.set(0));
        move_dir(&t.path().join("src/instances"), &dst.data.join("instances"), true).unwrap();
        // dosya + a/ + staging kökü + hedefin üst klasörü; kalıcılığın kendisi birim testle denenemez
        assert!(SYNCED.with(|c| c.get()) >= 4, "{}", SYNCED.with(|c| c.get()));
        assert_eq!(fs::read_to_string(dst.data.join("instances/a/options.txt")).unwrap(), "o");
    }

    #[cfg(unix)]
    #[test]
    fn non_utf8_names_are_not_dropped() {
        use std::os::unix::ffi::OsStrExt;
        let (_t, src, dst) = fixture();
        let name = std::ffi::OsStr::from_bytes(b"gizli-\xff.dat");
        fs::write(src.data.join(name), "x").unwrap();
        run(&plan(&src, &dst).unwrap(), &dst, &mut no_session()).unwrap();
        assert!(dst.data.join(name).is_file());
        assert!(!src.data.join(name).exists());
    }

    #[test]
    fn unreadable_root_is_an_error() {
        let t = tempfile::tempdir().unwrap();
        let src = Source { data: t.path().join("yok"), game: t.path().join("yok") };
        assert!(plan(&src, &Paths::under(&t.path().join("d"))).is_err());
    }

    #[test]
    fn staging_intent_without_target_is_redone() {
        let (_t, src, dst) = fixture();
        let steps = plan(&src, &dst).unwrap();
        let st = steps.iter().find(|s| matches!(s, Step::MoveDir { from, .. } if from.ends_with("java"))).unwrap().clone();
        let Step::MoveDir { from, to } = st.clone() else { panic!() };
        // "staging" yazıldı, rename'den önce çöktü: hedef yok, yarım .migrating artığı var
        put(&dst.data.join("java.migrating/yarim"), "y");
        put(&dst.data.join("migrate.journal"), &format!("staging\t{}\n", step_key(&st)));
        run(&steps, &dst, &mut no_session()).unwrap();
        assert!(!from.exists());
        assert!(to.join("17/bin/java").is_file());
        assert!(!to.join("yarim").exists());
        assert!(!dst.data.join("java.migrating").exists());
    }
}
