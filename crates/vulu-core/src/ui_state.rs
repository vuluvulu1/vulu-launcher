//! Arayüz durumu (`ui-state.json`): seçili instance, görülen duyuru, çevrimdışı oynama izni (sahiplik kaydı).

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::Result;
use crate::settings::{load_or_backup, save_json};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiState {
    /// Seçili instance klasörü.
    #[serde(default)]
    pub selected: Option<String>,
    /// Görülen son duyurunun kimliği.
    #[serde(default)]
    pub seen_announcement: Option<String>,
    /// Hesap adı → son çevrimiçi açılışta Minecraft sahipliği doğrulanmış mıydı.
    #[serde(default)]
    pub owners: BTreeMap<String, bool>,
    /// Radyoda son seçilen tür ve istasyon (C# anahtarları).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radio_genre: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radio_station: Option<String>,
}

impl UiState {
    /// Yoksa ya da bozuksa varsayılan (bozuk dosya `.bak`).
    pub fn load(path: &Path) -> Self {
        load_or_backup(path)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        save_json(path, self)
    }

    /// Çevrimdışı oynama yalnız sahipliği kayıtlı hesaba (kullanıcı kararı 2026-12-06).
    pub fn can_play_offline(&self, user: &str) -> bool {
        self.owners.get(user).copied().unwrap_or(false)
    }

    pub fn set_owner(&mut self, user: &str, owned: bool) {
        if owned {
            self.owners.insert(user.to_string(), true);
        } else {
            self.owners.remove(user);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ui_state_offline_only_for_recorded_owner() {
        let mut st = UiState::default();
        assert!(!st.can_play_offline("ali"));
        st.set_owner("ali", true);
        assert!(st.can_play_offline("ali"));
        assert!(!st.can_play_offline("veli"));
        st.set_owner("ali", false);
        assert!(!st.can_play_offline("ali"));
    }

    #[test]
    fn ui_state_roundtrip_and_corrupt_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ui-state.json");
        let mut st = UiState { selected: Some("vulu-resmi".into()), seen_announcement: Some("a1".into()), ..Default::default() };
        st.set_owner("ali", true);
        st.save(&path).unwrap();
        assert_eq!(UiState::load(&path), st);
        std::fs::write(&path, "bozuk").unwrap();
        assert_eq!(UiState::load(&path), UiState::default());
        assert_eq!(std::fs::read_to_string(dir.path().join("ui-state.json.bak")).unwrap(), "bozuk");
    }
}
