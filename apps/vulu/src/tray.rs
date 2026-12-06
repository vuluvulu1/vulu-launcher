//! Sistem tepsisi (ayarda "Tepside kal" seçiliyse). Linux: StatusNotifierItem (ksni); Windows: tray-icon.

/// Pencere kapatılınca ne olur.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseAction {
    /// Pencere gizlenir, uygulama tepside sürer.
    Hide,
    /// Uygulama kapanır (açık oyun sürer).
    Quit,
}

/// Tepside kalma yalnız ayar açıksa ve tepsi gerçekten başlatılabildiyse.
pub fn close_action(close_to_tray: bool, tray_ok: bool) -> CloseAction {
    if close_to_tray && tray_ok { CloseAction::Hide } else { CloseAction::Quit }
}

/// Tepsi simgesi: kiremit renkli yumuşak kenarlı disk (RGBA, `size`×`size`).
pub fn icon_rgba(size: u32) -> Vec<u8> {
    let r = size as f32 / 2.0;
    let mut px = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let d = ((x as f32 + 0.5 - r).powi(2) + (y as f32 + 0.5 - r).powi(2)).sqrt();
            let a = ((r - d).clamp(0.0, 1.0) * 255.0) as u8;
            px.extend_from_slice(&[0x7a, 0x3b, 0x2e, a]);
        }
    }
    px
}

type Callback = std::sync::Arc<dyn Fn() + Send + Sync>;

/// Çalışan tepsi; düşürülünce kaldırılır.
pub struct TrayHandle {
    #[cfg(target_os = "linux")]
    handle: ksni::Handle<linux::VuluTray>,
    #[cfg(windows)]
    _icon: tray_icon::TrayIcon,
    #[cfg(windows)]
    _timer: slint::Timer,
}

impl Drop for TrayHandle {
    fn drop(&mut self) {
        #[cfg(target_os = "linux")]
        {
            // kapatma isteği gönderilir; bitmesi beklenmez
            drop(self.handle.shutdown());
        }
    }
}

/// Tepsiyi başlatır ("Göster", "Çık"). Başlatılamazsa (ör. SNI yok) `None`, sebep günlüğe yazılır.
/// Arayüz iş parçacığında çağrılır.
#[allow(unused_variables)]
pub fn start(rt: &tokio::runtime::Handle, on_show: Callback, on_quit: Callback) -> Option<TrayHandle> {
    #[cfg(target_os = "linux")]
    {
        use ksni::TrayMethods;
        let tray = linux::VuluTray { on_show, on_quit };
        match rt.block_on(tray.spawn()) {
            Ok(handle) => Some(TrayHandle { handle }),
            Err(e) => {
                tracing::warn!("tepsi başlatılamadı: {e}");
                None
            }
        }
    }
    #[cfg(windows)]
    {
        windows::start(on_show, on_quit)
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        None
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::Callback;
    use crate::messages::{Msg, t};

    pub struct VuluTray {
        pub on_show: Callback,
        pub on_quit: Callback,
    }

    impl ksni::Tray for VuluTray {
        fn id(&self) -> String {
            "vulu".into()
        }
        fn title(&self) -> String {
            "vulu".into()
        }
        fn icon_pixmap(&self) -> Vec<ksni::Icon> {
            // RGBA → ARGB (ağ bayt sırası)
            let data = super::icon_rgba(32).as_chunks::<4>().0.iter().flat_map(|p| [p[3], p[0], p[1], p[2]]).collect();
            vec![ksni::Icon { width: 32, height: 32, data }]
        }
        fn activate(&mut self, _x: i32, _y: i32) {
            (self.on_show)();
        }
        fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
            use ksni::menu::StandardItem;
            vec![
                StandardItem { label: t(Msg::TrayShow).into(), activate: Box::new(|t: &mut Self| (t.on_show)()), ..Default::default() }
                    .into(),
                StandardItem { label: t(Msg::TrayQuit).into(), activate: Box::new(|t: &mut Self| (t.on_quit)()), ..Default::default() }
                    .into(),
            ]
        }
    }
}

#[cfg(windows)]
mod windows {
    use super::{Callback, TrayHandle};
    use crate::messages::{Msg, t};
    use tray_icon::menu::{Menu, MenuEvent, MenuItem};
    use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

    pub fn start(on_show: Callback, on_quit: Callback) -> Option<TrayHandle> {
        let show = MenuItem::new(t(Msg::TrayShow), true, None);
        let quit = MenuItem::new(t(Msg::TrayQuit), true, None);
        let menu = Menu::new();
        menu.append(&show).ok()?;
        menu.append(&quit).ok()?;
        let icon = Icon::from_rgba(super::icon_rgba(32), 32, 32).ok()?;
        let tray = match TrayIconBuilder::new().with_menu(Box::new(menu)).with_tooltip("vulu").with_icon(icon).build() {
            Ok(t) => t,
            Err(e) => {
                tracing::warn!("tepsi başlatılamadı: {e}");
                return None;
            }
        };
        let (show_id, quit_id) = (show.id().clone(), quit.id().clone());
        let timer = slint::Timer::default();
        timer.start(slint::TimerMode::Repeated, std::time::Duration::from_millis(200), move || {
            while let Ok(e) = MenuEvent::receiver().try_recv() {
                if e.id == show_id {
                    on_show();
                } else if e.id == quit_id {
                    on_quit();
                }
            }
            while let Ok(e) = TrayIconEvent::receiver().try_recv() {
                if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
                    on_show();
                }
            }
        });
        Some(TrayHandle { _icon: tray, _timer: timer })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn close_policy() {
        assert_eq!(close_action(true, true), CloseAction::Hide);
        assert_eq!(close_action(true, false), CloseAction::Quit, "tepsi yoksa (SNI yok) kapanır");
        assert_eq!(close_action(false, true), CloseAction::Quit);
        assert_eq!(close_action(false, false), CloseAction::Quit);
    }

    #[test]
    fn icon_is_a_disc() {
        let px = icon_rgba(32);
        assert_eq!(px.len(), 32 * 32 * 4);
        assert_eq!(px[3], 0, "köşe şeffaf");
        let c = (16 * 32 + 16) * 4;
        assert_eq!(px[c + 3], 255, "merkez opak");
    }
}
