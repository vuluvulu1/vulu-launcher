//! Hesap, paket ve instance komutları.

use std::io::Write;

use anyhow::{Context, Result, bail};
use vulu_auth::{Auth, KeyringStore};
use vulu_core::pack_apply::{self, Job};
use vulu_core::settings::Settings;
use vulu_core::{InstanceStore, Paths, packs};
use vulu_net::{CancellationToken, Existing, Net, ServerConfig};

pub struct Ctx {
    pub paths: Paths,
    pub net: Net,
}

impl Ctx {
    pub fn new(paths: Paths) -> Result<Self> {
        let net = Net::with_server(ServerConfig::vulu(Some(paths.server_address())))?;
        Ok(Self { paths, net })
    }

    fn auth(&self) -> Auth<KeyringStore> {
        Auth::new(self.net.clone(), KeyringStore::default()).with_lock(&self.paths.data.join("auth.lock"))
    }

    /// Kayıtlı oturumla şifresiz giriş; yoksa ne yapılacağını söyler.
    async fn require_login(&self) -> Result<vulu_auth::Account> {
        match self.auth().resume().await {
            Ok(a) => Ok(a),
            Err(vulu_auth::Error::NotLoggedIn) => bail!("giriş yapılmamış: önce `vulu-cli login`"),
            Err(e) => Err(e.into()),
        }
    }

    fn store(&self) -> InstanceStore {
        InstanceStore::new(&self.paths.instances())
    }
}

pub async fn login(ctx: &Ctx, user: Option<String>) -> Result<()> {
    let user = match user {
        Some(u) => u,
        None => {
            eprint!("kullanıcı adı: ");
            std::io::stderr().flush()?;
            let mut s = String::new();
            std::io::stdin().read_line(&mut s)?;
            s.trim().to_string()
        }
    };
    if user.is_empty() {
        bail!("kullanıcı adı boş");
    }
    let pass = rpassword::prompt_password("şifre: ").context("şifre okunamadı")?;
    let acc = ctx.auth().login(&user, &pass).await?;
    println!("giriş yapıldı: {}{}", acc.username, if acc.is_admin { " (admin)" } else { "" });
    Ok(())
}

pub async fn logout(ctx: &Ctx) -> Result<()> {
    ctx.auth().logout().await?;
    println!("çıkış yapıldı");
    Ok(())
}

pub async fn whoami(ctx: &Ctx) -> Result<()> {
    let acc = ctx.require_login().await?;
    println!("{}{}", acc.username, if acc.is_admin { " (admin)" } else { "" });
    Ok(())
}

pub async fn pack_list(ctx: &Ctx) -> Result<()> {
    ctx.require_login().await?;
    let store = ctx.store();
    for p in packs::list(&ctx.net).await? {
        let installed = store.find_by_pack(&p.id).map(|m| format!("  [kurulu: {}, rev {}]", m.folder, m.shared_pack_revision));
        println!(
            "{}  {}  {} {}{}  rev {}  {} içerik{}",
            p.id,
            p.name,
            p.mc_version,
            p.loader,
            p.loader_version.as_deref().map(|v| format!(" {v}")).unwrap_or_default(),
            p.revision,
            p.mods.len(),
            installed.unwrap_or_default()
        );
    }
    Ok(())
}

pub async fn pack_install(ctx: &Ctx, key: &str, update: bool) -> Result<()> {
    ctx.require_login().await?;
    let cancel = CancellationToken::new();
    let c = cancel.clone();
    tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            eprintln!("\niptal ediliyor...");
            c.cancel();
        }
    });
    let log = |s: &str| eprintln!("{s}");
    let job = Job { cancel: &cancel, log: &log };
    let store = ctx.store();
    let meta = if update {
        pack_apply::update(&ctx.net, &store, key, &job).await?
    } else {
        pack_apply::install(&ctx.net, &store, key, &job).await?
    };
    println!("{} {}: {} (rev {})", meta.name, if update { "güncellendi" } else { "kuruldu" }, meta.folder, meta.shared_pack_revision);
    for m in &meta.pending_manual {
        println!("  elle indirilecek: {} → {}/{}  ({})", m.title, m.folder, m.file_name, m.url);
    }
    Ok(())
}

