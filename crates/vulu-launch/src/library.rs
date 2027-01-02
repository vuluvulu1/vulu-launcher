//! Kütüphane çözümü: indirme adresi/yolu, natives, yinelenen ayıklama.

use crate::rules::{Env, allowed};
use crate::version::{Library, Version};

pub const MOJANG_LIBRARIES: &str = "https://libraries.minecraft.net/";

/// Kurulacak bir kütüphane dosyası. `path` `libraries/` köküne göre.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibFile {
    /// `grup:ad[:sınıflayıcı]` — yinelenen ayıklamanın anahtarı.
    pub key: String,
    pub path: String,
    pub url: Option<String>,
    pub sha1: Option<String>,
    pub size: Option<u64>,
    /// Yerel kütüphane (.so/.dll) içeriyor; natives klasörüne açılır.
    pub native: bool,
    /// Sınıf yoluna girer mi (eski natives sınıflayıcı jar'ları girmez).
    pub classpath: bool,
    /// Açarken atlanacak önekler (ör. `META-INF/`).
    pub exclude: Vec<String>,
}

/// `grup:ad:sürüm[:sınıflayıcı][@uzantı]` → Maven yolu.
pub fn maven_path(name: &str) -> Option<String> {
    let (coords, ext) = match name.split_once('@') {
        Some((c, e)) => (c, e),
        None => (name, "jar"),
    };
    let mut parts = coords.split(':');
    let group = parts.next()?;
    let artifact = parts.next()?;
    let version = parts.next()?;
    let classifier = parts.next();
    if parts.next().is_some() || group.is_empty() || artifact.is_empty() || version.is_empty() {
        return None;
    }
    let file = match classifier {
        Some(c) => format!("{artifact}-{version}-{c}.{ext}"),
        None => format!("{artifact}-{version}.{ext}"),
    };
    Some(format!("{}/{artifact}/{version}/{file}", group.replace('.', "/")))
}

pub(crate) fn key_of(name: &str) -> String {
    let coords = name.split('@').next().unwrap_or(name);
    let p: Vec<&str> = coords.split(':').collect();
    match p.as_slice() {
        [g, a, _v, c, ..] => format!("{g}:{a}:{c}"),
        [g, a, ..] => format!("{g}:{a}"),
        _ => name.to_string(),
    }
}

fn arch_bits(env: &Env) -> &'static str {
    if env.arch == crate::rules::Arch::X86 { "32" } else { "64" }
}

/// Bir kütüphane girdisinden çıkan dosyalar (ana jar ve/veya eski biçim natives jar'ı).
fn files_of(lib: &Library, env: &Env) -> Vec<LibFile> {
    let mut out = Vec::new();
    let key = key_of(&lib.name);
    let is_native_classifier = lib.name.split('@').next().unwrap_or("").split(':').nth(3).is_some_and(|c| c.starts_with("natives-"));
    let exclude = lib.extract.as_ref().map(|e| e.exclude.clone()).unwrap_or_default();

    let artifact = lib.downloads.as_ref().and_then(|d| d.artifact.as_ref());
    match artifact {
        Some(a) => {
            if let Some(path) = a.path.clone().or_else(|| maven_path(&lib.name)) {
                out.push(LibFile {
                    key: key.clone(),
                    url: (!a.url.is_empty()).then(|| a.url.clone()),
                    path,
                    sha1: a.sha1.clone(),
                    size: a.size,
                    native: is_native_classifier,
                    classpath: true,
                    exclude: exclude.clone(),
                });
            }
        }
        None if lib.natives.is_none() || lib.url.is_some() => {
            if let Some(path) = maven_path(&lib.name) {
                let base = lib.url.clone().unwrap_or_else(|| MOJANG_LIBRARIES.to_string());
                let base = if base.ends_with('/') { base } else { format!("{base}/") };
                out.push(LibFile {
                    key: key.clone(),
                    url: Some(format!("{base}{path}")),
                    path,
                    sha1: lib.sha1.clone(),
                    size: lib.size,
                    native: is_native_classifier,
                    classpath: true,
                    exclude: exclude.clone(),
                });
            }
        }
        None => {}
    }

    // Eski natives biçimi (1.13–1.18): "natives": {"linux": "natives-linux", "windows": "natives-windows-${arch}"}
    if let Some(classifier) = lib.natives.as_ref().and_then(|n| n.get(env.os_name())) {
        let classifier = classifier.replace("${arch}", arch_bits(env));
        let a = lib.downloads.as_ref().and_then(|d| d.classifiers.as_ref()).and_then(|c| c.get(&classifier));
        let path = a.and_then(|a| a.path.clone()).or_else(|| maven_path(&format!("{}:{classifier}", lib.name)));
        if let Some(path) = path {
            out.push(LibFile {
                key: format!("{key}:{classifier}"),
                url: a.map(|a| a.url.clone()).filter(|u| !u.is_empty()).or_else(|| Some(format!("{MOJANG_LIBRARIES}{path}"))),
                path,
                sha1: a.and_then(|a| a.sha1.clone()),
                size: a.and_then(|a| a.size),
                native: true,
                classpath: false,
                exclude,
            });
        }
    }
    out
}

