//! Seçimi efekte bağlayan ince katman: karar girdisini kurar, temanın efektini ya da sade geçişi başlatır,
//! fare bir vulu paketinin üstüne gelince ekran kartını önceden ısıtır, iş bitince bırakır.

use std::time::Duration;

use super::decide::{FxInput, FxKind, decide};

/// Açık tema.
pub fn theme() -> &'static str {
    if crate::light::on() { "kuantum" } else { "vulu" }
}

/// Yeni karenin alınma gecikmesi: arka plan resmi (backdrop.rs) hazırlanıp belirsin.
const NEW_FRAME_AFTER: Duration = Duration::from_millis(700);
/// Kısa efektler (sayfa) için ilk yeni kare, ondan önce de bekleme örtüsünün kalkması.
const FIRST_FRAME_AFTER: Duration = Duration::from_millis(380);
const VEIL_OFF_AFTER: Duration = Duration::from_millis(300);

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
    /// vulu temasına geçiş: eski ekran kâğıt gibi çevrilir.
    Page,
}

#[cfg(any(windows, target_os = "linux"))]
impl Effect {
    pub fn kit(self) -> super::gpu::Kit {
        match self {
            Effect::Corridor => super::gpu::Kit::Koridor,
            Effect::Sculpture | Effect::Opening | Effect::Superposition | Effect::Page => super::gpu::Kit::Kuantum,
        }
    }

    /// Takımın gölgelendiricisindeki `mode`.
    pub fn mode(self) -> u32 {
        match self {
            Effect::Corridor | Effect::Sculpture => 1,
            Effect::Opening => 2,
            Effect::Superposition => 3,
            Effect::Page => 4,
        }
    }

