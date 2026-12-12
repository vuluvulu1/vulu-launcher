//! Yayından önce denetim (C# `PackCheck`): aynı modun iki dosyası, kurulu olmayan zorunlu bağımlılıklar ve aynı dünya
//! oluşturma dosyasını değiştiren modlar (ör. Geophilic ile Terralith aynı biyom dosyalarını değiştirir; yalnız biri
//! geçerli olur). Yalnız okur.

use std::collections::BTreeMap;
use std::path::Path;

use crate::modscan;

const MAX_ISSUES: usize = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IssueKind {
    Duplicate,
    Missing,
    Override,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    pub kind: IssueKind,
    pub title: String,
    pub detail: String,
}

/// `data/minecraft/(worldgen/…|dimension(_type)?/…).json`: iki mod aynı dosyayı verirse biri diğerini ezer.
/// Etiketler (tags/) birleşir, onlar sayılmaz.
fn worldgen_file(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("data/minecraft/") else { return false };
    let Some(inner) = rest.strip_suffix(".json") else { return false };
    let tail = ["worldgen/", "dimension/", "dimension_type/"].iter().find_map(|p| inner.strip_prefix(p));
    tail.is_some_and(|t| !t.is_empty() && t.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_/.-".contains(&b)))
}

pub fn run(instance_dir: &Path, loader: &str) -> Vec<Issue> {
    if loader == "vanilla" {
        return vec![];
    }
    let scan = modscan::scan(instance_dir, loader);
    let mut issues = vec![];

    // Aynı mod iki dosya
    let mut by_id: BTreeMap<String, Vec<&modscan::ModInfo>> = BTreeMap::new();
    for m in &scan.mods {
        for id in &m.primary_ids {
            let list = by_id.entry(id.to_ascii_lowercase()).or_default();
            if !list.iter().any(|x| x.file == m.file) {
                list.push(m);
            }
        }
    }
    for list in by_id.values().filter(|l| l.len() > 1) {
        let files: Vec<&str> = list.iter().map(|m| m.file.as_str()).collect();
        issues.push(Issue {
            kind: IssueKind::Duplicate,
            title: format!("{} iki kez var", list[0].name),
            detail: format!(
                "Aynı modun birden çok dosyası: {}. Oyun açılmaz ya da yanlış sürümü yükler; eskisini sil.",
                files.join(", ")
            ),
        });
    }

    // Eksik bağımlılık
    for m in &scan.missing {
        issues.push(Issue {
            kind: IssueKind::Missing,
            title: format!("{} eksik", m.id),
            detail: format!("{} bu modu istiyor ama pakette yok. Kuranların oyunu açılmaz.", m.required_by.join(", ")),
        });
    }

    // Aynı dünya oluşturma dosyasını değiştiren modlar
    let mut owners: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for m in &scan.mods {
        let Ok(f) = std::fs::File::open(instance_dir.join("mods").join(&m.file)) else { continue };
        let Ok(zip) = zip::ZipArchive::new(f) else { continue };
        for name in zip.file_names().filter_map(|n| n.ok()).filter(|n| worldgen_file(n)) {
            let list = owners.entry(name.to_string()).or_default();
            if !list.contains(&m.name) {
                list.push(m.name.clone());
            }
        }
    }
    let mut clashes: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (file, mut names) in owners.into_iter().filter(|(_, v)| v.len() > 1) {
        names.sort_by_key(|n| n.to_lowercase());
        clashes.entry(names.join(" + ")).or_default().push(file);
    }
    let mut clashes: Vec<_> = clashes.into_iter().collect();
    clashes.sort_by_key(|c| std::cmp::Reverse(c.1.len()));
    for (mods, files) in clashes {
        let shown: Vec<&str> = files
            .iter()
            .take(4)
            .map(|f| f.rsplit('/').next().unwrap_or(f).trim_end_matches(".json"))
            .collect();
        let more = if files.len() > shown.len() { "…" } else { "" };
        issues.push(Issue {
            kind: IssueKind::Override,
            title: format!("{mods} aynı dünya dosyalarını değiştiriyor"),
            detail: format!(
                "{} dosyada ({}{more}) yalnızca birinin değişikliği geçerli olur; diğerinin o kısmı boşa gider. \
                 Birlikte çalışmak için yapılmamışlarsa birini kaldır.",
                files.len(),
                shown.join(", ")
            ),
        });
    }

    issues.truncate(MAX_ISSUES);
    issues
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn jar(path: &Path, id: &str, depends: &[&str], extra: &[&str]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut z = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
        let o = zip::write::SimpleFileOptions::default();
        let deps: Vec<String> = depends.iter().map(|d| format!("\"{d}\":\"*\"")).collect();
        z.start_file("fabric.mod.json", o).unwrap();
        write!(z, r#"{{"schemaVersion":1,"id":"{id}","name":"{id}","version":"1","depends":{{{}}}}}"#, deps.join(",")).unwrap();
        for e in extra {
            z.start_file(*e, o).unwrap();
            z.write_all(b"{}").unwrap();
        }
        z.finish().unwrap();
    }

    #[test]
    fn worldgen_pattern() {
        assert!(worldgen_file("data/minecraft/worldgen/biome/plains.json"));
        assert!(worldgen_file("data/minecraft/dimension_type/overworld.json"));
        assert!(worldgen_file("data/minecraft/dimension/overworld.json"));
        for no in ["data/minecraft/tags/worldgen/biome/x.json", "data/mymod/worldgen/biome/x.json", "data/minecraft/worldgen/.json", "data/minecraft/worldgen/Biome.json"] {
            assert!(!worldgen_file(no), "{no}");
        }
    }

    #[test]
    fn finds_duplicates_missing_and_worldgen_clashes() {
        let d = tempfile::tempdir().unwrap();
        let mods = d.path().join("mods");
        jar(&mods.join("a-1.jar"), "alpha", &[], &[]);
        jar(&mods.join("a-2.jar"), "alpha", &["beta"], &[]);
        jar(&mods.join("t.jar"), "terra", &[], &["data/minecraft/worldgen/biome/plains.json", "data/minecraft/worldgen/biome/desert.json"]);
        jar(&mods.join("g.jar"), "geo", &[], &["data/minecraft/worldgen/biome/plains.json", "data/minecraft/worldgen/biome/desert.json", "data/minecraft/tags/x.json"]);
        let issues = run(d.path(), "fabric");
        let kinds: Vec<_> = issues.iter().map(|i| i.kind).collect();
        assert_eq!(kinds, [IssueKind::Duplicate, IssueKind::Missing, IssueKind::Override], "{issues:#?}");
        assert!(issues[0].detail.contains("a-1.jar, a-2.jar"));
        assert_eq!(issues[1].title, "beta eksik");
        assert_eq!(issues[2].title, "geo + terra aynı dünya dosyalarını değiştiriyor");
        assert!(issues[2].detail.starts_with("2 dosyada (desert, plains)"), "{}", issues[2].detail);
        assert!(run(d.path(), "vanilla").is_empty());
    }
}
