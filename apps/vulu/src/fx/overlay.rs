//! Efekt penceresi (tasarım §2, §3): efekt, launcher'ın iç alanının tam üstünde açılan geçici, kenarsız bir
//! winit penceresinde, `gpu::Gpu` ile çizilir.
//!
//! - Pencere Slint'in winit olay döngüsünde `invoke_from_active_event_loop` ile açılır; olaylarını `Handler`
//!   (Slint'e takılan `CustomApplicationHandler`) işler. Efekt penceresi Slint'in bildiği bir pencere değildir.
//! - Bütün durum arayüz iş parçacığında, thread-local `STATE`te. `start` ile `stop` arası "oynuyor" sayılır
//!   (pencere henüz açılmamış olsa da).
//! - İlk kare gizli pencereye çizilir, **sonra** pencere gösterilir: boş/siyah kare görünmez.
//! - Efekt bitince (`stop`) pencere, yüzey ve kare dokuları bırakılır; `Rc<Gpu>` tutulmaz ki
//!   `gpu::release` cihazı bırakabilsin.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use slint::winit_030::winit;
use slint::winit_030::{CustomApplicationHandler, EventResult, WinitWindowAccessor as _};
use slint::{Rgba8Pixel, SharedPixelBuffer};
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, WindowEvent};
use winit::event_loop::ActiveEventLoop;
use winit::window::{Window, WindowId};

use super::gpu::{self, FxError, Gpu};
use super::trigger::Effect;

/// Odak ne ana pencerede ne efekt penceresinde kalırsa bu kadar beklenip efekt bitirilir
/// (odak iki pencere arasında geçerken arada bir an hiçbiri odaklı değildir).
const FOCUS_GRACE: Duration = Duration::from_millis(50);

/// Efekt bitince alttaki pencerenin çizdiği karenin ekrana gelmesi için.
const END_AFTER: Duration = Duration::from_millis(35);
/// Alttaki pencere çizmese de efekt en geç bu kadar sonra kapanır.
const END_LATEST: Duration = Duration::from_millis(250);

/// Atlanan efekt bu sürede yeni ekrana solar.
const SKIP_FADE: Duration = Duration::from_millis(380);
/// Solma en erken bu anda başlar: yeni ekranın görüntüsü alınmış ve alttaki pencere onu çizmiş olsun.
const SKIP_FROM: Duration = Duration::from_millis(420);

