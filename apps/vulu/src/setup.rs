//! Kurulum ve kaldırma pencereleri; sessiz kurulum. Kurulumun kendisi `vulu-update` içinde.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use vulu_core::Paths;
use vulu_update::feed::Channel;
use vulu_update::install::{self, InstallOptions, Integration, NoopIntegration};
use vulu_update::place::{self, Issue, PlaceReport};

use crate::messages::{Msg, t};
use crate::{SetupWindow, Theme, UninstallWindow, single};

/// Bu platformun kısayol/kayıt bütünleşmesi (gerçek kullanıcı klasörleri).
pub fn integration() -> Box<dyn Integration> {
    #[cfg(unix)]
    if let Some(i) = vulu_update::integ_linux::LinuxIntegration::system() {
        return Box::new(i);
    }
    #[cfg(windows)]
    return Box::new(vulu_update::integ_windows::WindowsIntegration::default());
    #[allow(unreachable_code)]
    Box::new(NoopIntegration)
}

/// Kurulum penceresindeki "Gizlilik politikası" bağlantısı.
pub const PRIVACY_URL: &str = "https://github.com/vuluvulu1/vulu-launcher/blob/main/PRIVACY.md";

/// Varsayılan kurulum yeri: Windows `%LOCALAPPDATA%\Programs\vulu`, Linux `<XDG_DATA_HOME ya da ~/.local/share>/vulu`.
pub fn default_install_dir() -> Option<PathBuf> {
    if cfg!(windows) {
        return std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("Programs").join("vulu"));
    }
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))?;
    Some(data.join("vulu"))
}

/// Pencerenin bütün metinlerini tek dile alır. Slint kendi metinlerini sistem diline göre kendisi seçer, Rust metinleri
/// seçmez; ayarlanmazsa pencere iki dilde karışık çıkar. Pencere oluşturulduktan sonra çağrılır.
fn use_window_language(paths: Option<&Paths>) {
    let saved = paths.and_then(|p| vulu_core::settings::Settings::load_or_default(&p.settings()).language);
    crate::apply_language(crate::messages::Lang::window_code(saved.as_deref(), sys_locale::get_locale().as_deref()));
}

fn issue_text(i: &Issue) -> String {
    match i {
        Issue::NotAbsolute => t(Msg::IssueNotAbsolute).into(),
        Issue::NotWritable => t(Msg::IssueNotWritable).into(),
        Issue::NeedsAdmin => t(Msg::IssueNeedsAdmin).into(),
        Issue::LowSpace { .. } => t(Msg::IssueLowSpace).into(),
        Issue::NotEmpty => t(Msg::IssueNotEmpty).into(),
        Issue::Synced(name) => format!("{} ({name})", t(Msg::IssueSynced)),
        Issue::Network => t(Msg::IssueNetwork).into(),
        Issue::NonAscii => t(Msg::IssueNonAscii).into(),
        Issue::Spaces => t(Msg::IssueSpaces).into(),
        Issue::LongPath => t(Msg::IssueLongPath).into(),
    }
}

fn strings(v: &[Issue]) -> ModelRc<SharedString> {
    ModelRc::from(Rc::new(VecModel::from(v.iter().map(|i| SharedString::from(issue_text(i))).collect::<Vec<_>>())))
}

/// Yer denetimi sonucunu pencereye yazar (engelleyiciler Kur'u kapatır).
pub fn apply_report(ui: &SetupWindow, report: &PlaceReport) {
    ui.set_blockers(strings(&report.blockers));
    ui.set_warnings(strings(&report.warnings));
}

/// Kullanıcının yazdığı yol: başındaki `~` ev klasörüne açılır.
fn typed_path(text: &str) -> PathBuf {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from);
    place::expand_tilde(text, home.as_deref())
}

/// Seçilen yeri denetler ve sonucu yazar (boş/göreli yol engelleyicidir).
pub fn refresh(ui: &SetupWindow) {
    apply_report(ui, &place::check(&typed_path(ui.get_path().as_str())));
}

/// Kurulum sürerken pencere kapatma isteği yok sayılır (kopya yarıda kalmasın).
fn close_response(installing: bool) -> slint::CloseRequestResponse {
    if installing { slint::CloseRequestResponse::KeepWindowShown } else { slint::CloseRequestResponse::HideWindow }
}

