//! vulu-cli — başlıksız araç: vulu girişi, vulu Packs, instance açma; geliştirme için sürüm kurma ve komut satırı.

mod commands;
mod game;

use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use commands::{Ctx, LaunchOpts};
use vulu_core::Paths;
use vulu_launch::args::LaunchContext;
use vulu_launch::session::Session;

const USAGE: &str = "kullanım:
  vulu-cli login [kullanıcı]          vulu hesabıyla giriş (şifre sorulur, saklanmaz)
  vulu-cli logout | whoami
  vulu-cli pack list | install <ad|id> | update <ad|id>
  vulu-cli instances                  kurulu instance'lar
  vulu-cli legacy [--data DIR]        eski launcher verisini yalnız okuyup listeler
  vulu-cli launch --instance <klasör> [--smoke] [--verify] [--world W]

  geliştirme:
  vulu-cli install <sürüm> [--verify] [--loader L]
  vulu-cli argv    <sürüm> [--java J] [--user U] [--ram MB] [--world W] [--loader L]
  vulu-cli launch  <sürüm> [--java J] [--user U] [--ram MB] [--world W] [--loader L] [--smoke]

  --root   varsayılan ~/.local/share/vulu-rs-dev
  --loader fabric[:sürüm] | quilt[:sürüm] | forge:sürüm | neoforge:sürüm
  --verify var olan dosyaların sha1'ini de denetle (varsayılan: yalnız boyut, açılıştaki gibi)
  --smoke  oyun penceresi açılınca süreci kapatır; 180 sn içinde açılmazsa hata";

#[derive(Default)]
struct Opts {
    pos: Vec<String>,
    root: Option<PathBuf>,
    data: Option<PathBuf>,
    java: Option<PathBuf>,
    user: Option<String>,
    ram: Option<u32>,
    world: Option<String>,
    instance: Option<String>,
    loader: Option<String>,
    smoke: bool,
    verify: bool,
}

fn parse() -> Result<Opts> {
    let mut o = Opts::default();
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        let mut val = || it.next().with_context(|| format!("{a} değeri eksik"));
        match a.as_str() {
            "--version" | "-V" => {
                println!("vulu-cli {}", vulu_core::VERSION);
                std::process::exit(0);
            }
            "--root" => o.root = Some(val()?.into()),
            "--data" => o.data = Some(val()?.into()),
            "--java" => o.java = Some(val()?.into()),
            "--user" => o.user = Some(val()?),
            "--ram" => o.ram = Some(val()?.parse().context("--ram sayı olmalı")?),
            "--world" => o.world = Some(val()?),
            "--instance" => o.instance = Some(val()?),
            "--loader" => o.loader = Some(val()?),
            "--smoke" => o.smoke = true,
            "--verify" => o.verify = true,
            s if s.starts_with("--") => bail!("bilinmeyen seçenek: {s}\n{USAGE}"),
            _ => o.pos.push(a),
        }
    }
    Ok(o)
}

#[tokio::main(flavor = "multi_thread", worker_threads = 4)]
async fn main() -> Result<()> {
    let o = parse()?;
    let paths = match &o.root {
        Some(r) => Paths::under(r),
        None => Paths::dev().context("HOME bulunamadı")?,
    };
    let pos: Vec<&str> = o.pos.iter().map(String::as_str).collect();
    match pos.as_slice() {
        ["login"] => commands::login(&Ctx::new(paths)?, o.user.clone()).await,
        ["login", user] => commands::login(&Ctx::new(paths)?, Some(user.to_string())).await,
        ["logout"] => commands::logout(&Ctx::new(paths)?).await,
        ["whoami"] => commands::whoami(&Ctx::new(paths)?).await,
        ["pack", "list"] => commands::pack_list(&Ctx::new(paths)?).await,
        ["pack", "install", key] => commands::pack_install(&Ctx::new(paths)?, key, false).await,
        ["pack", "update", key] => commands::pack_install(&Ctx::new(paths)?, key, true).await,
        ["instances"] => commands::instances(&paths),
        ["legacy"] => {
            let legacy = match &o.data {
                Some(d) => Paths::under(d),
                None => Paths::legacy().context("HOME bulunamadı")?,
            };
            commands::legacy(&legacy)
        }
        ["launch"] if o.instance.is_some() => {
            let opts = LaunchOpts { folder: o.instance.clone().unwrap(), smoke: o.smoke, verify: o.verify, world: o.world.clone() };
            commands::launch_instance(&Ctx::new(paths)?, opts).await
        }
        [cmd @ ("install" | "argv" | "launch"), version] => dev(&o, &paths, cmd, version).await,
        _ => {
            eprintln!("{USAGE}");
            std::process::exit(2);
        }
    }
}

/// Geliştirme komutları: sürümü kur, komut satırını yazdır ya da çevrimdışı oturumla aç.
async fn dev(o: &Opts, paths: &Paths, cmd: &str, version: &str) -> Result<()> {
    let net = vulu_net::Net::new()?;
    let existing = if o.verify { vulu_net::Existing::Hash } else { vulu_net::Existing::Size };
    let ready = game::prepare(&net, &paths.core(), version, o.loader.as_deref(), o.java.clone(), existing).await?;
    if cmd == "install" {
        return Ok(());
    }
    let version_id = ready.prepared.version.id.clone();
    let ctx = LaunchContext {
        core: paths.core(),
        game_dir: paths.instances().join(&version_id),
        java: ready.java,
        max_ram_mb: o.ram.unwrap_or(4096),
        agent_jvm: vec![],
        user_jvm: vec![],
        session: Session::offline(o.user.as_deref().unwrap_or("vulu")),
        launcher_name: "vulu".into(),
        launcher_version: vulu_core::VERSION.into(),
        quick_play_world: o.world.clone(),
        window: None,
    };
    let built = vulu_launch::args::build(&ready.prepared.version, &ready.prepared.libs, &ctx, &vulu_launch::Env::current())?;
    if cmd == "argv" {
        println!("{}", built.program.display());
        for a in &built.args {
            println!("{a}");
        }
        return Ok(());
    }
    game::run(&built, o.smoke, &[]).await
}
