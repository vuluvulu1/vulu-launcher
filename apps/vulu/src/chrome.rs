//! Çerçevesiz ana pencerenin sistem işleri: sürükleme, kenardan boyutlandırma, büyütme, tam ekran, yuvarlak köşeler ve
//! son boyutun hatırlanması (`pencere.json`).

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use slint::ComponentHandle as _;
use slint::winit_030::winit::event::{ElementState, WindowEvent};
use slint::winit_030::winit::keyboard::{Key, NamedKey};
use slint::winit_030::winit::window::ResizeDirection;
use slint::winit_030::{EventResult, WinitWindowAccessor as _};

use crate::{DialogBar, MainWindow};

/// Pencereyi öne alır (gizliyken ya da simge durumundan döndürüldükten sonra).
pub fn focus(w: &slint::Window) {
    w.with_winit_window(|ww| ww.focus_window());
}

thread_local! {
    static LAST_PRESS: Cell<Option<Instant>> = const { Cell::new(None) };
    static SAVE: RefCell<slint::Timer> = RefCell::new(slint::Timer::default());
    static FILE: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

/// Pencerenin son hali (mantıksal piksel; büyütülmüşken önceki boyut korunur).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
struct Place {
    width: f32,
    height: f32,
    #[serde(default)]
    maximized: bool,
}

const MIN: (f32, f32) = (880.0, 540.0);
/// main.slint'teki `preferred-width/height`.
const DEFAULT: (f32, f32) = (1040.0, 640.0);

/// Bir ekranın görev çubuğu dışında kalan alanı (fiziksel piksel) ve ölçeği.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Area {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    scale: f32,
}

impl Area {
    /// Bu boyuttaki (fiziksel) pencereyi ortalayan sol üst köşe; sığmıyorsa üst bar görünür kalır.
    fn center(&self, (w, h): (i32, i32)) -> (i32, i32) {
        (self.x + ((self.width - w) / 2).max(0), self.y + ((self.height - h) / 2).max(0))
    }

    /// Mantıksal boyutu ekrana sığdırır (en küçük boyutun altına inmeden).
    fn fit(&self, (w, h): (f32, f32)) -> (f32, f32) {
        (w.min(self.width as f32 / self.scale).max(MIN.0), h.min(self.height as f32 / self.scale).max(MIN.1))
    }
}

/// Pencerenin açılacağı ekran: farenin bulunduğu.
#[cfg(windows)]
fn target_area() -> Option<Area> {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::Graphics::Gdi::{MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint};
    use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;
    let mut p = POINT { x: 0, y: 0 };
    // SAFETY: geçerli yazılabilir POINT; başarısızsa (0, 0) kalır ve birincil ekran seçilir
    let monitor = unsafe {
        GetCursorPos(&mut p);
        MonitorFromPoint(p, MONITOR_DEFAULTTOPRIMARY)
    };
    area_of(monitor)
}

#[cfg(windows)]
fn area_of(monitor: windows_sys::Win32::Graphics::Gdi::HMONITOR) -> Option<Area> {
    use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITORINFO};
    use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    let (mut dx, mut dy) = (96u32, 96u32);
    // SAFETY: `cbSize` dolu, bütün işaretçiler yazılabilir; geçersiz tutamaçta işlevler hata döner
    let info = unsafe {
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            return None;
        }
        if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) != 0 {
            dx = 96;
        }
        info
    };
    let r = info.rcWork;
    Some(Area { x: r.left, y: r.top, width: r.right - r.left, height: r.bottom - r.top, scale: dx as f32 / 96.0 })
}

/// Diğer sistemlerde yeri pencere yöneticisi seçer (Wayland'de uygulama seçemez).
#[cfg(not(windows))]
fn target_area() -> Option<Area> {
    None
}

/// Pencere gösterilmeden önce: farenin bulunduğu ekranın ortasında açılsın. Yer verilmezse Windows her pencereyi
/// bir öncekinin biraz sağ altına koyar.
fn center_before_show(w: &slint::Window, (width, height): (f32, f32)) {
    let Some(a) = target_area() else { return };
    let px = |v: f32| (v * a.scale).round() as i32;
    let (x, y) = a.center((px(width), px(height)));
    w.set_position(slint::PhysicalPosition::new(x, y));
}