/// Atlanan efektin solma oranı (0 … 1). `skipped`: atlama istendiğinde efektin yaşı.
fn skip_fade(age: Duration, skipped: Duration) -> f32 {
    let t = (age.saturating_sub(skipped.max(SKIP_FROM)).as_secs_f32() / SKIP_FADE.as_secs_f32()).min(1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Oynayan efektin durumu (arayüz iş parçacığında, `STATE`te).
pub struct Overlay {
    /// Bu oynatmanın kimliği: geç gelen olay döngüsü işleri ve zamanlayıcılar eski oynatmaya dokunmasın.
    session: u64,
    effect: Effect,
    /// Ana (launcher) penceresi; odak ona döner. Testteki sahte kurulumda yok.
    main: Option<Arc<Window>>,
    main_id: Option<WindowId>,
    /// Açılacak efekt penceresinin konumu/boyutu (fiziksel piksel).
    rect: (PhysicalPosition<i32>, PhysicalSize<u32>),
    /// Efekt penceresi ve yüzeyi (`open` doldurur). Yüzey pencereden önce bırakılır (alan sırası).
    surface: Option<wgpu::Surface<'static>>,
    window: Option<Arc<Window>>,
    gpu: Option<Rc<Gpu>>,
    /// `set_new` için eski kare (`Gpu::set_frames` ikisini birlikte ister; paylaşımlı arabellek, kopya değil).
    old: Option<SharedPixelBuffer<Rgba8Pixel>>,
    /// İlk karenin gösterildiği an (t = 0).
    started: Option<Instant>,
    /// Atlama istendiğinde efektin yaşı.
    skipped: Option<Duration>,
    /// Efekt bitti: son kare, alttaki pencere kendini çizene kadar durur.
    ending: bool,
    main_focused: bool,
    overlay_focused: bool,
    on_end: Option<Box<dyn FnOnce()>>,
}

thread_local! {
    static STATE: RefCell<Option<Overlay>> = const { RefCell::new(None) };
    static SESSION: Cell<u64> = const { Cell::new(0) };
    /// `Handler` olay döngüsüne takılı mı (ilk `new_events`te işaretlenir). Takılı değilse efekt penceresinin olaylarını
    /// işleyen olmaz; pencere hiç açılmaz.
    static HOOKED: Cell<bool> = const { Cell::new(false) };
}

/// Efekt penceresinin konumu ve boyutu: ana pencerenin iç alanı, fiziksel pikselde, aynen (ölçek uygulanmaz).
pub fn overlay_rect(
    inner_pos: PhysicalPosition<i32>,
    inner_size: PhysicalSize<u32>,
) -> (PhysicalPosition<i32>, PhysicalSize<u32>) {
    (inner_pos, inner_size)
}

/// Efekti başlatır: `old` ana pencerenin şimdiki görüntüsü (fiziksel piksel). Pencere olay döngüsünün bir sonraki
/// turunda açılır. Isınmış bir `Gpu` yoksa, zaten oynuyorsa ya da ana pencereye erişilemezse `Err` döner; o zaman
/// `on_end` çağrılmaz (çağıran sade geçişe düşer). `Ok` dönerse `on_end` efekt bitince tam bir kez çağrılır.
pub fn start(main: &slint::Window, effect: Effect, old: SharedPixelBuffer<Rgba8Pixel>, on_end: Box<dyn FnOnce()>) -> Result<(), FxError> {
    if is_playing() {
        return Err(FxError::Surface("efekt zaten oynuyor".into()));
    }
    // engelleyici yol yok: yalnız önceden ısınmış tekil kullanılır (`warm` kuruluysa hemen döner)
    if !HOOKED.with(Cell::get) {
        return Err(FxError::Surface("olay işleyicisi takılı değil".into()));
    }
    if !gpu::installed(effect.kit()) {
        return Err(FxError::Device("ekran kartı hazır değil".into()));
    }
    let main_window = main_winit_window(main).ok_or_else(|| FxError::Surface("ana pencereye erişilemedi".into()))?;
    let inner_pos = main_window.inner_position().map_err(|e| FxError::Surface(format!("ana pencere konumu: {e}")))?;
    let rect = overlay_rect(inner_pos, main_window.inner_size());
    let g = gpu::warm(effect.kit())?;
    g.set_play(effect.mode(), main.scale_factor());
    g.set_frames(&old, None);

    let session = SESSION.with(|s| {
        s.set(s.get() + 1);
        s.get()
    });
    let main_focused = main_window.has_focus();
    STATE.with(|s| {
        *s.borrow_mut() = Some(Overlay {
            session,
            effect,
            main_id: Some(main_window.id()),
            main: Some(main_window),
            rect,
            surface: None,
            window: None,
            gpu: Some(g),
            old: Some(old),
            started: None,
            skipped: None,
            ending: false,
            main_focused,
            overlay_focused: false,
            on_end: Some(on_end),
        })
    });
    if let Err(e) = slint::winit_030::invoke_from_active_event_loop(move |el| open(el, session)) {
        // açılamadı: hiç başlamamış say (on_end çağrılmaz)
        if let Some(st) = STATE.with(|s| s.borrow_mut().take())
            && let Some(g) = &st.gpu
        {
            g.clear_frames();
        }
        return Err(FxError::Surface(format!("olay döngüsü: {e}")));
    }
    Ok(())
}

/// Yeni kareyi (seçimden ~250 ms sonra alınan görüntü) verir. Oynamıyorsa bir şey yapmaz.
pub fn set_new(new: SharedPixelBuffer<Rgba8Pixel>) {
    STATE.with(|s| {
        if let Some(st) = s.borrow().as_ref()
            && let (Some(g), Some(old)) = (&st.gpu, &st.old)
        {
            g.set_frames(old, Some(&new));
        }
    });
}

/// Kullanıcı efekti atladı: kesilmez, yeni ekrana yumuşakça solup biter. Sonraki istekler bir şey değiştirmez.
fn skip() {
    STATE.with(|s| {
        if let Some(st) = s.borrow_mut().as_mut()
            && st.skipped.is_none()
        {
            st.skipped = Some(st.started.map_or(Duration::ZERO, |t| t.elapsed()));
        }
    });
}

/// Efekt sürerken alttaki pencere çizilmemiş olabilir (Windows sırayı sürekli çizilen efekte verir); hemen kapanırsa bir an
/// eski ekran görünür. Onun için önce alttaki pencere çizdirilir, efekt onun ardından kapanır.
fn finish() {
    let session = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let st = s.as_mut().filter(|st| !st.ending)?;
        st.ending = true;
        if let Some(m) = &st.main {
            m.request_redraw();
        }
        Some(st.session)
    });
    if let Some(session) = session {
        stop_later(session, END_LATEST);
    }
}

