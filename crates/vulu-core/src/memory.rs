//! Bilgisayardaki toplam bellek: oyuna dayanamayacağı kadar RAM ayrılırsa uyarmak için.

const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
/// İşletim sistemine ve açık programlara kalması gereken yer (GB).
const SYSTEM_GB: f64 = 2.5;

/// Toplam fiziksel bellek (bayt); okunamazsa yok.
#[cfg(windows)]
pub fn total() -> Option<u64> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    // SAFETY: yapı düz veridir, sıfırlanmış hâli geçerlidir; dwLength çağrıdan önce doldurulur
    let mut m: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    m.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
    // SAFETY: m geçerli ve yazılabilir
    (unsafe { GlobalMemoryStatusEx(&mut m) } != 0).then_some(m.ullTotalPhys)
}

#[cfg(not(windows))]
pub fn total() -> Option<u64> {
    let text = std::fs::read_to_string("/proc/meminfo").ok()?;
    let kb: u64 = text.lines().find_map(|l| l.strip_prefix("MemTotal:"))?.split_whitespace().next()?.parse().ok()?;
    Some(kb * 1024)
}

/// Oyuna `gb` ayırmak bu bilgisayara fazla mı: fazlaysa toplam bellek (GB, yuvarlanmış).
pub fn too_much(gb: u32, total: Option<u64>) -> Option<u32> {
    let total = total? as f64 / GIB;
    (f64::from(gb) > (total - SYSTEM_GB).floor()).then_some(total.round() as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warns_only_when_the_system_would_be_left_without_memory() {
        let gb = |g: f64| Some((g * GIB) as u64);
        assert_eq!(too_much(12, gb(15.9)), None);
        assert_eq!(too_much(16, gb(15.9)), Some(16));
        assert_eq!(too_much(8, gb(7.8)), Some(8));
        assert_eq!(too_much(4, gb(7.8)), None);
        assert_eq!(too_much(16, None), None, "bilinmiyorsa uyarılmaz");
        assert!(total().is_some_and(|t| t > 1 << 30));
    }
}
