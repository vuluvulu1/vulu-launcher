//! Açılış penceresi ile ana pencere arasındaki devir zamanlaması.

use std::time::Duration;

/// Logonun ilk vuruşu; çekirdek bundan önce hazır olsa da açılış bu kadar görünür (kayıtlı oturumun ağ isteği
/// zaten bu sürede biter, açılış uzamaz).
pub const MIN_SPLASH: Duration = Duration::from_millis(700);
/// Çekirdek yavaşsa (ağ) en geç bu sürede ana pencereye geçilir ("Bağlanıyor…").
pub const MAX_SPLASH: Duration = Duration::from_millis(2000);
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const MS: fn(u64) -> Duration = Duration::from_millis;

    #[test]
    fn splash_hands_off_within_2s_when_core_slow() {
        // çekirdek hiç hazır olmadıysa en geç 2 sn
        assert_eq!(handoff_delay(None), MS(2000));
        assert_eq!(handoff_delay(Some(MS(3500))), MS(2000));
        // erken hazırsa logonun ilk vuruşu kadar (açılışı uzatmaz: ağ isteği zaten bu sürede)
        assert_eq!(handoff_delay(Some(MS(100))), MIN_SPLASH);
        assert_eq!(handoff_delay(Some(MS(1200))), MS(1200));
    }

    #[test]
    fn should_leave_follows_delay() {
        assert!(!should_leave(MS(500), None));
        assert!(should_leave(MS(2000), None));
        assert!(!should_leave(MS(600), Some(MS(100))));
        assert!(should_leave(MS(700), Some(MS(100))));
    }
}
