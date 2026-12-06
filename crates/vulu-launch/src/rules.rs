//! Mojang kural değerlendirmesi: kural yoksa izin; varsa önce yasak, eşleşen son kural belirler.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    Windows,
    Linux,
    Osx,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arch {
    X86,
    X64,
    Arm64,
}

/// Değerlendirme ortamı. `features` içinde olmayan özellik `false` sayılır.
#[derive(Debug, Clone, PartialEq)]
pub struct Env {
    pub os: Os,
    pub arch: Arch,
    pub os_version: String,
    pub features: BTreeMap<String, bool>,
}

impl Env {
    pub fn current() -> Self {
        let os = if cfg!(windows) {
            Os::Windows
        } else if cfg!(target_os = "macos") {
            Os::Osx
        } else {
            Os::Linux
        };
        let arch = match std::env::consts::ARCH {
            "x86" => Arch::X86,
            "aarch64" => Arch::Arm64,
            _ => Arch::X64,
        };
        Self { os, arch, os_version: String::new(), features: BTreeMap::new() }
    }

    pub fn os_name(&self) -> &'static str {
        match self.os {
            Os::Windows => "windows",
            Os::Linux => "linux",
            Os::Osx => "osx",
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct Rule {
    pub action: Action,
    #[serde(default)]
    pub os: Option<OsRule>,
    #[serde(default)]
    pub features: Option<BTreeMap<String, bool>>,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Allow,
    Disallow,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Default)]
pub struct OsRule {
    pub name: Option<String>,
    pub arch: Option<String>,
    pub version: Option<String>,
}

impl Rule {
    fn matches(&self, env: &Env) -> bool {
        if let Some(os) = &self.os {
            if os.name.as_deref().is_some_and(|n| n != env.os_name()) {
                return false;
            }
            if let Some(arch) = os.arch.as_deref() {
                let ok = match arch {
                    "x86" => env.arch == Arch::X86,
                    "x86_64" | "x64" => env.arch == Arch::X64,
                    "arm64" | "aarch64" => env.arch == Arch::Arm64,
                    _ => false,
                };
                if !ok {
                    return false;
                }
            }
            // os.version: düzenli ifade (yalnız eski macOS/Windows 10 kurallarında). Ortamda sürüm yoksa eşleşmez.
            if let Some(re) = os.version.as_deref() {
                if env.os_version.is_empty() || !simple_regex_match(re, &env.os_version) {
                    return false;
                }
            }
        }
        if let Some(features) = &self.features {
            for (k, v) in features {
                if env.features.get(k).copied().unwrap_or(false) != *v {
                    return false;
                }
            }
        }
        true
    }
}

/// Mojang'ın kullandığı biçimler için yeterli: `^10\.` gibi baş sabitli önek. Diğerlerinde eşleşmez sayılır.
fn simple_regex_match(re: &str, value: &str) -> bool {
    let Some(rest) = re.strip_prefix('^') else { return false };
    let prefix = rest.replace("\\.", ".");
    if prefix.chars().any(|c| "[]()*+?|\\$".contains(c)) {
        return false;
    }
    value.starts_with(&prefix)
}

pub fn allowed(rules: &[Rule], env: &Env) -> bool {
    if rules.is_empty() {
        return true;
    }
    let mut ok = false;
    for r in rules {
        if r.matches(env) {
            ok = r.action == Action::Allow;
        }
    }
    ok
}

#[cfg(test)]
mod tests {
    use super::*;

    fn linux() -> Env {
        Env { os: Os::Linux, arch: Arch::X64, os_version: String::new(), features: BTreeMap::new() }
    }
    fn rules(json: &str) -> Vec<Rule> {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn no_rules_allows() {
        assert!(allowed(&[], &linux()));
    }

    #[test]
    fn osx_only_is_disallowed_on_linux() {
        assert!(!allowed(&rules(r#"[{"action":"allow","os":{"name":"osx"}}]"#), &linux()));
    }

    #[test]
    fn last_matching_rule_wins() {
        let r = rules(r#"[{"action":"allow"},{"action":"disallow","os":{"name":"linux"}}]"#);
        assert!(!allowed(&r, &linux()));
        let r = rules(r#"[{"action":"disallow","os":{"name":"linux"}},{"action":"allow"}]"#);
        assert!(allowed(&r, &linux()));
    }

    #[test]
    fn missing_feature_counts_as_false() {
        let r = rules(r#"[{"action":"allow","features":{"is_demo_user":true}}]"#);
        assert!(!allowed(&r, &linux()));
        let mut env = linux();
        env.features.insert("is_demo_user".into(), true);
        assert!(allowed(&r, &env));
    }

    #[test]
    fn x86_arch_rule_does_not_match_x64() {
        assert!(!allowed(&rules(r#"[{"action":"allow","os":{"arch":"x86"}}]"#), &linux()));
    }
}