fn stop_later(session: u64, after: Duration) {
    slint::Timer::single_shot(after, move || {
        if STATE.with(|s| s.borrow().as_ref().is_some_and(|st| st.session == session)) {
            stop();
        }
    });
}

/// Efekti hemen bitirir (idempotent): pencereyi ve yüzeyi bırakır, gerekiyorsa odağı ana pencereye verir, `on_end`
/// çağrılır.
pub fn stop() {
    // önce durum dışarı alınır: `on_end` içinden yeniden `is_playing`/`start` çağrılabilir
    let Some(mut st) = STATE.with(|s| s.borrow_mut().take()) else {
        return;
    };
    tracing::info!(effect = ?st.effect, ms = st.started.map_or(0, |t| t.elapsed().as_millis() as u64), skipped = st.skipped.is_some(), "efekt bitti");
    // odak efekt penceresindeyse ana pencereye döner; başka uygulamaya geçildiyse odak çalınmaz
    let give_focus = st.window.as_ref().is_some_and(|w| w.has_focus());
    // pencere gizlenmeden önce: etkin pencere gizlenince Windows bir an başka bir uygulamayı öne getirebilir
    if let Some(m) = st.main.take()
        && give_focus
    {
        m.focus_window();
    }
    if let Some(w) = &st.window {
        w.set_visible(false);
    }
    st.surface.take();
    st.window.take();
    if let Some(g) = st.gpu.take() {
        g.clear_frames();
    }
    st.old.take();
    if let Some(f) = st.on_end.take() {
        f();
    }
}

/// `start` ile `stop` arası true.
pub fn is_playing() -> bool {
    STATE.with(|s| s.borrow().is_some())
}

/// Testte pencere ve ekran kartı olmadan "oynuyor" durumu kurar.
#[cfg(test)]
fn fake_start(on_end: Box<dyn FnOnce()>) {
    STATE.with(|s| {
        *s.borrow_mut() = Some(Overlay {
            session: 0,
            effect: Effect::Corridor,
            main: None,
            main_id: None,
            rect: (PhysicalPosition::new(0, 0), PhysicalSize::new(1, 1)),
            surface: None,
            window: None,
            gpu: None,
            old: None,
            started: None,
            skipped: None,
            ending: false,
            main_focused: true,
            overlay_focused: false,
            on_end: Some(on_end),
        })
    });
}

/// Ana pencerenin winit penceresi. Pencere oluşturulmuşsa gelecek ilk yoklamada hazırdır; değilse `None`.
fn main_winit_window(main: &slint::Window) -> Option<Arc<Window>> {
    use std::future::Future as _;
    use std::task::{Context, Poll, Waker};
    let fut = std::pin::pin!(main.winit_window());
    match fut.poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(Ok(w)) => Some(w),
        _ => None,
    }
}

/// Ana pencere için: bu olay efekti bitirir mi (taşındı, boyutlandı, küçültüldü/örtüldü, kapatılıyor).
fn main_event_ends(e: &WindowEvent) -> bool {
    matches!(e, WindowEvent::Moved(_) | WindowEvent::Resized(_) | WindowEvent::Occluded(true) | WindowEvent::CloseRequested)
}

/// `render` hatası: cihaz kaybı oturumun geri kalanında ekran kartını kapatır; her durumda efekt biter.
fn fail(e: FxError) {
    tracing::warn!("paket geçişi efekti durdu: {e}");
    if matches!(e, FxError::Lost) {
        gpu::mark_failed();
    }
    stop();
}

