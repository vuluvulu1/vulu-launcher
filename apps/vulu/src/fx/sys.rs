//! İşletim sistemi tercihleri (tasarım §1).

/// Windows'ta "Windows'ta animasyonları göster" (`SPI_GETCLIENTAREAANIMATION`); okunamazsa ve diğer sistemlerde true.
#[cfg(windows)]
pub fn os_animations_enabled() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW};
    let mut on: i32 = 1;
    // SAFETY: SPI_GETCLIENTAREAANIMATION çıktısı tek bir BOOL (i32); işaretçi çağrı boyunca geçerli.
    let ok = unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&raw mut on).cast(), 0) };
    ok == 0 || on != 0
}

/// Windows dışında böyle bir ayar okunmaz: açık sayılır.
#[cfg(not(windows))]
pub fn os_animations_enabled() -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn os_animations_enabled_returns_bool() {
        // paniklemeden bir değer döner (makinenin ayarına göre true ya da false)
        let _: bool = os_animations_enabled();
    }
}
