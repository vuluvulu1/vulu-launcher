//! Çerçevesiz ana pencerenin üst bar işleri: sürükleme, küçültme ve (Windows 11'de) yuvarlak köşeler.

use slint::winit_030::WinitWindowAccessor as _;

/// Üst şeritten tutulunca pencereyi sistemle sürükletir.
pub fn drag(w: &slint::Window) {
    w.with_winit_window(|ww| {
        let _ = ww.drag_window();
    });
}

/// Windows 11: çerçevesiz pencereye de sistemin yuvarlak köşeleri ve gölgesi. Eski Windows'ta etkisiz.
#[cfg(windows)]
pub fn round_corners(w: &slint::Window) {
    use slint::winit_030::winit::raw_window_handle::{HasWindowHandle as _, RawWindowHandle};
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute};
    w.with_winit_window(|ww| {
        let Ok(h) = ww.window_handle() else { return };
        let RawWindowHandle::Win32(h) = h.as_raw() else { return };
        let pref = DWMWCP_ROUND;
        // SAFETY: geçerli pencere tutamacı ve 4 baytlık değer; hata yok sayılır (eski Windows)
        unsafe {
            DwmSetWindowAttribute(
                h.hwnd.get() as _,
                DWMWA_WINDOW_CORNER_PREFERENCE as u32,
                (&pref as *const i32).cast(),
                std::mem::size_of::<i32>() as u32,
            );
        }
    });
}

#[cfg(not(windows))]
pub fn round_corners(_w: &slint::Window) {}
