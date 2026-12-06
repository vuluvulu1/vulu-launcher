//! `settings.json` (C# `AppSettings`): kullandığımız alanlar tipli, gerisi olduğu gibi korunur.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::{Error, Result};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    /// 0 = paketin önerdiği.
    #[serde(default)]
    pub default_ram_gb: u32,
    #[serde(default)]
    pub jvm_args: Option<String>,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

impl Settings {
    /// Dosya yoksa varsayılan.
    pub fn load(path: &Path) -> Result<Self> {
        match std::fs::read(path) {
            Ok(b) => serde_json::from_slice(&b).map_err(|e| Error::Json { path: path.display().to_string(), source: e }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(Error::io(path, e)),
        }
    }
}

/// Seçilebilir RAM (GB) ve seçenekte olmayan değerin en yakın küçüğe inmesi (C# `PackCatalog.FitRam`).
pub const RAM_OPTIONS_GB: [u32; 4] = [4, 8, 12, 16];

pub fn fit_ram(gb: u32) -> u32 {
    if RAM_OPTIONS_GB.contains(&gb) {
        return gb;
    }
    RAM_OPTIONS_GB.iter().copied().filter(|o| *o <= gb).max().unwrap_or(RAM_OPTIONS_GB[0])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_fields_survive_and_ram_fits() {
        let s: Settings = serde_json::from_str(r#"{"defaultRamGb":8,"theme":"neon","uiScale":1.25}"#).unwrap();
        assert_eq!(s.default_ram_gb, 8);
        let back = serde_json::to_value(&s).unwrap();
        assert_eq!(back["theme"], "neon");
        assert_eq!(back["uiScale"], 1.25);
        assert_eq!((fit_ram(8), fit_ram(10), fit_ram(2), fit_ram(64)), (8, 8, 4, 16));
    }
}
