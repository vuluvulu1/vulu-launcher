//! Komut satırı kurma: sürüm JSON'unun argüman şablonu + vulu'nun ekleri, CmlLib ile aynı sıra.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::library::LibFile;
use crate::rules::{Env, allowed};
use crate::session::Session;
use crate::version::{Argument, Arguments, Version};

/// CmlLib.Core 4 `MLaunchOption.DefaultExtraJvmArguments`.
pub const CMLLIB_DEFAULT_JVM: &[&str] = &[
    "-XX:+UnlockExperimentalVMOptions",
    "-XX:+UseG1GC",
    "-XX:G1NewSizePercent=20",
    "-XX:G1ReservePercent=20",
    "-XX:MaxGCPauseMillis=50",
    "-XX:G1HeapRegionSize=16M",
    "-Dlog4j2.formatMsgNoLookups=true",
];

/// vulu'nun ekleri (C# `GameLauncher`: EnglishLocaleArgs + SkipPerfCounterArgs).
pub const VULU_EXTRA_JVM: &[&str] = &[
    "-Duser.language=en",
    "-Duser.country=US",
    "-Doshi.os.windows.hkeyperfdata=false",
    "-Doshi.os.windows.perfproc.disabled=true",
];

#[derive(Debug, Clone)]
pub struct LaunchContext {
    /// `minecraft_core` klasörü.
    pub core: PathBuf,
    pub game_dir: PathBuf,
    pub java: PathBuf,
    pub max_ram_mb: u32,
    /// En başa (skin ajanı gibi).
    pub agent_jvm: Vec<String>,
    /// Kullanıcının JVM argümanları (vulu varsayılanlarından sonra).
    pub user_jvm: Vec<String>,
    pub session: Session,
    pub launcher_name: String,
    pub launcher_version: String,
    pub quick_play_world: Option<String>,
    /// Açılınca bağlanılacak sunucu (`host` ya da `host:port`).
    pub quick_play_server: Option<String>,
    /// Oyun penceresi (ayarlardan); `None` = oyunun varsayılanı.
    pub window: Option<GameWindow>,
}

/// Oyun penceresi boyutu; 0×0 = oyunun varsayılanı.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GameWindow {
    pub width: u32,
    pub height: u32,
    pub fullscreen: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
}

pub fn natives_dir(core: &Path, version_id: &str) -> PathBuf {
    core.join("versions").join(version_id).join("natives")
}

/// İndirilen istemci jar'ı (mod yükleyicide ebeveynin jar'ı).
pub fn client_jar(core: &Path, v: &Version) -> PathBuf {
    let id = v.jar_id();
    core.join("versions").join(id).join(format!("{id}.jar"))
}

/// Classpath'e giren jar: her zaman `versions/<id>/<id>.jar` (mod yükleyicide ebeveynin kopyası; resmi launcher ve CmlLib
/// gibi). Forge/NeoForge `-DignoreList=...${version_name}.jar` ile bu adı bekler, ebeveyn adıyla girerse modül çakışır.
pub fn launch_jar(core: &Path, v: &Version) -> PathBuf {
    core.join("versions").join(&v.id).join(format!("{}.jar", v.id))
}

fn sep() -> &'static str {
    if cfg!(windows) { ";" } else { ":" }
}

