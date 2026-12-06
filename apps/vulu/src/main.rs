// Release'te konsol penceresi açılmasın (Windows).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

// Görev 8'de arayüze bağlanana kadar kullanılmayanlar uyarı vermesin
#[allow(dead_code)]
mod controller;
#[allow(dead_code)]
mod logging;
mod model;
#[allow(dead_code)]
mod single;
#[allow(dead_code)]
mod state;

use std::rc::Rc;
use std::time::{Duration, Instant};

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

slint::include_modules!();

fn main() -> Result<(), slint::PlatformError> {
    let started = Instant::now();

    // Arka plan işleri için küçük çalışma zamanı; arayüz iş parçacığı Slint'in olay döngüsü.
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_time()
        .build()
        .expect("tokio çalışma zamanı");

    let ui = AppWindow::new()?;
    ui.set_version(vulu_core::VERSION.into());
    if cfg!(windows) {
        ui.global::<Theme>().set_serif("Georgia".into());
    }
    // Yalnız prototip/ölçüm: girişi atlayıp kütüphane sayfasını aç.
    if let Ok(user) = std::env::var("VULU_DEMO_USER") {
        ui.set_username(user.into());
        ui.set_page(1);
    }
    let packs: Vec<Pack> = model::sample_packs()
        .into_iter()
        .map(|p| Pack {
            name: p.name.into(),
            mc_version: p.mc_version.into(),
            loader: p.loader.into(),
            size_mb: p.size_mb as i32,
        })
        .collect();
    ui.set_packs(ModelRc::from(Rc::new(VecModel::from(packs))));

    let weak = ui.as_weak();
    ui.on_play(move || {
        let weak = weak.clone();
        if let Some(ui) = weak.upgrade() {
            ui.set_busy(true);
            ui.set_progress(0.0);
            ui.set_status("Dosyalar denetleniyor (taslak)…".into());
        }
        rt.spawn(async move {
            for p in model::progress_steps() {
                tokio::time::sleep(Duration::from_millis(100)).await;
                let w = weak.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = w.upgrade() {
                        ui.set_progress(p);
                    }
                });
            }
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ui) = weak.upgrade() {
                    ui.set_busy(false);
                    ui.set_status(SharedString::from("Oyun açıldı (taslak)."));
                }
            });
        });
    });

    // Ölçüm: VULU_STARTUP_PROBE=1 → ilk kare çizildikten sonra süreyi yaz ve çık.
    // Not: notifier içinde pencere durumu değiştirilemez (RefCell); çıkış bir sonraki tura bırakılır.
    if std::env::var_os("VULU_STARTUP_PROBE").is_some() {
        let report = move |how: &str| {
            eprintln!(
                "vulu-startup-ms {:.1} main'den, {} süreç başından ({how})",
                started.elapsed().as_secs_f64() * 1000.0,
                since_process_start_ms().map_or("?".into(), |ms| format!("{ms:.0}")),
            );
            slint::Timer::single_shot(Duration::ZERO, || {
                let _ = slint::quit_event_loop();
            });
        };
        let mut done = false;
        let notifier = ui.window().set_rendering_notifier(move |state, _| {
            if !done && matches!(state, slint::RenderingState::AfterRendering) {
                done = true;
                report("ilk kare");
            }
        });
        if notifier.is_err() {
            // Yazılım çizicide notifier yok: olay döngüsünün ilk turu (pencere gösterildikten sonra).
            slint::Timer::single_shot(Duration::ZERO, move || report("ilk tur"));
        }
    }

    ui.run()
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
