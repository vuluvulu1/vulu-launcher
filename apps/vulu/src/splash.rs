//! Kuantum açılışının zamanlaması: launcher'ın ekranı ne zaman görünür.

use std::time::Duration;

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
}
