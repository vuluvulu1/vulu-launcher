//! Eski Forge'un (1.7.2, 1.7.10'un ilk derlemeleri, kimi 1.6.4'ler) Java 8'de açılışta çökmesi: FML, LaunchWrapper'ın
//! üzerinde gezdiği listeyi sıralar; 8u20'den beri bu `ConcurrentModificationException` verir. Forge'un kendi çözümü
//! LegacyJavaFixer adlı küçük moddur: etkilenen Forge'da oyunun mod klasörüne konur.

use std::io::Read;
use std::path::Path;

use vulu_net::{DownloadItem, Existing, Net};

use crate::error::{Result, io};
use crate::library::LibFile;

const NAME: &str = "legacyjavafixer-1.0.jar";
const LIBRARY: &str = "net/minecraftforge/lex/legacyjavafixer/1.0/legacyjavafixer-1.0.jar";
const SHA1: &str = "a11b502bef19f49bfc199722b94da5f3d7b470a8";

/// Forge jar'ı listeyi yerinde mi sıralıyor (düzeltilmiş derlemeler kopyasını sıralar). Derleme numaraları dallara göre
/// karıştığından sürüme değil sınıfın kendisine bakılır.
fn sorts_in_place(forge: &Path) -> bool {
    let read = || -> Option<Vec<u8>> {
        let mut zip = zip::ZipArchive::new(std::io::BufReader::new(std::fs::File::open(forge).ok()?)).ok()?;
        let mut out = Vec::new();
        zip.by_name("cpw/mods/fml/relauncher/CoreModManager.class").ok()?.read_to_end(&mut out).ok()?;
        Some(out)
    };
    let Some(class) = read() else { return false };
    let has = |s: &str| class.windows(s.len()).any(|w| w == s.as_bytes());
    has("sortTweakList") && has("(Ljava/util/List;Ljava/util/Comparator;)V")
}

fn has_fixer(dir: &Path) -> bool {
    std::fs::read_dir(dir).into_iter().flatten().flatten().any(|e| {
        let n = e.file_name().to_string_lossy().to_ascii_lowercase();
        n.contains("legacyjavafixer") && n.ends_with(".jar")
    })
}

/// Gerekiyorsa düzeltmeyi `mods/<mc>/` altına koyar (FML bu klasörü de okur); koyduysa `true`.
pub async fn ensure(net: &Net, core: &Path, game_dir: &Path, mc: &str, libs: &[LibFile]) -> Result<bool> {
    let lib_dir = core.join("libraries");
    let affected = |l: &LibFile| l.path.contains("net/minecraftforge/") && sorts_in_place(&lib_dir.join(&l.path));
    if !crate::forge_legacy::is_legacy(mc) || !libs.iter().any(affected) {
        return Ok(false);
    }
    let mods = game_dir.join("mods");
    let dir = mods.join(mc);
    if has_fixer(&mods) || has_fixer(&dir) {
        return Ok(false);
    }
    let jar = lib_dir.join(LIBRARY);
    let item = DownloadItem {
        sha512: None,
        url: format!("https://maven.minecraftforge.net/{LIBRARY}"),
        path: jar.clone(),
        sha1: Some(SHA1.into()),
        size: None,
    };
    net.download_all_with(vec![item], 1, Existing::Hash, |_, _| {}).await?;
    std::fs::create_dir_all(&dir).map_err(|e| io(&dir, e))?;
    let to = dir.join(NAME);
    std::fs::copy(&jar, &to).map_err(|e| io(&to, e))?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn forge(path: &Path, class: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut z = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
        z.start_file("cpw/mods/fml/relauncher/CoreModManager.class", zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(class.as_bytes()).unwrap();
        z.finish().unwrap();
    }

    #[tokio::test]
    async fn fixer_goes_only_to_affected_forge_without_one() {
        let d = tempfile::tempdir().unwrap();
        let (core, game) = (d.path().join("core"), d.path().join("oyun"));
        let rel = "net/minecraftforge/forge/1/forge-1.jar";
        let libs = vec![LibFile {
            key: "forge".into(),
            path: rel.into(),
            url: None,
            sha1: None,
            size: None,
            native: false,
            classpath: true,
            exclude: vec![],
        }];
        let jar = core.join("libraries").join(rel);
        let net = Net::new().unwrap();

        // düzeltilmiş Forge: ağa çıkılmaz, klasör açılmaz
        forge(&jar, "sortTweakList ([Ljava/lang/Object;Ljava/util/Comparator;)V");
        assert!(!sorts_in_place(&jar));
        assert!(!ensure(&net, &core, &game, "1.7.10", &libs).await.unwrap());
        assert!(!game.join("mods").exists());

        forge(&jar, "sortTweakList (Ljava/util/List;Ljava/util/Comparator;)V");
        assert!(sorts_in_place(&jar));
        // pakette zaten var
        std::fs::create_dir_all(game.join("mods")).unwrap();
        std::fs::write(game.join("mods/LegacyJavaFixer-1.0.jar"), "x").unwrap();
        assert!(!ensure(&net, &core, &game, "1.7.2", &libs).await.unwrap());
        assert!(!sorts_in_place(&d.path().join("yok.jar")));
    }
}