/// İzin verilen kütüphaneler, yinelenenler ayıklanmış. Aynı anahtar ikinci kez gelirse ilk görülen kalır
/// (birleştirmede çocuk önce geldiği için mod yükleyicinin sürümü kazanır).
pub fn resolve(version: &Version, env: &Env) -> Vec<LibFile> {
    resolve_libs(&version.libraries, env)
}

/// `resolve`'un kütüphane listesi üzerinde çalışanı (Forge kurucu profili gibi sürüm olmayan listeler için).
pub fn resolve_libs(libs: &[crate::version::Library], env: &Env) -> Vec<LibFile> {
    let mut seen = std::collections::HashSet::new();
    libs
        .iter()
        .filter(|l| allowed(&l.rules, env))
        .flat_map(|l| files_of(l, env))
        .filter(|f| seen.insert(f.key.clone()))
        .collect()
}

/// İzin verilen bütün dosyalar, ayıklamasız (aynı kütüphanenin her sürümü kalır).
pub fn all_files(libs: &[crate::version::Library], env: &Env) -> Vec<LibFile> {
    libs.iter().filter(|l| allowed(&l.rules, env)).flat_map(|l| files_of(l, env)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maven_paths() {
        assert_eq!(
            maven_path("net.fabricmc:fabric-loader:0.20.1").as_deref(),
            Some("net/fabricmc/fabric-loader/0.20.1/fabric-loader-0.20.1.jar")
        );
        assert_eq!(
            maven_path("org.lwjgl:lwjgl:3.3.3:natives-linux").as_deref(),
            Some("org/lwjgl/lwjgl/3.3.3/lwjgl-3.3.3-natives-linux.jar")
        );
        assert_eq!(
            maven_path("de.oceanlabs.mcp:mcp_config:1.20.1@zip").as_deref(),
            Some("de/oceanlabs/mcp/mcp_config/1.20.1/mcp_config-1.20.1.zip")
        );
        assert_eq!(maven_path("bozuk"), None);
    }

    fn lib(json: &str) -> Library {
        serde_json::from_str(json).unwrap()
    }

    fn linux() -> Env {
        Env { os: crate::rules::Os::Linux, ..Env::current() }
    }

    #[test]
    fn first_duplicate_wins() {
        let v = Version {
            libraries: vec![
                lib(r#"{"name":"org.ow2.asm:asm:9.10.1","url":"https://maven.fabricmc.net/"}"#),
                lib(r#"{"name":"org.ow2.asm:asm:9.6"}"#),
            ],
            ..Default::default()
        };
        let r = resolve(&v, &linux());
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].path, "org/ow2/asm/asm/9.10.1/asm-9.10.1.jar");
        assert_eq!(r[0].url.as_deref(), Some("https://maven.fabricmc.net/org/ow2/asm/asm/9.10.1/asm-9.10.1.jar"));
    }

    #[test]
    fn new_format_native_is_marked_and_on_classpath() {
        let p = format!("{}/tests/fixtures/26.3.json", env!("CARGO_MANIFEST_DIR"));
        let v = Version::from_json(&std::fs::read_to_string(p).unwrap()).unwrap();
        let r = resolve(&v, &linux());
        let n = r.iter().find(|f| f.key == "org.lwjgl:lwjgl:natives-linux").expect("lwjgl natives");
        assert!(n.native && n.classpath);
        assert!(!r.iter().any(|f| f.key.contains("natives-windows") || f.key.contains("natives-macos")));
        assert!(!r.iter().any(|f| f.key.starts_with("ca.weblite:java-objc-bridge")));
    }

    #[test]
    fn legacy_natives_map_resolves_classifier() {
        let l = lib(r#"{"name":"org.lwjgl:lwjgl-glfw:3.2.2","natives":{"linux":"natives-linux"},
            "extract":{"exclude":["META-INF/"]},
            "downloads":{"artifact":{"path":"org/lwjgl/lwjgl-glfw/3.2.2/lwjgl-glfw-3.2.2.jar","sha1":"a","size":1,"url":"https://libraries.minecraft.net/org/lwjgl/lwjgl-glfw/3.2.2/lwjgl-glfw-3.2.2.jar"},
            "classifiers":{"natives-linux":{"path":"org/lwjgl/lwjgl-glfw/3.2.2/lwjgl-glfw-3.2.2-natives-linux.jar","sha1":"b","size":2,"url":"https://libraries.minecraft.net/x.jar"}}}}"#);
        let r = resolve(&Version { libraries: vec![l], ..Default::default() }, &linux());
        assert_eq!(r.len(), 2);
        assert!(r[0].classpath && !r[0].native);
        assert!(r[1].native && !r[1].classpath);
        assert_eq!(r[1].exclude, vec!["META-INF/".to_string()]);
    }
}