/// İlk çizimden hemen önce: ekranların ölçeği farklıysa sistem pencereyi taşırken boyutunu değiştirir; gerçek boyutuyla
/// yeniden ortalanır.
#[cfg(windows)]
fn center_exactly(w: &slint::Window) {
    use slint::winit_030::winit::raw_window_handle::{HasWindowHandle as _, RawWindowHandle};
    use windows_sys::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromWindow};
    w.with_winit_window(|ww| {
        if ww.is_maximized() || ww.fullscreen().is_some() {
            return;
        }
        let Ok(h) = ww.window_handle() else { return };
        let RawWindowHandle::Win32(h) = h.as_raw() else { return };
        // SAFETY: geçerli pencere tutamacı
        let Some(a) = area_of(unsafe { MonitorFromWindow(h.hwnd.get() as _, MONITOR_DEFAULTTONEAREST) }) else { return };
        let size = ww.outer_size();
        let (x, y) = a.center((size.width as i32, size.height as i32));
        if ww.outer_position().is_ok_and(|p| (p.x, p.y) != (x, y)) {
            ww.set_outer_position(slint::winit_030::winit::dpi::PhysicalPosition::new(x, y));
        }
    });
}

#[cfg(not(windows))]
fn center_exactly(_w: &slint::Window) {}

/// Kayıtlı hali okur; yoksa, bozuksa ya da anlamsızsa yok sayılır.
fn load(file: &Path) -> Option<Place> {
    let p: Place = serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
    let sane = |v: f32, min: f32| v.is_finite() && v >= min - 1.0 && v < 16_000.0;
    (sane(p.width, MIN.0) && sane(p.height, MIN.1)).then_some(p)
}

/// Pencere gösterilmeden önce: son boyut, F11 ve üst bar bağları.
pub fn setup(ui: &MainWindow, file: PathBuf) {
    let saved = load(&file);
    let (width, height) = saved.map_or(DEFAULT, |p| (p.width, p.height));
    // kayıtlı boyut bu ekrana sığmıyorsa (ekran ya da ölçek değişmiş) küçültülür
    let (width, height) = target_area().map_or((width, height), |a| a.fit((width, height)));
    ui.window().set_size(slint::LogicalSize::new(width, height));
    center_before_show(ui.window(), (width, height));
    ui.window().set_maximized(saved.is_some_and(|p| p.maximized));
    FILE.with(|f| *f.borrow_mut() = Some(file));
    let w = ui.as_weak();
    ui.on_win_drag(move || {
        let Some(ui) = w.upgrade() else { return };
        if double_press() {
            toggle_maximized(&ui);
        } else if !ui.window().is_fullscreen() {
            ui.window().with_winit_window(|ww| {
                let _ = ww.drag_window();
            });
        }
    });
    let w = ui.as_weak();
    ui.on_win_resize(move |edge| {
        let Some(ui) = w.upgrade() else { return };
        ui.window().with_winit_window(|ww| {
            let _ = ww.drag_resize_window(direction(edge));
        });
    });
    let w = ui.as_weak();
    ui.on_win_minimize(move || {
        if let Some(ui) = w.upgrade() {
            ui.window().set_minimized(true);
        }
    });
    let w = ui.as_weak();
    ui.on_win_maximize(move || {
        if let Some(ui) = w.upgrade() {
            toggle_maximized(&ui);
        }
    });
    let w = ui.as_weak();
    ui.on_win_close(move || {
        if let Some(ui) = w.upgrade() {
            ui.window().dispatch_event(slint::platform::WindowEvent::CloseRequested);
        }
    });
    // F11, Ctrl+F ve katmanı kapatan Esc odak nerede olursa olsun çalışır; katman yokken Esc tam ekrandan çıkarır
    let ctrl = Cell::new(false);
    let w = ui.as_weak();
    let placed = Cell::new(false);
    ui.window().on_winit_window_event(move |win, ev| {
        if matches!(ev, WindowEvent::RedrawRequested) && !placed.replace(true) {
            center_exactly(win);
        }
        if let WindowEvent::ModifiersChanged(m) = ev {
            let m = m.state();
            ctrl.set(m.control_key() && !m.alt_key());
        }
        if let (WindowEvent::HoveredFile(_) | WindowEvent::HoveredFileCancelled | WindowEvent::DroppedFile(_), Some(ui)) = (ev, w.upgrade()) {
            match ev {
                WindowEvent::HoveredFile(p) => crate::drops::hover(&ui, p.clone()),
                WindowEvent::DroppedFile(p) => crate::drops::dropped(&ui, p.clone()),
                _ => crate::drops::leave(&ui),
            }
        }
        let WindowEvent::KeyboardInput { event, .. } = ev else { return EventResult::Propagate };
        if event.state != ElementState::Pressed || event.repeat {
            return EventResult::Propagate;
        }
        let Some(ui) = w.upgrade() else { return EventResult::Propagate };
        let full = ui.window().is_fullscreen();
        match &event.logical_key {
            Key::Named(NamedKey::F11) => set_fullscreen(&ui, !full),
            Key::Character(c) if ctrl.get() && c.eq_ignore_ascii_case("f") => ui.invoke_find(),
            Key::Named(NamedKey::Escape) if ui.get_modal() != 0 => ui.invoke_close_modal(),
            Key::Named(NamedKey::Escape) if full && ui.get_modal() == 0 => set_fullscreen(&ui, false),
            _ => return EventResult::Propagate,
        }
        EventResult::PreventDefault
    });
}