/// Kurulum iş parçacığının sonucunu yoklar: iş parçacığı sonuç göndermeden öldüyse (çöktü) hata sayılır.
fn poll_install(rx: &std::sync::mpsc::Receiver<Result<PathBuf, String>>) -> Option<Result<PathBuf, String>> {
    match rx.try_recv() {
        Ok(r) => Some(r),
        Err(std::sync::mpsc::TryRecvError::Empty) => None,
        Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(Err(t(Msg::InstallFailed).to_string())),
    }
}

/// Kaldırmada silinecek veri klasörü: yalnız kullanıcı istediyse.
pub fn data_to_delete(delete_data: bool, paths: &Paths) -> Option<PathBuf> {
    delete_data.then(|| paths.data.clone())
}

fn options(desktop: bool, menu: bool) -> InstallOptions {
    InstallOptions { version: vulu_core::VERSION.to_string(), channel: Channel::Stable, desktop, menu, bin_link: false }
}

/// Pencere olmadan, varsayılan seçeneklerle kurar (`--install --quiet`; tek satır kurulum).
pub fn run_quiet_install(exe: &Path) -> anyhow::Result<()> {
    let dir = default_install_dir().ok_or_else(|| anyhow::anyhow!("HOME bulunamadı"))?;
    let report = place::check(&dir);
    if !report.blockers.is_empty() {
        anyhow::bail!("{}: {}", dir.display(), report.blockers.iter().map(issue_text).collect::<Vec<_>>().join(" "));
    }
    let installed = install::install(exe, &dir, &options(true, true), integration().as_ref())?;
    eprintln!("kuruldu: {}", installed.display());
    Ok(())
}

pub fn run_setup(exe: &Path) -> anyhow::Result<()> {
    let ui = SetupWindow::new()?;
    use_window_language(crate::app_paths().as_ref());
    crate::chrome::setup_dialog(&ui);
    if cfg!(windows) {
        ui.global::<Theme>().set_serif("Georgia".into());
    }
    ui.set_version(vulu_core::VERSION.into());
    if let Some(d) = default_install_dir() {
        ui.set_path(d.to_string_lossy().as_ref().into());
    }
    refresh(&ui);

    ui.on_path_edited({
        let w = ui.as_weak();
        move |_| {
            if let Some(ui) = w.upgrade() {
                refresh(&ui);
            }
        }
    });
    ui.on_browse({
        let w = ui.as_weak();
        move || {
            let start = w.upgrade().map(|u| PathBuf::from(u.get_path().as_str()));
            let mut d = rfd::AsyncFileDialog::new().set_title(t(Msg::PickInstallDir));
            if let Some(dir) = start.as_ref().and_then(|p| p.ancestors().find(|a| a.is_dir())) {
                d = d.set_directory(dir);
            }
            let w = w.clone();
            let _ = slint::spawn_local(async move {
                if let Some(f) = d.pick_folder().await
                    && let Some(ui) = w.upgrade()
                {
                    ui.set_path(f.path().to_string_lossy().as_ref().into());
                }
            });
        }
    });
    let installed_exe: Rc<RefCell<Option<PathBuf>>> = Rc::default();
    ui.on_install({
        let w = ui.as_weak();
        let exe = exe.to_path_buf();
        let installed_exe = installed_exe.clone();
        move || {
            let Some(ui) = w.upgrade() else { return };
            if !ui.get_can_install() {
                return;
            }
            // çalışan vulu.exe'nin üstüne yazılamaz (Windows): anlaşılmaz bir "erişim engellendi" yerine söylenir
            if crate::app_paths().is_some_and(|p| single::another_running(&p.data)) {
                ui.set_error(t(Msg::CloseLauncherFirst).into());
                return;
            }
            ui.set_busy(true);
            ui.set_error("".into());
            let dir = typed_path(ui.get_path().as_str());
            let opts = options(ui.get_desktop(), ui.get_menu());
            let launch = ui.get_launch();
            let (exe, w, installed_exe) = (exe.clone(), w.clone(), installed_exe.clone());
            // kopyalama arayüzü dondurmasın
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let r = install::install(&exe, &dir, &opts, integration().as_ref()).map_err(|e| e.to_string());
                let _ = tx.send(r);
            });
            let timer = Rc::new(slint::Timer::default());
            let t2 = timer.clone();
            timer.start(slint::TimerMode::Repeated, std::time::Duration::from_millis(80), move || {
                let Some(r) = poll_install(&rx) else { return };
                t2.stop();
                let Some(ui) = w.upgrade() else { return };
                ui.set_busy(false);
                match r {
                    Ok(installed) => {
                        if launch {
                            launch_installed(&installed);
                            let _ = slint::quit_event_loop();
                        } else {
                            *installed_exe.borrow_mut() = Some(installed);
                            ui.set_done(true);
                        }
                    }
                    Err(e) => ui.set_error(format!("{}: {e}", t(Msg::InstallFailed)).into()),
                }
            });
        }
    });
    ui.on_open_privacy(|| crate::controller::open_url(PRIVACY_URL));
    ui.on_open_app({
        let installed_exe = installed_exe.clone();
        move || {
            if let Some(p) = installed_exe.borrow().as_ref() {
                launch_installed(p);
            }
            let _ = slint::quit_event_loop();
        }
    });
    ui.on_quit(|| {
        let _ = slint::quit_event_loop();
    });
    ui.window().on_close_requested({
        let w = ui.as_weak();
        move || {
            let resp = close_response(w.upgrade().is_some_and(|u| u.get_busy()));
            if matches!(resp, slint::CloseRequestResponse::HideWindow) {
                let _ = slint::quit_event_loop();
            }
            resp
        }
    });
    ui.show()?;
    slint::run_event_loop_until_quit()?;
    Ok(())
}

