//! Seçimi efekte bağlayan ince katman: karar girdisini kurar, koridoru ya da sade geçişi başlatır,
//! fare bir vulu paketinin üstüne gelince ekran kartını önceden ısıtır.

use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, Instant};

use super::decide::{FxInput, FxKind, decide};

/// Bugünkü tema. Tema seçimi gelince ayardan okunur.
pub const THEME: &str = "vulu";

/// Yeni karenin alınma gecikmesi: arayüzdeki kısa animasyonlar (kart arka planı) bitsin.
const NEW_FRAME_AFTER: Duration = Duration::from_millis(250);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    Corridor,
}

/// Temanın vulu paketine geçişte oynattığı efekt (§8). Yeni tema kendi efektini buraya ekler.
pub fn effect_for_theme(theme: &str) -> Option<Effect> {
    match theme {
        "vulu" => Some(Effect::Corridor),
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

thread_local! {
    /// Paket klasörü → son koridorun oynadığı an.
    static LAST: RefCell<HashMap<String, Instant>> = RefCell::new(HashMap::new());
}

pub fn record(folder: &str, at: Instant) {
    LAST.with(|m| m.borrow_mut().insert(folder.to_string(), at));
}

pub fn since(folder: &str, now: Instant) -> Option<Duration> {
    LAST.with(|m| m.borrow().get(folder).map(|t| now.saturating_duration_since(*t)))
}

pub fn build_input<'a>(p: &'a Pick, e: Env, since_last: Option<Duration>) -> FxInput<'a> {
    FxInput {
        prev: p.prev.as_deref(),
        next: p.next.as_deref(),
        next_shared: p.next_shared,
        user_initiated: e.user_initiated,
        setting_on: p.setting_on,
        os_animations: e.os_animations,
        gpu_available: e.gpu_ready,
        window_visible: e.window_visible,
        since_last_corridor: since_last,
        playing: e.playing,
    }
}

/// Karar + tema eşlemesi: tema koridor vermiyorsa sade.
pub fn kind_for(p: &Pick, e: Env, now: Instant, theme: &str) -> FxKind {
    let since_last = p.next.as_deref().and_then(|f| since(f, now));
    match decide(&build_input(p, e, since_last)) {
        FxKind::Corridor if effect_for_theme(theme).is_none() => FxKind::Plain,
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
        gpu::available() && gpu::installed()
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
        let now = Instant::now();
        let kind = kind_for(&p, env, now, THEME);
        // ekran kartı henüz hazır değilse bu sefer sade; bir sonrakine hazırlansın
        if p.next_shared && p.setting_on && gpu::available() && !env.gpu_ready {
            gpu::warm_in_background();
        }
        tracing::info!(?kind, gpu_hazir = env.gpu_ready, "paket geçişi");
        let old = if kind == FxKind::Corridor { w.take_snapshot().ok() } else { None };
        apply();
        match (kind, old) {
            (FxKind::Corridor, Some(old)) => {
                let started = overlay::start(w, old, Box::new(|| {}));
                if let Err(e) = &started {
                    tracing::warn!(?e, "koridor başlatılamadı");
                }
                if started.is_ok() {
                    if let Some(f) = p.next.as_deref() {
                        record(f, now);
                    }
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
            (FxKind::Corridor, None) | (FxKind::Plain, _) => plain(ui),
            (FxKind::None, _) => {}
        }
    }

    fn plain(ui: &MainWindow) {
        ui.set_scene_tick(ui.get_scene_tick().wrapping_add(1));
    }

    /// Fare bir paket kartının üstüne geldi: vulu paketiyse ekran kartı arka planda hazırlanır.
    pub fn on_hover(shared: bool, setting_on: bool) {
        if !shared || !setting_on || effect_for_theme(THEME).is_none() {
            return;
        }
        if !gpu::available() || gpu::installed() || overlay::is_playing() {
            return;
        }
        gpu::warm_in_background();
        // kullanılmazsa bırakılsın (30 sn + pay)
        slint::Timer::single_shot(Duration::from_secs(31), || gpu::release_if_idle(Instant::now()));
    }
}

#[cfg(any(windows, target_os = "linux"))]
pub use live::{on_hover, on_select};

/// Ekran kartı yolu olmayan platformlar: her zaman sade.
#[cfg(not(any(windows, target_os = "linux")))]
pub fn on_select(ui: &crate::MainWindow, p: Pick, apply: impl FnOnce()) {
    let _ = p;
    apply();
    ui.set_scene_tick(ui.get_scene_tick().wrapping_add(1));
}

#[cfg(not(any(windows, target_os = "linux")))]
pub fn on_hover(_shared: bool, _setting_on: bool) {}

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
    fn theme_mapping_vulu_is_corridor_other_is_none() {
        assert_eq!(effect_for_theme("vulu"), Some(Effect::Corridor));
        assert_eq!(effect_for_theme("neon"), None);
    }

    #[test]
    fn shared_pack_with_ready_gpu_is_corridor() {
        assert_eq!(kind_for(&pick(), env(), Instant::now(), "vulu"), FxKind::Corridor);
    }

    #[test]
    fn other_theme_falls_back_to_plain() {
        assert_eq!(kind_for(&pick(), env(), Instant::now(), "neon"), FxKind::Plain);
    }

    #[test]
    fn second_select_while_playing_is_plain() {
        let e = Env { playing: true, ..env() };
        assert_eq!(kind_for(&pick(), e, Instant::now(), "vulu"), FxKind::Plain);
    }

    #[test]
    fn gpu_not_ready_is_plain() {
        let e = Env { gpu_ready: false, ..env() };
        assert_eq!(kind_for(&pick(), e, Instant::now(), "vulu"), FxKind::Plain);
    }

    #[test]
    fn records_corridor_time_per_folder() {
        let t0 = Instant::now();
        record("rec-b", t0);
        assert_eq!(since("rec-b", t0 + Duration::from_secs(10)), Some(Duration::from_secs(10)));
        assert_eq!(since("rec-c", t0), None);
    }

    #[test]
    fn recent_corridor_on_same_pack_is_plain() {
        let now = Instant::now();
        let p = Pick { next: Some("cool-b".into()), ..pick() };
        record("cool-b", now);
        assert_eq!(kind_for(&p, env(), now + Duration::from_secs(60), "vulu"), FxKind::Plain);
    }

    #[test]
    fn startup_selection_not_user_initiated_is_none() {
        let e = Env { user_initiated: false, ..env() };
        assert_eq!(kind_for(&pick(), e, Instant::now(), "vulu"), FxKind::None);
    }
}
