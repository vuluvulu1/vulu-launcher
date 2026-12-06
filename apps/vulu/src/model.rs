//! Prototip verisi (sahte). Gerçek veri F2'de vulu-core'dan gelecek.

#[derive(Debug, Clone, PartialEq)]
pub struct PackRow {
    pub name: &'static str,
    pub mc_version: &'static str,
    pub loader: &'static str,
    pub size_mb: u32,
}

pub fn sample_packs() -> Vec<PackRow> {
    let row = |name, mc_version, loader, size_mb| PackRow { name, mc_version, loader, size_mb };
    vec![
        row("vulu resmi", "26.3", "Fabric", 412),
        row("Yaratıcı Atölye", "1.21.1", "NeoForge", 768),
        row("Gökyüzü Adası", "1.20.1", "Forge", 530),
        row("Sade Hayatta Kalma", "1.21.4", "Vanilla", 96),
    ]
}

/// Sahte ilerleme: 20 eşit adım, son değer tam 1.0.
pub fn progress_steps() -> impl Iterator<Item = f32> {
    (1..=20u8).map(|i| f32::from(i) / 20.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_packs_has_official_first() {
        let p = sample_packs();
        assert_eq!(p.len(), 4);
        assert_eq!(p[0].name, "vulu resmi");
        assert_eq!(p[0].mc_version, "26.3");
    }

    #[test]
    fn progress_is_monotonic_and_ends_at_one() {
        let v: Vec<f32> = progress_steps().collect();
        assert_eq!(v.len(), 20);
        assert_eq!(v.last().copied(), Some(1.0));
        assert!(v.windows(2).all(|w| w[0] < w[1]));
    }
}
