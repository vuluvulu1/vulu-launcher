//! Oyun dosyalarını hazırlama: Java (verilmezse Mojang'ın), yükleyici ve sürüm dosyaları.

use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result};
use vulu_launch::Env;
use vulu_launch::install::{self, Prepared};
use vulu_net::{Existing, Net};

use crate::{Event, Events, Stage};

pub struct Ready {
    pub prepared: Prepared,
    pub java: PathBuf,
}

/// `loader`: `fabric:0.16.0`, `quilt` (en yeni kararlı)...
pub async fn prepare(
    net: &Net,
    core: &Path,
    mc: &str,
    loader: Option<&str>,
    java: Option<PathBuf>,
    existing: Existing,
    events: &Events,
) -> Result<Ready> {
    let env = Env::current();
    let started = Instant::now();
    let log = |s: String| events(Event::Log(s));
    // Java önce: Forge/NeoForge kurucusu da onunla çalışır. Bileşen MC sürümünden gelir (yükleyiciler değiştirmez).
    events(Event::Stage(Stage::Java));
    let java = match java {
        Some(j) => j,
        None => {
            let base = install::resolve_version(net, core, mc).await.with_context(|| format!("{mc} bulunamadı"))?;
            let component =
                base.java_version.as_ref().map_or(vulu_launch::java::LEGACY_COMPONENT.to_string(), |j| j.component.clone());
            let t = Instant::now();
            let j = vulu_launch::java::ensure(net, core, &component, &env, existing).await?;
            log(format!("java: {component} → {} ({} ms)", j.display(), t.elapsed().as_millis()));
            j
        }
    };
    let version_id = match loader {
        None => mc.to_string(),
        Some(spec) => {
            events(Event::Stage(Stage::Loader));
            let (name, ver) = spec.split_once(':').map_or((spec, None), |(n, v)| (n, Some(v.to_string())));
            let loader = vulu_launch::loader::Loader::parse(name).with_context(|| format!("bilinmeyen yükleyici: {name}"))?;
            let ver = match ver.filter(|v| !v.is_empty()) {
                Some(v) => v,
                None => vulu_launch::loader::latest_stable(net, loader, mc).await?,
            };
            let t = Instant::now();
            let id = vulu_launch::loader::install(net, core, loader, mc, &ver, &java, &env, existing)
                .await
                .with_context(|| format!("{name} {ver} kurulamadı"))?;
            log(format!("yükleyici: {id} ({} ms)", t.elapsed().as_millis()));
            id
        }
    };
    events(Event::Stage(Stage::Files));
    let prepared = install::ensure(net, core, &version_id, &env, existing, |done, total| {
        events(Event::Progress { done, total });
    })
    .await
    .with_context(|| format!("{version_id} kurulamadı"))?;
    log(format!("hazır: {} ({} ms)", prepared.version.id, started.elapsed().as_millis()));
    Ok(Ready { prepared, java })
}
