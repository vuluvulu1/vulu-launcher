//! Sürüm JSON'u (Mojang biçimi + mod yükleyici profilleri) ve `inheritsFrom` birleştirmesi.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::rules::Rule;

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Version {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inherits_from: Option<String>,
    #[serde(default)]
    pub main_class: Option<String>,
    #[serde(default)]
    pub arguments: Option<Arguments>,
    /// Eski biçim (1.12 ve öncesi). Okunur, desteklenmez.
    #[serde(default)]
    pub minecraft_arguments: Option<String>,
    #[serde(default)]
    pub libraries: Vec<Library>,
    #[serde(default)]
    pub asset_index: Option<AssetIndexRef>,
    #[serde(default)]
    pub assets: Option<String>,
    #[serde(default)]
    pub downloads: BTreeMap<String, Artifact>,
    #[serde(default)]
    pub java_version: Option<JavaVersion>,
    #[serde(default)]
    pub logging: Option<Logging>,
    #[serde(default, rename = "type")]
    pub kind: Option<String>,
    /// İstemci jar'ı başka bir sürümünkiyse (mod yükleyici profilleri).
    #[serde(default)]
    pub jar: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Default)]
pub struct Arguments {
    #[serde(default)]
    pub game: Vec<Argument>,
    #[serde(default)]
    pub jvm: Vec<Argument>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(untagged)]
pub enum Argument {
    Plain(String),
    Conditional { rules: Vec<Rule>, value: ArgValue },
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(untagged)]
pub enum ArgValue {
    One(String),
    Many(Vec<String>),
}

impl ArgValue {
    pub fn iter(&self) -> impl Iterator<Item = &String> {
        match self {
            ArgValue::One(s) => std::slice::from_ref(s).iter(),
            ArgValue::Many(v) => v.iter(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Default)]
pub struct Library {
    pub name: String,
    #[serde(default)]
    pub downloads: Option<LibraryDownloads>,
    /// Maven deposu (Fabric/Quilt biçimi; `downloads` yok).
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub sha1: Option<String>,
    #[serde(default)]
    pub size: Option<u64>,
    #[serde(default)]
    pub rules: Vec<Rule>,
    /// Eski natives biçimi (1.19 öncesi): okunur, desteklenmez.
    #[serde(default)]
    pub natives: Option<BTreeMap<String, String>>,
    #[serde(default)]
    pub extract: Option<Extract>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Default)]
pub struct LibraryDownloads {
    #[serde(default)]
    pub artifact: Option<Artifact>,
    #[serde(default)]
    pub classifiers: Option<BTreeMap<String, Artifact>>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Default)]
pub struct Artifact {
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub sha1: Option<String>,
    #[serde(default)]
    pub size: Option<u64>,
    #[serde(default)]
    pub url: String,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Default)]
pub struct Extract {
    #[serde(default)]
    pub exclude: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct AssetIndexRef {
    pub id: String,
    pub sha1: String,
    #[serde(default)]
    pub size: Option<u64>,
    #[serde(default)]
    pub total_size: Option<u64>,
    pub url: String,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct JavaVersion {
    pub component: String,
    pub major_version: u32,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Default)]
pub struct Logging {
    #[serde(default)]
    pub client: Option<LoggingClient>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Default)]
pub struct LoggingClient {
    pub argument: String,
    pub file: LoggingFile,
    #[serde(default, rename = "type")]
    pub kind: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Default)]
pub struct LoggingFile {
    pub id: String,
    pub sha1: String,
    #[serde(default)]
    pub size: Option<u64>,
    pub url: String,
}

impl Version {
    pub fn from_json(json: &str) -> crate::Result<Self> {
        serde_json::from_str(json).map_err(|source| crate::Error::Json { what: "sürüm JSON'u".into(), source })
    }

