//! Eski Forge kurucusu (1.6.1 – 1.12.2'nin ilk derlemeleri): `install_profile.json` içinde `install` + `versionInfo`, yanında
//! Forge'un kendi jar'ı. Java ile çalıştırılacak adım yok: jar kütüphane klasörüne konur, sürüm JSON'u yazılır, geri
//! kalan kütüphaneleri `install::ensure` indirir.

use std::io::{Read, Seek};
use std::path::Path;

use serde_json::{Value, json};

use crate::error::{Error, Result, io};
use crate::library::maven_path;

pub const FORGE_METADATA: &str = "https://maven.minecraftforge.net/net/minecraftforge/forge/maven-metadata.xml";
const FORGE_MAVEN: &str = "https://maven.minecraftforge.net/";

/// Minecraft 1.13 öncesi mi (Forge adları ve kurucusu o zaman değişti).
pub fn is_legacy(mc: &str) -> bool {
    minor(mc).is_some_and(|m| m < 13)
}

/// Forge'un kurulabildiği ilk sürüm 1.6.1. 1.5.2 ve öncesi oyun klasörünü tanımaz (dosyaları `%APPDATA%\\.minecraft`'a
/// yazar) ya da oyunun jar'ına elle eklenir.
pub fn has_installer(mc: &str) -> bool {
    match minor(mc) {
        Some(m) => m > 5,
        None => mc.split('.').next().and_then(|a| a.parse::<u32>().ok()).is_some_and(|a| a > 1),
    }
}

/// `1.x` sürümünün x'i.
fn minor(mc: &str) -> Option<u32> {
    mc.strip_prefix("1.")?.split(['.', '-', '_', ' ']).next()?.parse().ok()
}

/// Forge'un depodaki tam adı: bazı sürümler Minecraft sürümünü sonda yineler (`1.7.10-10.13.4.1614-1.7.10`,
/// `1.7.2-10.12.2.1161-mc172`). `all`: depodaki bütün adlar.
pub fn full_name<'a>(all: &'a [String], mc: &str, v: &str) -> Option<&'a str> {
    let base = format!("{mc}-{v}");
    let suffixed = format!("{base}-");
    all.iter().find(|x| **x == base).or_else(|| all.iter().find(|x| x.starts_with(&suffixed))).map(String::as_str)
}

/// Kurucudan yazılacak sürüm JSON'u ve Forge jar'ı: (JSON, jar'ın `libraries/` altındaki yolu, kurucudaki adı).
fn plan(profile: &Value, id: &str, mc: &str) -> Result<(Value, String, String)> {
    let text = |k: &str| profile["install"][k].as_str().map(str::to_string);
    let bad = || Error::Other("Forge kurucusunun bilgisi okunamadı".into());
    let (coord, file) = (text("path").ok_or_else(bad)?, text("filePath").ok_or_else(bad)?);
    if text("minecraft").is_some_and(|m| m != mc) {
        return Err(Error::Other(format!("kurucu {} için, istenen {mc}", text("minecraft").unwrap_or_default())));
    }
    let jar = maven_path(&coord).filter(|p| !p.contains("..")).ok_or_else(bad)?;
    let mut v = profile["versionInfo"].clone();
    let o = v.as_object_mut().ok_or_else(bad)?;
    o.insert("id".into(), id.into());
    // 1.7.2 ve öncesinin profili ebeveyn söylemez: kaynaklar, Java ve istemci jar'ı vanilla'dan gelir
    o.insert("inheritsFrom".into(), mc.into());
    o.remove("jar");
    for l in o.get_mut("libraries").and_then(Value::as_array_mut).into_iter().flatten() {
        if l["name"] == coord.as_str() {
            // kurucunun içinden çıkar, indirilmez
            *l = json!({ "name": coord, "downloads": { "artifact": { "path": jar, "url": "" } } });
        } else if l["url"].as_str().is_some_and(|u| u.contains("minecraftforge.net")) {
            // ilk kurucular bugün olmayan adresi yazar (http://files.minecraftforge.net/maven/)
            l["url"] = FORGE_MAVEN.into();
        }
    }
    Ok((v, jar, file))
}

