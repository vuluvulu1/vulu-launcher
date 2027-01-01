//! Windows bildirimi: launcher önde değilken gelen mesaj, arkadaşlık isteği ve biten kurulum. Ek paket yok; bildirim alanı simgesinin
//! balonu kullanılır (Windows 10/11 bunu olağan bildirim olarak gösterir, oyun tam ekranken kendisi susturur).
//! Simge yalnız bildirim dururken vardır. Linux'ta bildirim yok.

/// Bildirime tıklanınca açılacak yer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Opens {
    Dm(String),
    Friends,
    /// Kurulan paketin klasörü; kurulamadıysa boş, yalnız pencere öne gelir.
    Pack(String),
}

/// Gösterilecek bildirim.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub title: String,
    pub body: String,
    pub opens: Opens,
}

#[cfg(windows)]
pub use windows::{in_front, show};

#[cfg(not(windows))]
pub fn in_front() -> bool {
    true
}

#[cfg(not(windows))]
pub fn show(_: Note, _: Box<dyn Fn(Note)>) {}

#[cfg(windows)]
mod windows {
    use super::Note;
    #[cfg(test)]
    use super::Opens;
    use std::cell::{Cell, RefCell};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::Shell::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    /// Simgeden gelen olayların iletisi.
    const EVENT: u32 = WM_APP + 1;
    const ID: u32 = 1;

    /// Gösterilen bildirim ve tıklanınca çağrılacak işlev.
    type Shown = (Note, Box<dyn Fn(Note)>);

    thread_local! {
        static HOST: Cell<HWND> = const { Cell::new(std::ptr::null_mut()) };
        static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
        #[cfg(test)]
        static SEEN: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
    }

    /// Öndeki pencere launcher'ın mı.
    pub fn in_front() -> bool {
        // SAFETY: işaretçi yerel değişkene; öndeki pencere yoksa 0 döner.
        unsafe {
            let mut pid = 0;
            GetWindowThreadProcessId(GetForegroundWindow(), &mut pid);
            pid == GetCurrentProcessId()
        }
    }

    fn wide<const N: usize>(s: &str) -> [u16; N] {
        let mut out = [0; N];
        let mut at = 0;
        for c in s.chars().filter(|c| !c.is_control() || *c == '\n') {
            let mut b = [0; 2];
            let u = c.encode_utf16(&mut b);
            // sondaki sıfıra yer kalsın, harf ortadan bölünmesin
            if at + u.len() >= N {
                break;
            }
            out[at..at + u.len()].copy_from_slice(u);
            at += u.len();
        }
        out
    }

