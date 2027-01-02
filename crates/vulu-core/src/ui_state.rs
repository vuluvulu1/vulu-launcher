//! Arayüz durumu (`ui-state.json`): seçili instance, görülen duyuru, çevrimdışı oynama izni (sahiplik kaydı).

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::Result;
use crate::settings::{load_or_backup, save_json};

/// Yıldızlanan istasyon ya da şarkı. Dizin her gün başka ilk 30'u verdiği için adresiyle saklanır.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RadioFavorite {
    pub genre: String,
    pub id: String,
    pub name: String,
    /// vulu Radyo şarkısında yok.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    pub country: String,
    pub bitrate: u32,
}

/// Sol sütundaki paket grubu; paketlerin sırası `UiState::order`dadır.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PackGroup {
    pub name: String,
    /// Klasörler.
    pub packs: Vec<String>,
    /// Paketleri gizli.
    pub closed: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiState {
    /// Seçili instance klasörü.
    #[serde(default)]
    pub selected: Option<String>,
    /// Paketlerin kullanıcının sürükleyerek verdiği sırası (klasörler).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub order: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<PackGroup>,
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub radio_favorites: Vec<RadioFavorite>,
    /// Instance klasörü → oyun penceresinin genelde kaç saniyede açıldığı.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub boot_secs: BTreeMap<String, u32>,
    /// Ana ekranın sağındaki kutular, sırasıyla (`boxes::Kind::id`); seçilmediyse yok.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home_boxes: Option<Vec<String>>,
    /// vulu temasının en son oynayan açılışı: aynısı üst üste gelmesin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_opening: Option<u8>,
}

impl UiState {
    /// Yoksa ya da bozuksa varsayılan (bozuk dosya `.bak`).
    pub fn load(path: &Path) -> Self {
        load_or_backup(path)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        save_json(path, self)
    }

    /// Kullanıcının sırasındaki yeri; sıralanmamış (yeni) paketler sona, eskisi gibi kendi sıralarıyla gelir.
    pub fn rank(&self, folder: &str) -> usize {
        self.order.iter().position(|f| f == folder).unwrap_or(usize::MAX)
    }

    /// Çevrimdışı oynama yalnız sahipliği kayıtlı hesaba (kullanıcı kararı 2026-12-06).
    pub fn can_play_offline(&self, user: &str) -> bool {
        self.owners.get(user).copied().unwrap_or(false)
    }

    /// Yeni ölçüm eskisiyle ortalanır: tek yavaş açılış tahmini bozmasın.
    pub fn record_boot(&mut self, folder: &str, secs: u32) {
        let secs = secs.max(1);
        self.boot_secs.entry(folder.to_string()).and_modify(|s| *s = (*s + secs).div_ceil(2)).or_insert(secs);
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
    fn boot_time_is_averaged_per_instance() {
        let mut st = UiState::default();
        st.record_boot("a", 40);
        st.record_boot("a", 20);
        st.record_boot("b", 0);
        assert_eq!((st.boot_secs["a"], st.boot_secs["b"]), (30, 1));
    }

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
