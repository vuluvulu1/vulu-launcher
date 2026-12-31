//! Paketin teknik bilgileri (Bilgi sekmesi): sürümler, Java, kaynak, içerik sayıları, disk. Bellek burada yok: panelde
//! değiştirilebildiği için `ui.rs` o anki seçimden yazar.

use std::path::Path;

use vulu_core::instances::InstanceMeta;
use vulu_core::paths::Paths;
use vulu_core::settings::Settings;

use crate::messages::{Msg, t};

/// Ad ve değer.
pub type Row = (String, String);

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PackInfo {
    pub folder: String,
    pub path: String,
    pub setup: Vec<Row>,
    pub content: Vec<Row>,
}

/// "forge" → "Forge", "neoforge" → "NeoForge".
pub fn loader_name(loader: &str) -> String {
    if loader.eq_ignore_ascii_case("neoforge") {
        return "NeoForge".into();
    }
    let mut c = loader.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

/// Java klasöründeki `release` dosyasında yazan sürüm.
fn release(home: &Path) -> Option<String> {
    let text = std::fs::read_to_string(home.join("release")).ok()?;
    text.lines().find_map(|l| Some(l.strip_prefix("JAVA_VERSION=")?.trim().trim_matches('"').to_string())).filter(|v| !v.is_empty())
}

/// Oyunun açılacağı Java: kendi seçtiği ya da Minecraft sürümünün istediği Mojang Java'sı.
fn java(meta: &InstanceMeta, s: &Settings, core: &Path) -> String {
    if let Some(exe) = vulu_play::java_override(&meta.game.over(s)) {
        // <java>/bin/java.exe
        let ver = exe.parent().and_then(Path::parent).and_then(release);
        return ver.map_or_else(|| exe.display().to_string(), |v| format!("{v} · {}", exe.display()));
    }
    let mc = &meta.mc_version;
    let version = std::fs::read(core.join("versions").join(mc).join(format!("{mc}.json"))).ok();
    let Some(v) = version.and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()) else {
        return t(Msg::InfoJavaLater).into();
    };
    let component = v.pointer("/javaVersion/component").and_then(|c| c.as_str()).unwrap_or(vulu_launch::java::LEGACY_COMPONENT);
    release(&core.join("runtime").join(component)).unwrap_or_else(|| t(Msg::InfoJavaLater).into())
}

/// Klasördeki paket dosyaları: (açık, kapalı).
fn count(dir: &Path, exts: &[&str]) -> (usize, usize) {
    let (mut on, mut off) = (0, 0);
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().to_lowercase();
        let (base, n) = match name.strip_suffix(vulu_core::content::DISABLED) {
            Some(b) => (b, &mut off),
            None => (name.as_str(), &mut on),
        };
        if exts.iter().any(|x| base.ends_with(x)) {
            *n += 1;
        }
    }
    (on, off)
}

/// Sürümler, Java ve kaynak. Bellek satırını `ui::add_memory` ekler.
pub fn setup(meta: &InstanceMeta, s: &Settings, paths: &Paths) -> Vec<Row> {
    let row = |m: Msg, v: String| (t(m).to_string(), v);
    let mut setup = vec![("Minecraft".to_string(), meta.mc_version.clone())];
    let loader = match meta.loader.as_str() {
        "vanilla" | "" => t(Msg::InfoNone).to_string(),
        l => format!("{} {}", loader_name(l), meta.loader_version.as_deref().unwrap_or("")).trim_end().to_string(),
    };
    setup.push(row(Msg::InfoLoader, loader));
    setup.push(("Java".into(), java(meta, s, &paths.core())));
    if let Some(a) = meta.game.over(s).jvm_args.filter(|a| !a.trim().is_empty()) {
        setup.push(row(Msg::InfoJvm, a));
    }
    let source = match (&meta.shared_pack_id, meta.modpack_project_id.as_deref()) {
        (Some(_), _) => format!("vulu Packs · rev {}", meta.shared_pack_revision),
        (None, Some(p)) if p.starts_with("curseforge:") => "CurseForge".into(),
        (None, Some(_)) => "Modpack".into(),
        (None, None) => t(Msg::InfoOwnPack).into(),
    };
    setup.push(row(Msg::InfoSource, source));
    if let Some(v) = meta.modpack_version.clone().filter(|v| !v.is_empty()) {
        setup.push(row(Msg::InfoPackVersion, v));
    }
    setup
}