/// Olay döngüsünde: efekt penceresini açar, yüzeyi kurar, ilk kareyi gizliyken çizer, sonra gösterir.
fn open(el: &ActiveEventLoop, session: u64) {
    let prepared = STATE.with(|s| {
        let s = s.borrow();
        let st = s.as_ref().filter(|st| st.session == session && st.window.is_none())?;
        Some((st.rect, st.main.clone(), st.gpu.clone(), st.effect.span().0, st.main_focused))
    });
    // arada durduysa (ya da yeni bir oynatma başladıysa) bir şey yapma
    let Some((rect, main, Some(g), from, focus)) = prepared else {
        return;
    };
    match create(el, rect, main.as_deref(), &g) {
        Ok((window, surface)) => {
            let size = window.inner_size();
            if let Err(e) = g.render(&surface, (size.width, size.height), from) {
                drop(surface);
                drop(window);
                fail(e);
                return;
            }
            window.set_visible(true);
            // launcher önde değilken odak çalınmaz
            if focus {
                window.focus_window();
            }
            tracing::debug!(
                "paket geçişi efekti: pencere {:?} {:?}, ana iç alan {:?}",
                window.inner_position().ok(),
                size,
                rect
            );
            window.request_redraw();
            STATE.with(|s| {
                if let Some(st) = s.borrow_mut().as_mut() {
                    st.surface = Some(surface);
                    st.window = Some(window);
                    st.started = Some(Instant::now());
                }
            });
        }
        Err(e) => fail(e),
    }
}

/// Gizli, kenarsız, görev çubuğunda görünmeyen ve ana pencerenin sahipliğindeki efekt penceresi ile yüzeyi.
fn create(
    el: &ActiveEventLoop,
    (pos, size): (PhysicalPosition<i32>, PhysicalSize<u32>),
    main: Option<&Window>,
    g: &Gpu,
) -> Result<(Arc<Window>, wgpu::Surface<'static>), FxError> {
    let attrs = Window::default_attributes()
        .with_title("vulu")
        .with_decorations(false)
        .with_resizable(false)
        .with_visible(false)
        .with_position(pos)
        .with_inner_size(size);
    let attrs = platform_attributes(attrs, main);
    let window = Arc::new(el.create_window(attrs).map_err(|e| FxError::Surface(format!("pencere: {e}")))?);
    no_system_animation(&window);
    if main.is_none_or(|m| !m.is_maximized()) {
        crate::chrome::round(&window);
    }
    let surface = g
        .instance()
        .create_surface(window.clone())
        .map_err(|e| FxError::Surface(format!("yüzey oluşturulamadı: {e}")))?;
    Ok((window, surface))
}

/// Windows pencere açılıp kapanırken kendi büyüme/sönme animasyonunu oynatır; efekt bitince ikinci bir geçiş gibi görünür.
#[cfg(windows)]
fn no_system_animation(w: &Window) {
    use winit::raw_window_handle::{HasWindowHandle as _, RawWindowHandle};
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_TRANSITIONS_FORCEDISABLED, DwmSetWindowAttribute};
    let Ok(h) = w.window_handle() else { return };
    let RawWindowHandle::Win32(h) = h.as_raw() else { return };
    let on: i32 = 1;
    // SAFETY: geçerli pencere tutamacı ve 4 baytlık BOOL; hata yok sayılır
    unsafe {
        DwmSetWindowAttribute(h.hwnd.get() as _, DWMWA_TRANSITIONS_FORCEDISABLED as u32, (&on as *const i32).cast(), 4);
    }
}

#[cfg(not(windows))]
fn no_system_animation(_w: &Window) {}

/// Windows: görev çubuğunda yok, ana pencerenin sahipliğinde (ana pencere öne gelince onunla gelir, hep üstünde kalır).
#[cfg(windows)]
fn platform_attributes(attrs: winit::window::WindowAttributes, main: Option<&Window>) -> winit::window::WindowAttributes {
    use winit::platform::windows::WindowAttributesExtWindows as _;
    use winit::raw_window_handle::{HasWindowHandle as _, RawWindowHandle};
    let attrs = attrs.with_skip_taskbar(true);
    let owner = main.and_then(|m| m.window_handle().ok()).and_then(|h| match h.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
        _ => None,
    });
    match owner {
        Some(hwnd) => attrs.with_owner_window(hwnd),
        None => attrs,
    }
}

