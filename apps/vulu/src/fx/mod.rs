//! Ekran kartı efektleri: vulu temasının malikâne koridoru, Kuantum temasının ışık heykeli ve açılışı.

pub mod decide;
pub mod emboss;
#[cfg(any(windows, target_os = "linux"))]
pub mod gpu;
#[cfg(any(windows, target_os = "linux"))]
pub mod overlay;
pub mod sys;
pub mod trigger;

/// Koridor shader'ı (WGSL). Bağlamalar `koridor.wgsl` başındaki açıklamada.
pub const KORIDOR_WGSL: &str = include_str!("koridor.wgsl");

/// "vulu exclusive" yazı maskesi: 1760×1080, tek kanal (yazı alfası).
pub const MASK_PNG: &[u8] = include_bytes!("../../assets/fx/vulu-exclusive.png");

/// Kuantum temasının efektleri (WGSL).
pub const KUANTUM_WGSL: &str = include_str!("kuantum.wgsl");

/// El yazısı "vulu exclusive": 1024×512 RGBA (vulu, exclusive, ikisinin bulanığı).
pub const YAZI_PNG: &[u8] = include_bytes!("../../assets/fx/quantum-wordmark.png");

#[cfg(test)]
mod koridor_tests;
