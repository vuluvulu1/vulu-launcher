//! Geçiş efektinin türünü seçen saf karar fonksiyonu.

use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FxKind {
    /// 3,9 sn'lik "vulu exclusive" koridor efekti.
    Corridor,
    /// 0,3 sn'lik sade geçiş.
    Plain,
    /// Hiç efekt yok.
    None,
}

pub struct FxInput<'a> {
    /// Önceki seçili paketin klasörü.
    pub prev: Option<&'a str>,
    /// Yeni seçili paketin klasörü (yoksa None).
    pub next: Option<&'a str>,
    /// `InstanceView::shared_pack`.
    pub next_shared: bool,
    /// Yalnız `on_select`'ten true.
    pub user_initiated: bool,
    /// `Settings::pack_fx_enabled()`.
    pub setting_on: bool,
    /// `fx::sys::os_animations_enabled()`.
    pub os_animations: bool,
    /// `fx::gpu::available()` (Wayland/başarısızlık → false).
    pub gpu_available: bool,
    /// Görünür ve küçültülmemiş.
    pub window_visible: bool,
    /// Bu pakete son koridordan beri geçen süre.
    pub since_last_corridor: Option<Duration>,
    /// Şu an bir efekt oynuyor mu.
    pub playing: bool,
}

/// Aynı pakete koridor en erken bu kadar sonra tekrar oynar.
pub const REPLAY_COOLDOWN: Duration = Duration::from_secs(600);

/// Kural sırası: önce `None` koşulları, sonra `Plain`, en son `Corridor`.
pub fn decide(i: &FxInput) -> FxKind {
    let Some(next) = i.next else { return FxKind::None };
    if i.prev == Some(next) || !i.user_initiated || !i.window_visible {
        return FxKind::None;
    }
    let cooling = i.since_last_corridor.is_some_and(|d| d < REPLAY_COOLDOWN);
    if !i.next_shared || !i.setting_on || !i.os_animations || !i.gpu_available || cooling || i.playing {
        return FxKind::Plain;
    }
    FxKind::Corridor
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> FxInput<'static> {
        FxInput {
            prev: Some("a"),
            next: Some("b"),
            next_shared: true,
            user_initiated: true,
            setting_on: true,
            os_animations: true,
            gpu_available: true,
            window_visible: true,
            since_last_corridor: None,
            playing: false,
        }
    }

    #[test]
    fn shared_new_pack_plays_corridor() {
        assert_eq!(decide(&base()), FxKind::Corridor);
    }

    #[test]
    fn non_shared_is_plain() {
        assert_eq!(decide(&FxInput { next_shared: false, ..base() }), FxKind::Plain);
    }

    #[test]
    fn same_pack_is_none() {
        assert_eq!(decide(&FxInput { next: Some("a"), ..base() }), FxKind::None);
    }

    #[test]
    fn no_next_is_none() {
        assert_eq!(decide(&FxInput { next: None, ..base() }), FxKind::None);
    }

    #[test]
    fn not_user_initiated_is_none() {
        assert_eq!(decide(&FxInput { user_initiated: false, ..base() }), FxKind::None);
    }

    #[test]
    fn hidden_window_is_none() {
        assert_eq!(decide(&FxInput { window_visible: false, ..base() }), FxKind::None);
    }

    #[test]
    fn setting_off_is_plain() {
        assert_eq!(decide(&FxInput { setting_on: false, ..base() }), FxKind::Plain);
    }

    #[test]
    fn os_animations_off_is_plain() {
        assert_eq!(decide(&FxInput { os_animations: false, ..base() }), FxKind::Plain);
    }

    #[test]
    fn no_gpu_is_plain() {
        assert_eq!(decide(&FxInput { gpu_available: false, ..base() }), FxKind::Plain);
    }

    #[test]
    fn cooldown_blocks_replay() {
        let at = |s| FxInput { since_last_corridor: Some(Duration::from_secs(s)), ..base() };
        assert_eq!(decide(&at(599)), FxKind::Plain);
        assert_eq!(decide(&at(600)), FxKind::Corridor);
    }

    #[test]
    fn playing_is_plain() {
        assert_eq!(decide(&FxInput { playing: true, ..base() }), FxKind::Plain);
    }
}
