//! Prism/MultiMC paketinin kendi parçaları (`patches/*.json`): paket oyunun, Forge'un ya da LWJGL'nin yerine kendi sürümünü
//! getirebilir (GTNH'nin Java 17+ paketi gibi). İçe aktarırken `.vulu-prism/` altında saklanır; açılışta bilinen sürümle
//! birleştirilip tek bir sürüm JSON'u (`versions/<mc>-prism-<özet>/`) yazılır, gerisini `install::ensure` yapar.

use std::path::{Path, PathBuf};

use serde::Deserialize;
use vulu_net::Net;

use crate::error::{Error, Result, io};
use crate::version::{Arguments, Artifact, AssetIndexRef, JavaVersion, Library, Version};

/// Instance klasöründe paketin parçalarının durduğu yer: `mmc-pack.json`, `patches/`, `libraries/`.
pub const DIR: &str = ".vulu-prism";

/// Yükleyici bileşenleri (Prism kimliği, vulu adı).
pub const LOADERS: [(&str, &str); 4] =
    [("net.minecraftforge", "forge"), ("net.neoforged", "neoforge"), ("net.fabricmc.fabric-loader", "fabric"), ("org.quiltmc.quilt-loader", "quilt")];

#[derive(Debug, Deserialize)]
struct Pack {
    #[serde(default)]
    components: Vec<Component>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Component {
    #[serde(default)]
    uid: String,
    #[serde(default)]
    version: Option<String>,
    #[serde(default)]
    cached_version: Option<String>,
    #[serde(default)]
    disabled: bool,
}

/// Parça dosyası (Prism'in "OneSix" biçimi).
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Patch {
    #[serde(default)]
    main_class: Option<String>,
    #[serde(default)]
    minecraft_arguments: Option<String>,
    #[serde(default, rename = "+tweakers")]
    tweakers: Vec<String>,
    #[serde(default, rename = "+jvmArgs")]
    jvm_args: Vec<String>,
    #[serde(default)]
    libraries: Vec<PatchLibrary>,
    #[serde(default, rename = "+libraries")]
    more_libraries: Vec<PatchLibrary>,
    #[serde(default)]
    main_jar: Option<PatchLibrary>,
    #[serde(default)]
    asset_index: Option<AssetIndexRef>,
    #[serde(default)]
    compatible_java_majors: Vec<u32>,
    #[serde(default, rename = "type")]
    kind: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct PatchLibrary {
    #[serde(flatten)]
    lib: Library,
    /// `local`: dosya paketin `libraries/` klasöründedir.
    #[serde(default, rename = "MMC-hint")]
    hint: Option<String>,
    #[serde(default, rename = "MMC-absoluteUrl")]
    absolute_url: Option<String>,
    #[serde(default, rename = "MMC-filename")]
    file_name: Option<String>,
}

/// Paketin parçaları okunmuş hali.
#[derive(Debug)]
pub struct Parts {
    dir: PathBuf,
    components: Vec<Component>,
    /// Parçaların içeriğine bağlı kısa özet (sürüm klasörünün adı için).
    digest: String,
}

/// Birleştirilmiş sürüm ve eklenecek JVM argümanları.
#[derive(Debug)]
pub struct Composed {
    pub version: Version,
    pub jvm_args: Vec<String>,
}

fn bad(what: &str) -> Error {
    Error::Other(format!("paketin Prism bilgisi okunamadı: {what}"))
}

impl Parts {
    /// Instance'ta Prism parçaları varsa ve paketin sürümleri (kullanıcı sonradan değiştirmediyse) hâlâ aynıysa okur.
    pub fn open(game_dir: &Path, mc: &str, loader_version: Option<&str>) -> Result<Option<Parts>> {
        use sha1::Digest;
        let dir = game_dir.join(DIR);
        let Ok(bytes) = std::fs::read(dir.join("mmc-pack.json")) else { return Ok(None) };
        let pack: Pack = serde_json::from_slice(&bytes).map_err(|_| bad("mmc-pack.json"))?;
        let components: Vec<Component> = pack.components.into_iter().filter(|c| !c.disabled).collect();
        let version = |uid: &str| {
            let c = components.iter().find(|c| c.uid == uid)?;
            c.version.as_deref().or(c.cached_version.as_deref())
        };
        let loader = LOADERS.iter().find_map(|(uid, _)| version(uid));
        if version("net.minecraft") != Some(mc) || loader.is_some_and(|l| Some(l) != loader_version) {
            return Ok(None);
        }
        let mut h = sha1::Sha1::new();
        h.update(&bytes);
        for c in &components {
            if let Ok(b) = std::fs::read(patch_path(&dir, &c.uid)) {
                h.update(&b);
            }
        }
        // yerel kütüphanelerin yolu pakete göredir: aynı paketin iki kopyası birbirinin dosyasını göstermesin
        h.update(dir.to_string_lossy().as_bytes());
        let digest = hex::encode(h.finalize())[..12].to_string();
        Ok(Some(Parts { dir, components, digest }))
    }

    fn patched(&self, uid: &str) -> bool {
        patch_path(&self.dir, uid).is_file()
    }

    /// Paket oyunun kendisini değiştirmiş mi.
    pub fn own_game(&self) -> bool {
        self.patched("net.minecraft")
    }

    /// Paket mod yükleyiciyi kendi getiriyor mu (o zaman ayrıca kurulmaz).
    pub fn own_loader(&self) -> bool {
        LOADERS.iter().any(|(uid, _)| self.patched(uid))
    }

    pub fn id(&self, mc: &str) -> String {
        format!("{mc}-prism-{}", self.digest)
    }

    /// `base`: paketin değiştirmediği oyun ve yükleyicinin birleşmiş sürümü (oyun `own_game` ise `None`).
    pub async fn compose(&self, net: &Net, mc: &str, base: Option<Version>, loader: Option<Version>) -> Result<Composed> {
        let own_game = base.is_none();
        let mut v = base.unwrap_or_default();
        let mut jvm_args = Vec::new();
        for c in &self.components {
            let patch = match std::fs::read(patch_path(&self.dir, &c.uid)) {
                Ok(b) => serde_json::from_slice::<Patch>(&b).map_err(|_| bad(&c.uid))?,
                // Oyunun kendi dosyası LWJGL'yi saymaz; Prism onu ayrı listesinden alır
                Err(_) if own_game && matches!(c.uid.as_str(), "org.lwjgl" | "org.lwjgl3") => {
                    let ver = c.version.as_deref().or(c.cached_version.as_deref()).ok_or_else(|| bad(&c.uid))?;
                    net.get_json(&format!("https://meta.prismlauncher.net/v1/{}/{ver}.json", c.uid)).await?
                }
                Err(_) => {
                    if let Some(l) = loader.as_ref().filter(|_| LOADERS.iter().any(|(uid, _)| *uid == c.uid)) {
                        v = Version::merge(l.clone(), v);
                    }
                    continue;
                }
            };
            self.apply(&mut v, &mut jvm_args, patch);
        }
        v.id = self.id(mc);
        v.inherits_from = None;
        // oyun jar'ı vanilla ile aynıysa ortak dosya, değilse bu sürümün kendi dosyası
        let official = v.downloads.get("client").is_some_and(|a| a.url.contains(".mojang.com/"));
        v.jar = official.then(|| mc.to_string());
        if v.assets.is_none() {
            v.assets = v.asset_index.as_ref().map(|a| a.id.clone());
        }
        Ok(Composed { version: v, jvm_args })
    }

    fn apply(&self, v: &mut Version, jvm_args: &mut Vec<String>, p: Patch) {
        v.main_class = p.main_class.or(v.main_class.take());
        v.kind = p.kind.or(v.kind.take());
        v.asset_index = p.asset_index.or(v.asset_index.take());
        if let Some(line) = p.minecraft_arguments {
            (v.minecraft_arguments, v.arguments) = (Some(line), None);
        }
        for t in p.tweakers {
            match (&mut v.minecraft_arguments, &mut v.arguments) {
                (_, Some(Arguments { game, .. })) => {
                    game.extend(["--tweakClass".to_string(), t].map(crate::version::Argument::Plain));
                }
                (line, None) => *line = Some(format!("{} --tweakClass {t}", line.take().unwrap_or_default()).trim().to_string()),
            }
        }
        jvm_args.extend(p.jvm_args);
        if let Some(java) = java_for(&p.compatible_java_majors) {
            v.java_version = Some(java);
        }
        if let Some(a) = p.main_jar.map(|l| self.library(l)).and_then(|l| l.downloads).and_then(|d| d.artifact) {
            v.downloads.insert("client".into(), a);
        }
        for l in p.libraries.into_iter().chain(p.more_libraries) {
            let l = self.library(l);
            // aynı kütüphane: paketinki geçerlidir, sınıf yolundaki yeri değişmez (kuralları ayrı olabilir: hepsi kalır)
            let key = crate::library::key_of(&l.name);
            match v.libraries.iter().position(|o| crate::library::key_of(&o.name) == key && o.rules == l.rules && o.natives.is_some() == l.natives.is_some()) {
                Some(i) => v.libraries[i] = l,
                None => v.libraries.push(l),
            }
        }
    }

    fn library(&self, p: PatchLibrary) -> Library {
        let mut l = p.lib;
        if p.hint.as_deref() == Some("local") {
            // mutlak yol: ortak kütüphane klasörüne eklenince kendisi kalır
            let file = p.file_name.or_else(|| crate::library::maven_path(&l.name).and_then(|m| m.rsplit('/').next().map(str::to_string)));
            let path = file.filter(|f| !f.contains(['/', '\\', ':']) && f != "..").map(|f| self.dir.join("libraries").join(f).display().to_string());
            l.downloads = Some(crate::version::LibraryDownloads { artifact: Some(Artifact { path, ..Default::default() }), classifiers: None });
        } else if let Some(url) = p.absolute_url {
            l.downloads = Some(crate::version::LibraryDownloads { artifact: Some(Artifact { url, ..Default::default() }), classifiers: None });
        }
        l
    }
}

fn patch_path(dir: &Path, uid: &str) -> PathBuf {
    // kimlik dosya adı olur: klasör dışına çıkamasın
    let safe = !uid.is_empty() && !uid.contains(['/', '\\', ':']) && !uid.contains("..");
    dir.join("patches").join(if safe { format!("{uid}.json") } else { "-".into() })
}

/// Paketin istediği Java: Mojang'ın sunduklarından en yenisi (yeni Java'ya uyarlanan paketler orada daha hızlıdır).
fn java_for(majors: &[u32]) -> Option<JavaVersion> {
    const MOJANG: [(u32, &str); 5] =
        [(25, "java-runtime-epsilon"), (21, "java-runtime-delta"), (17, "java-runtime-gamma"), (16, "java-runtime-alpha"), (8, "jre-legacy")];
    MOJANG.into_iter().find(|(m, _)| majors.contains(m)).map(|(m, c)| JavaVersion { component: c.into(), major_version: m })
}

/// Birleşmiş sürümü `install::ensure`'un okuyacağı yere yazar.
pub fn write(core: &Path, v: &Version) -> Result<()> {
    let path = core.join("versions").join(&v.id).join(format!("{}.json", v.id));
    let dir = path.parent().expect("sürüm klasörü");
    std::fs::create_dir_all(dir).map_err(|e| io(dir, e))?;
    std::fs::write(&path, serde_json::to_vec(v).expect("JSON")).map_err(|e| io(&path, e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Env;

    fn pack(dir: &Path, files: &[(&str, &str)]) {
        for (n, t) in files {
            let p = dir.join(DIR).join(n);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, t).unwrap();
        }
    }

    const PACK: &str = r#"{"components":[{"uid":"org.lwjgl3","version":"3.4.3"},{"uid":"net.minecraft","version":"1.7.10"},
        {"uid":"erken","cachedVersion":"1"},{"uid":"net.minecraftforge","version":"10.13.4.1614"}]}"#;

    #[tokio::test]
    async fn pack_with_its_own_game_forge_and_lwjgl_is_composed() {
        let d = tempfile::tempdir().unwrap();
        pack(d.path(), &[
            ("mmc-pack.json", PACK),
            ("patches/org.lwjgl3.json", r#"{"libraries":[{"name":"org.lwjgl:lwjgl:3.4.3","downloads":{"artifact":{"url":"https://x/l.jar"}}}]}"#),
            ("patches/net.minecraft.json", r#"{"mainClass":"M","minecraftArguments":"--username ${auth_player_name}","compatibleJavaMajors":[17,21,25,26],
                "assetIndex":{"id":"1.7.10","sha1":"a","url":"u"},"libraries":[{"name":"a:b:1"}],
                "mainJar":{"name":"com.mojang:minecraft:1.7.10:client","downloads":{"artifact":{"url":"https://launcher.mojang.com/c.jar","sha1":"s","size":5}}}}"#),
            ("patches/erken.json", r#"{"+jvmArgs":["-Dx=1"],"libraries":[{"name":"g:yama:3:forgePatches","MMC-hint":"local"}]}"#),
            ("patches/net.minecraftforge.json", r#"{"mainClass":"R","+tweakers":["T"],"libraries":[{"name":"a:b:2"},{"name":"f:forge:1","MMC-absoluteUrl":"https://y/f.jar"}]}"#),
        ]);
        assert!(Parts::open(d.path(), "1.7.10", Some("1")).unwrap().is_none(), "kullanıcı Forge'u değiştirmiş");
        assert!(Parts::open(d.path(), "1.8", Some("10.13.4.1614")).unwrap().is_none());
        let p = Parts::open(d.path(), "1.7.10", Some("10.13.4.1614")).unwrap().unwrap();
        assert!(p.own_game() && p.own_loader());
        let c = p.compose(&Net::new().unwrap(), "1.7.10", None, None).await.unwrap();
        let v = &c.version;
        assert_eq!((v.main_class.as_deref(), v.minecraft_arguments.as_deref()), (Some("R"), Some("--username ${auth_player_name} --tweakClass T")));
        assert_eq!(v.java_version.as_ref().map(|j| j.component.as_str()), Some("java-runtime-epsilon"));
        assert_eq!((v.jar_id(), v.downloads["client"].size, c.jvm_args.as_slice()), ("1.7.10", Some(5), ["-Dx=1".to_string()].as_slice()));
        let libs = crate::library::resolve(v, &Env::current());
        let own = d.path().join(DIR).join("libraries").join("yama-3-forgePatches.jar");
        let got: Vec<&str> = libs.iter().map(|l| l.path.as_str()).collect();
        assert_eq!(got, ["org/lwjgl/lwjgl/3.4.3/lwjgl-3.4.3.jar", "a/b/2/b-2.jar", own.to_str().unwrap(), "f/forge/1/forge-1.jar"]);
        assert_eq!((libs[2].url.as_deref(), libs[3].url.as_deref()), (None, Some("https://y/f.jar")));
        // yazılan JSON geri okununca aynı
        write(d.path(), v).unwrap();
        let f = d.path().join("versions").join(&v.id).join(format!("{}.json", v.id));
        assert_eq!(&Version::from_json(&std::fs::read_to_string(f).unwrap()).unwrap(), v);
    }

    #[tokio::test]
    async fn patch_over_known_game_keeps_the_rest() {
        let d = tempfile::tempdir().unwrap();
        pack(d.path(), &[
            ("mmc-pack.json", r#"{"components":[{"uid":"net.minecraft","version":"1.20.1"},{"uid":"net.fabricmc.fabric-loader","version":"0.16"},{"uid":"ek"},{"uid":"../kacis"}]}"#),
            ("patches/ek.json", r#"{"+libraries":[{"name":"e:k:1","url":"https://z/"}]}"#),
        ]);
        let p = Parts::open(d.path(), "1.20.1", Some("0.16")).unwrap().unwrap();
        assert!(!p.own_game() && !p.own_loader());
        let base = Version { id: "1.20.1".into(), main_class: Some("M".into()), arguments: Some(Arguments::default()), ..Default::default() };
        let loader = Version { id: "f".into(), main_class: Some("Knot".into()), ..Default::default() };
        let c = p.compose(&Net::new().unwrap(), "1.20.1", Some(base), Some(loader)).await.unwrap();
        assert_eq!(c.version.main_class.as_deref(), Some("Knot"));
        assert_eq!(c.version.libraries[0].name, "e:k:1");
        assert!(c.version.id.starts_with("1.20.1-prism-"));
    }
}
