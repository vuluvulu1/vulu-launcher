//! Altın komut satırları: `tools/cmllib-golden` (CmlLib 4.0.6) çıktısıyla Rust motorunun çıktısı karşılaştırılır.
//! Normalize: kök → `<ROOT>`, java → `<JAVA>`, UUID → `<UUID>` (CmlLib çevrimdışı UUID'yi rastgele üretir).
//! Bilinçli farklar: `minecraft.launcher.brand/version` (CmlLib: minecraft-launcher / 2, vulu: vulu / sürüm; testte
//! CmlLib değerleri verilir). Mod yükleyicide istemci jar'ı ikisinde de `versions/<çocuk>/<çocuk>.jar` (ebeveynin kopyası;
//! Forge/NeoForge `-DignoreList=...${version_name}.jar` ile bu adı bekliyor).
#![cfg(unix)]

use vulu_launch::args::{self, LaunchContext};
use vulu_launch::rules::{Arch, Env, Os};
use vulu_launch::session::Session;
use vulu_launch::{Version, library};

fn load(name: &str) -> Version {
    let p = format!("{}/tests/fixtures/{name}.json", env!("CARGO_MANIFEST_DIR"));
    Version::from_json(&std::fs::read_to_string(p).unwrap()).unwrap()
}

fn rust_argv(v: &Version, game_dir: &str) -> Vec<String> {
    let env = Env { os: Os::Linux, arch: Arch::X64, ..Env::current() };
    let libs = library::resolve(v, &env);
    let ctx = LaunchContext {
        core: "<ROOT>/minecraft_core".into(),
        game_dir: format!("<ROOT>/instances/{game_dir}").into(),
        java: "<JAVA>".into(),
        max_ram_mb: 4096,
        agent_jvm: vec![],
        user_jvm: vec![],
        session: Session::offline("Steve"),
        launcher_name: "minecraft-launcher".into(),
        launcher_version: "2".into(),
        quick_play_world: None,
        quick_play_server: None,
        window: None,
    };
    let cmd = args::build(v, &libs, &ctx, &env).unwrap();
    let mut out = vec![cmd.program.display().to_string()];
    out.extend(cmd.args.into_iter().map(|a| if a == ctx.session.uuid { "<UUID>".to_string() } else { a }));
    out
}

fn golden(id: &str) -> Vec<String> {
    let p = format!("{}/tests/golden/{id}.argv", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(p).unwrap().lines().map(str::to_string).collect()
}

fn assert_same(id: &str, v: &Version) {
    assert_same_in(id, v, id);
}

/// `game_dir`: altın araç oyun klasörünü komut satırındaki sürüm adıyla kurar; Forge/NeoForge'da bu MC sürümüdür.
fn assert_same_in(id: &str, v: &Version, game_dir: &str) {
    let (g, r) = (golden(id), rust_argv(v, game_dir));
    for (i, (a, b)) in g.iter().zip(&r).enumerate() {
        assert_eq!(a, b, "{id}: {i}. argüman farklı");
    }
    assert_eq!(g.len(), r.len(), "{id}: argüman sayısı farklı");
}

#[test]
fn vanilla_1_21_4_matches_cmllib() {
    assert_same("1.21.4", &load("1.21.4"));
}

#[test]
fn vanilla_26_3_matches_cmllib() {
    assert_same("26.3", &load("26.3"));
}

#[test]
fn fabric_26_3_matches_cmllib() {
    let v = Version::merge(load("fabric-loader-0.20.1-26.3"), load("26.3"));
    assert_same("fabric-loader-0.20.1-26.3", &v);
}

#[test]
fn quilt_1_21_4_matches_cmllib() {
    let v = Version::merge(load("quilt-loader-0.30.2-1.21.4"), load("1.21.4"));
    assert_same("quilt-loader-0.30.2-1.21.4", &v);
}

#[test]
fn neoforge_1_21_1_matches_cmllib() {
    let v = Version::merge(load("neoforge-21.1.268"), load("1.21.1"));
    assert_same_in("neoforge-21.1.268", &v, "1.21.1");
}

#[test]
fn forge_1_20_1_matches_cmllib() {
    let v = Version::merge(load("1.20.1-forge-47.4.28"), load("1.20.1"));
    assert_same_in("1.20.1-forge-47.4.28", &v, "1.20.1");
}

#[test]
fn legacy_neoforge_1_20_1_matches_cmllib() {
    let v = Version::merge(load("neoforge-legacy-1.20.1-forge-47.1.106"), load("1.20.1"));
    assert_same_in("1.20.1-forge-47.1.106", &v, "1.20.1");
}

#[test]
fn vanilla_1_16_5_matches_cmllib() {
    // Java 8 dönemi: eski natives biçimi ("natives" haritası + sınıflayıcılar)
    assert_same("1.16.5", &load("1.16.5"));
}