pub fn instances(paths: &Paths) -> Result<()> {
    let list = InstanceStore::new(&paths.instances()).list();
    if list.is_empty() {
        println!("(instance yok: {})", paths.instances().display());
    }
    for m in list {
        println!(
            "{}  \"{}\"  {} {}{}  {} içerik{}{}",
            m.folder,
            m.name,
            m.mc_version,
            m.loader,
            m.loader_version.as_deref().map(|v| format!(" {v}")).unwrap_or_default(),
            m.content.len(),
            m.shared_pack_id.as_deref().map(|p| format!("  paket {p} rev {}", m.shared_pack_revision)).unwrap_or_default(),
            if m.pending_manual.is_empty() { String::new() } else { format!("  {} elle indirilecek", m.pending_manual.len()) },
        );
    }
    Ok(())
}

/// Gerçek launcher verisini yalnız okur.
pub fn legacy(paths: &Paths) -> Result<()> {
    let s = Settings::load(&paths.settings())?;
    println!("kök: {}", paths.data.display());
    println!(
        "ayarlar: varsayılan RAM {} GB, dil {}, {} alan daha",
        s.default_ram_gb,
        s.language.as_deref().filter(|l| !l.is_empty()).unwrap_or("-"),
        s.extra.len()
    );
    instances(paths)
}

pub struct LaunchOpts {
    pub folder: String,
    pub smoke: bool,
    pub verify: bool,
    pub world: Option<String>,
}

/// Instance'ı vulu oturumu ve skinlerle açar (akış `vulu_play::launch`'ta).
pub async fn launch_instance(ctx: &Ctx, o: LaunchOpts) -> Result<()> {
    let acc = ctx.require_login().await?;
    let settings = Settings::load(&ctx.paths.settings()).unwrap_or_default();
    let play = vulu_play::Play {
        net: &ctx.net,
        paths: &ctx.paths,
        settings: &settings,
        account: &acc.username,
        offline: false,
        existing: if o.verify { Existing::Hash } else { Existing::Size },
        quick_play_world: o.world,
        events: crate::print_events(),
    };
    let running = vulu_play::launch(&play, &o.folder).await?;
    let info = running.wait_opts(&vulu_play::RunOpts { smoke: o.smoke, expect: vec![] }).await?;
    if info.crashed && !o.smoke {
        bail!("oyun hata koduyla kapandı: {:?}", info.code);
    }
    Ok(())
}

/// Yolu çözer: var olan en derin üst klasörü `canonicalize` eder, kalanı ekler (henüz olmayan hedefler için).
fn resolve_loose(p: &std::path::Path) -> std::path::PathBuf {
    let abs = std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
    let mut rest = Vec::new();
    let mut cur = abs.as_path();
    loop {
        if let Ok(c) = cur.canonicalize() {
            return rest.iter().rev().fold(c, |acc, part| acc.join(part));
        }
        match (cur.parent(), cur.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name.to_owned());
                cur = parent;
            }
            _ => return abs,
        }
    }
}

/// Gizli dev komutu: C# düzenindeki bir KOPYAYI Rust düzenine devralır. Gerçek launcher verisine asla uygulanmaz.
pub fn migrate(from: &std::path::Path, to: &std::path::Path) -> Result<()> {
    use vulu_core::migrate;
    if let Some(real) = Paths::legacy() {
        let real = resolve_loose(&real.data);
        for (ad, p) in [("--from", from), ("--to", to)] {
            if resolve_loose(p).starts_with(&real) {
                bail!("{ad} gerçek launcher verisinde ({}): bu komut yalnız kopyalarda çalışır", real.display());
            }
        }
    }
    let src = migrate::Source { data: from.to_path_buf(), game: from.to_path_buf() };
    let dst = Paths::under(to);
    let steps = migrate::plan(&src, &dst);
    println!("{} adım", steps.len());
    // dev komutu: anahtarlığa bakmaz; kimlik dosyası hep yerinde kalır
    let report = migrate::run(&steps, &dst, &mut || false)?;
    for p in &report.moved {
        println!("taşındı: {}", p.display());
    }
    for s in &report.skipped {
        println!("atlandı: {s}");
    }
    println!("{} taşındı, {} atlandı", report.moved.len(), report.skipped.len());
    Ok(())
}
