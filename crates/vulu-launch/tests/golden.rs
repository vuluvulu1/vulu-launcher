//! Altın komut satırları: `tools/cmllib-golden` (CmlLib 4.0.6) çıktısıyla Rust motorunun çıktısı karşılaştırılır.
//! Normalize: kök → `<ROOT>`, java → `<JAVA>`, UUID → `<UUID>` (CmlLib çevrimdışı UUID'yi rastgele üretir).
//! Bilinçli farklar: `minecraft.launcher.brand/version` (CmlLib: minecraft-launcher / 2, vulu: vulu / sürüm; testte
//! CmlLib değerleri verilir) ve mod yükleyicide istemci jar'ı: CmlLib ebeveynin jar'ını `versions/<çocuk>/<çocuk>.jar`
//! olarak kopyalar, vulu kopyalamadan `versions/<ebeveyn>/<ebeveyn>.jar`'ı kullanır (ikisi de açılıyor; duman testi).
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

fn golden(id: &str, parent: Option<&str>) -> Vec<String> {
    let p = format!("{}/tests/golden/{id}.argv", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(p).unwrap();
    let text = match parent {
        Some(parent) => text.replace(
            &format!("<ROOT>/minecraft_core/versions/{id}/{id}.jar"),
            &format!("<ROOT>/minecraft_core/versions/{parent}/{parent}.jar"),
        ),
        None => text,
    };
    text.lines().map(str::to_string).collect()
}

fn assert_same(id: &str, v: &Version) {
    let parent = (v.jar_id() != id).then(|| v.jar_id().to_string());
    let (g, r) = (golden(id, parent.as_deref()), rust_argv(v, id));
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
