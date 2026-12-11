//! vulu-launch — Minecraft sürüm bilgisi, kurallar, kütüphaneler, kaynaklar, natives, argümanlar (arayüzsüz).
//! Yalnız modern sürümler (1.13+); eski biçimler `Error::LegacyUnsupported`.

mod error;
pub mod args;
pub mod assets;
pub mod catalog;
pub mod forge;
pub mod install;
pub mod java;
pub mod launch;
pub mod library;
pub mod loader;
pub mod manifest;
pub mod natives;
pub mod rules;
pub mod session;
pub mod version;

pub use error::{Error, Result};
pub use rules::Env;
pub use version::Version;

pub fn crate_name() -> &'static str {
    env!("CARGO_PKG_NAME")
}

#[cfg(test)]
mod tests {
    #[test]
    fn crate_name_matches() {
        assert_eq!(super::crate_name(), "vulu-launch");
    }
}
