//! Seçimi efekte bağlayan ince katman: karar girdisini kurar, temanın efektini ya da sade geçişi başlatır,
//! fare bir vulu paketinin üstüne gelince ekran kartını önceden ısıtır.

use std::time::Duration;

use super::decide::{FxInput, FxKind, decide};

/// Açık tema.
pub fn theme() -> &'static str {
    if crate::light::on() { "kuantum" } else { "vulu" }
}

/// Yeni karenin alınma gecikmesi: arka plan resmi (backdrop.rs) hazırlanıp belirsin.
const NEW_FRAME_AFTER: Duration = Duration::from_millis(700);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    /// vulu temasının vulu paketi geçişi: malikâne koridoru.
    Corridor,
    /// Kuantum temasının vulu paketi geçişi: dönen ışık heykeli.
    Sculpture,
    /// Kuantum temasının açılışı.
    Opening,
    /// Kuantum temasına geçiş: iki tema üst üste durur, ölçülünce yenisine çöker.
    Superposition,
}

#[cfg(any(windows, target_os = "linux"))]
impl Effect {
    pub fn kit(self) -> super::gpu::Kit {
        match self {
            Effect::Corridor => super::gpu::Kit::Koridor,
            Effect::Sculpture | Effect::Opening | Effect::Superposition => super::gpu::Kit::Kuantum,
        }
    }

    /// Takımın gölgelendiricisindeki `mode`.
    pub fn mode(self) -> u32 {
        match self {
            Effect::Corridor | Effect::Sculpture => 1,
            Effect::Opening => 2,
            Effect::Superposition => 3,
        }
    }

    /// Oynatılan zaman aralığı (sn). Açılışın başındaki çizgiyi ekran kartı hazırlanırken arayüz çizer (`light_line.slint`).
    pub fn span(self) -> (f32, f32) {
        match self {
            Effect::Corridor => (0.0, 3.9),
            Effect::Sculpture => (0.0, 4.3),
            Effect::Opening => (0.5, 3.0),
            Effect::Superposition => (0.0, 2.5),
        }
    }
}

/// Temanın vulu paketine geçişte oynattığı efekt (§8). Yeni tema kendi efektini buraya ekler.
pub fn effect_for_theme(theme: &str) -> Option<Effect> {
    match theme {
        "vulu" => Some(Effect::Corridor),
        "kuantum" => Some(Effect::Sculpture),
        _ => None,
    }
}

/// Seçim anında durumdan okunanlar (Home'dan, seçim uygulanmadan önce).
#[derive(Debug, Clone, Default)]
pub struct Pick {
    pub prev: Option<String>,
    pub next: Option<String>,
    pub next_shared: bool,
    pub setting_on: bool,
}

/// Sistem ve pencere durumu.
#[derive(Debug, Clone, Copy)]
pub struct Env {
    pub user_initiated: bool,
    pub os_animations: bool,
    pub gpu_ready: bool,
    pub window_visible: bool,
    pub playing: bool,
}

pub fn build_input<'a>(p: &'a Pick, e: Env) -> FxInput<'a> {
    FxInput {
        prev: p.prev.as_deref(),
        next: p.next.as_deref(),
        next_shared: p.next_shared,
        user_initiated: e.user_initiated,
        setting_on: p.setting_on,
        os_animations: e.os_animations,
        gpu_available: e.gpu_ready,
        window_visible: e.window_visible,
        playing: e.playing,
    }
}

/// Karar + tema eşlemesi: tema koridor vermiyorsa sade.
pub fn kind_for(p: &Pick, e: Env, theme: &str) -> FxKind {
    match decide(&build_input(p, e)) {
        FxKind::Exclusive if effect_for_theme(theme).is_none() => FxKind::Plain,
        k => k,
    }
}

#[cfg(any(windows, target_os = "linux"))]
mod live {
    use super::*;
    use crate::fx::{gpu, overlay, sys};
    use crate::MainWindow;
    use slint::ComponentHandle;

    fn gpu_ready() -> bool {
        effect_for_theme(theme()).is_some_and(|e| gpu::installed(e.kit()))
    }

    /// Gereken ekran kartı takımını arka planda kurar: tema birazdan değişebilecekse Kuantum'unkini, yoksa temanınkini.
    fn warm() {
        if THEME_SOON.get() {
            gpu::warm_in_background(Effect::Superposition.kit());
        } else if let Some(e) = effect_for_theme(theme()) {
            gpu::warm_in_background(e.kit());
        }
    }

