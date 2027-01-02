// Release'te ve elle deneme yapısında (`deneme` profili) konsol penceresi açılmasın (Windows).
#![cfg_attr(any(not(debug_assertions), no_console), windows_subsystem = "windows")]

mod art;
mod backdrop;
mod community;
mod dms;
mod radio;
mod runs;
mod scenery;
mod controller;
mod discord;
mod drops;
mod chrome;
mod fx;
mod groups;
mod logging;
mod look;
mod menu_art;
mod messages;
mod modes;
mod notify;
mod light;
mod boxes;
mod pack_info;
mod setup;
mod single;
mod skin;
mod signature;
mod signature_paths;
mod splash;
mod state;
mod taskbar;
mod takeover;
mod tray;
mod ui;

use std::cell::RefCell;
use std::sync::Arc;
use std::time::{Duration, Instant};

use slint::{ComponentHandle, Model};
use vulu_core::Paths;
use vulu_core::ui_state::UiState;

use crate::controller::Cmd;
use crate::state::{Home, Modal, SettingsForm, Update};
use vulu_core::settings::Settings;

slint::include_modules!();

thread_local! {
    /// Arayüz durumu; yalnız olay döngüsü iş parçacığında.
    static HOME: RefCell<Home> = RefCell::new(Home::default());
    /// Çekirdeğin ilk cevabı (açılış penceresinin devri için).
    static READY: std::cell::Cell<Option<Duration>> = const { std::cell::Cell::new(None) };
    /// Tepsi ("Tepside kal" açıkken ilk kapatmada başlar).
    static TRAY: RefCell<Option<tray::TrayHandle>> = const { RefCell::new(None) };
    /// Güncelleme yerine kondu: olay döngüsü bitince yeni sürüm bu eski sürüm bilgisiyle başlatılır.
    /// (eski sürüm, yeni sürüm).
    static RESTART: RefCell<Option<(String, String)>> = const { RefCell::new(None) };
    /// Ana pencere gösterildi ve sağlık işareti bekliyor (temiz çıkışta da işaretlenir).
    static HEALTH_PENDING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Arka plan için görsel önbelleği ve instance klasörü.
    static PATHS: RefCell<Option<(std::path::PathBuf, std::path::PathBuf)>> = const { RefCell::new(None) };
    static DEV_CLOSED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// İkinci kopyadan gelen işi (kısayol) çalışan kopyaya veren işlev.
    static ACTION_SINK: RefCell<Option<ActionSink>> = const { RefCell::new(None) };
    static DEV_DM: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static DEV_MODAL: std::cell::Cell<Option<i32>> =
        std::cell::Cell::new(std::env::var("VULU_DEV_MODAL").ok().and_then(|v| v.parse().ok()));
}

/// İkinci kopyadan gelen işi çalışan kopyaya veren işlev.
type ActionSink = Box<dyn Fn(single::Action)>;

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // Güncelleme uygulayıcısı yeni ikiliyi bununla sınar: sürümü yazıp çıkar; pencere, günlük, kilit ve geri dönüş yok.
    if args.iter().any(|a| a == "--self-test") {
        println!("{}", vulu_core::VERSION);
        return Ok(());
    }
    // Windows kaldırma artığı (yalnız Windows'ta var): pencere yok, klasörü siler
    #[cfg(windows)]
    if let Some(f) = modes::parse_finish_uninstall(&args) {
        let paths = app_paths().ok_or_else(|| anyhow::anyhow!("HOME bulunamadı"))?;
        return modes::run_finish_uninstall(&f, &paths);
    }
    let exe = std::env::current_exe()?;
    match modes::decide(&args, &exe) {
        modes::Mode::Run { updated_from, rolled_back } => {
            // Her şeyden önce (pencere ve tek kopya kilidinden önce): önceki güncelleme sağlıksız kaldıysa eski
            // sürüm yerine konur ve o başlatılır. Kurulu olmayan exe'ye dokunulmaz.
            // günlük en başta açılır: geri dönüş hataları da yazılsın
            if let Some(p) = app_paths() {
                logging::init(&p.logs());
            }
            let installed = vulu_update::install::installed_dir(&exe).is_some();
            let mut pending_health = false;
            // İstisna: başka kopya çalışıyorsa (sağlık süresinde ikinci çift tık) geri dönüş yapılmaz; ikinci
            // kopya aşağıda "göster" deyip çıkar.
            let other_running = app_paths().is_some_and(|p| single::another_running(&p.data));
            if installed && !other_running {
                let state = vulu_update::swap::on_start(&exe, vulu_core::VERSION);
                // Deneme (yalnız VULU_DEV_CRASH_BUILD ile derlenen yapı): geri dönüş yolunu sınamak için açılır açılmaz çöker.
                // Geri dönülen önceki sürüm bu yapı değildir; ortamı miras alsa bile etkilenmez (derleme zamanı bayrağı).
                if option_env!("VULU_DEV_CRASH_BUILD").is_some() && !matches!(state, vulu_update::swap::StartState::RolledBack { .. }) {
                    anyhow::bail!("VULU_DEV_CRASH_BUILD: açılışta çökme denemesi");
                }
                match state {
                    vulu_update::swap::StartState::RolledBack { from } => {
                        return restart_with(&exe, "--rolled-back", &from).map_err(|e| {
                            tracing::error!("eski sürüm yeniden başlatılamadı: {e}");
                            e.into()
                        });
                    }
                    vulu_update::swap::StartState::PendingHealth => pending_health = true,
                    vulu_update::swap::StartState::Normal => {}
                }
            }
            run_launcher(Launch { exe: installed.then_some(exe), pending_health, updated_from, rolled_back })
        }
        // kurulmadan çalışır: geliştirme ve deneme (güncelleme denetimi yok)
        modes::Mode::Portable => run_launcher(Launch::default()),
        modes::Mode::SelfTest => {
            println!("{}", vulu_core::VERSION);
            Ok(())
        }
        modes::Mode::Install { quiet: true } => setup::run_quiet_install(&exe),
        modes::Mode::Install { quiet: false } => setup::run_setup(&exe),
        modes::Mode::Uninstall => {
            let paths = app_paths().ok_or_else(|| anyhow::anyhow!("HOME bulunamadı"))?;
            setup::run_uninstall(&exe, &paths)
        }
    }
}

/// Launcher'ın nasıl açıldığı. `exe` yalnız kurulu çalışmada dolu: güncelleme denetimi ve sağlık işareti ona bağlı.
#[derive(Default)]
struct Launch {
    exe: Option<std::path::PathBuf>,
    /// Yeni sürümün ilk açılışı: ana pencere gösterilip birkaç sn ayakta kalınca `mark_healthy`.
    pending_health: bool,
    updated_from: Option<String>,
    rolled_back: Option<String>,
}

/// Güncelleme yerine kondu ve oyun/paket işi yoksa olay döngüsünden çıkılır (yeniden başlatma döngü bitince).
fn quit_if_restart_due() {
    let due = RESTART.with(|r| r.borrow().is_some()) && !HOME.with(|h| h.borrow().busy_for_update());
    if due {
        let _ = slint::quit_event_loop();
    }
}

/// Ana pencere (yeniden) göründü.
fn window_shown(ui: &MainWindow) {
    chrome::round_corners(ui.window());
    taskbar::forget();
    HOME.with(|h| ui::sync_fx(ui, &h.borrow()));
}

