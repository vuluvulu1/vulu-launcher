//! vulu-cli — başlıksız araç: sürüm kurma, komut satırı yazdırma, oyunu açma (test ve geliştirme için).

use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use tokio::io::{AsyncBufReadExt, BufReader};
use vulu_launch::args::{self, LaunchContext};
use vulu_launch::session::Session;
use vulu_launch::{Env, install, launch};

const USAGE: &str = "kullanım:
  vulu-cli --version
  vulu-cli install <sürüm> [--root R] [--verify]
  vulu-cli argv    <sürüm> [--root R] [--java J] [--user U] [--ram MB] [--world W] [--loader L]
  vulu-cli launch  <sürüm> [--root R] [--java J] [--user U] [--ram MB] [--world W] [--loader L] [--smoke]

  --java   Java yolu (verilmezse Mojang'ın Java'sı <root>/minecraft_core/runtime altına kurulur)
  --root   varsayılan ~/.local/share/vulu-rs-dev (oyun dosyaları <root>/minecraft_core, oyun klasörü <root>/instances/<sürüm>)
  --loader fabric[:sürüm] | quilt[:sürüm] | forge:sürüm | neoforge:sürüm  mod yükleyici
           (Fabric/Quilt'te sürüm verilmezse en yeni kararlı)
  --verify var olan dosyaların sha1'ini de denetle (varsayılan: yalnız boyut, açılıştaki gibi)
  --smoke  oyun penceresi açılınca (\"Backend library\" satırı) süreci kapatır; 180 sn içinde açılmazsa hata";

struct Opts {
    cmd: String,
    version: String,
    root: PathBuf,
    /// Verilmezse Mojang Java'sı kurulur (sürümün istediği bileşen).
    java: Option<PathBuf>,
    user: String,
    ram: u32,
    world: Option<String>,
    smoke: bool,
    verify: bool,
    /// `fabric:0.20.1`, `quilt` (en yeni kararlı) ...
    loader: Option<String>,
}

fn default_root() -> PathBuf {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_default();
    home.join(".local/share/vulu-rs-dev")
}

fn parse() -> Result<Opts> {
    let mut it = std::env::args().skip(1);
    let cmd = it.next().unwrap_or_default();
    if cmd == "--version" || cmd == "-V" {
        println!("vulu-cli {}", vulu_core::VERSION);
        std::process::exit(0);
    }
    if !matches!(cmd.as_str(), "install" | "argv" | "launch") {
        eprintln!("{USAGE}");
        std::process::exit(2);
    }
    let version = it.next().context("sürüm verilmedi")?;
    let mut o = Opts { cmd, version, root: default_root(), java: None, user: "vulu".into(), ram: 4096, world: None, smoke: false, verify: false, loader: None };
    while let Some(a) = it.next() {
        let mut val = || it.next().with_context(|| format!("{a} değeri eksik"));
        match a.as_str() {
            "--root" => o.root = val()?.into(),
            "--java" => o.java = Some(val()?.into()),
            "--user" => o.user = val()?,
            "--ram" => o.ram = val()?.parse().context("--ram sayı olmalı")?,
            "--world" => o.world = Some(val()?),
            "--smoke" => o.smoke = true,
            "--verify" => o.verify = true,
            "--loader" => o.loader = Some(val()?),
            _ => bail!("bilinmeyen seçenek: {a}\n{USAGE}"),
        }
    }
    Ok(o)
}

#[tokio::main(flavor = "multi_thread", worker_threads = 4)]
async fn main() -> Result<()> {
    let o = parse()?;
    let net = vulu_net::Net::new()?;
    let core = o.root.join("minecraft_core");
    let env = Env::current();

    let started = std::time::Instant::now();
    let mc = o.version.clone();
    let existing = if o.verify { vulu_net::Existing::Hash } else { vulu_net::Existing::Size };
    // Java önce: Forge/NeoForge kurucusu da onunla çalışır. Bileşen MC sürümünden gelir (yükleyiciler değiştirmez).
    let java = match o.java.clone() {
        Some(j) => j,
        None => {
            let base = install::resolve_version(&net, &core, &mc).await.with_context(|| format!("{mc} bulunamadı"))?;
            let component = base.java_version.as_ref().map_or(vulu_launch::java::LEGACY_COMPONENT.to_string(), |j| j.component.clone());
            let t = std::time::Instant::now();
            let j = vulu_launch::java::ensure(&net, &core, &component, &env, existing).await?;
            eprintln!("java: {component} → {} ({} ms)", j.display(), t.elapsed().as_millis());
            j
        }
    };
    let version_id = match &o.loader {
        None => mc.clone(),
        Some(spec) => {
            let (name, ver) = spec.split_once(':').map_or((spec.as_str(), None), |(n, v)| (n, Some(v.to_string())));
            let loader = vulu_launch::loader::Loader::parse(name).with_context(|| format!("bilinmeyen yükleyici: {name}"))?;
            let ver = match ver {
                Some(v) => v,
                None => vulu_launch::loader::latest_stable(&net, loader, &mc).await?,
            };
            let t = std::time::Instant::now();
            let id = vulu_launch::loader::install(&net, &core, loader, &mc, &ver, &java, &env, existing)
                .await
                .with_context(|| format!("{name} {ver} kurulamadı"))?;
            eprintln!("yükleyici: {id} ({} ms)", t.elapsed().as_millis());
            id
        }
    };
    let last = std::sync::atomic::AtomicU64::new(u64::MAX);
    let prepared = install::ensure(&net, &core, &version_id, &env, existing, |done, total| {
        let pct = done.saturating_mul(100) / total.max(1);
        if total > 0 && last.swap(pct, std::sync::atomic::Ordering::Relaxed) != pct {
            eprint!("\rindiriliyor: %{pct:<3}");
        }
    })
    .await
    .with_context(|| format!("{version_id} kurulamadı"))?;
    eprintln!("\rhazır: {} ({} ms)            ", prepared.version.id, started.elapsed().as_millis());
    if o.cmd == "install" {
        return Ok(());
    }

    let ctx = LaunchContext {
        core: core.clone(),
        game_dir: o.root.join("instances").join(&version_id),
        java,
        max_ram_mb: o.ram,
        agent_jvm: vec![],
        user_jvm: vec![],
        session: Session::offline(&o.user),
        launcher_name: "vulu".into(),
        launcher_version: vulu_core::VERSION.into(),
        quick_play_world: o.world.clone(),
    };
    let cmd = args::build(&prepared.version, &prepared.libs, &ctx, &env)?;
    if o.cmd == "argv" {
        println!("{}", cmd.program.display());
        for a in &cmd.args {
            println!("{a}");
        }
        return Ok(());
    }

    let mut child = launch::spawn(&cmd)?;
    let stdout = BufReader::new(child.stdout.take().context("stdout yok")?);
    let stderr = BufReader::new(child.stderr.take().context("stderr yok")?);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    for mut lines in [Box::pin(stdout.lines()) as std::pin::Pin<Box<dyn LinesStream>>, Box::pin(stderr.lines())] {
        let tx = tx.clone();
        tokio::spawn(async move {
            while let Ok(Some(l)) = lines.as_mut().next_line_boxed().await {
                let _ = tx.send(l);
            }
        });
    }
    drop(tx);

    let deadline = tokio::time::sleep(Duration::from_secs(180));
    tokio::pin!(deadline);
    loop {
        tokio::select! {
            line = rx.recv() => match line {
                Some(l) => {
                    println!("{l}");
                    if o.smoke && l.contains("Backend library:") {
                        eprintln!("duman testi: pencere açıldı ({} ms), kapatılıyor", started.elapsed().as_millis());
                        tokio::time::sleep(Duration::from_secs(2)).await;
                        let _ = child.kill().await;
                        return Ok(());
                    }
                }
                None => break,
            },
            _ = &mut deadline, if o.smoke => {
                let _ = child.kill().await;
                bail!("duman testi: 180 sn içinde pencere açılmadı");
            }
        }
    }
    let status = child.wait().await?;
    if o.smoke {
        bail!("duman testi: oyun pencere açılmadan kapandı ({status})");
    }
    if !status.success() {
        bail!("oyun hata koduyla kapandı: {status}");
    }
    Ok(())
}

/// stdout ve stderr satır akışlarını tek türde toplamak için.
trait LinesStream: Send {
    fn next_line_boxed(self: std::pin::Pin<&mut Self>) -> std::pin::Pin<Box<dyn std::future::Future<Output = std::io::Result<Option<String>>> + Send + '_>>;
}

impl<R: tokio::io::AsyncBufRead + Unpin + Send> LinesStream for tokio::io::Lines<R> {
    fn next_line_boxed(self: std::pin::Pin<&mut Self>) -> std::pin::Pin<Box<dyn std::future::Future<Output = std::io::Result<Option<String>>> + Send + '_>> {
        let this = self.get_mut();
        Box::pin(this.next_line())
    }
}
