//! Süren indirmenin yüzdesi Windows görev çubuğundaki simgede. Zamanlayıcı yok: yalnız yüzde değişince yazılır.

use crate::state::{Home, PlayButton};

/// Simgede gösterilecek yüzde: paket kurulumu, launcher güncellemesi, paketteki iş, oyun hazırlığı (öncelik sırasıyla).
pub fn progress(h: &Home) -> Option<u8> {
    let update = h.update.as_ref().filter(|u| u.applying).map(|u| (u.progress * 100.0) as u8);
    let play = match h.play {
        PlayButton::Busy { pct, .. } => pct,
        _ => None,
    };
    h.install.as_ref().and_then(|j| j.pct).or(update).or_else(|| h.job.as_ref().and_then(|j| j.pct)).or(play)
}

#[cfg(windows)]
mod imp {
    use std::cell::{Cell, RefCell};

    use slint::winit_030::WinitWindowAccessor as _;
    use slint::winit_030::winit::raw_window_handle::{HasWindowHandle as _, RawWindowHandle};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
    use windows::Win32::UI::Shell::{ITaskbarList3, TBPF_NOPROGRESS, TaskbarList};

    thread_local! {
        static SHOWN: Cell<Option<u8>> = const { Cell::new(None) };
        /// İlk ilerlemede kurulur; kurulamazsa bir daha denenmez.
        static LIST: RefCell<Option<Option<ITaskbarList3>>> = const { RefCell::new(None) };
    }

    pub fn forget() {
        SHOWN.set(None);
    }

    pub fn set(w: &slint::Window, pct: Option<u8>) {
        if SHOWN.get() == pct {
            return;
        }
        let hwnd = w.with_winit_window(|ww| match ww.window_handle().ok()?.as_raw() {
            RawWindowHandle::Win32(h) => Some(HWND(h.hwnd.get() as _)),
            _ => None,
        });
        // pencere henüz yoksa sonraki çizimde
        let Some(Some(hwnd)) = hwnd else { return };
        SHOWN.set(pct);
        LIST.with_borrow_mut(|l| {
            let list = l.get_or_insert_with(|| {
                // SAFETY: arayüz iş parçacığı; COM'u winit açar, açık değilse çağrı hata döner.
                unsafe { CoCreateInstance::<_, ITaskbarList3>(&TaskbarList, None, CLSCTX_INPROC_SERVER).and_then(|t| t.HrInit().map(|()| t)) }
                    .inspect_err(|e| tracing::debug!("görev çubuğu: {e}"))
                    .ok()
            });
            let Some(t) = list else { return };
            // SAFETY: geçerli pencere tutamacı; hata yok sayılır (yalnız görüntü).
            unsafe {
                let _ = match pct {
                    Some(p) => t.SetProgressValue(hwnd, u64::from(p), 100),
                    None => t.SetProgressState(hwnd, TBPF_NOPROGRESS),
                };
            }
        });
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn forget() {}
    pub fn set(_w: &slint::Window, _pct: Option<u8>) {}
}

/// `forget`: pencere yeniden gösterildi, simgesi de yenilendi; yüzde bir sonraki çizimde yeniden yazılır.
pub use imp::{forget, set};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{Job, UpdateOffer};

    #[test]
    fn install_comes_first_and_idle_shows_nothing() {
        let mut h = Home::default();
        assert_eq!(progress(&h), None);
        h.play = PlayButton::Busy { stage: vulu_play::Stage::Files, pct: Some(12) };
        assert_eq!(progress(&h), Some(12));
        h.job = Some(Job { pct: Some(30), ..Default::default() });
        h.update = Some(UpdateOffer { progress: 0.5, ..Default::default() });
        assert_eq!(progress(&h), Some(30), "uygulanmayan güncelleme sayılmaz");
        h.update.as_mut().unwrap().applying = true;
        assert_eq!(progress(&h), Some(50));
        h.install = Some(Job { pct: Some(70), ..Default::default() });
        assert_eq!(progress(&h), Some(70));
        h.install = None;
        h.update = None;
        h.job = None;
        h.play = PlayButton::InGame;
        assert_eq!(progress(&h), None);
    }
}
