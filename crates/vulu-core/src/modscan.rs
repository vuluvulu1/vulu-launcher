//! (görev 2'de doldurulur)
use std::path::Path;

/// Bir sınıfı içeren modun kimliği (görev 2).
pub fn class_owner(_dir: &Path) -> Box<dyn Fn(&str) -> Option<String>> {
    Box::new(|_| None)
}