/// Üst bara çift basıldı mı. Sürüklemeyi sistem devralınca çift tıklama arayüze gelmez: basışların arası burada ölçülür.
fn double_press() -> bool {
    let now = Instant::now();
    let double = LAST_PRESS.with(|l| l.replace(Some(now))).is_some_and(|t| now - t < Duration::from_millis(400));
    if double {
        LAST_PRESS.with(|l| l.set(None));
    }
    double
}

/// Kurulum ve kaldırma pencereleri (`size`: tercih edilen boyutları): launcher'daki üst barın bağları (boyut hatırlanmaz, tam ekran yok).
pub fn setup_dialog<T>(ui: &T, size: (f32, f32))
where
    T: slint::ComponentHandle + 'static,
    for<'a> DialogBar<'a>: slint::Global<'a, T>,
{
    fn toggle(w: &slint::Window) {
        w.set_maximized(!w.is_maximized());
    }
    center_before_show(ui.window(), size);
    let bar = ui.global::<DialogBar>();
    let w = ui.as_weak();
    bar.on_drag(move || {
        let Some(ui) = w.upgrade() else { return };
        if double_press() {
            toggle(ui.window());
        } else {
            ui.window().with_winit_window(|ww| {
                let _ = ww.drag_window();
            });
        }
    });
    let w = ui.as_weak();
    bar.on_minimize(move || {
        if let Some(ui) = w.upgrade() {
            ui.window().set_minimized(true);
        }
    });
    let w = ui.as_weak();
    bar.on_maximize(move || {
        if let Some(ui) = w.upgrade() {
            toggle(ui.window());
        }
    });
    let w = ui.as_weak();
    bar.on_close(move || {
        if let Some(ui) = w.upgrade() {
            ui.window().dispatch_event(slint::platform::WindowEvent::CloseRequested);
        }
    });
    let w = ui.as_weak();
    let rounded = Cell::new(false);
    let placed = Cell::new(false);
    ui.window().on_winit_window_event(move |win, ev| {
        if matches!(ev, WindowEvent::RedrawRequested) && !placed.replace(true) {
            center_exactly(win);
        }
        // sistem penceresi ancak olaylar gelmeye başlayınca hazırdır
        if !rounded.replace(true) {
            round_corners(win);
        }
        if matches!(ev, WindowEvent::Resized(_))
            && let Some(ui) = w.upgrade()
        {
            let big = win.with_winit_window(|ww| ww.is_maximized()).unwrap_or(false);
            ui.global::<DialogBar>().set_big(big);
        }
        EventResult::Propagate
    });
}

fn direction(edge: i32) -> ResizeDirection {
    match edge {
        0 => ResizeDirection::North,
        1 => ResizeDirection::NorthEast,
        2 => ResizeDirection::East,
        3 => ResizeDirection::SouthEast,
        4 => ResizeDirection::South,
        5 => ResizeDirection::SouthWest,
        6 => ResizeDirection::West,
        _ => ResizeDirection::NorthWest,
    }
}

fn set_fullscreen(ui: &MainWindow, on: bool) {
    ui.window().set_fullscreen(on);
    ui.set_win_full(on);
}

/// Büyüt / eski boyuta dön; tam ekrandaysa önce ondan çıkar.
fn toggle_maximized(ui: &MainWindow) {
    if ui.window().is_fullscreen() {
        set_fullscreen(ui, false);
        return;
    }
    let on = !ui.window().is_maximized();
    ui.window().set_maximized(on);
    ui.set_win_max(on);
}