    /// Çocuk (ör. Fabric profili) ile ebeveyni (vanilla) birleştirir.
    /// - `id`, `mainClass`, `type` çocuktan (yoksa ebeveynden).
    /// - Argümanlar: ebeveynin ardından çocuğunki.
    /// - Kütüphaneler: önce çocuğunkiler, sonra ebeveyninkiler (yinelenenler `library::resolve`'da ayıklanır; ilk görülen = çocuk kazanır).
    /// - `assetIndex`, `assets`, `downloads`, `javaVersion`, `logging` çocukta yoksa ebeveynden (boş `logging: {}` yok sayılır).
    /// - İstemci jar'ı: çocuğun `jar`'ı, yoksa ebeveynin kimliği.
    pub fn merge(child: Version, parent: Version) -> Version {
        let arguments = match (parent.arguments, child.arguments) {
            (None, None) => None,
            (p, c) => {
                let (p, c) = (p.unwrap_or_default(), c.unwrap_or_default());
                Some(Arguments {
                    game: p.game.into_iter().chain(c.game).collect(),
                    jvm: p.jvm.into_iter().chain(c.jvm).collect(),
                })
            }
        };
        let jar = child.jar.or(parent.jar).or_else(|| Some(parent.id.clone()));
        Version {
            id: child.id,
            inherits_from: parent.inherits_from,
            main_class: child.main_class.or(parent.main_class),
            arguments,
            minecraft_arguments: child.minecraft_arguments.or(parent.minecraft_arguments),
            libraries: child.libraries.into_iter().chain(parent.libraries).collect(),
            asset_index: child.asset_index.or(parent.asset_index),
            assets: child.assets.or(parent.assets),
            downloads: if child.downloads.is_empty() { parent.downloads } else { child.downloads },
            java_version: child.java_version.or(parent.java_version),
            logging: child.logging.filter(|l| l.client.is_some()).or(parent.logging),
            kind: child.kind.or(parent.kind),
            jar,
        }
    }

    /// İstemci jar'ının ait olduğu sürüm kimliği.
    pub fn jar_id(&self) -> &str {
        self.jar.as_deref().unwrap_or(&self.id)
    }

    /// Sürüm JSON'u quick play'i destekliyor mu (ada değil argümanlara bakılır).
    pub fn supports_quick_play(&self) -> bool {
        self.game_arg_uses("${quickPlaySingleplayer}")
    }

    /// Sunucuya doğrudan giriş için `--quickPlayMultiplayer` var mı (1.20+).
    pub fn supports_quick_play_multiplayer(&self) -> bool {
        self.game_arg_uses("${quickPlayMultiplayer}")
    }

    fn game_arg_uses(&self, var: &str) -> bool {
        self.arguments.as_ref().is_some_and(|a| {
            a.game.iter().any(|arg| match arg {
                Argument::Plain(s) => s.contains(var),
                Argument::Conditional { value, .. } => value.iter().any(|s| s.contains(var)),
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> Version {
        let p = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
        Version::from_json(&std::fs::read_to_string(p).unwrap()).unwrap()
    }

    #[test]
    fn parses_vanilla_1_21_4() {
        let v = fixture("1.21.4.json");
        assert_eq!(v.main_class.as_deref(), Some("net.minecraft.client.main.Main"));
        assert_eq!(v.java_version.as_ref().unwrap().major_version, 21);
        assert!(v.downloads.contains_key("client"));
        assert!(v.logging.as_ref().unwrap().client.is_some());
        assert!(v.supports_quick_play());
    }

    #[test]
    fn empty_child_logging_keeps_parent_log_config() {
        // Forge 1.20.1 sürüm JSON'unda "logging": {} var; CmlLib boşu yok sayar
        let v = Version::merge(fixture("1.20.1-forge-47.4.28.json"), fixture("1.20.1.json"));
        assert_eq!(v.logging.and_then(|l| l.client).map(|c| c.file.id).as_deref(), Some("client-1.12.xml"));
    }

    #[test]
    fn merges_fabric_child_with_vanilla_parent() {
        let child = fixture("fabric-loader-0.20.1-26.3.json");
        let parent = fixture("26.3.json");
        let parent_jvm = parent.arguments.as_ref().unwrap().jvm.len();
        let child_first_lib = child.libraries[0].name.clone();
        let m = Version::merge(child, parent.clone());
        assert_eq!(m.id, "fabric-loader-0.20.1-26.3");
        assert_eq!(m.main_class.as_deref(), Some("net.fabricmc.loader.impl.launch.knot.KnotClient"));
        assert_eq!(m.asset_index, parent.asset_index);
        assert_eq!(m.jar_id(), "26.3");
        assert_eq!(m.libraries[0].name, child_first_lib);
        let jvm = &m.arguments.as_ref().unwrap().jvm;
        assert_eq!(jvm[..parent_jvm], parent.arguments.as_ref().unwrap().jvm[..]);
        assert_eq!(jvm.last(), Some(&Argument::Plain("-DFabricMcEmu= net.minecraft.client.main.Main ".into())));
    }
}