    /// Oynatılan zaman aralığı (sn). Açılışın başındaki çizgiyi ekran kartı hazırlanırken arayüz çizer (`light_line.slint`).
    pub fn span(self) -> (f32, f32) {
        match self {
            Effect::Corridor => (0.0, 3.9),
            Effect::Sculpture => (0.0, 4.3),
            Effect::Opening => (0.5, 3.0),
            Effect::Superposition => (0.0, 2.5),
            Effect::Page => (0.0, 1.72),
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
    /// Ekran kartı yolu var (henüz kurulmamış olabilir).
    pub gpu_usable: bool,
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
        gpu_available: e.gpu_usable,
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
    use std::cell::Cell;
    use std::time::Instant;

    use super::*;
    use crate::fx::{gpu, overlay, sys};
    use crate::MainWindow;
    use slint::ComponentHandle;

    /// Ekran kartı son kullanımdan bu kadar sonra bırakılır.
    const IDLE: Duration = Duration::from_secs(10);
    /// Tıklandığında ekran kartı hazır değilse en çok bu kadar beklenir; eski ekran bu sırada usulca kararır. Oyun
    /// açıkken hazırlık 3 saniyeyi geçebilir.
    const MAX_WAIT: Duration = Duration::from_secs(10);
    /// Efekt sürerken değişen ekran bu kadar sonra, arka arkaya değişenler bir kerede efekte verilir.
    const CHANGE_AFTER: Duration = Duration::from_millis(80);

    thread_local! {
        /// Açılış oynayacak ya da oynuyor: ekran kartı bırakılmaz.
        static HOLD: Cell<bool> = const { Cell::new(false) };
        /// Tıklandı, ekran kartı hazırlanıyor.
        static WAITING: Cell<bool> = const { Cell::new(false) };
        /// Pencere görünür, oyun kapalı, ayar açık: ekran kartı tıklanmadan da hazırlanabilir.
        static ALLOWED: Cell<bool> = const { Cell::new(false) };
        static RELEASE: slint::Timer = slint::Timer::default();
        static WAIT: slint::Timer = slint::Timer::default();
        static CHANGE: slint::Timer = slint::Timer::default();
    }

    /// Bir efekt oynuyor ya da oynamak üzere: arka plan kendi geçişini yapmaz.
    pub fn busy() -> bool {
        HOLD.get() || WAITING.get() || overlay::is_playing()
    }

    fn release_later() {
        RELEASE.with(|t| {
            t.start(slint::TimerMode::SingleShot, IDLE, || {
                if busy() { release_later() } else { gpu::release() }
            })
        });
    }

    fn warm(e: Effect) {
        gpu::warm_in_background(e.kit());
        release_later();
    }

    /// Efekt birazdan istenebilir (fare bir vulu paketinin ya da öteki temanın üstünde): ekran kartı hazırlanmaya başlar.
    fn hint(e: Effect) {
        if ALLOWED.get() && !busy() && gpu::available() && sys::os_animations_enabled() {
            warm(e);
        }
    }

    pub fn hint_pack() {
        if let Some(e) = effect_for_theme(theme()) {
            hint(e);
        }
    }

    pub fn hint_theme() {
        hint(Effect::Superposition);
    }

    /// Kullanıcı bir pakete tıkladı. `apply` seçimi uygular ve arayüzü yazar.
    pub fn on_select(ui: &MainWindow, p: Pick, apply: impl FnOnce()) {
        let w = ui.window();
        let env = Env {
            user_initiated: true,
            os_animations: sys::os_animations_enabled(),
            gpu_usable: gpu::available(),
            window_visible: w.is_visible() && !w.is_minimized(),
            playing: busy(),
        };
        let kind = kind_for(&p, env, theme());
        tracing::info!(?kind, "paket geçişi");
        match (kind, effect_for_theme(theme())) {
            (FxKind::Exclusive, Some(effect)) => run(ui, effect, apply),
            (FxKind::None, _) => apply(),
            _ => {
                apply();
                plain(ui);
            }
        }
    }

    /// Tema seçildi: ekran kartı yolu varsa temanın kendi geçişi oynar, yoksa yalnız uygulanır.
    pub fn on_theme(ui: &MainWindow, quantum: bool, setting_on: bool, apply: impl FnOnce()) {
        let w = ui.window();
        let play = quantum != crate::light::on()
            && setting_on
            && sys::os_animations_enabled()
            && gpu::available()
            && w.is_visible()
            && !w.is_minimized()
            && !busy();
        if play {
            run(ui, if quantum { Effect::Superposition } else { Effect::Page }, apply);
        } else {
            apply();
        }
    }

    /// Eski ekranın görüntüsünü alır, `apply` ile değişikliği uygular ve efekti oynatır. Eski görüntü efekt
    /// başlayana dek örtü olarak durur; ekran kartı hazır değilse bu sırada kararır, hazır olunca efekt o görüntüden başlar; hazırlanamazsa örtü kalkar.
    fn run(ui: &MainWindow, effect: Effect, apply: impl FnOnce()) {
        let Ok(old) = ui.window().take_snapshot() else {
            apply();
            return plain(ui);
        };
        WAITING.set(true);
        warm(effect);
        // yeni ekran, efekt penceresi üste gelmeden bir an bile görünmesin
        let ready = gpu::installed(effect.kit());
        ui.set_veil_picture(slint::Image::from_rgba8(old.clone()));
        ui.set_veil_dim(!ready);
        ui.set_veil(true);
        apply();
        if ready {
            return begin(ui, effect, old);
        }
        drop(old);
        let (weak, since) = (ui.as_weak(), Instant::now());
        WAIT.with(|t| {
            t.start(slint::TimerMode::Repeated, Duration::from_millis(30), move || {
                let Some(ui) = weak.upgrade() else { return };
                let ready = gpu::installed(effect.kit());
                let give_up = !gpu::available() || since.elapsed() > MAX_WAIT || !ui.window().is_visible();
                if !ready && !give_up {
                    // başka temanın takımı hazırlanıyorduysa sıra buna gelir
                    return gpu::warm_in_background(effect.kit());
                }
                WAIT.with(|t| t.stop());
                tracing::info!(ready, ms = since.elapsed().as_millis() as u64, "efekt: ekran kartı beklendi");
                match ui.window().take_snapshot() {
                    Ok(dimmed) if ready => begin(&ui, effect, dimmed),
                    _ => {
                        WAITING.set(false);
                        drop_veil(&ui);
                        plain(&ui);
                    }
                }
            })
        });
    }

    fn begin(ui: &MainWindow, effect: Effect, old: slint::SharedPixelBuffer<slint::Rgba8Pixel>) {
        let started = overlay::start(ui.window(), effect, old, Box::new(release_later));
        WAITING.set(false);
        if let Err(e) = started {
            tracing::warn!("efekt başlatılamadı: {e}");
            drop_veil(ui);
            return plain(ui);
        }
        // örtü efekt penceresinin altında kalkar; görüntü sonraki turda alınır (`take_snapshot` çizicinin "değişti"
        // işaretlerini siler, aynı turda kalkan örtü ekranda kalırdı)
        let weak = ui.as_weak();
        slint::Timer::single_shot(VEIL_OFF_AFTER, move || {
            if let Some(ui) = weak.upgrade() {
                drop_veil(&ui);
            }
        });
        for after in [FIRST_FRAME_AFTER, NEW_FRAME_AFTER] {
            let weak = ui.as_weak();
            slint::Timer::single_shot(after, move || {
                if let Some(ui) = weak.upgrade() {
                    refresh_screen(&ui);
                }
            });
        }
    }

    fn drop_veil(ui: &MainWindow) {
        ui.set_veil(false);
        ui.set_veil_picture(slint::Image::default());
    }

    fn plain(ui: &MainWindow) {
        ui.set_scene_tick(ui.get_scene_tick().wrapping_add(1));
    }

    /// Pencere gizlenince, oyun açılınca ya da ayar kapanınca ekran kartı hemen bırakılır.
    pub fn allow(on: bool) {
        ALLOWED.set(on);
        if !on && !busy() {
            gpu::release();
        }
    }

    /// Kuantum açılışı oynatılabilir mi (animasyonlar açık, ekran kartı yolu var); öyleyse ekran kartı hazırlanmaya başlar.
    pub fn prepare_opening(setting_on: bool) -> bool {
        let can = setting_on && sys::os_animations_enabled() && gpu::available();
        HOLD.set(can);
        if can {
            warm(Effect::Opening);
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

    /// Launcher'ın ekranı değişti (resim hazırlandı, çekirdekten haber geldi). Efekt sürüyorsa yeni hâlini alır: bitince
    /// alttan başka bir ekran çıkmaz.
    pub fn screen_changed(ui: &MainWindow) {
        if !overlay::is_playing() {
            return;
        }
        let weak = ui.as_weak();
        CHANGE.with(|t| {
            t.start(slint::TimerMode::SingleShot, CHANGE_AFTER, move || {
                // örtü ya da açılış çizgisi daha duruyorsa kalktıktan sonra zaten yeni görüntü alınır
                if let Some(ui) = weak.upgrade().filter(|ui| !ui.get_veil() && !ui.get_opening()) {
                    refresh_screen(&ui);
                }
            })
        });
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
pub use live::{allow, busy, cancel_opening, hint_pack, hint_theme, on_select, on_theme, opening_ready, play_opening, prepare_opening, refresh_screen, screen_changed, shutdown};

/// Ekran kartı yolu olmayan platformlar: her zaman sade.
#[cfg(not(any(windows, target_os = "linux")))]
pub fn on_select(ui: &crate::MainWindow, p: Pick, apply: impl FnOnce()) {
    let _ = p;
    apply();
    ui.set_scene_tick(ui.get_scene_tick().wrapping_add(1));
}

#[cfg(not(any(windows, target_os = "linux")))]
pub fn on_theme(_ui: &crate::MainWindow, _quantum: bool, _setting_on: bool, apply: impl FnOnce()) {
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
    pub fn screen_changed(_ui: &crate::MainWindow) {}
    pub fn allow(_on: bool) {}
    pub fn busy() -> bool {
        false
    }
    pub fn hint_pack() {}
    pub fn hint_theme() {}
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
        Env { user_initiated: true, os_animations: true, gpu_usable: true, window_visible: true, playing: false }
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
    fn without_gpu_is_plain() {
        let e = Env { gpu_usable: false, ..env() };
        assert_eq!(kind_for(&pick(), e, "vulu"), FxKind::Plain);
    }

    #[test]
    fn startup_selection_not_user_initiated_is_none() {
        let e = Env { user_initiated: false, ..env() };
        assert_eq!(kind_for(&pick(), e, "vulu"), FxKind::None);
    }
}