/// Linux (yalnız X11; Wayland'de efekt hiç açılmaz, `gpu::available`): pencere yöneticisi yerleştirmesin ve görev
/// çubuğunda görünmesin diye "override-redirect". Böyle bir pencere klavye odağı almaz; tuşla atlama ana pencere
/// üzerinden yakalanır (`Handler`).
#[cfg(target_os = "linux")]
fn platform_attributes(attrs: winit::window::WindowAttributes, _main: Option<&Window>) -> winit::window::WindowAttributes {
    use winit::platform::x11::WindowAttributesExtX11 as _;
    attrs.with_override_redirect(true)
}

/// Olayın geldiği pencere: efekt penceresi mi, ana pencere mi (oynamıyorsa hiçbiri).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    Overlay,
    Main,
}

fn role_of(id: WindowId) -> Option<Role> {
    STATE.with(|s| {
        let s = s.borrow();
        let st = s.as_ref()?;
        if st.window.as_ref().is_some_and(|w| w.id() == id) {
            Some(Role::Overlay)
        } else if st.main_id == Some(id) {
            Some(Role::Main)
        } else {
            None
        }
    })
}

/// Odak değişti; iki pencere de odaksız kalırsa `FOCUS_GRACE` sonra (hâlâ öyleyse) efekt solarak biter.
fn focus_changed(role: Role, focused: bool) {
    let session = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let st = s.as_mut()?;
        match role {
            Role::Overlay => st.overlay_focused = focused,
            Role::Main => st.main_focused = focused,
        }
        Some(st.session)
    });
    let Some(session) = session else { return };
    if focused {
        return;
    }
    slint::Timer::single_shot(FOCUS_GRACE, move || {
        let lost = STATE.with(|s| {
            s.borrow().as_ref().is_some_and(|st| st.session == session && !st.main_focused && !st.overlay_focused)
        });
        if lost {
            tracing::info!("efekt soluyor: odak başka uygulamaya geçti");
            skip();
        }
    });
}

/// Efekt penceresinde yeniden çizim: süre dolduysa biter, değilse bir kare çizip sonrakini ister.
fn redraw() {
    let result = STATE.with(|s| {
        let s = s.borrow();
        let st = s.as_ref().filter(|st| !st.ending)?;
        let (Some(w), Some(surface), Some(g), Some(started)) = (&st.window, &st.surface, &st.gpu, st.started) else {
            return None;
        };
        let (from, to) = st.effect.span();
        let age = started.elapsed();
        let t = from + age.as_secs_f32();
        let fade = st.skipped.map_or(0.0, |at| skip_fade(age, at));
        g.set_fade(fade);
        if t >= to || fade >= 1.0 {
            return Some(Ok(false));
        }
        let size = w.inner_size();
        Some(g.render(surface, (size.width, size.height), t).map(|()| {
            w.request_redraw();
            true
        }))
    });
    match result {
        Some(Ok(false)) => finish(),
        Some(Err(e)) => fail(e),
        _ => {}
    }
}

/// Slint'in winit olay döngüsüne takılan işleyici. Efekt penceresinin olaylarını kendisi işler; diğer bütün olayları
/// Slint'e bırakır (ana pencerenin efekti bitiren olayları da Slint'e gider).
#[derive(Default)]
pub struct Handler;

impl CustomApplicationHandler for Handler {
    fn window_event(
        &mut self,
        _event_loop: &ActiveEventLoop,
        window_id: WindowId,
        _winit_window: Option<&Window>,
        _slint_window: Option<&slint::Window>,
        event: &WindowEvent,
    ) -> EventResult {
        let Some(role) = role_of(window_id) else {
            return EventResult::Propagate;
        };
        match role {
            Role::Overlay => {
                match event {
                    WindowEvent::MouseInput { state: ElementState::Pressed, .. }
                    | WindowEvent::KeyboardInput { event: winit::event::KeyEvent { state: ElementState::Pressed, .. }, .. } => skip(),
                    WindowEvent::CloseRequested => stop(),
                    WindowEvent::RedrawRequested => redraw(),
                    WindowEvent::Focused(f) => focus_changed(Role::Overlay, *f),
                    _ => {}
                }
                // Slint bu pencereyi tanımaz; hiçbir olayı ona gitmez
                EventResult::PreventDefault
            }
            Role::Main => {
                if main_event_ends(event) {
                    tracing::info!(?event, "efekt bitti: ana pencere değişti");
                    stop();
                    return EventResult::Propagate;
                }
                match event {
                    // Slint bu olayın ardından çizer; efekt, çizilen kare ekrana gelince kapanır
                    WindowEvent::RedrawRequested => {
                        if let Some(session) = STATE.with(|s| s.borrow().as_ref().filter(|st| st.ending).map(|st| st.session)) {
                            stop_later(session, END_AFTER);
                        }
                        EventResult::Propagate
                    }
                    WindowEvent::Focused(f) => {
                        focus_changed(Role::Main, *f);
                        EventResult::Propagate
                    }
                    // efekt sırasında seçim değiştirilemez: ana pencereye ulaşan tıklama/tuş (ör. X11'de odak ana
                    // pencerede kalır) efekti atlatır ve arayüze gitmez
                    WindowEvent::MouseInput { state: ElementState::Pressed, .. }
                    | WindowEvent::KeyboardInput { event: winit::event::KeyEvent { state: ElementState::Pressed, .. }, .. } => {
                        skip();
                        EventResult::PreventDefault
                    }
                    _ => EventResult::Propagate,
                }
            }
        }
    }

