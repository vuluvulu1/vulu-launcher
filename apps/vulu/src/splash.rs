//! Açılış penceresi ile ana pencere arasındaki devir zamanlaması.

use std::time::Duration;

/// İmzanın atılması: gösterildikten 0,3 sn sonra kalem başlar, harfler ve kuyruk ~2 sn (signature.rs DONE_MS), son
/// harfin mürekkebi ve kısa bir duruş. Çekirdek bundan önce hazır olsa da açılış bu kadar görünür; imza yarıda kesilmez.
pub const MIN_SPLASH: Duration = Duration::from_millis(2700);
/// Çekirdek yavaşsa (ağ) en geç bu sürede ana pencereye geçilir ("Bağlanıyor…").
pub const MAX_SPLASH: Duration = Duration::from_millis(3400);
/// Açılış penceresinin çıkış animasyonu.
pub const EXIT_ANIM: Duration = Duration::from_millis(380);

/// Süreç başından ne zaman devredilmeli. `ready`: çekirdeğin ilk cevabının geldiği an (başlangıçtan itibaren).
pub fn handoff_delay(ready: Option<Duration>) -> Duration {
    match ready {
        Some(r) => r.clamp(MIN_SPLASH, MAX_SPLASH),
        None => MAX_SPLASH,
    }
}

pub fn should_leave(elapsed: Duration, ready: Option<Duration>) -> bool {
    elapsed >= handoff_delay(ready)
}

/// Kuantum açılışındaki çizginin en az ve en çok süresi: bu arada çekirdek, ekran kartı ve resimler hazırlanır.
pub const MIN_LINE: Duration = Duration::from_millis(600);
pub const MAX_LINE: Duration = Duration::from_millis(3400);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineStep {
    Wait,
    /// Efekt oynar.
    Play,
    /// Efektsiz: çizgi söner, ekran görünür.
    Fade,
}

/// `screen`: launcher'ın ekranı hazır. `gpu`: ekran kartı hazır, hazırlanıyor ya da hiç yok (`None`).
pub fn line_step(elapsed: Duration, screen: bool, gpu: Option<bool>) -> LineStep {
    if elapsed < MIN_LINE || (elapsed < MAX_LINE && (!screen || gpu == Some(false))) {
        LineStep::Wait
    } else if gpu == Some(true) {
        LineStep::Play
    } else {
        LineStep::Fade
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn line_waits_for_screen_and_gpu_but_not_forever() {
        assert_eq!(line_step(MS(300), true, Some(true)), LineStep::Wait);
        assert_eq!(line_step(MS(800), true, Some(true)), LineStep::Play);
        assert_eq!(line_step(MS(800), false, Some(true)), LineStep::Wait);
        assert_eq!(line_step(MS(800), true, Some(false)), LineStep::Wait);
        assert_eq!(line_step(MS(800), true, None), LineStep::Fade);
        assert_eq!(line_step(MS(3400), false, Some(false)), LineStep::Fade);
        assert_eq!(line_step(MS(3400), false, Some(true)), LineStep::Play);
    }

    const MS: fn(u64) -> Duration = Duration::from_millis;

    #[test]
    fn splash_hands_off_within_3_4s_when_core_slow() {
        // çekirdek hiç hazır olmadıysa en geç 3,4 sn
        assert_eq!(handoff_delay(None), MS(3400));
        assert_eq!(handoff_delay(Some(MS(3500))), MS(3400));
        // erken hazırsa imza bitene kadar
        assert_eq!(handoff_delay(Some(MS(100))), MIN_SPLASH);
        assert_eq!(handoff_delay(Some(MS(3000))), MS(3000));
    }

    #[test]
    fn should_leave_follows_delay() {
        assert!(!should_leave(MS(500), None));
        assert!(should_leave(MS(3400), None));
        assert!(!should_leave(MS(2600), Some(MS(100))));
        assert!(should_leave(MS(2700), Some(MS(100))));
    }
}

#[cfg(test)]
mod signature_fits {
    /// Açılış, imza bitmeden (kalem + son mürekkep) devretmez.
    #[test]
    fn min_splash_covers_the_signature() {
        let need = super::super::SIGN_AFTER_SHOW_MS + crate::signature::DONE_MS + crate::signature::INK_MS;
        assert!(super::MIN_SPLASH.as_secs_f32() * 1000.0 >= need, "{need} ms gerekli");
    }
}
