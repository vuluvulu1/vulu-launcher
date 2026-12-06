//! Oyun dosyalarını hazırlama (Java, yükleyici, sürüm) ve oyunu çalıştırma.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use tokio::io::{AsyncBufReadExt, BufReader};
use vulu_launch::install::{self, Prepared};
use vulu_launch::{Env, launch};
use vulu_net::{Existing, Net};

pub struct Ready {
    pub prepared: Prepared,
    pub java: PathBuf,
}

/// Java (verilmezse Mojang'ın), yükleyici ve sürüm dosyaları. `loader`: `fabric:0.16.0`, `quilt` (en yeni kararlı)...
pub async fn prepare(net: &Net, core: &Path, mc: &str, loader: Option<&str>, java: Option<PathBuf>, existing: Existing) -> Result<Ready> {
    let env = Env::current();
    let started = Instant::now();
    // Java önce: Forge/NeoForge kurucusu da onunla çalışır. Bileşen MC sürümünden gelir (yükleyiciler değiştirmez).
    let java = match java {
        Some(j) => j,
        None => {
            let base = install::resolve_version(net, core, mc).await.with_context(|| format!("{mc} bulunamadı"))?;
            let component =
                base.java_version.as_ref().map_or(vulu_launch::java::LEGACY_COMPONENT.to_string(), |j| j.component.clone());
            let t = Instant::now();
            let j = vulu_launch::java::ensure(net, core, &component, &env, existing).await?;
            eprintln!("java: {component} → {} ({} ms)", j.display(), t.elapsed().as_millis());
            j
        }
    };
    let version_id = match loader {
        None => mc.to_string(),
        Some(spec) => {
            let (name, ver) = spec.split_once(':').map_or((spec, None), |(n, v)| (n, Some(v.to_string())));
            let loader = vulu_launch::loader::Loader::parse(name).with_context(|| format!("bilinmeyen yükleyici: {name}"))?;
            let ver = match ver {
                Some(v) => v,
                None => vulu_launch::loader::latest_stable(net, loader, mc).await?,
            };
            let t = Instant::now();
            let id = vulu_launch::loader::install(net, core, loader, mc, &ver, &java, &env, existing)
                .await
                .with_context(|| format!("{name} {ver} kurulamadı"))?;
            eprintln!("yükleyici: {id} ({} ms)", t.elapsed().as_millis());
            id
        }
    };
    let last = std::sync::atomic::AtomicU64::new(u64::MAX);
    let prepared = install::ensure(net, core, &version_id, &env, existing, |done, total| {
        let pct = done.saturating_mul(100) / total.max(1);
        if total > 0 && last.swap(pct, std::sync::atomic::Ordering::Relaxed) != pct {
            eprint!("\rindiriliyor: %{pct:<3}");
        }
    })
    .await
    .with_context(|| format!("{version_id} kurulamadı"))?;
    eprintln!("\rhazır: {} ({} ms)            ", prepared.version.id, started.elapsed().as_millis());
    Ok(Ready { prepared, java })
}

/// Oyunu açar, çıktısını aktarır. `smoke`: pencere açılınca ("Backend library") kapatır; 180 sn sınırı.
/// `expect`: duman testinde çıktıda görülmesi gereken satır parçaları (ör. "Setting user: ali").
pub async fn run(cmd: &vulu_launch::args::Command, smoke: bool, expect: &[String]) -> Result<()> {
    let started = Instant::now();
    let mut child = launch::spawn(cmd)?;
    let stdout = BufReader::new(child.stdout.take().context("stdout yok")?);
    let stderr = BufReader::new(child.stderr.take().context("stderr yok")?);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    {
        let tx2 = tx.clone();
        tokio::spawn(async move {
            let mut lines = stdout.lines();
            while let Ok(Some(l)) = lines.next_line().await {
                let _ = tx2.send(l);
            }
        });
        tokio::spawn(async move {
            let mut lines = stderr.lines();
            while let Ok(Some(l)) = lines.next_line().await {
                let _ = tx.send(l);
            }
        });
    }
    let mut seen = vec![false; expect.len()];
    let deadline = tokio::time::sleep(Duration::from_secs(180));
    tokio::pin!(deadline);
    loop {
        tokio::select! {
            line = rx.recv() => match line {
                Some(l) => {
                    println!("{l}");
                    for (i, e) in expect.iter().enumerate() {
                        seen[i] |= l.contains(e.as_str());
                    }
                    if smoke && l.contains("Backend library:") {
                        eprintln!("duman testi: pencere açıldı ({} ms), kapatılıyor", started.elapsed().as_millis());
                        tokio::time::sleep(Duration::from_secs(2)).await;
                        let _ = child.kill().await;
                        let missing: Vec<&String> = expect.iter().zip(&seen).filter(|(_, s)| !**s).map(|(e, _)| e).collect();
                        if !missing.is_empty() {
                            bail!("duman testi: beklenen satırlar görülmedi: {missing:?}");
                        }
                        return Ok(());
                    }
                }
                None => break,
            },
            _ = &mut deadline, if smoke => {
                let _ = child.kill().await;
                bail!("duman testi: 180 sn içinde pencere açılmadı");
            }
        }
    }
    let status = child.wait().await?;
    if smoke {
        bail!("duman testi: oyun pencere açılmadan kapandı ({status})");
    }
    if !status.success() {
        bail!("oyun hata koduyla kapandı: {status}");
    }
    Ok(())
}