/// Kurulan vulu'yu ayrı süreç olarak başlatır.
fn launch_installed(exe: &Path) {
    if let Err(e) = std::process::Command::new(exe).current_dir(exe.parent().unwrap_or(Path::new("."))).spawn() {
        tracing::warn!("kurulan vulu açılamadı: {e}");
    }
}

pub fn run_uninstall(exe: &Path, paths: &Paths) -> anyhow::Result<()> {
    let Some(dir) = install::installed_dir(exe) else {
        anyhow::bail!("bu vulu bir kurulumun içinde değil: {}", exe.display());
    };
    let ui = UninstallWindow::new()?;
    use_window_language(Some(paths));
    crate::chrome::setup_dialog(&ui);
    if cfg!(windows) {
        ui.global::<Theme>().set_serif("Georgia".into());
    }
    // vulu açıksa tek kopya kilidi alınamaz; kilit kaldırma boyunca tutulur (arada yeni kopya açılamaz)
    let guard: Rc<RefCell<Option<single::Guard>>> = Rc::default();
    let check = {
        let (w, guard, data) = (ui.as_weak(), guard.clone(), paths.data.clone());
        Rc::new(move || {
            if guard.borrow().is_some() {
                return;
            }
            if let single::Instance::First(g) = single::acquire(&data, &single::Action::Show, |_| {}) {
                *guard.borrow_mut() = Some(g);
            }
            if let Some(ui) = w.upgrade() {
                ui.set_running(guard.borrow().is_none());
            }
        })
    };
    check();
    ui.on_recheck({
        let check = check.clone();
        move || check()
    });
    ui.on_quit(|| {
        let _ = slint::quit_event_loop();
    });
    ui.on_uninstall({
        let w = ui.as_weak();
        let (exe, dir, paths) = (exe.to_path_buf(), dir, paths.clone());
        #[cfg_attr(not(windows), allow(unused_variables))]
        let guard = guard.clone();
        move || {
            let Some(ui) = w.upgrade() else { return };
            if !ui.get_can_uninstall() {
                return;
            }
            let data = data_to_delete(ui.get_delete_data(), &paths);
            ui.set_busy(true);
            match finish_uninstall(&exe, &dir, data.as_deref()) {
                Ok(()) => {
                    ui.set_done(true);
                    // Windows: geçici kopya silmeyi sürdürür; bu süreç kilidi ve exe'yi bırakmak için kısa süre sonra çıkar
                    #[cfg(windows)]
                    {
                        guard.borrow_mut().take();
                        slint::Timer::single_shot(std::time::Duration::from_millis(1500), || {
                            let _ = slint::quit_event_loop();
                        });
                    }
                }
                Err(e) => ui.set_error(format!("{}: {e}", t(Msg::UninstallFailed)).into()),
            }
            ui.set_busy(false);
        }
    });
    ui.window().on_close_requested(|| {
        let _ = slint::quit_event_loop();
        slint::CloseRequestResponse::HideWindow
    });
    ui.show()?;
    // Deneme (yalnız VULU_DEV_AUTO_UNINSTALL ile derlenen yapı): tıklama aracı olmayan ortamda kaldırmayı kendisi yapar;
    // VULU_DEV_UNINSTALL_DATA=1 çalışma zamanında "verilerimi de sil" kutusunu işaretler.
    let auto = option_env!("VULU_DEV_AUTO_UNINSTALL").is_some().then(slint::Timer::default);
    if let Some(t) = &auto {
        let w = ui.as_weak();
        t.start(slint::TimerMode::SingleShot, std::time::Duration::from_millis(1500), move || {
            if let Some(ui) = w.upgrade() {
                ui.set_delete_data(std::env::var_os("VULU_DEV_UNINSTALL_DATA").is_some());
                ui.invoke_uninstall();
            }
        });
    }
    slint::run_event_loop_until_quit()?;
    drop(auto);
    drop(guard);
    Ok(())
}