    /// Kullanıcı bir pakete tıkladı. `apply` seçimi uygular ve arayüzü yazar.
    pub fn on_select(ui: &MainWindow, p: Pick, apply: impl FnOnce()) {
        let w = ui.window();
        let env = Env {
            user_initiated: true,
            os_animations: sys::os_animations_enabled(),
            gpu_ready: gpu_ready(),
            window_visible: w.is_visible() && !w.is_minimized(),
            playing: overlay::is_playing(),
        };
        let kind = kind_for(&p, env, theme());
        // ekran kartı henüz hazır değilse bu sefer sade; bir sonrakine hazırlansın
        if p.next_shared && p.setting_on && gpu::available() && !env.gpu_ready {
            warm();
        }
        tracing::info!(?kind, gpu_hazir = env.gpu_ready, "paket geçişi");
        let old = if kind == FxKind::Exclusive { w.take_snapshot().ok() } else { None };
        apply();
        match (kind, old.zip(effect_for_theme(theme()))) {
            (FxKind::Exclusive, Some((old, effect))) => {
                let started = overlay::start(w, effect, old, Box::new(|| {}));
                if let Err(e) = &started {
                    tracing::warn!(?e, "paket geçişi efekti başlatılamadı");
                }
                if started.is_ok() {
                    let weak = ui.as_weak();
                    slint::Timer::single_shot(NEW_FRAME_AFTER, move || {
                        if !overlay::is_playing() {
                            return;
                        }
                        if let Some(ui) = weak.upgrade() {
                            if let Ok(new) = ui.window().take_snapshot() {
                                overlay::set_new(new);
                            }
                        }
                    });
                } else {
                    plain(ui);
                }
            }
            (FxKind::Exclusive, None) | (FxKind::Plain, _) => plain(ui),
            (FxKind::None, _) => {}
        }
    }

    fn plain(ui: &MainWindow) {
        ui.set_scene_tick(ui.get_scene_tick().wrapping_add(1));
    }

    /// Ekran kartı efekt oynayabilecekken hazır tutulur (kurulması saniyeler sürer; gerekince kurmaya başlansa ilk geçiş kaçar),
    /// gerekmiyorken (pencere gizli, oyun açık, ayar kapalı, vulu paketi yok) bırakılır.
    /// `theme_soon`: tema seçimi açık (ayarlar ya da ilk açılış sorusu), Kuantum'a geçilebilir.
    pub fn keep_ready(want: bool, theme_soon: bool) {
        THEME_SOON.set(theme_soon);
        if want || theme_soon || HOLD.get() {
            warm();
        } else {
            gpu::release();
        }
    }