/// Kurucu eski biçimdeyse kurar ve Forge jar'ının yolunu döner; yeni biçimse `None`.
pub(crate) fn install<R: Read + Seek>(
    zip: &mut zip::ZipArchive<R>,
    profile: &Value,
    id: &str,
    mc: &str,
    lib_dir: &Path,
    json_path: &Path,
) -> Result<Option<String>> {
    if profile.get("versionInfo").is_none() {
        return Ok(None);
    }
    let (version, jar, file) = plan(profile, id, mc)?;
    let bytes = crate::forge::read_entry(zip, &file, json_path)?;
    let out = lib_dir.join(&jar);
    for (path, data) in [(out.as_path(), bytes), (json_path, serde_json::to_vec_pretty(&version).expect("JSON"))] {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d).map_err(|e| io(d, e))?;
        }
        std::fs::write(path, data).map_err(|e| io(path, e))?;
    }
    Ok(Some(jar))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn legacy_range() {
        for mc in ["1.12.2", "1.7.10", "1.5.2", "1.0"] {
            assert!(is_legacy(mc), "{mc}");
        }
        for mc in ["1.13", "1.20.1", "26.3", "24w14a"] {
            assert!(!is_legacy(mc), "{mc}");
        }
        assert!(has_installer("1.6.1") && has_installer("1.7.10") && has_installer("1.20.1") && has_installer("26.3"));
        assert!(!has_installer("1.5.2") && !has_installer("1.2.5"));
    }

    #[test]
    fn full_name_finds_repeated_minecraft_version() {
        let all: Vec<String> = ["1.7.10-10.13.4.1614-1.7.10", "1.7.10-10.13.4.161", "1.7.2-10.12.2.1161-mc172", "1.12.2-14.23.5.2860"].map(String::from).into();
        assert_eq!(full_name(&all, "1.7.10", "10.13.4.1614"), Some("1.7.10-10.13.4.1614-1.7.10"));
        assert_eq!(full_name(&all, "1.7.10", "10.13.4.161"), Some("1.7.10-10.13.4.161"));
        assert_eq!(full_name(&all, "1.7.2", "10.12.2.1161"), Some("1.7.2-10.12.2.1161-mc172"));
        assert_eq!(full_name(&all, "1.12.2", "1"), None);
    }

    #[test]
    fn old_installer_writes_jar_and_child_profile() {
        let d = tempfile::tempdir().unwrap();
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut buf);
            z.start_file("forge-universal.jar", zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(b"JAR").unwrap();
            z.finish().unwrap();
        }
        let mut zip = zip::ZipArchive::new(buf).unwrap();
        let profile = json!({
            "install": { "path": "net.minecraftforge:forge:1.7.10-1-1.7.10", "filePath": "forge-universal.jar", "minecraft": "1.7.10" },
            "versionInfo": { "id": "1.7.10-Forge1", "jar": "1.7.10", "mainClass": "L", "minecraftArguments": "--username ${auth_player_name}",
                "libraries": [
                    { "name": "net.minecraftforge:forge:1.7.10-1-1.7.10", "url": "http://files.minecraftforge.net/maven/" },
                    { "name": "a:b:1", "url": "http://files.minecraftforge.net/maven/" },
                    { "name": "c:d:1" } ] }
        });
        let json_path = d.path().join("v/x.json");
        let jar = install(&mut zip, &profile, "1.7.10-forge-1", "1.7.10", &d.path().join("lib"), &json_path).unwrap().unwrap();
        assert_eq!(std::fs::read(d.path().join("lib").join(&jar)).unwrap(), b"JAR");
        let v = crate::Version::from_json(&std::fs::read_to_string(&json_path).unwrap()).unwrap();
        assert_eq!((v.id.as_str(), v.inherits_from.as_deref(), v.jar.as_deref()), ("1.7.10-forge-1", Some("1.7.10"), None));
        let libs = crate::library::resolve(&v, &crate::Env::current());
        assert_eq!((libs[0].path.as_str(), libs[0].url.as_deref()), (jar.as_str(), None), "Forge jar'ı indirilmez");
        assert_eq!(libs[1].url.as_deref(), Some("https://maven.minecraftforge.net/a/b/1/b-1.jar"));
        assert_eq!(libs[2].url.as_deref(), Some("https://libraries.minecraft.net/c/d/1/d-1.jar"));
        // yanlış Minecraft sürümü ve yeni biçim
        assert!(install(&mut zip, &profile, "x", "1.8", d.path(), &json_path).is_err());
        assert!(install(&mut zip, &json!({ "spec": 0 }), "x", "1.12.2", d.path(), &json_path).unwrap().is_none());
    }
}