/// Windows: çalışan exe kendini silemez → geçici kopya bitirir. Diğer sistemlerde doğrudan kaldırılır.
fn finish_uninstall(exe: &Path, dir: &Path, data: Option<&Path>) -> anyhow::Result<()> {
    #[cfg(windows)]
    {
        crate::modes::spawn_finish_uninstall(exe, dir, data.is_some())?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = exe;
        install::uninstall(dir, data, integration().as_ref())?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use i_slint_backend_testing::ElementHandle;
    use slint::Model;

    fn button(ui: &impl ComponentHandle, label: &str) -> ElementHandle {
        ElementHandle::find_by_accessible_label(ui, label)
            .find(|e| e.type_name().as_deref() != Some("Text"))
            .unwrap_or_else(|| panic!("öğe yok: {label}"))
    }

    #[test]
    fn setup_blocks_install_on_blocker() {
        i_slint_backend_testing::init_no_event_loop();
        let ui = SetupWindow::new().unwrap();
        slint::select_bundled_translation("").unwrap(); // etiketler Türkçe; sistem dili İngilizce olabilir
        ui.show().unwrap();
        ui.set_path("/tmp/vulu-deneme".into());
        apply_report(&ui, &PlaceReport::default());
        assert_eq!(button(&ui, "Kur").accessible_enabled(), Some(true));
        // uyarı yalnız bilgi verir
        apply_report(&ui, &PlaceReport { blockers: vec![], warnings: vec![Issue::Spaces] });
        assert_eq!(button(&ui, "Kur").accessible_enabled(), Some(true));
        assert_eq!(ui.get_warnings().row_count(), 1);
        // engelleyici varken Kur kapalı
        apply_report(&ui, &PlaceReport { blockers: vec![Issue::NotEmpty], warnings: vec![] });
        assert!(!ui.get_can_install());
        assert_eq!(button(&ui, "Kur").accessible_enabled(), Some(false));
        assert_eq!(ui.get_blockers().row_count(), 1);
    }

    #[test]
    fn setup_checks_real_place_on_edit() {
        i_slint_backend_testing::init_no_event_loop();
        let ui = SetupWindow::new().unwrap();
        slint::select_bundled_translation("").unwrap(); // etiketler Türkçe; sistem dili İngilizce olabilir
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("baska.txt"), "x").unwrap();
        ui.set_path(dir.path().to_string_lossy().as_ref().into());
        refresh(&ui);
        assert!(ui.get_blockers().row_count() >= 1, "dolu klasör engellenmeli");
        assert!(!ui.get_can_install());
    }

    #[test]
    fn close_ignored_while_installing() {
        assert!(matches!(close_response(true), slint::CloseRequestResponse::KeepWindowShown));
        assert!(matches!(close_response(false), slint::CloseRequestResponse::HideWindow));
    }

    #[test]
    fn install_thread_panic_reports_failure() {
        let (tx, rx) = std::sync::mpsc::channel::<Result<PathBuf, String>>();
        assert!(poll_install(&rx).is_none(), "henüz sonuç yok");
        tx.send(Ok(PathBuf::from("/k/vulu"))).unwrap();
        assert_eq!(poll_install(&rx), Some(Ok(PathBuf::from("/k/vulu"))));
        drop(tx); // iş parçacığı sonuç göndermeden öldü
        assert!(matches!(poll_install(&rx), Some(Err(m)) if m.contains(t(Msg::InstallFailed))));
    }

    #[test]
    fn setup_blocks_empty_and_relative_path() {
        i_slint_backend_testing::init_no_event_loop();
        let ui = SetupWindow::new().unwrap();
        slint::select_bundled_translation("").unwrap(); // etiketler Türkçe; sistem dili İngilizce olabilir
        for bad in ["", "goreli/klasor"] {
            ui.set_path(bad.into());
            refresh(&ui);
            assert!(!ui.get_can_install(), "{bad:?}");
            assert_eq!(ui.get_blockers().row_count(), 1, "{bad:?}");
        }
    }

    #[test]
    fn tilde_is_expanded_for_check() {
        if let Some(h) = std::env::var_os("HOME") {
            assert_eq!(typed_path("~/vulu-deneme"), PathBuf::from(h).join("vulu-deneme"));
        }
    }

    #[test]
    fn uninstall_default_keeps_data() {
        i_slint_backend_testing::init_no_event_loop();
        let ui = UninstallWindow::new().unwrap();
        slint::select_bundled_translation("").unwrap(); // etiketler Türkçe; sistem dili İngilizce olabilir
        assert!(!ui.get_delete_data());
        let paths = Paths::under(Path::new("/k/veri"));
        assert_eq!(data_to_delete(ui.get_delete_data(), &paths), None);
        assert_eq!(data_to_delete(true, &paths), Some(PathBuf::from("/k/veri")));
        ui.show().unwrap();
        assert_eq!(button(&ui, "Kaldır").accessible_enabled(), Some(true));
        ui.set_running(true);
        assert_eq!(button(&ui, "Kaldır").accessible_enabled(), Some(false));
    }

    /// Üst barın düğmeleri iki pencerede de var, pencerenin içinde ve başka denetimin üstüne binmiyor; bastıkça bağa ulaşır.
    #[test]
    fn title_bar_buttons_work_in_both_windows() {
        use crate::DialogBar;
        fn check<T>(ui: &T, width: f32, below: &str)
        where
            T: ComponentHandle,
            for<'a> DialogBar<'a>: slint::Global<'a, T>,
        {
            slint::select_bundled_translation("").unwrap();
            ui.show().unwrap();
            let got = Rc::new(RefCell::new(Vec::new()));
            let bar = ui.global::<DialogBar>();
            let g = got.clone();
            bar.on_minimize(move || g.borrow_mut().push("küçült"));
            let g = got.clone();
            bar.on_maximize(move || g.borrow_mut().push("büyüt"));
            let g = got.clone();
            bar.on_close(move || g.borrow_mut().push("kapat"));
            // "Kapat" adlı ikinci düğme bitti ekranınındır (altta): en üstteki alınır
            let top = |label: &str| {
                ElementHandle::find_by_accessible_label(ui, label)
                    .filter(|e| e.type_name().as_deref() != Some("Text"))
                    .min_by(|a, b| a.absolute_position().y.total_cmp(&b.absolute_position().y))
                    .unwrap_or_else(|| panic!("öğe yok: {label}"))
            };
            for label in ["Simge durumuna küçült", "Büyüt", "Kapat"] {
                let e = top(label);
                let (p, s) = (e.absolute_position(), e.size());
                assert!(p.y >= 0.0 && p.x + s.width <= width, "{label} pencere dışında");
                assert!(p.y + s.height <= top(below).absolute_position().y, "{label} içeriğe biniyor");
                e.invoke_accessible_default_action();
            }
            assert_eq!(*got.borrow(), ["küçült", "büyüt", "kapat"]);
        }
        i_slint_backend_testing::init_no_event_loop();
        check(&SetupWindow::new().unwrap(), 720.0, "Kurulum klasörü");
        check(&UninstallWindow::new().unwrap(), 520.0, "Oyun verilerimi de sil (instance'lar, dünyalar, ayarlar)");
    }

    #[test]
    fn default_dir_follows_xdg_on_linux() {
        if cfg!(unix) {
            assert!(default_install_dir().unwrap().ends_with("vulu"));
        }
    }
}