/// Boyut değişti: düğmenin hali güncellenir, yeni boyut kısa süre sonra yazılır.
pub fn resized(ui: &MainWindow) {
    let w = ui.window();
    ui.set_win_max(w.is_maximized());
    ui.set_win_full(w.is_fullscreen());
    let weak = ui.as_weak();
    SAVE.with(|t| {
        t.borrow().start(slint::TimerMode::SingleShot, Duration::from_millis(600), move || {
            if let Some(ui) = weak.upgrade() {
                save(&ui);
            }
        });
    });
}

fn save(ui: &MainWindow) {
    let w = ui.window();
    if w.is_fullscreen() || w.is_minimized() || !w.is_visible() {
        return;
    }
    let Some(file) = FILE.with(|f| f.borrow().clone()) else { return };
    let size = w.size().to_logical(w.scale_factor());
    let old = load(&file);
    let place = if w.is_maximized() {
        let (width, height) = old.map_or(DEFAULT, |p| (p.width, p.height));
        Place { width, height, maximized: true }
    } else {
        Place { width: size.width, height: size.height, maximized: false }
    };
    if old == Some(place) {
        return;
    }
    if let Ok(b) = serde_json::to_vec(&place)
        && let Err(e) = std::fs::write(&file, b)
    {
        tracing::debug!("pencere boyutu yazılamadı: {e}");
    }
}

/// Windows 11: çerçevesiz pencereye de sistemin yuvarlak köşeleri ve gölgesi. Eski Windows'ta etkisiz.
#[cfg(windows)]
pub fn round_corners(w: &slint::Window) {
    w.with_winit_window(round);
}

#[cfg(windows)]
pub fn round(ww: &slint::winit_030::winit::window::Window) {
    use slint::winit_030::winit::raw_window_handle::{HasWindowHandle as _, RawWindowHandle};
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute};
    let Ok(h) = ww.window_handle() else { return };
    let RawWindowHandle::Win32(h) = h.as_raw() else { return };
    let pref = DWMWCP_ROUND;
    // SAFETY: geçerli pencere tutamacı ve 4 baytlık değer; hata yok sayılır (eski Windows)
    unsafe {
        DwmSetWindowAttribute(h.hwnd.get() as _, DWMWA_WINDOW_CORNER_PREFERENCE as u32, (&pref as *const i32).cast(), 4);
    }
}

#[cfg(not(windows))]
pub fn round_corners(_w: &slint::Window) {}

#[cfg(target_os = "linux")]
pub fn round(_w: &slint::winit_030::winit::window::Window) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_open_in_the_middle_of_any_screen() {
        // 1080p, görev çubuğu altta
        let main = Area { x: 0, y: 0, width: 1920, height: 1032, scale: 1.0 };
        assert_eq!(main.center((1040, 640)), (440, 196));
        // soldaki ikinci ekran, %150 ölçek, görev çubuğu üstte
        let left = Area { x: -2560, y: 72, width: 2560, height: 1368, scale: 1.5 };
        assert_eq!(left.center((1560, 960)), (-2060, 276));
        // sığmayan pencerenin üst barı ekranda kalır
        let tiny = Area { x: 100, y: 50, width: 800, height: 500, scale: 1.0 };
        assert_eq!(tiny.center((880, 540)), (100, 50));
    }

    #[test]
    fn saved_size_shrinks_to_the_screen() {
        let small = Area { x: 0, y: 0, width: 1920, height: 1032, scale: 1.5 };
        assert_eq!(small.fit((1040.0, 640.0)), (1040.0, 640.0));
        assert_eq!(small.fit((1900.0, 1000.0)), (1280.0, 688.0));
        let tiny = Area { scale: 2.5, ..small };
        assert_eq!(tiny.fit((1040.0, 640.0)), MIN);
    }

    #[test]
    fn broken_or_tiny_saved_size_is_ignored() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("pencere.json");
        assert_eq!(load(&f), None);
        for bad in ["bozuk", r#"{"width":10,"height":10}"#, r#"{"width":1e9,"height":600}"#] {
            std::fs::write(&f, bad).unwrap();
            assert_eq!(load(&f), None, "{bad}");
        }
        std::fs::write(&f, r#"{"width":1200,"height":700,"maximized":true}"#).unwrap();
        assert_eq!(load(&f), Some(Place { width: 1200.0, height: 700.0, maximized: true }));
    }
}