fn substitute(s: &str, vars: &HashMap<&str, String>) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        match after.find('}') {
            Some(end) => {
                let key = &after[..end];
                match vars.get(key) {
                    Some(v) => out.push_str(v),
                    None => out.push_str(&rest[start..start + 2 + end + 1]),
                }
                rest = &after[end + 1..];
            }
            None => {
                out.push_str(&rest[start..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

fn expand(list: &[Argument], env: &Env, vars: &HashMap<&str, String>, out: &mut Vec<String>) {
    for a in list {
        match a {
            Argument::Plain(s) => out.push(substitute(s, vars)),
            Argument::Conditional { rules, value } => {
                if allowed(rules, env) {
                    out.extend(value.iter().map(|s| substitute(s, vars)));
                }
            }
        }
    }
}

/// `arguments`'ı olmayan sürümlerin (1.12.2 ve öncesi) JVM argümanları; yeni sürümlerde bunlar JSON'da yazar.
const LEGACY_JVM: [&str; 5] = [
    "-Djava.library.path=${natives_directory}",
    "-Dminecraft.launcher.brand=${launcher_name}",
    "-Dminecraft.launcher.version=${launcher_version}",
    "-cp",
    "${classpath}",
];

/// Eski biçimin argüman şablonu: oyunun satırı boşluktan bölünür (yer tutucular sonra dolar, boşluklu yol bölünmez).
fn legacy_arguments(line: &str) -> Arguments {
    let plain = |s: &str| Argument::Plain(s.to_string());
    Arguments { game: line.split_whitespace().map(plain).collect(), jvm: LEGACY_JVM.iter().map(|s| plain(s)).collect() }
}

/// Komutu kurar. `libs`: `library::resolve` çıktısı.
pub fn build(v: &Version, libs: &[LibFile], ctx: &LaunchContext, env: &Env) -> crate::Result<Command> {
    let legacy = v.arguments.is_none();
    let arguments = match (&v.arguments, &v.minecraft_arguments) {
        (Some(a), _) => a.clone(),
        (None, Some(line)) => legacy_arguments(line),
        (None, None) => return Err(crate::Error::Other(format!("{}: sürümde argüman yok", v.id))),
    };
    let main_class = v.main_class.clone().ok_or_else(|| crate::Error::Other("sürümde mainClass yok".into()))?;

    let lib_dir = ctx.core.join("libraries");
    let mut cp: Vec<String> = libs.iter().filter(|l| l.classpath).map(|l| lib_dir.join(&l.path).display().to_string()).collect();
    cp.push(launch_jar(&ctx.core, v).display().to_string());

    let s = &ctx.session;
    let assets = ctx.core.join("assets");
    let mut vars: HashMap<&str, String> = HashMap::new();
    vars.insert("auth_player_name", s.name.clone());
    vars.insert("auth_uuid", s.uuid.clone());
    vars.insert("auth_access_token", s.access_token.clone());
    vars.insert("auth_session", s.access_token.clone());
    vars.insert("user_type", s.user_type.clone());
    // CmlLib, Microsoft dışı oturumda bu ikisini şablon adlarıyla doldurur; oyun bunları yok sayıyor.
    vars.insert("auth_xuid", s.xuid.clone().unwrap_or_else(|| "xuid".into()));
    vars.insert("clientid", s.client_id.clone().unwrap_or_else(|| "clientId".into()));
    vars.insert("user_properties", "{}".into());
    vars.insert("version_name", v.id.clone());
    vars.insert("version_type", v.kind.clone().unwrap_or_else(|| "release".into()));
    vars.insert("game_directory", ctx.game_dir.display().to_string());
    vars.insert("assets_root", assets.display().to_string());
    // 1.7.2 ve öncesi kaynakları adlarıyla açılmış klasörde arar
    let named = v.asset_index.as_ref().map(|a| crate::assets::virtual_dir(&assets, &a.id)).filter(|d| d.is_dir());
    vars.insert("game_assets", named.unwrap_or_else(|| assets.clone()).display().to_string());
    vars.insert(
        "assets_index_name",
        v.asset_index.as_ref().map(|a| a.id.clone()).or_else(|| v.assets.clone()).unwrap_or_default(),
    );
    vars.insert("natives_directory", natives_dir(&ctx.core, &v.id).display().to_string());
    vars.insert("library_directory", lib_dir.display().to_string());
    vars.insert("classpath_separator", sep().into());
    vars.insert("classpath", cp.join(sep()));
    vars.insert("launcher_name", ctx.launcher_name.clone());
    vars.insert("launcher_version", ctx.launcher_version.clone());

    let mut env = env.clone();
    if let Some(world) = &ctx.quick_play_world
        && v.supports_quick_play()
    {
        env.features.insert("is_quick_play_singleplayer".into(), true);
        vars.insert("quickPlaySingleplayer", world.clone());
    }
    // Sunucuya giriş: 1.20+ quick play; eskilerde --server/--port (oyunun eski bayrakları)
    let mut legacy_server = None;
    if let Some(server) = ctx.quick_play_server.as_deref().filter(|_| ctx.quick_play_world.is_none()) {
        if v.supports_quick_play_multiplayer() {
            env.features.insert("is_quick_play_multiplayer".into(), true);
            vars.insert("quickPlayMultiplayer", server.to_string());
        } else {
            legacy_server = Some(vulu_net::ping::split_address(server));
        }
    }

    let mut legacy_size = vec![];
    if let Some(w) = ctx.window
        && w.width > 0
        && w.height > 0
    {
        env.features.insert("has_custom_resolution".into(), true);
        vars.insert("resolution_width", w.width.to_string());
        vars.insert("resolution_height", w.height.to_string());
        if legacy {
            legacy_size = vec!["--width".to_string(), w.width.to_string(), "--height".into(), w.height.to_string()];
        }
    }

    let mut args: Vec<String> = ctx.agent_jvm.clone();
    expand(&arguments.jvm, &env, &vars, &mut args);
    // Forge 1.20.3-49.0.2 yerini söylemeden `libraries` klasörünü çalışma klasöründe arar; instance'ta o klasör yok
    if main_class.starts_with("net.minecraftforge.bootstrap.") && !args.iter().any(|a| a.starts_with("-DlibraryDirectory=")) {
        args.push(format!("-DlibraryDirectory={}", lib_dir.display()));
    }
    // kullanıcı başka çöp toplayıcı seçtiyse G1 ile birlikte Java açılmaz
    let other = crate::jvm::other_collector(&ctx.user_jvm);
    args.extend(CMLLIB_DEFAULT_JVM.iter().filter(|a| !(other && a.contains("G1"))).map(|s| s.to_string()));
    args.extend(VULU_EXTRA_JVM.iter().map(|s| s.to_string()));
    args.extend(ctx.user_jvm.iter().cloned());
    args.push(format!("-Xmx{}m", ctx.max_ram_mb));
    if let Some(log) = v.logging.as_ref().and_then(|l| l.client.as_ref()) {
        let path = assets.join("log_configs").join(&log.file.id);
        args.push(log.argument.replace("${path}", &path.display().to_string()));
    }
    args.push(main_class);
    expand(&arguments.game, &env, &vars, &mut args);
    args.extend(legacy_size);
    if ctx.window.is_some_and(|w| w.fullscreen) {
        args.push("--fullscreen".into());
    }
    if let Some((host, port)) = legacy_server {
        args.extend(["--server".into(), host, "--port".into(), port.to_string()]);
    }

    Ok(Command { program: ctx.java.clone(), args, cwd: ctx.game_dir.clone() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> Version {
        let p = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
        Version::from_json(&std::fs::read_to_string(p).unwrap()).unwrap()
    }

    fn ctx() -> LaunchContext {
        LaunchContext {
            core: "/r/minecraft_core".into(),
            game_dir: "/r/instances/x".into(),
            java: "/usr/bin/java".into(),
            max_ram_mb: 4096,
            agent_jvm: vec![],
            user_jvm: vec![],
            session: Session::offline("Steve"),
            launcher_name: "vulu".into(),
            launcher_version: "0.0.1".into(),
            quick_play_world: None,
            quick_play_server: None,
            window: None,
        }
    }

    fn linux() -> Env {
        Env { os: crate::rules::Os::Linux, arch: crate::rules::Arch::X64, ..Env::current() }
    }

    #[test]
    fn unknown_placeholder_is_kept() {
        let vars = HashMap::from([("a", "1".to_string())]);
        assert_eq!(substitute("x${a}y${b}z", &vars), "x1y${b}z");
    }

    #[test]
    fn builds_vanilla_order_and_classpath() {
        let v = fixture("26.3.json");
        let libs = crate::library::resolve(&v, &linux());
        let c = build(&v, &libs, &ctx(), &linux()).unwrap();
        // yol ve sınıf yolu ayırıcısı sisteme göre değişir
        let a: Vec<String> = c.args.iter().map(|s| s.replace('\\', "/")).collect();
        let cp_i = a.iter().position(|s| s == "-cp").unwrap();
        assert!(a[cp_i + 1].ends_with(&format!("{}/r/minecraft_core/versions/26.3/26.3.jar", sep())));
        let main_i = a.iter().position(|s| s == "net.minecraft.client.main.Main").unwrap();
        assert!(a[main_i - 1].starts_with("-Dlog4j.configurationFile=/r/minecraft_core/assets/log_configs/"));
        assert_eq!(a[main_i - 2], "-Xmx4096m");
        assert!(a.contains(&"-Djava.library.path=/r/minecraft_core/versions/26.3/natives/java".to_string()));
        assert!(!a.iter().any(|s| s.contains("${")), "{a:?}");
        assert!(!a.contains(&"--demo".to_string()));
        assert!(!a.iter().any(|s| s.starts_with("--quickPlay")));
    }

    #[test]
    fn forge_bootstrap_is_told_where_the_libraries_are() {
        let mut v = fixture("26.3.json");
        let has = |v: &Version| build(v, &[], &ctx(), &linux()).unwrap().args.iter().filter(|a| a.starts_with("-DlibraryDirectory=")).count();
        assert_eq!(has(&v), 0);
        v.main_class = Some("net.minecraftforge.bootstrap.ForgeBootstrap".into());
        assert_eq!(has(&v), 1);
        v.arguments.as_mut().unwrap().jvm.push(crate::version::Argument::Plain("-DlibraryDirectory=${library_directory}".into()));
        assert_eq!(has(&v), 1, "yazılıysa ikinci kez verilmez");
    }

    #[test]
    fn quick_play_only_when_requested_and_supported() {
        let v = fixture("26.3.json");
        let mut cx = ctx();
        cx.quick_play_world = Some("Yeni Dünya".into());
        let c = build(&v, &[], &cx, &linux()).unwrap();
        let i = c.args.iter().position(|s| s == "--quickPlaySingleplayer").expect("quick play");
        assert_eq!(c.args[i + 1], "Yeni Dünya");
    }

    #[test]
    fn custom_resolution_and_fullscreen_args() {
        let v = fixture("26.3.json");
        let plain = build(&v, &[], &ctx(), &linux()).unwrap();
        assert!(!plain.args.iter().any(|s| s == "--width" || s == "--fullscreen"));
        let mut cx = ctx();
        cx.window = Some(GameWindow { width: 1280, height: 720, fullscreen: true });
        let a = build(&v, &[], &cx, &linux()).unwrap().args;
        let w = a.iter().position(|s| s == "--width").expect("--width");
        assert_eq!((a[w + 1].as_str(), a[w + 2].as_str(), a[w + 3].as_str()), ("1280", "--height", "720"));
        assert!(a.contains(&"--fullscreen".to_string()));
        // yalnız tam ekran: boyut eklenmez
        cx.window = Some(GameWindow { width: 0, height: 0, fullscreen: true });
        let a = build(&v, &[], &cx, &linux()).unwrap().args;
        assert!(a.contains(&"--fullscreen".to_string()) && !a.contains(&"--width".to_string()));
    }

    #[test]
    fn legacy_minecraft_arguments_become_a_full_command() {
        let v = Version {
            id: "1.7.10".into(),
            minecraft_arguments: Some("--username ${auth_player_name}  --gameDir ${game_directory} --userProperties ${user_properties}".into()),
            main_class: Some("Main".into()),
            ..Default::default()
        };
        let mut cx = ctx();
        cx.game_dir = "/r/bir iki".into();
        cx.window = Some(GameWindow { width: 800, height: 600, fullscreen: false });
        cx.quick_play_server = Some("oyun.vulu".into());
        let a: Vec<String> = build(&v, &[], &cx, &linux()).unwrap().args.iter().map(|s| s.replace('\\', "/")).collect();
        let main = a.iter().position(|s| s == "Main").unwrap();
        assert_eq!(
            a[main + 1..],
            ["--username", "Steve", "--gameDir", "/r/bir iki", "--userProperties", "{}", "--width", "800", "--height", "600", "--server", "oyun.vulu", "--port", "25565"]
        );
        assert_eq!(a[0], "-Djava.library.path=/r/minecraft_core/versions/1.7.10/natives");
        let cp = a.iter().position(|s| s == "-cp").unwrap();
        assert!(cp < main && a[cp + 1].ends_with("versions/1.7.10/1.7.10.jar"));
        assert!(build(&Version { main_class: Some("x".into()), ..Default::default() }, &[], &ctx(), &linux()).is_err());
    }

    #[test]
    fn server_join_uses_quick_play_on_new_versions() {
        let v = fixture("26.3.json");
        let mut cx = ctx();
        cx.quick_play_server = Some("oyun.vulu:25570".into());
        let c = build(&v, &[], &cx, &linux()).unwrap();
        let i = c.args.iter().position(|s| s == "--quickPlayMultiplayer").expect("quick play");
        assert_eq!(c.args[i + 1], "oyun.vulu:25570");
        assert!(!c.args.contains(&"--server".to_string()));
    }

    #[test]
    fn server_join_falls_back_to_server_flags_on_old_versions() {
        let v = fixture("1.16.5.json");
        let mut cx = ctx();
        cx.quick_play_server = Some("oyun.vulu".into());
        let c = build(&v, &[], &cx, &linux()).unwrap();
        let i = c.args.iter().position(|s| s == "--server").expect("--server");
        assert_eq!(&c.args[i + 1..i + 4], ["oyun.vulu", "--port", "25565"]);
        assert!(!c.args.iter().any(|s| s.starts_with("--quickPlay")));
    }
}