    thread_local! {
        /// Açılış ya da tema geçişi başlamak üzere (açılışta oynarken de): ekran kartı bırakılmaz.
        static HOLD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
        static THEME_SOON: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    /// Tema seçildi. Kuantum'a geçerken ekran kartı hazırsa iki tema üst üste oynar; değilse yalnız uygulanır.
    pub fn on_theme(ui: &MainWindow, quantum: bool, setting_on: bool, apply: impl FnOnce(), on_end: impl FnOnce() + 'static) {
        let w = ui.window();
        let play = quantum
            && !crate::light::on()
            && setting_on
            && sys::os_animations_enabled()
            && gpu::installed(Effect::Superposition.kit())
            && w.is_visible()
            && !w.is_minimized()
            && !overlay::is_playing();
        let old = if play { w.take_snapshot().ok() } else { None };
        // uygulanan tema ekran kartını bıraktırır; efekt başlayana dek tutulur
        HOLD.set(old.is_some());
        apply();
        let Some(old) = old else { return };
        let started = overlay::start(w, Effect::Superposition, old, Box::new(on_end));
        HOLD.set(false);
        match started {
            Ok(()) => {
                let weak = ui.as_weak();
                slint::Timer::single_shot(NEW_FRAME_AFTER, move || {
                    if let Some(ui) = weak.upgrade() {
                        refresh_screen(&ui);
                    }
                });
            }
            Err(e) => tracing::warn!("tema geçişi oynatılamadı: {e}"),
        }
    }

    /// Kuantum açılışı oynatılabilir mi (animasyonlar açık, ekran kartı yolu var); öyleyse ekran kartı hazırlanmaya başlar.
    pub fn prepare_opening(setting_on: bool) -> bool {
        let can = setting_on && sys::os_animations_enabled() && gpu::available();
        HOLD.set(can);
        if can {
            gpu::warm_in_background(Effect::Opening.kit());
        }
        can
    }

    /// Ekran kartı hazır (`Some(true)`), hazırlanıyor (`Some(false)`) ya da açılış oynatılamaz (`None`).
    pub fn opening_ready() -> Option<bool> {
        (HOLD.get() && gpu::available()).then(|| gpu::installed(Effect::Opening.kit()))
    }

    /// Açılışı ana pencerenin üstünde oynatır: `light` temanın ışığı, `screen` launcher'ın ekranı. Başlamazsa `false`.
    pub fn play_opening(
        ui: &MainWindow,
        light: slint::SharedPixelBuffer<slint::Rgba8Pixel>,
        screen: slint::SharedPixelBuffer<slint::Rgba8Pixel>,
        on_end: impl FnOnce() + 'static,
    ) -> bool {
        let end = Box::new(move || {
            HOLD.set(false);
            on_end();
        });
        match overlay::start(ui.window(), Effect::Opening, light, end) {
            Ok(()) => {
                overlay::set_new(screen);
                true
            }
            Err(e) => {
                tracing::warn!("açılış oynatılamadı: {e}");
                HOLD.set(false);
                false
            }
        }
    }

    /// Açılış sürerken launcher'ın ekranı yenilenir (paketler ve resim bu arada gelmiş olabilir).
    pub fn refresh_screen(ui: &MainWindow) {
        if overlay::is_playing()
            && let Ok(new) = ui.window().take_snapshot()
        {
            overlay::set_new(new);
        }
    }

    /// Açılıştan vazgeçildi.
    pub fn cancel_opening() {
        HOLD.set(false);
    }

    /// Çıkışta: efekt durur, ekran kartı main bitmeden bırakılır. İş parçacığı yerellerinin yıkımına kalırsa
    /// wgpu kendi yerellerine erişemeyip süreci çökertir (çıkış kodu 122).
    pub fn shutdown() {
        overlay::stop();
        gpu::release();
    }
}

#[cfg(any(windows, target_os = "linux"))]
pub use live::{cancel_opening, keep_ready, on_select, on_theme, opening_ready, play_opening, prepare_opening, refresh_screen, shutdown};

/// Ekran kartı yolu olmayan platformlar: her zaman sade.
#[cfg(not(any(windows, target_os = "linux")))]
pub fn on_select(ui: &crate::MainWindow, p: Pick, apply: impl FnOnce()) {
    let _ = p;
    apply();
    ui.set_scene_tick(ui.get_scene_tick().wrapping_add(1));
}

#[cfg(not(any(windows, target_os = "linux")))]
pub fn keep_ready(_want: bool, _theme_soon: bool) {}

#[cfg(not(any(windows, target_os = "linux")))]
pub fn on_theme(_ui: &crate::MainWindow, _quantum: bool, _setting_on: bool, apply: impl FnOnce(), _on_end: impl FnOnce() + 'static) {
    apply();
}

#[cfg(not(any(windows, target_os = "linux")))]
pub fn shutdown() {}

#[cfg(not(any(windows, target_os = "linux")))]
mod no_opening {
    type Buf = slint::SharedPixelBuffer<slint::Rgba8Pixel>;
    pub fn prepare_opening(_setting_on: bool) -> bool {
        false
    }
    pub fn opening_ready() -> Option<bool> {
        None
    }
    pub fn play_opening(_ui: &crate::MainWindow, _light: Buf, _screen: Buf, _on_end: impl FnOnce() + 'static) -> bool {
        false
    }
    pub fn refresh_screen(_ui: &crate::MainWindow) {}
    pub fn cancel_opening() {}
}
#[cfg(not(any(windows, target_os = "linux")))]
pub use no_opening::*;

#[cfg(test)]
mod tests {
    use super::*;

    fn pick() -> Pick {
        Pick { prev: Some("a".into()), next: Some("b".into()), next_shared: true, setting_on: true }
    }

    fn env() -> Env {
        Env { user_initiated: true, os_animations: true, gpu_ready: true, window_visible: true, playing: false }
    }

    #[test]
    fn each_theme_has_its_own_effect() {
        assert_eq!(effect_for_theme("vulu"), Some(Effect::Corridor));
        assert_eq!(effect_for_theme("kuantum"), Some(Effect::Sculpture));
        assert_eq!(effect_for_theme("neon"), None);
    }

    #[test]
    fn shared_pack_with_ready_gpu_is_corridor() {
        assert_eq!(kind_for(&pick(), env(), "vulu"), FxKind::Exclusive);
    }

    #[test]
    fn other_theme_falls_back_to_plain() {
        assert_eq!(kind_for(&pick(), env(), "neon"), FxKind::Plain);
    }

    #[test]
    fn second_select_while_playing_is_plain() {
        let e = Env { playing: true, ..env() };
        assert_eq!(kind_for(&pick(), e, "vulu"), FxKind::Plain);
    }

    #[test]
    fn gpu_not_ready_is_plain() {
        let e = Env { gpu_ready: false, ..env() };
        assert_eq!(kind_for(&pick(), e, "vulu"), FxKind::Plain);
    }

    #[test]
    fn startup_selection_not_user_initiated_is_none() {
        let e = Env { user_initiated: false, ..env() };
        assert_eq!(kind_for(&pick(), e, "vulu"), FxKind::None);
    }
}
