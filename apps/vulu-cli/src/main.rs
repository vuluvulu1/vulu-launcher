//! vulu-cli — başlıksız araç: vulu girişi, vulu Packs, instance açma; geliştirme için sürüm kurma ve komut satırı.

mod commands;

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
  vulu-cli pack publish <klasör> [--dry-run] [--note N] [--out ZIP] [--force]
                                      (admin) bağlı paketi günceller; --dry-run hiçbir şey yüklemez
  vulu-cli import <zip|instance.cfg>  Prism, MultiMC, Technic ya da CurseForge paketini içe aktarır
  vulu-cli cf search <sınıf> <metin|proje>  projeler; numara verilirse o projenin dosyaları
  vulu-cli cf install <proje> [dosya] CurseForge modpack'i kurar
  vulu-cli cf add <klasör> <proje> [dosya]
                                      instance'a CurseForge içeriği ekler (bağımlılıklarıyla)
  vulu-cli create <ad> <sürüm> [--loader L:sürüm]
  vulu-cli manual <klasör> [--data DIR]
                                      elle indirilen dosyaları DIR'den (varsayılan İndirilenler) yerine koyar
  vulu-cli instances                  kurulu instance'lar
  vulu-cli missing <klasör>           modların isteyip bulamadığı modlar
  vulu-cli legacy [--data DIR]        eski launcher verisini yalnız okuyup listeler
  vulu-cli launch --instance <klasör> [--smoke] [--verify] [--world W] [--user U]
                                      --user: giriş yapmadan, çevrimdışı oturumla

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
    from: Option<PathBuf>,
    to: Option<PathBuf>,
    loader: Option<String>,
    note: Option<String>,
    out: Option<PathBuf>,
    dry_run: bool,
    force: bool,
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
            "--from" => o.from = Some(val()?.into()),
            "--to" => o.to = Some(val()?.into()),
            "--loader" => o.loader = Some(val()?),
            "--note" => o.note = Some(val()?),
            "--out" => o.out = Some(val()?.into()),
            "--dry-run" => o.dry_run = true,
            "--force" => o.force = true,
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
        ["pack", "publish", folder] => {
            let opts = commands::PublishOpts { folder: folder.to_string(), dry_run: o.dry_run, note: o.note.clone(), out: o.out.clone(), force: o.force };
            commands::pack_publish(&Ctx::new(paths)?, opts).await
        }
        ["import", path] => commands::import(paths, std::path::Path::new(path)).await,
        ["cf", "search", kind, text] => commands::cf_search(&Ctx::new(paths)?, kind, text).await,
        ["cf", "install", id] => commands::cf_install(&Ctx::new(paths)?, id, None).await,
        ["cf", "install", id, file] => commands::cf_install(&Ctx::new(paths)?, id, Some(file)).await,
        ["cf", "add", folder, id] => commands::cf_add(&Ctx::new(paths)?, folder, id, None).await,
        ["cf", "add", folder, id, file] => commands::cf_add(&Ctx::new(paths)?, folder, id, Some(file)).await,
        ["create", name, mc] => commands::create(&paths, name, mc, o.loader.as_deref()),
        ["manual", folder] => commands::manual(&paths, folder, o.data.clone()),
        ["instances"] => commands::instances(&paths),
        ["missing", folder] => commands::missing(&paths, folder),
        ["legacy"] => {
            let legacy = match &o.data {
                Some(d) => Paths::under(d),
                None => Paths::legacy().context("HOME bulunamadı")?,
            };
            commands::legacy(&legacy)
        }
        ["migrate"] => match (&o.from, &o.to) {
            (Some(from), Some(to)) => commands::migrate(from, to),
            _ => bail!("migrate: --from <dizin> ve --to <dizin> gerekli"),
        },
        ["launch"] if o.instance.is_some() => {
            let opts = LaunchOpts { folder: o.instance.clone().unwrap(), smoke: o.smoke, verify: o.verify, world: o.world.clone(), offline: o.user.clone() };
            commands::launch_instance(&Ctx::new(paths)?, opts).await
        }
        [cmd @ ("install" | "argv" | "launch"), version] => dev(&o, &paths, cmd, version).await,
        _ => {
            eprintln!("{USAGE}");
            std::process::exit(2);
        }
    }
}

/// Olayları terminale yazar (oyun çıktısı stdout, launcher satırları stderr).
pub(crate) fn print_events() -> vulu_play::Events {
    let last = std::sync::atomic::AtomicU64::new(u64::MAX);
    std::sync::Arc::new(move |e| match e {
        vulu_play::Event::GameLine(l) => println!("{l}"),
        vulu_play::Event::Log(l) if !l.is_empty() => eprintln!("\r{l:<40}"),
        vulu_play::Event::Progress { done, total } if total > 0 => {
            let pct = done.saturating_mul(100) / total;
            if last.swap(pct, std::sync::atomic::Ordering::Relaxed) != pct {
                eprint!("\rindiriliyor: %{pct:<3}");
            }
        }
        _ => {}
    })
}

/// Geliştirme komutları: sürümü kur, komut satırını yazdır ya da çevrimdışı oturumla aç.
async fn dev(o: &Opts, paths: &Paths, cmd: &str, version: &str) -> Result<()> {
    let net = vulu_net::Net::new()?;
    let existing = if o.verify { vulu_net::Existing::Hash } else { vulu_net::Existing::Size };
    let events = print_events();
    let ready = vulu_play::prepare(&net, &paths.core(), version, o.loader.as_deref(), o.java.clone(), None, existing, &events).await?;
    if cmd == "install" {
        return Ok(());
    }
    let version_id = ready.prepared.version.id.clone();
    ready.prepared.place_resources(&paths.instances().join(&version_id))?;
    let session = Session::offline(o.user.as_deref().unwrap_or("vulu"));
    let ctx = LaunchContext {
        core: paths.core(),
        game_dir: paths.instances().join(&version_id),
        java: ready.java,
        max_ram_mb: o.ram.unwrap_or(4096),
        agent_jvm: vec![],
        user_jvm: vec![],
        session: session.clone(),
        launcher_name: "vulu".into(),
        launcher_version: vulu_core::VERSION.into(),
        quick_play_world: o.world.clone(),
        quick_play_server: None,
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
    let running = vulu_play::Running::spawn(&built, session.name, events)?;
    let info = running.wait_opts(&vulu_play::RunOpts { smoke: o.smoke, ..Default::default() }).await?;
    if info.crashed && !o.smoke {
        bail!("oyun hata koduyla kapandı: {:?}", info.code);
    }
    Ok(())
}