    fn data(host: HWND) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: host, uID: ID, ..Default::default() }
    }

    fn remove(host: HWND) {
        // SAFETY: yapı geçerli; simge yoksa çağrı başarısız olur, zararı yok.
        unsafe { Shell_NotifyIconW(NIM_DELETE, &data(host)) };
    }

    unsafe extern "system" fn on_message(host: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        if msg == EVENT {
            #[cfg(test)]
            SEEN.with(|s| s.borrow_mut().push(l as u32));
            match l as u32 {
                NIN_BALLOONUSERCLICK => {
                    remove(host);
                    if let Some((note, open)) = SHOWN.with(|s| s.borrow_mut().take()) {
                        open(note);
                    }
                }
                NIN_BALLOONTIMEOUT => {
                    remove(host);
                    SHOWN.with(|s| s.borrow_mut().take());
                }
                _ => {}
            }
            return 0;
        }
        // SAFETY: Windows'un verdiği değerler aynen geçirilir.
        unsafe { DefWindowProcW(host, msg, w, l) }
    }

    /// Olayları alan görünmez pencere (arayüz iş parçacığında bir kez kurulur; iletilerini olay döngüsü dağıtır).
    fn host() -> Option<HWND> {
        let have = HOST.with(Cell::get);
        if !have.is_null() {
            return Some(have);
        }
        let class: [u16; 16] = wide("vulu-bildirim");
        // SAFETY: sınıf adı çağrı boyunca yaşar; Windows kopyalar.
        let h = unsafe {
            let inst = GetModuleHandleW(std::ptr::null());
            let c = WNDCLASSW { lpfnWndProc: Some(on_message), hInstance: inst, lpszClassName: class.as_ptr(), ..Default::default() };
            RegisterClassW(&c);
            CreateWindowExW(0, class.as_ptr(), class.as_ptr(), 0, 0, 0, 0, 0, HWND_MESSAGE, std::ptr::null_mut(), inst, std::ptr::null())
        };
        HOST.with(|c| c.set(h));
        (!h.is_null()).then_some(h)
    }

    /// Bildirimi gösterir (öncekinin yerine geçer); tıklanınca `open`. Arayüz iş parçacığında çağrılır.
    pub fn show(note: Note, open: Box<dyn Fn(Note)>) {
        let Some(host) = host() else {
            tracing::warn!("bildirim penceresi kurulamadı");
            return;
        };
        remove(host);
        let mut d = data(host);
        // SAFETY: exe'nin kendi simgesi (winresource 1 numarayla gömer); yoksa null döner.
        let icon = unsafe { LoadIconW(GetModuleHandleW(std::ptr::null()), 1 as *const u16) };
        d.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_INFO;
        d.uCallbackMessage = EVENT;
        d.hIcon = icon;
        d.hBalloonIcon = icon;
        d.szTip = wide("vulu");
        d.szInfoTitle = wide(&note.title);
        d.szInfo = wide(&note.body);
        d.dwInfoFlags = if icon.is_null() { NIIF_INFO } else { NIIF_USER | NIIF_LARGE_ICON } | NIIF_RESPECT_QUIET_TIME;
        SHOWN.with(|s| *s.borrow_mut() = Some((note, open)));
        // SAFETY: yapı geçerli ve boyutu yazılı.
        if unsafe { Shell_NotifyIconW(NIM_ADD, &d) } == 0 {
            tracing::warn!("bildirim gösterilemedi");
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// Gerçek bir bildirim gösterir (elle: `cargo test -p vulu -- --ignored real_note`).
        #[test]
        #[ignore = "ekranda bildirim çıkarır"]
        fn real_note_is_shown_and_click_opens_it() {
            let opened = std::rc::Rc::new(RefCell::new(None));
            let note = || Note { title: "vulu".into(), body: "Bildirim denemesi".into(), opens: Opens::Dm("ali".into()) };
            let o = opened.clone();
            show(note(), Box::new(move |n| *o.borrow_mut() = Some(n)));
            let to = host().unwrap();
            // SAFETY: kendi penceremize ileti (tıklama).
            unsafe { SendMessageW(to, EVENT, 0, NIN_BALLOONUSERCLICK as LPARAM) };
            assert_eq!(opened.borrow().as_ref().map(|n| n.opens.clone()), Some(Opens::Dm("ali".into())));
            show(note(), Box::new(|_| {}));
            let end = std::time::Instant::now() + std::time::Duration::from_secs(4);
            while std::time::Instant::now() < end {
                // SAFETY: bu iş parçacığının iletileri dağıtılır.
                unsafe {
                    let mut m = MSG::default();
                    while PeekMessageW(&mut m, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                        DispatchMessageW(&m);
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            remove(to);
            let seen = SEEN.with(|s| s.borrow().clone());
            assert!(seen.contains(&NIN_BALLOONSHOW), "Windows bildirimi göstermedi: {seen:?}");
        }

        #[test]
        fn text_is_cut_whole_and_zero_ended() {
            let w: [u16; 4] = wide("ab\u{7}cde");
            assert_eq!(w, [97, 98, 99, 0]);
            let w: [u16; 4] = wide("ab😀");
            assert_eq!(w, [97, 98, 0, 0], "iki parçalı harf bölünmez");
        }
    }
}
