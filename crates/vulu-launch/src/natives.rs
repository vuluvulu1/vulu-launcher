//! Natives jar'larını açma. Yol kaçışı ve dizin girdileri atlanır.

use std::path::{Component, Path};

use crate::error::{Error, Result, io};

/// `jar` içindeki dosyaları `dir`'e açar; `exclude` öneklerini ve `..`/mutlak yolları atlar. Var olan aynı boyutlu dosyaya dokunmaz.
pub fn extract(jar: &Path, dir: &Path, exclude: &[String]) -> Result<()> {
    let zerr = |source| Error::Zip { path: jar.display().to_string(), source };
    let file = std::fs::File::open(jar).map_err(|e| io(jar, e))?;
    let mut zip = zip::ZipArchive::new(file).map_err(zerr)?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(zerr)?;
        if entry.is_dir() {
            continue;
        }
        let name = entry.name().map_err(zerr)?.to_string();
        if exclude.iter().any(|e| name.starts_with(e.as_str())) || name.starts_with("META-INF/") {
            continue;
        }
        let rel = Path::new(&name);
        if rel.components().any(|c| !matches!(c, Component::Normal(_))) {
            continue;
        }
        let out = dir.join(rel);
        if std::fs::metadata(&out).is_ok_and(|m| m.len() == entry.size()) {
            continue;
        }
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent).map_err(|e| io(parent, e))?;
        }
        let mut f = std::fs::File::create(&out).map_err(|e| io(&out, e))?;
        std::io::copy(&mut entry, &mut f).map_err(|e| io(&out, e))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn skips_traversal_and_meta_inf() {
        let dir = tempfile::tempdir().unwrap();
        let jar = dir.path().join("n.jar");
        {
            let mut z = zip::ZipWriter::new(std::fs::File::create(&jar).unwrap());
            let o: zip::write::SimpleFileOptions = Default::default();
            for (n, b) in [("liblwjgl.so", &b"so"[..]), ("../evil.so", b"x"), ("META-INF/MANIFEST.MF", b"m"), ("sub/libx.so", b"y")] {
                z.start_file(n, o).unwrap();
                z.write_all(b).unwrap();
            }
            z.finish().unwrap();
        }
        let out = dir.path().join("out");
        extract(&jar, &out, &["META-INF/".into()]).unwrap();
        assert_eq!(std::fs::read(out.join("liblwjgl.so")).unwrap(), b"so");
        assert!(out.join("sub/libx.so").exists());
        assert!(!dir.path().join("evil.so").exists());
        assert!(!out.join("META-INF").exists());
    }
}