/// Diskten okur (klasör boyutu için bütün dosyalar gezilir): arka plan iş parçacığında çağrılır.
pub fn collect(meta: &InstanceMeta, s: &Settings, paths: &Paths, dir: &Path) -> PackInfo {
    let row = |m: Msg, v: String| (t(m).to_string(), v);
    let setup = setup(meta, s, paths);

    // eski Forge modları `mods/<sürüm>/` içinde de arar
    let (a, b) = (count(&dir.join("mods"), &[".jar"]), count(&dir.join("mods").join(&meta.mc_version), &[".jar"]));
    let (on, off) = (a.0 + b.0, a.1 + b.1);
    let mods = if off > 0 { t(Msg::InfoModsOff).replace("{a}", &on.to_string()).replace("{b}", &off.to_string()) } else { on.to_string() };
    let worlds = std::fs::read_dir(dir.join("saves")).map_or(0, |rd| rd.flatten().filter(|e| e.path().join("level.dat").is_file()).count());
    let content = vec![
        row(Msg::InfoMods, mods),
        row(Msg::InfoResourcePacks, count(&dir.join("resourcepacks"), &[".zip"]).0.to_string()),
        row(Msg::InfoShaders, count(&dir.join("shaderpacks"), &[".zip"]).0.to_string()),
        row(Msg::InfoWorlds, worlds.to_string()),
        row(Msg::InfoDisk, crate::ui::size_label(vulu_core::storage::size(dir))),
    ];
    PackInfo { folder: meta.folder.clone(), path: dir.display().to_string(), setup, content }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn value<'a>(rows: &'a [Row], m: Msg) -> &'a str {
        &rows.iter().find(|r| r.0 == t(m)).unwrap().1
    }

    #[test]
    fn info_reads_versions_java_and_counts() {
        let d = tempfile::tempdir().unwrap();
        let paths = Paths::under(d.path());
        let dir = paths.instances().join("p");
        for f in ["mods/a.jar", "mods/b.jar.disabled", "mods/1.7.10/c.jar", "mods/readme.txt", "resourcepacks/r.zip", "saves/w/level.dat"] {
            let p = dir.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b"x").unwrap();
        }
        let mut meta = InstanceMeta {
            folder: "p".into(),
            mc_version: "1.7.10".into(),
            loader: "neoforge".into(),
            loader_version: Some("9".into()),
            modpack_project_id: Some("curseforge:5".into()),
            modpack_version: Some("2.0".into()),
            ..Default::default()
        };
        let s = Settings::default();
        let i = collect(&meta, &s, &paths, &dir);
        assert_eq!(value(&i.setup, Msg::InfoLoader), "NeoForge 9");
        assert_eq!(value(&i.setup, Msg::InfoSource), "CurseForge");
        assert_eq!(value(&i.setup, Msg::InfoPackVersion), "2.0");
        assert_eq!(i.setup[2].1, t(Msg::InfoJavaLater), "sürüm daha inmedi");
        assert_eq!(value(&i.content, Msg::InfoMods), "2 (1 kapalı)");
        assert_eq!(value(&i.content, Msg::InfoResourcePacks), "1");
        assert_eq!(value(&i.content, Msg::InfoWorlds), "1");

        // `javaVersion` yazmayan eski sürüm: jre-legacy
        let v = paths.core().join("versions/1.7.10");
        std::fs::create_dir_all(&v).unwrap();
        std::fs::write(v.join("1.7.10.json"), b"{}").unwrap();
        let j = paths.core().join("runtime/jre-legacy");
        std::fs::create_dir_all(&j).unwrap();
        std::fs::write(j.join("release"), "OS=\"x\"\nJAVA_VERSION=\"1.8.0_51\"\n").unwrap();
        assert_eq!(collect(&meta, &s, &paths, &dir).setup[2].1, "1.8.0_51");

        meta.game.java_path = Some("/yok/bin/java".into());
        assert_eq!(collect(&meta, &s, &paths, &dir).setup[2].1, "/yok/bin/java");
    }
}
