//! Altın komut satırları: `tools/cmllib-golden` (CmlLib 4.0.6) çıktısıyla Rust motorunun çıktısı karşılaştırılır.
//! Normalize: kök → `<ROOT>`, java → `<JAVA>`, UUID → `<UUID>` (CmlLib çevrimdışı UUID'yi rastgele üretir).
//! Bilinçli farklar: `minecraft.launcher.brand/version` (CmlLib: minecraft-launcher / 2, vulu: vulu / sürüm).
#![cfg(unix)]

use vulu_launch::args::{self, LaunchContext};
use vulu_launch::rules::{Arch, Env, Os};
use vulu_launch::session::Session;
use vulu_launch::{Version, library};

fn load(name: &str) -> Version {
    let p = format!("{}/tests/fixtures/{name}.json", env!("CARGO_MANIFEST_DIR"));
    Version::from_json(&std::fs::read_to_string(p).unwrap()).unwrap()
}

fn rust_argv(v: &Version, id: &str) -> Vec<String> {
    let env = Env { os: Os::Linux, arch: Arch::X64, ..Env::current() };
    let libs = library::resolve(v, &env);
    let ctx = LaunchContext {
        core: "<ROOT>/minecraft_core".into(),
        game_dir: format!("<ROOT>/instances/{id}").into(),
        java: "<JAVA>".into(),
        max_ram_mb: 4096,
        agent_jvm: vec![],
        user_jvm: vec![],
        session: Session::offline("Steve"),
        launcher_name: "minecraft-launcher".into(),
        launcher_version: "2".into(),
        quick_play_world: None,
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
    let (g, r) = (golden(id), rust_argv(v, id));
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
