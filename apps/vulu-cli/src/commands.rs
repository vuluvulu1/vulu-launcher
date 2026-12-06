//! Hesap, paket ve instance komutları.

use std::io::Write;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use vulu_auth::{Auth, KeyringStore, SkinState, authlib};
use vulu_core::pack_apply::{self, Job};
use vulu_core::settings::{Settings, fit_ram};
use vulu_core::{InstanceStore, Paths, packs};
use vulu_launch::args::LaunchContext;
use vulu_launch::session::Session;
use vulu_net::{CancellationToken, Existing, Net, ServerConfig};

use crate::game;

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

/// Instance'ı vulu oturumu ve skinlerle açar (C# `LaunchAsync` + `PrepareSkinsAsync`).
pub async fn launch_instance(ctx: &Ctx, o: LaunchOpts) -> Result<()> {
    let acc = ctx.require_login().await?;
    let store = ctx.store();
    let mut meta = store.get(&o.folder)?;
    // Elle indirilip yerine konmuş (sha1'i tutan) dosyalar listeden düşer
    let before = meta.pending_manual.len();
    let dir = store.path_of(&meta.folder);
    meta.pending_manual.retain(|m| !vulu_core::pack_apply::manual_in_place(&dir, m));
    if meta.pending_manual.len() != before {
        store.save(&meta)?;
    }
    if !meta.pending_manual.is_empty() {
        let names: Vec<&str> = meta.pending_manual.iter().map(|m| m.title.as_str()).collect();
        bail!("önce elle indirilecek dosyalar yerine konmalı: {}", names.join(", "));
    }
    // Skin oturumu dosya hazırlığıyla eşzamanlı; sunucu yavaşsa en fazla 6 sn beklenir (C# gibi)
    let net = ctx.net.clone();
    let authlib_dir = ctx.paths.authlib();
    let name = acc.username.clone();
    let skins = tokio::spawn(async move {
        let state = vulu_auth::game_session(&net, &name).await?;
        let SkinState::Skins(gs) = state else { return Ok::<_, vulu_auth::Error>((state, None)) };
        let jar = authlib::ensure(&net, &authlib_dir, authlib::LATEST_URL, |s| eprintln!("{s}")).await;
        Ok((SkinState::Skins(gs), jar))
    });

    let loader = (meta.loader != "vanilla").then(|| format!("{}:{}", meta.loader, meta.loader_version.clone().unwrap_or_default()));
    let existing = if o.verify { Existing::Hash } else { Existing::Size };
    let ready = game::prepare(&ctx.net, &ctx.paths.core(), &meta.mc_version, loader.as_deref(), None, existing).await?;

    let skins = match tokio::time::timeout(Duration::from_secs(6), skins).await {
        Ok(Ok(Ok(s))) => Some(s),
        Ok(Ok(Err(vulu_auth::Error::Forbidden(m)))) => bail!("{m}"),
        Ok(Ok(Err(e))) => {
            eprintln!("skin oturumu alınamadı: {e}");
            None
        }
        Ok(Err(e)) => bail!("skin görevi çöktü: {e}"),
        Err(_) => {
            eprintln!("Skin sunucusu yanıt vermedi; oyun varsayılan skinlerle açılıyor.");
            None
        }
    };
    let (session, agent_jvm) = match skins {
        Some((SkinState::Skins(gs), Some(jar))) => {
            eprintln!("Skinler etkin.");
            let agent = vulu_auth::agent_args(&jar, &gs);
            let s = Session {
                name: gs.name.clone(),
                uuid: gs.profile_id.clone(),
                access_token: gs.access_token.clone(),
                user_type: "mojang".into(),
                xuid: None,
                client_id: None,
            };
            (s, agent)
        }
        Some((SkinState::Skins(_), None)) => {
            eprintln!("authlib-injector yok; oyun varsayılan skinlerle açılıyor.");
            (Session::offline(&acc.username), vec![])
        }
        Some((SkinState::Skinless(why), _)) => {
            eprintln!("skinsiz açılıyor: {why}");
            (Session::offline(&acc.username), vec![])
        }
        None => (Session::offline(&acc.username), vec![]),
    };

    let settings = Settings::load(&ctx.paths.settings()).unwrap_or_default();
    let ram_gb = if meta.ram_gb > 0 { meta.ram_gb } else if settings.default_ram_gb > 0 { settings.default_ram_gb } else { 4 };
    let user_jvm: Vec<String> = settings.jvm_args.as_deref().unwrap_or("").split_whitespace().map(str::to_string).collect();
    let ctx_l = LaunchContext {
        core: ctx.paths.core(),
        game_dir: store.path_of(&meta.folder),
        java: ready.java,
        max_ram_mb: fit_ram(ram_gb) * 1024,
        agent_jvm: agent_jvm.clone(),
        user_jvm,
        session: session.clone(),
        launcher_name: "vulu".into(),
        launcher_version: vulu_core::VERSION.into(),
        quick_play_world: o.world,
        window: None,
    };
    let cmd = vulu_launch::args::build(&ready.prepared.version, &ready.prepared.libs, &ctx_l, &vulu_launch::Env::current())?;
    let expect = vec![format!("Setting user: {}", session.name)];
    game::run(&cmd, o.smoke, &expect).await
}
