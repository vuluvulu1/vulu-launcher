//! vulu-core — F0 iskeleti; içerik sonraki aşamalarda gelecek.

/// Crate adı (iskelet testi için).
pub fn crate_name() -> &'static str {
    env!("CARGO_PKG_NAME")
}

#[cfg(test)]
mod tests {
    #[test]
    fn crate_name_matches() {
        assert_eq!(super::crate_name(), "vulu-core");
    }
}

/// Uygulama sürümü (workspace sürümü).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
