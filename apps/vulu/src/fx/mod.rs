//! Paket geçişi efekti (malikâne koridoru).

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

#[cfg(test)]
mod koridor_tests;