    fn new_events(&mut self, _event_loop: &ActiveEventLoop, _cause: winit::event::StartCause) -> EventResult {
        HOOKED.with(|h| h.set(true));
        EventResult::Propagate
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) -> EventResult {
        // olay döngüsü biterken pencere ve yüzey olay döngüsünden önce bırakılsın
        stop();
        EventResult::Propagate
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use slint::winit_030::winit::dpi::{PhysicalPosition, PhysicalSize};
    use slint::winit_030::winit::event::{DeviceId, WindowEvent};
    use std::cell::Cell;
    use std::rc::Rc;

    #[test]
    fn overlay_rect_uses_physical_pixels() {
        let (p, s) = overlay_rect(PhysicalPosition::new(100, 50), PhysicalSize::new(1320, 810));
        assert_eq!(p, PhysicalPosition::new(100, 50));
        assert_eq!(s, PhysicalSize::new(1320, 810));
    }

    #[test]
    fn stop_is_idempotent_and_calls_on_end_once() {
        let n = Rc::new(Cell::new(0));
        let n2 = n.clone();
        fake_start(Box::new(move || n2.set(n2.get() + 1)));
        assert!(is_playing());
        stop();
        stop();
        assert_eq!(n.get(), 1);
        assert!(!is_playing());
    }

    #[test]
    fn finished_effect_stays_until_the_window_below_is_drawn() {
        let n = Rc::new(Cell::new(0));
        let n2 = n.clone();
        fake_start(Box::new(move || n2.set(n2.get() + 1)));
        finish();
        finish();
        assert!(is_playing(), "son kare hemen kalkmaz");
        assert_eq!(n.get(), 0);
        stop();
        assert_eq!(n.get(), 1);
    }

    #[test]
    fn skipping_fades_instead_of_cutting() {
        const MS: fn(u64) -> Duration = Duration::from_millis;
        // erken tıklama: yeni ekran hazır olana dek solma başlamaz
        assert_eq!(skip_fade(MS(300), MS(100)), 0.0);
        assert_eq!(skip_fade(MS(420), MS(100)), 0.0);
        assert!((skip_fade(MS(610), MS(100)) - 0.5).abs() < 0.01);
        // geç tıklama: hemen başlar
        assert_eq!(skip_fade(MS(2000), MS(2000)), 0.0);
        assert!(skip_fade(MS(2100), MS(2000)) > 0.0);
        assert_eq!(skip_fade(MS(2380), MS(2000)), 1.0);

        let n = Rc::new(Cell::new(0));
        let n2 = n.clone();
        fake_start(Box::new(move || n2.set(n2.get() + 1)));
        skip();
        skip();
        assert!(is_playing(), "atlamak efekti kesmez");
        stop();
        assert_eq!(n.get(), 1);
    }

    #[test]
    fn ends_on_main_hidden() {
        assert!(main_event_ends(&WindowEvent::Moved(PhysicalPosition::new(1, 2))));
        assert!(main_event_ends(&WindowEvent::Resized(PhysicalSize::new(3, 4))));
        assert!(main_event_ends(&WindowEvent::Occluded(true)));
        assert!(main_event_ends(&WindowEvent::CloseRequested));
        assert!(!main_event_ends(&WindowEvent::Occluded(false)));
        let device_id = DeviceId::dummy();
        assert!(!main_event_ends(&WindowEvent::CursorMoved { device_id, position: (5.0, 6.0).into() }));
    }
}