/// Ayarlıysa oyun penceresi açılınca launcher küçülür, oyun kapanınca geri gelir.
fn minimize_for_game(ui: &MainWindow, folder: &str, e: &vulu_play::Event) {
    thread_local!(static MINIMIZED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
    match e {
        vulu_play::Event::Started if HOME.with(|h| h.borrow().settings.minimize) => {
            // tepsideyse ya da kullanıcı zaten küçülttüyse dokunulmaz
            if ui.window().is_visible() && !ui.window().is_minimized() {
                ui.window().set_minimized(true);
                MINIMIZED.set(true);
            }
        }
        // başka oyun sürüyorsa launcher onun üstüne çıkmaz; son oyun kapanınca gelir
        vulu_play::Event::Exited(_) if !HOME.with(|h| h.borrow().in_game_besides(folder)) && MINIMIZED.take() => {
            ui.window().set_minimized(false);
            window_shown(ui);
        }
        _ => {}
    }
}

/// Bildirime tıklandı: pencere öne gelir, mesajsa o kişiyle sohbet, istekse arkadaşlar açılır.
fn open_from_note(w: slint::Weak<MainWindow>, tx: Option<tokio::sync::mpsc::UnboundedSender<Cmd>>, n: notify::Note) {
    let _ = w.upgrade_in_event_loop(move |ui| {
        discord::send(discord::DMsg::Hidden(false));
        let _ = ui.show();
        ui.window().set_minimized(false);
        window_shown(&ui);
        chrome::focus(ui.window());
        HOME.with(|h| {
            let cmds = {
                let mut h = h.borrow_mut();
                let first = h.on_note(&n);
                [first, h.dm_sync()]
            };
            for c in cmds.into_iter().flatten() {
                if let Some(tx) = &tx {
                    let _ = tx.send(c);
                }
            }
            ui::render(&ui, &h.borrow());
        });
    });
}

/// Ana pencere göründükten sonra sağlık işaretine kadar beklenecek süre (en çok 20 sn).
const HEALTH_AFTER_SHOW: Duration = Duration::from_secs(10);

/// exe'yi `<bayrak> <değer>` ile yeniden başlatır (güncelleme sonrası ve geri dönüşte); bu süreç hemen çıkmalı.
fn restart_with(exe: &std::path::Path, flag: &str, value: &str) -> std::io::Result<()> {
    std::process::Command::new(exe).arg(flag).arg(value).spawn()?;
    Ok(())
}

/// Uygulamanın veri kökü: geliştirme yapısı (debug ya da `target/` içinden) geliştirme kökünü, kurulu yapı yayın kökünü
/// kullanır (`VULU_DATA_ROOT` ikisini de geçer).
pub fn app_paths() -> Option<Paths> {
    let dev = cfg!(debug_assertions) || std::env::current_exe().is_ok_and(|e| modes::in_cargo_target(&e));
    Paths::app(dev)
}

/// Slint'in winit arka ucunu, ilk pencereden önce, efekt penceresinin işleyicisiyle kurar (tasarım §3).
/// Çizici seçilmez: varsayılan yazılım çizicisi, `gpu` özelliğinde femtovg (ve `SLINT_BACKEND` ile verilen) aynen kalır.
fn select_backend() {
    let selector = slint::BackendSelector::new().backend_name("winit".into());
    #[cfg(any(windows, target_os = "linux"))]
    let selector = selector.with_winit_custom_application_handler(fx::overlay::Handler::default());
    if let Err(e) = selector.select() {
        // efekt penceresi olmadan sürer (efekt hiç başlamaz, sade geçiş)
        tracing::warn!("Slint arka ucu kurulamadı: {e}");
    }
}

fn run_launcher(launch: Launch) -> anyhow::Result<()> {
    let started = Instant::now();
    let paths = app_paths().ok_or_else(|| anyhow::anyhow!("HOME bulunamadı"))?;
    logging::init(&paths.logs());
    tracing::info!("vulu {} başlıyor", vulu_core::VERSION);

    let Launch { exe: install_exe, pending_health, updated_from, rolled_back } = launch;
    // Tek kopya: ikinci kopya çalışana "göster" der ve çıkar
    let shown = Arc::new(std::sync::Mutex::new(None::<slint::Weak<MainWindow>>));
    let s2 = shown.clone();
    let first_action = single::Action::from_args(&std::env::args().skip(1).collect::<Vec<_>>());
    let guard = match single::acquire(&paths.data, &first_action, move |a| {
        if let Some(w) = s2.lock().unwrap().clone() {
            discord::send(discord::DMsg::Hidden(false));
            let _ = w.upgrade_in_event_loop(move |ui| {
                let _ = ui.show();
                window_shown(&ui);
                ui.window().request_redraw();
                // kısayoldan gelen iş: çalışan kopyada yapılır
                ACTION_SINK.with(|s| {
                    if let Some(f) = s.borrow().as_ref() {
                        f(a);
                    }
                });
            });
        }
    }) {
        single::Instance::First(g) => g,
        single::Instance::Second => {
            tracing::info!("zaten açık: çalışan kopyaya haber verildi");
            return Ok(());
        }
    };
    // Tek kopya kilidi alındıktan sonra, ayar ve paketler okunmadan önce: eski launcher'ın verisi devralınır.
    // Geliştirme yapısı (geliştirme kökü) eski veriye dokunmaz.
    let takeover = takeover::run(&paths);

    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;

    select_backend();
    let ui = MainWindow::new()?;
    *shown.lock().unwrap() = Some(ui.as_weak());
    ui.set_version(vulu_core::VERSION.into());
    if cfg!(windows) {
        ui.global::<Theme>().set_mono("Consolas".into());
    }
    PATHS.with(|p| *p.borrow_mut() = Some((art::dir(&paths.data), paths.instances())));
    HOME.with(|h| {
        let st = UiState::load(&paths.ui_state());
        let mut h = h.borrow_mut();
        h.saved = st.selected;
        h.groups = st.groups;
        h.pending_action = Some(first_action.clone());
        if let Some(n) = takeover.clone() {
            h.notice = Some(n);
        }
        h.seen_announcement = st.seen_announcement;
        h.boxes.kinds = boxes::parse(st.home_boxes.as_deref());
        h.radio.genre = st.radio_genre.clone().unwrap_or_default();
        h.radio.saved_station = st.radio_station.clone();
        h.radio.favorites = st.radio_favorites.clone();
        h.radio.volume = Settings::load_or_default(&paths.settings()).music_volume();
        h.settings = SettingsForm::from_settings(&Settings::load_or_default(&paths.settings()));
        light::set(h.settings.quantum);
        h.ask_theme = !h.settings.theme_chosen;
        apply_language(&h.settings.language);
        discord::start(h.settings.discord);
        if let Some(v) = &updated_from {
            tracing::info!("güncellendi: önceki sürüm {v}");
            h.apply(Update::Updated(vulu_core::VERSION.into()));
        }
        if let Some(v) = &rolled_back {
            tracing::warn!("sağlıksız sürümden geri dönüldü: {v}");
            h.apply(Update::RolledBack(v.clone()));
        }
    });

    // Geliştirme: VULU_DEV_AUTOPLAY=1 → liste gelince bir kez Oyna (tıklama aracı olmadan uçtan uca deneme)
    let autoplay = Arc::new(std::sync::atomic::AtomicBool::new(std::env::var_os("VULU_DEV_AUTOPLAY").is_some()));
    let tx_cell: Arc<std::sync::OnceLock<tokio::sync::mpsc::UnboundedSender<Cmd>>> = Arc::default();
    let weak = ui.as_weak();
    let tx_for_sink = tx_cell.clone();
    let sink: controller::Sink = Arc::new(move |u: Update| {
        let w = weak.clone();
        let autoplay = autoplay.clone();
        let tx = tx_for_sink.clone();
        // oyun satırları yalnız konsol açıkken ekrana yansır (saniyede yüzlerce gelebilir)
        let quiet = matches!(&u, Update::Play(_, vulu_play::Event::GameLine(_)));
        let _ = slint::invoke_from_event_loop(move || {
            if let Update::UpdateApplied { old, new } = &u {
                RESTART.with(|r| *r.borrow_mut() = Some((old.clone(), new.clone())));
                // oyun ya da paket işi sürüyorsa çıkış bitene kadar bekler (aşağıdaki denetim)
                quit_if_restart_due();
                return;
            }
            if let Update::Icons(list) = u {
                if art::set_icons(list)
                    && let Some(ui) = w.upgrade()
                {
                    HOME.with(|h| ui::render(&ui, &h.borrow()));
                }
                return;
            }
            if let Update::Art { folder, paths } = u {
                if art::set(&folder, paths)
                    && let Some(ui) = w.upgrade()
                {
                    HOME.with(|h| ui::render(&ui, &h.borrow()));
                }
                return;
            }
            READY.with(|r| {
                if r.get().is_none() {
                    r.set(Some(started.elapsed()));
                }
            });
            if let (Update::Play(folder, e), Some(ui)) = (&u, w.upgrade()) {
                minimize_for_game(&ui, folder, e);
            }
            HOME.with(|h| {
                let offered = matches!(&u, Update::UpdateAvailable { .. });
                h.borrow_mut().apply(u);
                quit_if_restart_due();
                // Deneme (yalnız VULU_DEV_AUTO_UPDATE ile derlenen yapı): sunulan güncellemeyi, katman görülebilsin diye
                // birkaç sn sonra kendisi uygular (tıklama aracı olmayan ortamda uçtan uca deneme).
                if offered && option_env!("VULU_DEV_AUTO_UPDATE").is_some() {
                    let (w2, tx2) = (w.clone(), tx.clone());
                    slint::Timer::single_shot(Duration::from_secs(4), move || {
                        let cmd = HOME.with(|h| h.borrow_mut().on_apply_update());
                        if let (Some(c), Some(tx)) = (cmd, tx2.get()) {
                            let _ = tx.send(c);
                        }
                        if let Some(ui) = w2.upgrade() {
                            HOME.with(|h| ui::render(&ui, &h.borrow()));
                        }
                    });
                }
                // bekleyen güncelleme: oyun ya da kurulum bitti
                let deferred = h.borrow_mut().take_followup();
                if let (Some(c), Some(tx)) = (deferred, tx.get()) {
                    let _ = tx.send(c);
                }
                // mesajlar: açık sohbet ve anahtar durumu işçiye bildirilir
                let dm = h.borrow_mut().dm_sync();
                if let (Some(c), Some(tx)) = (dm, tx.get()) {
                    let _ = tx.send(c);
                }
                // ana ekrandaki kutuların verisi eskidiyse yenisi istenir
                if let Some(tx) = tx.get() {
                    h.borrow_mut().boxes_sync().into_iter().for_each(|c| drop(tx.send(c)));
                }
                // launcher önde değilken: Windows bildirimi (birden çoksa sonuncusu)
                let note = std::mem::take(&mut h.borrow_mut().notes).pop();
                if let Some(n) = note
                    && h.borrow().settings.notify
                    && !notify::in_front()
                {
                    let (w2, tx2) = (w.clone(), tx.clone());
                    notify::show(n, Box::new(move |n| open_from_note(w2.clone(), tx2.get().cloned(), n)));
                }
                // kısayoldan gelen iş: giriş yapılıp liste gelince
                let action = h.borrow_mut().take_action();
                if let (Some(c), Some(tx)) = (action, tx.get()) {
                    let _ = tx.send(c);
                }
                // Geliştirme: VULU_DEV_MODAL=<n> → liste gelince o katmanı aç (görsel denetim)
                if !h.borrow().instances.is_empty()
                    && let Some(m) = DEV_MODAL.with(|d| d.take())
                    && let Some(ui) = w.upgrade()
                {
                    ui.invoke_open_modal(m);
                }
                // Geliştirme: VULU_DEV_DM=<1 sohbet|2 not ve rozet|3 şifre|4 arkadaşlar> → örnek mesaj görünümü (görsel denetim)
                if cfg!(debug_assertions)
                    && !h.borrow().instances.is_empty()
                    && let Some(k) = std::env::var("VULU_DEV_DM").ok().and_then(|v| v.parse().ok())
                    && !DEV_DM.with(|c| c.replace(true))
                {
                    dms::dev_demo(&mut h.borrow_mut(), k);
                }
                // Geliştirme: VULU_DEV_CLOSE=1 → liste gelince bir kez kapatma isteği (tepsi denemesi)
                // (VULU_DEV_CLOSE_EMPTY=1: paketsiz kurulumda da; güncelleme denemesinde çıkış yolunu sınamak için)
                if (!h.borrow().instances.is_empty() || std::env::var_os("VULU_DEV_CLOSE_EMPTY").is_some())
                    && std::env::var_os("VULU_DEV_CLOSE").is_some()
                    && !DEV_CLOSED.with(|c| c.replace(true))
                {
                    // VULU_DEV_CLOSE=<sn>: o kadar sonra (ör. oyun açıkken kapatma denemesi)
                    let secs = std::env::var("VULU_DEV_CLOSE").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
                    let w2 = w.clone();
                    slint::Timer::single_shot(Duration::from_secs(secs), move || {
                        if let Some(ui) = w2.upgrade() {
                            ui.window().dispatch_event(slint::platform::WindowEvent::CloseRequested);
                        }
                    });
                }
                if !h.borrow().instances.is_empty() && autoplay.swap(false, std::sync::atomic::Ordering::SeqCst) {
                    let cmd = h.borrow_mut().on_play();
                    if let (Some(c), Some(tx)) = (cmd, tx.get()) {
                        let _ = tx.send(c);
                    }
                }
                if quiet && h.borrow().modal != Modal::Console {
                    return;
                }
                if let Some(ui) = w.upgrade() {
                    ui.set_login_busy(false);
                    ui::render(&ui, &h.borrow());
                    if std::mem::take(&mut h.borrow_mut().celebrate) {
                        ui.set_celebrate(true);
                        let w2 = w.clone();
                        slint::Timer::single_shot(Duration::from_millis(1400), move || {
                            if let Some(ui) = w2.upgrade() {
                                ui.set_celebrate(false);
                            }
                        });
                    }
                }
            });
        });
    });
    let updater = install_exe.as_ref().map(|e| controller::Updater::for_exe(e.clone(), vulu_core::VERSION));
    let (tx, shutdown) = controller::spawn(&rt, paths.clone(), sink, updater)?;
    let _ = tx_cell.set(tx.clone());

    // Arayüz düğmeleri: durum burada değişir, gerekirse denetleyiciye komut gider
    let act = {
        let weak = ui.as_weak();
        let tx = tx.clone();
        move |f: &dyn Fn(&mut Home) -> Option<Cmd>| {
            HOME.with(|h| {
                let cmd = f(&mut h.borrow_mut());
                if let Some(c) = cmd {
                    let _ = tx.send(c);
                }
                if let Some(c) = h.borrow_mut().dm_sync() {
                    let _ = tx.send(c);
                }
                h.borrow_mut().boxes_sync().into_iter().for_each(|c| drop(tx.send(c)));
                if let Some(ui) = weak.upgrade() {
                    ui::render(&ui, &h.borrow());
                }
            });
        }
    };
    {
        let tx = tx.clone();
        let weak = ui.as_weak();
        ui.on_login(move |u, p| {
            if let Some(ui) = weak.upgrade() {
                ui.set_login_busy(true);
            }
            let _ = tx.send(Cmd::Login { user: u.trim().to_string(), pass: p.to_string() });
        });
    }
    {
        let w = ui.as_weak();
        ui.global::<Keyboard>().on_fallback(move |key, repeat| w.upgrade().is_some_and(|ui| ui.invoke_key_fallback(key, repeat)));
    }
    ui.on_register(|| controller::open_url("https://vuluvulu.com.tr/kayit"));
    {
        let act = act.clone();
        ui.on_files_dropped(move || {
            let files = drops::take();
            act(&|h| h.on_drop_open(&files));
            act(&|h| h.on_drop(&files));
        });
    }
    {
        let act = act.clone();
        ui.on_play(move || act(&|h| h.on_play()));
    }
    {
        let act = act.clone();
        let weak = ui.as_weak();
        let a = act.clone();
        ui.on_reorder(move |from, to| a(&|h| h.on_reorder(from.max(0) as usize, to)));
        ui::wire_packs(&ui);
        let a = act.clone();
        ui.on_pack_filter_edited(move |q| {
            a(&|h| {
                h.pack_filter = q.to_string();
                None
            })
        });
        let (a, w) = (act.clone(), ui.as_weak());
        ui.on_pack_filter_done(move |pick| {
            let found = std::cell::Cell::new(None);
            a(&|h| {
                found.set(h.on_pack_filter_done(pick));
                None
            });
            if let (Some(i), Some(ui)) = (found.get(), w.upgrade()) {
                ui.invoke_select(i as i32);
            }
        });
        let w = ui.as_weak();
        ui.on_step_pack(move |by| {
            let next = HOME.with(|h| h.borrow().pack_beside(by));
            if let (Some(i), Some(ui)) = (next, w.upgrade()) {
                ui.invoke_select(i as i32);
            }
        });
        ui.on_select(move |i| {
            let i = i.max(0) as usize;
            // efekt kararı için seçimden önceki durum
            let pick = HOME.with(|h| {
                let h = h.borrow();
                let next = h.instances.get(i);
                fx::trigger::Pick {
                    prev: h.current().map(|c| c.folder.clone()),
                    next: next.map(|c| c.folder.clone()),
                    next_shared: next.is_some_and(|c| c.shared_pack),
                    setting_on: h.settings.pack_fx,
                }
            });
            let apply = || {
                act(&|h| {
                    h.select(i);
                    h.current().map(|c| Cmd::Select(c.folder.clone()))
                })
            };
            match weak.upgrade() {
                Some(ui) => fx::trigger::on_select(&ui, pick, apply),
                None => apply(),
            }
        });
    }
    // fare bir vulu paketinin ya da temanın üstünde durunca efekt hazırlanır
    ui.on_hint_pack(|i| {
        let wanted = HOME.with(|h| {
            let h = h.borrow();
            let next = h.instances.get(i.max(0) as usize);
            next.is_some_and(|n| n.shared_pack && h.current().is_none_or(|c| c.folder != n.folder))
        });
        if wanted {
            fx::trigger::hint_pack();
        }
    });
    ui.on_hint_theme(fx::trigger::hint_theme);
    // ana ekrandaki kutular
    {
        let quick = |a: &dyn Fn(&dyn Fn(&mut Home) -> Option<Cmd>), f: &dyn Fn(&mut Home)| {
            a(&|h| {
                f(h);
                None
            })
        };
        let a = act.clone();
        ui.on_boxes_edit(move |on| quick(&a, &|h| h.on_boxes_edit(on)));
        let a = act.clone();
        ui.on_boxes_pick(move |on| quick(&a, &|h| h.boxes.pick = on));
        let a = act.clone();
        ui.on_boxes_search(move || quick(&a, &|h| h.on_box_search()));
        let a = act.clone();
        ui.on_boxes_filter(move |q| quick(&a, &|h| h.boxes.filter = q.to_string()));
        let a = act.clone();
        ui.on_box_toggle(move |i| a(&|h| h.on_box_toggle(i.max(0) as usize)));
        let a = act.clone();
        ui.on_box_open(move |i| a(&|h| h.on_box_open(i.max(0) as usize)));
        let a = act.clone();
        ui.on_box_drop(move || a(&|h| h.on_box_drop()));
        // sürüklerken ve pencere boyutu değişince yalnız kutular yeniden dizilir
        let place = {
            let w = ui.as_weak();
            move |f: &dyn Fn(&mut Home, f32)| {
                let Some(ui) = w.upgrade() else { return };
                let room = ui.get_boxes_room();
                HOME.with(|h| {
                    // boyut iletisi bir çizimin içinden de gelebilir
                    if let Ok(mut h) = h.try_borrow_mut() {
                        f(&mut h, room);
                        ui::sync_boxes(&ui, &h, room);
                    }
                });
            }
        };
        let p = place.clone();
        ui.on_box_grab(move |y| p(&|h, room| h.on_box_grab(y, room)));
        let p = place.clone();
        ui.on_box_drag(move |y| p(&|h, room| h.on_box_drag(y, room)));
        ui.on_boxes_resized(move || place(&|_, _| {}));
    }
    // paketin sağ tık menüsü
    {
        let (a, b, w) = (act.clone(), act.clone(), ui.as_weak());
        ui.on_pack_menu(move |i| {
            a(&|h| {
                h.on_pack_menu(i.max(0) as usize);
                None
            })
        });
        ui.on_pack_menu_action(move |k| match k {
            0 => {
                let chosen = std::cell::Cell::new(false);
                b(&|h| h.on_menu_select().inspect(|_| chosen.set(true)));
                if chosen.get() {
                    b(&|h| h.on_play());
                }
            }
            1 => b(&|h| h.menu_pack().map(Cmd::OpenFolder)),
            2 => b(&|h| h.on_menu_copy()),
            3 => b(&|h| h.on_menu_delete()),
            4 => {
                let name = w.upgrade().map(|ui| ui.get_group_name()).unwrap_or_default();
                b(&|h| h.on_menu_new_group(&name));
            }
            5 => b(&|h| h.on_menu_group(None)),
            _ => b(&|h| h.on_menu_group(usize::try_from(k - 10).ok())),
        });
        let a = act.clone();
        ui.on_group_toggle(move |g| a(&|h| h.on_group_toggle(g.max(0) as usize)));
        let (a, w) = (act.clone(), ui.as_weak());
        ui.on_group_action(move |g, k| {
            let (g, name) = (g.max(0) as usize, w.upgrade().map(|ui| ui.get_group_name()).unwrap_or_default());
            a(&|h| if k == 0 { h.on_group_rename(g, &name) } else { h.on_group_remove(g) });
        });
    }
    // özel üst bar, büyütme, tam ekran, kenardan boyutlandırma ve son boyut (kapatma tepsi kuralından geçer)
    chrome::setup(&ui, paths.data.join("pencere.json"));
    {
        let w = ui.as_weak();
        ui.on_win_resized(move || {
            if let Some(ui) = w.upgrade() {
                chrome::resized(&ui);
                HOME.with(|h| {
                    // boyut iletisi bir çizimin içinden de gelebilir
                    if let Ok(h) = h.try_borrow() {
                        ui::sync_backdrop(&ui, &h);
                    }
                });
            }
        });
    }
    {
        let act = act.clone();
        ui.on_install(move |id| act(&|h| h.on_install(&id)));
    }
    {
        let act = act.clone();
        ui.on_cancel_job(move || act(&|h| h.on_cancel_job()));
    }
    {
        let act = act.clone();
        ui.on_cancel_install(move || act(&|h| h.on_cancel_install()));
    }
    {
        let act = act.clone();
        ui.on_cancel_play(move || act(&|h| h.on_cancel_play()));
    }
    {
        let act = act.clone();
        ui.on_dismiss_install_error(move || {
            act(&|h| {
                h.on_dismiss_install_error();
                None
            })
        });
    }
    {
        let act = act.clone();
        ui.on_update_choice(move |u| act(&|h| h.on_update_choice(u)));
    }
    {
        let act = act.clone();
        ui.on_delete_instance(move || act(&|h| h.on_delete()));
    }
    {
        let act = act.clone();
        ui.on_select_world(move |i| {
            act(&|h| {
                h.on_select_world(i.max(0) as usize);
                None
            })
        });
    }
    {
        let act = act.clone();
        ui.on_backup_world(move |w| act(&|h| h.on_backup(&w)));
    }
    {
        let act = act.clone();
        ui.on_play_world(move || act(&|h| h.on_play_world()));
    }
    {
        let act = act.clone();
        ui.on_restore_backup(move |f| act(&|h| h.on_restore(&f)));
    }
    {
        let act = act.clone();
        ui.on_delete_backup(move |f| act(&|h| h.on_delete_backup(&f)));
    }
    {
        let act = act.clone();
        ui.on_cancel_backup_confirm(move || {
            act(&|h| {
                h.on_cancel_confirm();
                None
            })
        });
    }
    {
        let act = act.clone();
        ui.on_open_backups_folder(move || act(&|h| h.on_open_backups_folder()));
    }
    {
        let act = act.clone();
        ui.on_verify_instance(move || act(&|h| h.on_verify()));
    }
    {
        let act = act.clone();
        ui.on_care_install(move |i| act(&|h| h.on_care_install(i.max(0) as usize)));
    }
    {
        let act = act.clone();
        ui.on_care_mod_off(move |i| act(&|h| h.on_care_mod_off(i.max(0) as usize)));
    }
    {
        let act = act.clone();
        ui.on_care_primary_clicked(move || act(&|h| h.on_care_primary()));
    }
    {
        let act = act.clone();
        ui.on_recheck_manual(move || act(&|h| h.on_recheck()));
    }
    {
        let act = act.clone();
        ui.on_manual_next(move || act(&|h| h.on_manual_next()));
    }
    {
        let act = act.clone();
        ui.on_copy_instance({
            let act = act.clone();
            move || act(&|h| h.on_copy())
        });
        ui.on_open_folder(move || act(&|h| h.current().map(|c| Cmd::OpenFolder(c.folder.clone()))));
    }
    {
        let (a, b) = (act.clone(), act.clone());
        ui.on_pick_look(move |k| a(&|h| h.on_look(k.max(0) as usize, true)));
        ui.on_clear_look(move |k| b(&|h| h.on_look(k.max(0) as usize, false)));
    }
    {
        // paketin oyun ayarları
        let a = act.clone();
        ui.on_pack_java(move |own| {
            a(&|h| {
                if own {
                    h.current().map(|c| Cmd::PickPackJava(c.folder.clone()))
                } else {
                    h.on_pack_game(|g| g.java_path = None)
                }
            })
        });
        let a = act.clone();
        ui.on_pack_jvm(move |s| a(&|h| h.on_pack_game(|g| g.jvm_args = Some(s.trim().to_string()).filter(|s| !s.is_empty()))));
        let a = act.clone();
        ui.on_pack_size(move |w, hh| {
            let n = |s: &str| s.trim().parse().unwrap_or(0);
            a(&|h| h.on_pack_game(|g| (g.width, g.height) = (n(&w), n(&hh))))
        });
        let a = act.clone();
        ui.on_pack_fullscreen(move |k| a(&|h| h.on_pack_game(|g| g.fullscreen = [None, Some(true), Some(false)][k.clamp(0, 2) as usize])));
    }
    {
        let (a, b) = (act.clone(), act.clone());
        ui.on_edit_open(move || {
            a(&|h| {
                h.on_edit_open();
                None
            })
        });
        ui.on_edit_cancel(move || {
            b(&|h| {
                h.on_edit_cancel();
                None
            })
        });
    }
    {
        let act = act.clone();
        ui.on_set_ram(move |gb| act(&|h| h.current().map(|c| Cmd::SetRam { folder: c.folder.clone(), gb: gb.max(0) as u32 })));
    }
    {
        let tx = tx.clone();
        ui.on_open_url(move |u| {
            let _ = tx.send(Cmd::OpenUrl(u.to_string()));
        });
    }
    // CurseForge
    {
        let act = act.clone();
        ui.on_cf_open(move || act(&|h| h.on_cf_open()));
    }
    {
        let act = act.clone();
        ui.on_cf_search(move |q, m| act(&|h| h.on_cf_search(&q, &m)));
    }
    {
        let act = act.clone();
        ui.on_cf_set_loader(move |i| act(&|h| h.on_cf_set_loader(i.max(0) as usize)));
    }
    {
        let act = act.clone();
        ui.on_cf_set_sort(move |i| act(&|h| h.on_cf_set_sort(i.max(0) as usize)));
    }
    {
        let act = act.clone();
        ui.on_cf_page(move |d| act(&|h| h.on_cf_page(d)));
    }
    {
        let act = act.clone();
        ui.on_cf_details(move |i| act(&|h| h.on_cf_details(i.max(0) as usize)));
    }
    {
        let act = act.clone();
        ui.on_cf_back(move || {
            act(&|h| {
                h.on_cf_back();
                None
            })
        });
    }
    {
        let act = act.clone();
        ui.on_cf_select_file(move |i| {
            act(&|h| {
                h.on_cf_select_file(i.max(0) as usize);
                None
            })
        });
    }
    {
        let act = act.clone();
        ui.on_cf_install(move || act(&|h| h.on_cf_install()));
    }
    {
        let act = act.clone();
        ui.on_cf_import_zip(move || act(&|h| h.on_cf_import_zip(None)));
    }
    {
        let act = act.clone();
        ui.on_cf_switch(move |i| act(&|h| h.on_cf_switch(i.max(0) as usize)));
    }
    // Kendi instance'ım
    {
        let act = act.clone();
        ui.on_create_open(move || act(&|h| h.on_create_open()));
    }
    {
        let act = act.clone();
        ui.on_create_pick_kind(move |i| act(&|h| h.on_create_kind(i.max(0) as usize)));
    }
    {
        let act = act.clone();
        ui.on_create_pick_mc(move |i| act(&|h| h.on_create_mc(i.max(0) as usize)));
    }
    {
        let act = act.clone();
        ui.on_create_pick_loader(move |i| act(&|h| h.on_create_loader(i.max(0) as usize)));
    }
    {
        let act = act.clone();
        ui.on_create_pick_lv(move |i| {
            act(&|h| {
                h.on_create_lv(i.max(0) as usize);
                None
            })
        });
    }
    {
        let act = act.clone();
        ui.on_create_submit(move |n| act(&|h| h.on_create_submit(&n)));
    }
    // İçerik
    {
        let act = act.clone();
        ui.on_content_tab(move |i| {
            act(&|h| {
                h.on_content_tab(i.max(0) as usize);
                None
            })
        });
    }
    {
        // arama ve çoklu seçim
        let a = act.clone();
        ui.on_content_search(move |q| {
            a(&|h| {
                h.on_content_filter(&q);
                None
            })
        });
        let a = act.clone();
        ui.on_content_pick_mode(move |on| {
            a(&|h| {
                h.on_content_pick_mode(on);
                None
            })
        });
        let a = act.clone();
        ui.on_content_pick(move |i| {
            a(&|h| {
                h.on_content_pick(i.max(0) as usize);
                None
            })
        });
        let a = act.clone();
        ui.on_content_pick_all(move || {
            a(&|h| {
                h.on_content_pick_all();
                None
            })
        });
        let a = act.clone();
        let b = a.clone();
        ui.on_content_picked_remove(move || b(&|h| h.on_content_picked_remove()));
        let b = a.clone();
        ui.on_content_only(move |i| {
            b(&|h| {
                h.on_content_only(match i {
                    1 => state::Only::Updates,
                    2 => state::Only::Off,
                    _ => state::Only::Group((i - 3).max(0) as usize),
                });
                None
            })
        });
        let b = act.clone();
        ui.on_content_picked_group(move |name| b(&|h| h.on_content_picked_group(Some(name.as_str()).filter(|n| !n.is_empty()))));
        ui.on_content_picked_enable(move |on| a(&|h| h.on_content_picked_enable(on)));
    }
    {
        let act = act.clone();
        ui.on_content_toggle(move |i| act(&|h| h.on_content_toggle(i.max(0) as usize)));
    }
    {
        let act = act.clone();
        let b = act.clone();
        ui.on_content_hold(move |i| b(&|h| h.on_content_hold(i.max(0) as usize)));
        ui.on_content_check_updates(move || act(&|h| h.on_content_check()));
    }
    {
        let act = act.clone();
        ui.on_content_update(move |i| act(&|h| h.on_content_update(i.max(0) as usize)));
    }
    {
        let act = act.clone();
        ui.on_content_update_all(move || act(&|h| h.on_content_update_all()));
    }
    {
        let act = act.clone();
        ui.on_content_rollback(move |i| act(&|h| h.on_content_rollback(i.max(0) as usize)));
    }
    {
        let act = act.clone();
        ui.on_content_remove(move |i| act(&|h| h.on_content_remove(i.max(0) as usize)));
    }
    {
        let act = act.clone();
        ui.on_content_cancel_confirm(move || {
            act(&|h| {
                h.on_content_cancel_confirm();
                None
            })
        });
    }
    {
        let act = act.clone();
        ui.on_content_add_local(move || act(&|h| h.on_content_add_local(vec![])));
    }
    {
        let act = act.clone();
        ui.on_content_cf_open(move || act(&|h| h.on_content_cf_open()));
    }
    {
        let act = act.clone();
        ui.on_content_cf_back(move || {
            act(&|h| {
                h.on_content_cf_back();
                None
            })
        });
    }
    {
        let act = act.clone();
        ui.on_content_cf_search(move |q| act(&|h| h.on_content_cf_search(&q)));
    }
    {
        let act = act.clone();
        ui.on_content_cf_set_sort(move |i| act(&|h| h.on_content_cf_sort(i.max(0) as usize)));
    }
    {
        let act = act.clone();
        ui.on_content_cf_page(move |d| act(&|h| h.on_content_cf_page(d)));
    }
    {
        let act = act.clone();
        ui.on_content_cf_install(move |i| act(&|h| h.on_content_cf_install(i.max(0) as usize)));
    }
    {
        let act = act.clone();
        ui.on_modal_changed(move |m| {
            let m = match m {
                1 => Modal::AddPack,
                2 => Modal::Instance,
                3 => Modal::Settings,
                4 => Modal::Account,
                5 => Modal::Announcement,
                6 => Modal::Console,
                7 => Modal::Manual,
                8 => Modal::UpdatePrompt,
                9 => Modal::Backups,
                10 => Modal::CfVersions,
                11 => Modal::Content,
                12 => Modal::Care,
                13 => Modal::Community,
                14 => Modal::Servers,
                15 => Modal::Radio,
                16 => Modal::PackSettings,
                17 => Modal::LauncherUpdate,
                _ => Modal::None,
            };
            act(&|h| h.on_modal(m))
        });
    }
    {
        let act = act.clone();
        ACTION_SINK.with(|s| {
            *s.borrow_mut() = Some(Box::new(move |a| {
                act(&|h| {
                    // düz açılış ("göster") bekleyen kısayol işini silmez
                    if a != single::Action::Show {
                        h.pending_action = Some(a.clone());
                    }
                    h.take_action()
                })
            }))
        });
    }
    // Radyo
    {
        let act = act.clone();
        ui.on_radio_toggle(move || act(&|h| h.on_radio_toggle()));
    }
    {
        let act = act.clone();
        ui.on_radio_genre(move |g| act(&|h| h.on_radio_genre(&g)));
    }
    {
        let act = act.clone();
        ui.on_radio_pick(move |i| act(&|h| h.on_radio_pick(i.max(0) as usize)));
    }
    {
        let act = act.clone();
        ui.on_radio_step({
            let act = act.clone();
            move |d| act(&|h| h.on_radio_step(d))
        });
        ui.on_radio_star(move |i| act(&|h| h.on_radio_star(i.max(0) as usize)));
    }
    {
        let act = act.clone();
        ui.on_radio_search(move |q| {
            act(&|h| {
                h.on_radio_search(&q);
                None
            })
        });
    }
    {
        let act = act.clone();
        ui.on_radio_volume(move |v| act(&|h| h.on_radio_volume(v)));
    }
    {
        let act = act.clone();
        ui.on_instance_shortcut(move || act(&|h| h.on_instance_shortcut()));
    }
    {
        let act = act.clone();
        ui.on_care_share(move || act(&|h| h.on_care_share()));
    }
    {
        let act = act.clone();
        ui.on_server_shortcut(move |i| act(&|h| h.on_server_shortcut(i.max(0) as usize)));
    }
    {
        let act = act.clone();
        ui.on_share_log_ask(move || {
            act(&|h| {
                h.on_share_log_ask();
                None
            })
        });
    }
    {
        let act = act.clone();
        ui.on_share_log(move |y| act(&|h| h.on_share_log(y)));
    }
    // Topluluk ve sunucular
    {
        let act = act.clone();
        ui.on_community_tab(move |i| {
            act(&|h| {
                h.on_community_tab(i.max(0) as usize);
                None
            })
        });
    }
    {
        use vulu_auth::community::FriendAction as F;
        let on = |action: F| {
            let act = act.clone();
            move |n: slint::SharedString| act(&|h| h.on_friend(action, &n))
        };
        ui.on_friend_add(on(F::Add));
        ui.on_friend_accept(on(F::Accept));
        ui.on_friend_drop(on(F::Drop));
        ui.on_friend_remove(on(F::Remove));
    }
    {
        let act = act.clone();
        ui.on_select_server(move |i| act(&|h| h.on_select_server(i.max(0) as usize)));
    }
    {
        let act = act.clone();
        ui.on_join_server(move |i| act(&|h| h.on_join(i.max(0) as usize)));
    }
    {
        let act = act.clone();
        ui.on_servers_refresh(move || act(&|h| h.on_servers_refresh()));
    }
    {
        let act = act.clone();
        ui.on_chat_send(move |t| act(&|h| h.on_chat_send(&t)));
    }
    {
        let act = act.clone();
        ui.on_chat_older(move || act(&|h| h.on_chat_older()));
    }
    // direkt mesajlar
    {
        let act = act.clone();
        ui.on_dm_open(move |n| act(&|h| h.on_dm_open(&n)));
    }
    {
        let act = act.clone();
        ui.on_dm_back(move || act(&|h| h.on_dm_back()));
    }
    {
        let act = act.clone();
        ui.on_dm_send(move |t| act(&|h| h.on_dm_send(&t)));
    }
    {
        let act = act.clone();
        let weak = ui.as_weak();
        ui.on_dm_unlock(move |p| {
            // şifre arayüzde kalmaz
            if let Some(ui) = weak.upgrade() {
                ui.set_dm_pass("".into());
            }
            act(&|h| h.on_dm_unlock(&p));
        });
    }
    {
        let act = act.clone();
        ui.on_dm_toast_clicked(move || act(&|h| h.on_dm_toast()));
    }
    // Açık katmanın yoklaması (kim oynuyor 45 sn, sohbet 3 sn)
    let poll = slint::Timer::default();
    {
        let act = act.clone();
        poll.start(slint::TimerMode::Repeated, community::TICK, move || {
            // katman kapalıyken arayüz boşuna yeniden çizilmez
            if HOME.with(|h| matches!(h.borrow().modal, Modal::Community | Modal::Servers)) {
                act(&|h| h.on_tick());
            }
            // yeni mesaj notu birkaç saniye sonra kaybolur
            if HOME.with(|h| h.borrow().dm.toast.is_some()) {
                act(&|h| {
                    h.on_dm_clock();
                    None
                });
            }
            // elle indirilecek dosyalar açıkken İndirilenler taranır
            if HOME.with(|h| h.borrow().modal == Modal::Manual || !h.borrow().manual_opened.1.is_empty()) {
                act(&|h| h.on_manual_tick());
            }
        });
    }
    // Ayarlar: her değişiklik bütün formu kaydeder
    {
        let act = act.clone();
        ui.on_set_default_ram(move |gb| act(&|h| h.on_settings(|f| f.ram_gb = gb.max(0) as u32)));
    }
    {
        let act = act.clone();
        ui.on_set_java_custom(move |c| act(&|h| h.on_settings(|f| f.java_custom = c)));
    }
    {
        let act = act.clone();
        ui.on_set_game_size(move |w, hh| {
            let (w, hh) = (w.trim().parse().unwrap_or(0), hh.trim().parse().unwrap_or(0));
            act(&|h| {
                h.on_settings(|f| {
                    f.width = w;
                    f.height = hh;
                })
            })
        });
    }
    {
        let act = act.clone();
        ui.on_set_fullscreen(move |v| act(&|h| h.on_settings(|f| f.fullscreen = v)));
    }
    {
        let act = act.clone();
        ui.on_set_language(move |l| {
            apply_language(&l);
            act(&|h| h.on_settings(|f| f.language = l.to_string()))
        });
    }
    {
        let act = act.clone();
        ui.on_set_beta(move |v| act(&|h| h.on_settings(|f| f.beta = v)));
    }
    {
        let act = act.clone();
        ui.on_set_presence(move |p| act(&|h| h.on_settings(|f| f.presence = p.to_string())));
    }
    {
        let act = act.clone();
        let act2 = act.clone();
        ui.on_set_notify(move |v| act2(&|h| h.on_settings(|f| f.notify = v)));
        ui.on_set_discord(move |d| act(&|h| h.on_settings(|f| f.discord = d)));
    }
    {
        let act = act.clone();
        ui.on_apply_update(move || act(&|h| h.on_apply_update()));
    }
    {
        let act = act.clone();
        ui.on_check_update(move || act(&|h| h.on_check_update()));
    }
    {
        let act = act.clone();
        ui.on_dismiss_banner(move || {
            act(&|h| {
                h.on_dismiss_banner();
                None
            })
        });
    }
    {
        let act = act.clone();
        ui.on_set_tray(move |v| act(&|h| h.on_settings(|f| f.tray = v)));
    }
    {
        let act = act.clone();
        ui.on_set_minimize(move |v| act(&|h| h.on_settings(|f| f.minimize = v)));
    }
    {
        let act = act.clone();
        ui.on_storage_clean(move || act(&|h| h.on_storage_clean()));
    }
    {
        let act = act.clone();
        ui.on_set_pack_fx(move |v| act(&|h| h.on_settings(|f| f.pack_fx = v)));
    }
    {
        let act = act.clone();
        let weak = ui.as_weak();
        ui.on_set_quantum(move |v| {
            let apply = || act(&|h| h.on_theme(v));
            match weak.upgrade() {
                Some(ui) => {
                    let setting_on = HOME.with(|h| h.borrow().settings.pack_fx);
                    fx::trigger::on_theme(&ui, v, setting_on, apply);
                }
                None => apply(),
            }
        });
    }
    {
        let act = act.clone();
        ui.on_pick_java(move || act(&|_| Some(Cmd::PickJava)));
    }
    // Hesap
    {
        let act = act.clone();
        ui.on_pick_skin(move |slim| act(&|h| h.on_account(Cmd::PickSkin { slim, path: None })));
    }
    {
        let act = act.clone();
        ui.on_ely_skin(move |nick| act(&|h| h.on_account(Cmd::ElySkin(nick.to_string()))));
    }
    {
        let act = act.clone();
        ui.on_reset_skin(move || act(&|h| h.on_account(Cmd::ResetSkin)));
    }
    {
        let act = act.clone();
        ui.on_set_skin_model(move |slim| act(&|h| h.on_account(Cmd::SetSkinModel(slim))));
    }
    {
        let act = act.clone();
        ui.on_change_password(move |c, a, b| act(&|h| h.on_change_password(&c, &a, &b)));
    }
    {
        let act = act.clone();
        ui.on_logout(move || act(&|_| Some(Cmd::Logout)));
    }
    {
        let act = act.clone();
        ui.on_open_logs(move || act(&|_| Some(Cmd::OpenLogs)));
    }

    // Kapatma: "Tepside kal" açıksa ve tepsi kurulabildiyse gizlen, değilse çık (açık oyun sürer)
    {
        let rt_handle = rt.handle().clone();
        let weak = ui.as_weak();
        ui.window().on_close_requested(move || {
            let want = HOME.with(|h| h.borrow().settings.tray);
            let ok = want
                && TRAY.with(|t| {
                    let mut t = t.borrow_mut();
                    if t.is_none() {
                        let w = weak.clone();
                        let on_show: std::sync::Arc<dyn Fn() + Send + Sync> = std::sync::Arc::new(move || {
                            discord::send(discord::DMsg::Hidden(false));
                            let _ = w.upgrade_in_event_loop(|ui| {
                                let _ = ui.show();
                                window_shown(&ui);
                            });
                        });
                        let on_quit: std::sync::Arc<dyn Fn() + Send + Sync> = std::sync::Arc::new(|| {
                            let _ = slint::invoke_from_event_loop(|| {
                                let _ = slint::quit_event_loop();
                            });
                        });
                        *t = tray::start(&rt_handle, on_show, on_quit);
                    }
                    t.is_some()
                });
            if tray::close_action(want, ok) == tray::CloseAction::Quit {
                let _ = slint::quit_event_loop();
            } else {
                tracing::info!("pencere tepsiye gizlendi");
                fx::trigger::allow(false);
                // tepside Discord'da görünmesin (oyun açıksa "oynuyor" kalır)
                discord::send(discord::DMsg::Hidden(true));
            }
            slint::CloseRequestResponse::HideWindow
        });
    }
    startup_probe(&ui, started);
    let handoff = slint::Timer::default();
    let health = install_exe.clone().filter(|_| pending_health);
    if light::on() {
        play_light_opening(&ui, &handoff, health)?;
    } else {
        play_paper_opening(&ui, &handoff, health)?;
    }
    // pencere gizlenince (tepsi) döngü sürer; çıkış yalnız quit_event_loop ile
    let looped = slint::run_event_loop_until_quit();
    fx::trigger::shutdown();
    looped?;
    // 10 sn dolmadan temiz çıkış: pencere göründüyse yeni sürüm sağlıklıdır (yoksa çalışan sürüm geri alınırdı)
    let restart_set = RESTART.with(|r| r.borrow().is_some());
    if let (true, Some(exe)) = (
        modes::mark_healthy_on_exit(HEALTH_PENDING.with(|p| p.get()), restart_set, controller::swapped()),
        install_exe.as_ref(),
    ) {
        vulu_update::swap::mark_healthy(exe);
    }
    TRAY.with(|t| t.borrow_mut().take());
    // süren kurulum iptal edilip yarım instance temizlenir; açık oyun sürer
    shutdown.run(&rt);
    drop(rt);
    // güncelleme: tek kopya kilidi bırakıldıktan sonra yeni sürüm başlatılır (yoksa kendini "ikinci kopya" sanırdı)
    drop(guard);
    if let (Some((old, new)), Some(exe)) = (RESTART.with(|r| r.borrow_mut().take()), &install_exe) {
        // başlatılamazsa yedek hemen geri konur ve eski sürüm açılır (yeni sürümün on_start'a ulaşması beklenmez)
        return modes::restart_or_rollback(exe, &old, &new, &|flag, value| restart_with(exe, flag, value));
    }
    Ok(())
}

/// Pencere göründü: birkaç sn ayakta kalırsa yeni sürüm sağlıklı sayılır.
fn health_after_show(health: Option<std::path::PathBuf>) {
    let Some(exe) = health else { return };
    HEALTH_PENDING.with(|p| p.set(true));
    slint::Timer::single_shot(HEALTH_AFTER_SHOW, move || {
        // zamanlayıcı işaretledi: çıkışta yinelenmez (sonradan yerine konan sürümün yedeği silinmesin)
        HEALTH_PENDING.with(|p| p.set(false));
        vulu_update::swap::mark_healthy(&exe);
    });
}

/// Çekirdek cevap verdi ve arka plan hazır: açılışın altındaki ekran gösterilebilir.
fn screen_ready(ui: &MainWindow) -> bool {
    READY.with(|r| r.get()).is_some() && ui.get_backdrop().size().width > 0
}

/// vulu temasının açılışı: pencere kâğıt zeminle görünür, kalem "vulu" yazar. Yazı bitip ekran hazır olunca zemin solar,
/// yazı logonun yerine süzülür, arayüz yerine kayar. Ekran kartı kullanılmaz.
fn play_paper_opening(ui: &MainWindow, timer: &slint::Timer, health: Option<std::path::PathBuf>) -> anyhow::Result<()> {
    let ink = std::rc::Rc::new(slint::VecModel::from(vec![0.0f32; signature_paths::LETTERS.len()]));
    ui.set_pen_ink(slint::ModelRc::from(ink.clone()));
    ui.set_paper(backdrop::paper());
    ui.set_entered(false);
    ui.set_opening(true);
    ui.show()?;
    window_shown(ui);
    health_after_show(health);
    let (weak, shown, sig) = (ui.as_weak(), Instant::now(), signature::Signature::new());
    let (mut written, mut left) = (false, false);
    // tıklanınca yazı kesilmez: kalem hızlanıp bitirir, açılış aynı yumuşak sonla geçer
    let hurry = std::rc::Rc::new(std::cell::Cell::new(false));
    ui.on_skip_opening({
        let hurry = hurry.clone();
        move || hurry.set(true)
    });
    let (mut pen_ms, mut last) = (0.0f32, Instant::now());
    timer.start(slint::TimerMode::Repeated, Duration::from_millis(16), move || {
        let Some(ui) = weak.upgrade().filter(|_| !left) else { return };
        if !written {
            pen_ms += last.elapsed().as_secs_f32() * 1000.0 * if hurry.get() { 4.0 } else { 1.0 };
            last = Instant::now();
            let ms = pen_ms;
            let f = sig.frame(ms);
            ui.set_pen_commands(f.pen.into());
            for (i, k) in f.ink.iter().enumerate() {
                if ink.row_data(i) != Some(*k) {
                    ink.set_row_data(i, *k);
                }
            }
            ui.set_pen_on(f.tip.is_some());
            if let Some((x, y)) = f.tip {
                ui.set_pen_x(x);
                ui.set_pen_y(y);
            }
            written = ms > signature::DONE_MS;
        }
        if !written || !splash::paper_leaves(shown.elapsed(), screen_ready(&ui), hurry.get()) {
            return;
        }
        left = true;
        tracing::info!(ms = shown.elapsed().as_millis() as u64, "vulu açılışı");
        ui.set_opening_leaving(true);
        let after = |d: Duration, f: fn(&MainWindow)| {
            let weak = weak.clone();
            slint::Timer::single_shot(d, move || {
                if let Some(ui) = weak.upgrade() {
                    f(&ui);
                }
            });
        };
        after(splash::PAPER_ENTER, |ui| ui.set_entered(true));
        after(splash::PAPER_GONE, |ui| {
            ui.set_opening(false);
            ui.set_paper(slint::Image::default());
        });
    });
    Ok(())
}

/// Kuantum temasının açılışı: pencere karanlıkta tek bir ışık çizgisiyle görünür; çekirdek, arka plan ve ekran kartı
/// hazır olunca çizgi açılıp ekranı kurar. Ekran kartı yoksa ya da animasyonlar kapalıysa çizgi söner.
fn play_light_opening(ui: &MainWindow, timer: &slint::Timer, health: Option<std::path::PathBuf>) -> anyhow::Result<()> {
    ui.set_opening(true);
    ui.show()?;
    window_shown(ui);
    health_after_show(health);
    let (setting_on, key) = HOME.with(|h| {
        let h = h.borrow();
        (h.settings.pack_fx, h.saved.clone().unwrap_or_else(|| "vulu-giris-1".into()))
    });
    let light = Arc::new(std::sync::OnceLock::new());
    if fx::trigger::prepare_opening(setting_on) {
        let (light, size) = (light.clone(), ui.window().size());
        std::thread::spawn(move || light.set(backdrop::opening_light(&key, (size.width.max(1), size.height.max(1)))).is_ok());
    }
    let (weak, shown) = (ui.as_weak(), Instant::now());
    let mut done = false;
    timer.start(slint::TimerMode::Repeated, Duration::from_millis(30), move || {
        let Some(ui) = weak.upgrade().filter(|_| !done) else { return };
        let screen = screen_ready(&ui);
        let gpu = fx::trigger::opening_ready().map(|g| g && light.get().is_some());
        let step = splash::line_step(shown.elapsed(), screen, gpu);
        if step == splash::LineStep::Wait {
            return;
        }
        done = true;
        tracing::info!(?step, ms = shown.elapsed().as_millis() as u64, "Kuantum açılışı");
        let mut played = false;
        if step == splash::LineStep::Play
            && let Some(light) = light.get()
        {
            // çizginin altındaki ekranın görüntüsü: pencerede bir kare bile görünmez
            ui.set_opening_hidden(true);
            let under = ui.window().take_snapshot();
            ui.set_opening_hidden(false);
            let end = {
                let weak = weak.clone();
                move || {
                    if let Some(ui) = weak.upgrade() {
                        ui.set_opening(false);
                        HOME.with(|h| ui::sync_fx(&ui, &h.borrow()));
                    }
                }
            };
            played = under.is_ok_and(|u| fx::trigger::play_opening(&ui, light.clone(), u, end));
        }
        let weak = weak.clone();
        if played {
            // efekt penceresi üstte: arada değişen ekran efekte yeniden verilir, sonra çizgi kalkar. İkisi ayrı turda:
            // görüntü almak çizicinin "değişti" işaretlerini siler, aynı turda kalkan çizgi ekranda kalırdı.
            slint::Timer::single_shot(Duration::from_millis(500), move || {
                let Some(ui) = weak.upgrade() else { return };
                ui.set_opening_hidden(true);
                fx::trigger::refresh_screen(&ui);
                ui.set_opening_hidden(false);
                let weak = ui.as_weak();
                slint::Timer::single_shot(Duration::from_millis(60), move || {
                    if let Some(ui) = weak.upgrade() {
                        ui.set_opening(false);
                    }
                });
            });
        } else {
            fx::trigger::cancel_opening();
            ui.set_opening_leaving(true);
            slint::Timer::single_shot(Duration::from_millis(450), move || {
                if let Some(ui) = weak.upgrade() {
                    ui.set_opening(false);
                    HOME.with(|h| ui::sync_fx(&ui, &h.borrow()));
                }
            });
        }
    });
    Ok(())
}

/// Dili hemen uygular: Slint metinleri (gömülü çeviri; Türkçe kaynak = boş seçim) ve Rust metinleri.
fn apply_language(code: &str) {
    let lang = messages::Lang::from_code(code);
    messages::set_lang(lang);
    let sel = if lang == messages::Lang::En { "en" } else { "" };
    if let Err(e) = slint::select_bundled_translation(sel) {
        tracing::warn!("dil seçilemedi ({code}): {e}");
    }
}

/// Ölçüm: VULU_STARTUP_PROBE=1 → pencerenin ilk karesinin süresini yazar, sonra çıkar.
/// Not: notifier içinde pencere durumu değiştirilemez (RefCell); çıkış bir sonraki tura bırakılır.
fn startup_probe(ui: &MainWindow, started: Instant) {
    if std::env::var_os("VULU_STARTUP_PROBE").is_none() {
        return;
    }
    fn report(what: &str, how: &str, started: Instant) {
        eprintln!(
            "vulu-startup-ms {what}: {:.1} main'den, {} süreç başından ({how})",
            started.elapsed().as_secs_f64() * 1000.0,
            since_process_start_ms().map_or("?".into(), |ms| format!("{ms:.0}")),
        );
    }
    let quit = || {
        slint::Timer::single_shot(Duration::ZERO, || {
            let _ = slint::quit_event_loop();
        })
    };
    let mut done = false;
    let notifier = ui.window().set_rendering_notifier(move |state, _| {
        if !done && matches!(state, slint::RenderingState::AfterRendering) {
            done = true;
            report("ana pencere", "ilk kare", started);
            quit();
        }
    });
    if notifier.is_err() {
        // Yazılım çizici: pencerenin görünür olduğu an ölçülür.
        let uw = ui.as_weak();
        let t = slint::Timer::default();
        t.start(slint::TimerMode::Repeated, Duration::from_millis(5), move || {
            if uw.upgrade().is_some_and(|u| u.window().is_visible()) {
                report("ana pencere", "görünür oldu", started);
                quit();
            }
        });
        std::mem::forget(t);
    }
}

/// Süreç başlangıcından bu yana geçen süre (Linux, /proc; 10 ms çözünürlük). C# PerfProbe ile aynı başlangıç noktası.
fn since_process_start_ms() -> Option<f64> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
    // comm alanı boşluk içerebilir: kapanış parantezinden sonrası alan 3'ten başlar; starttime alan 22.
    let rest = &stat[stat.rfind(')')? + 2..];
    let start_ticks: f64 = rest.split(' ').nth(19)?.parse().ok()?;
    let uptime: f64 = std::fs::read_to_string("/proc/uptime").ok()?.split(' ').next()?.parse().ok()?;
    Some((uptime - start_ticks / 100.0) * 1000.0)
}
