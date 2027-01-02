//! vulu-launch — Minecraft sürüm bilgisi, kurallar, kütüphaneler, kaynaklar, natives, argümanlar (arayüzsüz).
//! Bütün sürümler: 1.13 öncesinin `minecraftArguments`'ı ve adlarıyla açılan kaynakları da.

mod error;
pub mod args;
pub mod assets;
pub mod catalog;
pub mod forge;
pub mod forge_legacy;
pub mod install;
pub mod java;
pub mod javafix;
pub mod jvm;
pub mod launch;
pub mod library;
pub mod loader;
pub mod manifest;
pub mod mmc;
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
