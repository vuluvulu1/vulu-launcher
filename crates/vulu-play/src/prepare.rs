//! Oyun dosyalarını hazırlama: Java (verilmezse Mojang'ın), yükleyici ve sürüm dosyaları.

use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result};
use vulu_launch::Env;
use vulu_launch::install::{self, Prepared};
use vulu_launch::mmc;
use vulu_net::{Existing, Net};

use crate::{Event, Events, Stage};

pub struct Ready {
    pub prepared: Prepared,
    pub java: PathBuf,
    /// Paketin kendi parçalarının istediği JVM argümanları (Prism).
    pub jvm_args: Vec<String>,
}

/// `loader`: `fabric:0.16.0`, `quilt` (en yeni kararlı)...
pub async fn prepare(
    net: &Net,
    core: &Path,
    mc: &str,
    loader: Option<&str>,
    java: Option<PathBuf>,
    parts: Option<mmc::Parts>,
    existing: Existing,
    events: &Events,
) -> Result<Ready> {
    let env = Env::current();
    let started = Instant::now();
    let log = |s: String| events(Event::Log(s));
    let progress = |done, total| events(Event::Progress { done, total });
    // Java önce: Forge/NeoForge kurucusu da onunla çalışır. Bileşen MC sürümünden gelir (yükleyiciler değiştirmez).
    events(Event::Stage(Stage::Java));
    let custom_java = java.clone();
    // yükleyiciyi paket kendi getiriyorsa kurulmaz
    let loader = loader.filter(|_| !parts.as_ref().is_some_and(mmc::Parts::own_loader));
    let java = match java {
        Some(j) => j,
        // oyun da paketin kendisininse Java'sını aşağıda o seçer
        None if loader.is_none() && parts.as_ref().is_some_and(mmc::Parts::own_game) => PathBuf::new(),
        None => {
            let base = install::resolve_version(net, core, mc).await.with_context(|| format!("{mc} bulunamadı"))?;
            let component =
                base.java_version.as_ref().map_or(vulu_launch::java::LEGACY_COMPONENT.to_string(), |j| j.component.clone());
            let t = Instant::now();
            let j = vulu_launch::java::ensure(net, core, &component, &env, existing, progress).await?;
            log(format!("java: {component} → {} ({} ms)", j.display(), t.elapsed().as_millis()));
            j
        }
    };
    let version_id = match loader {
        None => mc.to_string(),
        Some(spec) => {
            let (name, ver) = spec.split_once(':').map_or((spec, None), |(n, v)| (n, Some(v.to_string())));
            let loader = vulu_launch::loader::Loader::parse(name).with_context(|| format!("bilinmeyen yükleyici: {name}"))?;
            let ver = match ver.filter(|v| !v.is_empty()) {
                Some(v) => v,
                None => vulu_launch::loader::latest_stable(net, loader, mc).await?,
            };
            // Forge/NeoForge kurucusu oyun dosyalarını ister (ilk seferde yüzlerce MB): "yükleyici" adı altında sessizce inmesin
            if vulu_launch::loader::needs_base(core, loader, mc, &ver) {
                events(Event::Stage(Stage::Files));
                install::ensure(net, core, mc, &env, Existing::Size, progress).await.with_context(|| format!("{mc} kurulamadı"))?;
            }
            events(Event::Stage(Stage::Loader));
            let t = Instant::now();
            let id = vulu_launch::loader::install(net, core, loader, mc, &ver, &java, &env, existing, &progress)
                .await
                .with_context(|| format!("{name} {ver} kurulamadı"))?;
            log(format!("yükleyici: {id} ({} ms)", t.elapsed().as_millis()));
            id
        }
    };
    let (version_id, java, jvm_args) = match parts {
        None => (version_id, java, vec![]),
        Some(parts) => {
            let (base, own_loader) = if parts.own_game() {
                let l = loader.map(|_| install::installed_json(core, &version_id)).transpose()?;
                (None, l)
            } else {
                (Some(install::resolve_version(net, core, &version_id).await?), None)
            };
            let c = parts.compose(net, mc, base, own_loader).await.context("paketin Prism parçaları birleştirilemedi")?;
            mmc::write(core, &c.version)?;
            let java = match custom_java {
                Some(j) => j,
                None => {
                    events(Event::Stage(Stage::Java));
                    let component = c.version.java_version.as_ref().map_or(vulu_launch::java::LEGACY_COMPONENT, |j| &j.component);
                    let j = vulu_launch::java::ensure(net, core, component, &env, existing, progress).await?;
                    log(format!("paketin kendi parçaları kullanılıyor, java: {component} → {}", j.display()));
                    j
                }
            };
            (c.version.id, java, c.jvm_args)
        }
    };
    events(Event::Stage(Stage::Files));
    let prepared = install::ensure(net, core, &version_id, &env, existing, progress).await.with_context(|| format!("{version_id} kurulamadı"))?;
    log(format!("hazır: {} ({} ms)", prepared.version.id, started.elapsed().as_millis()));
    Ok(Ready { prepared, java, jvm_args })
}
