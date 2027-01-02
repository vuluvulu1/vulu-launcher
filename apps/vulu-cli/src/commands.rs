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

pub struct PublishOpts {
    pub folder: String,
    pub dry_run: bool,
    pub note: Option<String>,
    pub out: Option<std::path::PathBuf>,
    /// Denetim bulgusu olsa da yayınla.
    pub force: bool,
}

/// Bağlı paketi tek tıkla günceller (vulu Admin'in "Güncelle"si) ya da `--dry-run` ile yalnız hazırlar.
pub async fn pack_publish(ctx: &Ctx, o: PublishOpts) -> Result<()> {
    use vulu_core::publish;
    let acc = ctx.require_login().await?;
    let store = ctx.store();
    let meta = store.get(&o.folder)?;
    let dir = store.path_of(&o.folder);
    let modrinth = publish::modrinth::Modrinth::new(Net::new()?);
    let src = publish::Sources { net: &ctx.net, modrinth: &modrinth };
    let log = |s: &str| eprintln!("{s}");

    let existing = match &meta.shared_pack_id {
        Some(id) => packs::get(&ctx.net, id).await?,
        None => None,
    };
    let form = match &existing {
        Some(p) => publish::update_form(p, &meta, o.note.as_deref().unwrap_or("")),
        None if o.dry_run => publish::Form {
            name: meta.name.clone(),
            includes: publish::default_includes(&dir, &meta),
            roles: Some(vec![]), // kuru denemede hiçbir şey gönderilmez; kitle denetimi geçsin
            ..Default::default()
        },
        None => bail!("{} bir vulu paketine bağlı değil; yeni paket vulu Admin'den yayınlanır", meta.name),
    };

    let issues = publish::check::run(&dir, &meta.loader);
    for i in &issues {
        eprintln!("denetim: {} — {}", i.title, i.detail);
    }
    if !o.dry_run {
        if !issues.is_empty() && !o.force {
            bail!("denetimde {} bulgu var; yine de yayınlamak için --force", issues.len());
        }
        if !acc.is_admin {
            bail!("bu hesap admin değil");
        }
        let pack = publish::publish(&src, &store, &o.folder, form, &log).await?;
        println!("{} yayınlandı: rev {}", pack.name, pack.revision);
        return Ok(());
    }

    let form = publish::normalize(&meta, &dir, form)?;
    let tmp = std::env::temp_dir().join(format!("vulu-dry-{}.zip", std::process::id()));
    // `--out` önce yanına yazılır, başarıda yerine taşınır: hata olursa var olan dosya bozulmaz
    let zip = o.out.as_ref().map_or(tmp.clone(), |out| out.with_extension("zip.part"));
    let built = publish::prepare(&src, &meta, &dir, &form.includes, &zip, &log).await;
    let built = match built {
        Ok(b) => b,
        Err(e) => {
            let _ = std::fs::remove_file(&zip); // yarım zip kalmasın
            return Err(e.into());
        }
    };
    let zip = match &o.out {
        Some(out) => {
            if let Err(e) = std::fs::rename(&zip, out) {
                let _ = std::fs::remove_file(&zip);
                return Err(e).with_context(|| format!("{} yazılamadı", out.display()));
            }
            out.clone()
        }
        None => zip,
    };
    for w in &built.warnings {
        eprintln!("uyarı: {w}");
    }
    let manual = built.mods.iter().filter(|m| m.manual).count();
    let cf = built.mods.iter().filter(|m| m.source.as_deref() == Some("curseforge") && !m.manual).count();
    println!("paket: {} (girdiler: {})", form.name, form.includes.join(", "));
    println!(
        "bağlantı: {} (CurseForge {cf}, Modrinth {}, elle {manual}) · zip: {} dosya, {:.1} MB",
        built.mods.len(),
        built.mods.len() - cf - manual,
        built.files,
        built.zip_size as f64 / 1024.0 / 1024.0
    );
    if built.zip_size > publish::MAX_OVERRIDES {
        println!("uyarı: zip 200 MB sınırını aşıyor, sunucu kabul etmez");
    }
    if o.out.is_some() {
        println!("zip: {}", zip.display());
    } else {
        let _ = std::fs::remove_file(&tmp);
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
    let log = |s: &str, _: Option<u8>| eprintln!("{s}");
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

pub async fn import(paths: Paths, path: &std::path::Path) -> Result<()> {
    let cancel = CancellationToken::new();
    let job = Job { cancel: &cancel, log: &say };
    let store = InstanceStore::new(&paths.instances());
    if let Some(i) = vulu_core::prism::import(&store, path, &job)? {
        report(&i.meta);
        for u in &i.unsupported {
            println!("  desteklenmiyor: {u}");
        }
        return Ok(());
    }
    let ctx = Ctx::new(paths)?;
    ctx.require_login().await?;
    report(&vulu_core::cf_modpack::import_zip(&ctx.net, &store, path, &job).await?);
    Ok(())
}

fn say(s: &str, pct: Option<u8>) {
    if pct.is_none() {
        eprintln!("{s}");
    }
}

fn report(m: &vulu_core::InstanceMeta) {
    println!("{}: {} {} {}  {} içerik", m.folder, m.mc_version, m.loader, m.loader_version.as_deref().unwrap_or(""), m.content.len());
    for p in &m.pending_manual {
        println!("  elle indirilecek: {} → {}/{}  ({})", p.title, p.folder, p.file_name, p.url);
    }
}

fn number(s: &str) -> Result<u32> {
    s.parse().with_context(|| format!("sayı olmalı: {s}"))
}

/// `kind`: CurseForge sınıf numarası (4471 modpack, 6 mod, 12 kaynak paketi, 6552 shader).
pub async fn cf_search(ctx: &Ctx, kind: &str, text: &str) -> Result<()> {
    use vulu_core::curseforge::{self as cf, Sort};
    ctx.require_login().await?;
    if let Ok(id) = text.parse() {
        for f in cf::files(&ctx.net, id).await? {
            let needs: Vec<u32> = f.dependencies.iter().filter(|d| d.relation_type == cf::RELATION_REQUIRED).map(|d| d.mod_id).collect();
            println!("{}  {}  {:?}{}  gerekli: {needs:?}", f.id, f.display_name, f.game_versions, if f.manual_only() { "  ELLE" } else { "" });
        }
        return Ok(());
    }
    let (mc, loader, query) = match text.split('|').collect::<Vec<_>>()[..] {
        [q, mc, loader] => (Some(mc), Some(loader), q),
        _ => (None, None, text),
    };
    for m in cf::search(&ctx.net, number(kind)?, query, mc, loader, Sort::from_name("popularity"), 0).await?.0 {
        println!("{}  {}  {} indirme{}", m.id, m.name, m.download_count, if m.allow_mod_distribution == Some(false) { "  ELLE" } else { "" });
    }
    Ok(())
}

pub async fn cf_install(ctx: &Ctx, id: &str, file: Option<&str>) -> Result<()> {
    ctx.require_login().await?;
    let cancel = CancellationToken::new();
    let job = Job { cancel: &cancel, log: &say };
    report(&vulu_core::cf_modpack::install_modpack(&ctx.net, &ctx.store(), number(id)?, file.map(number).transpose()?, &job).await?);
    Ok(())
}

pub async fn cf_add(ctx: &Ctx, folder: &str, id: &str, file: Option<&str>) -> Result<()> {
    ctx.require_login().await?;
    let cancel = CancellationToken::new();
    let job = Job { cancel: &cancel, log: &say };
    let (done, manual) = vulu_core::content::install_cf(&ctx.net, &ctx.store(), folder, number(id)?, file.map(number).transpose()?, &job).await?;
    println!("kuruldu: {done:?}");
    println!("elle: {manual:?}");
    Ok(())
}

pub fn create(paths: &Paths, name: &str, mc: &str, loader: Option<&str>) -> Result<()> {
    let (loader, version) = loader.map_or(("vanilla", None), |l| l.split_once(':').map_or((l, None), |(l, v)| (l, Some(v))));
    report(&InstanceStore::new(&paths.instances()).create_custom(name, mc, loader, version)?);
    Ok(())
}

pub fn missing(paths: &Paths, folder: &str) -> Result<()> {
    let store = InstanceStore::new(&paths.instances());
    let loader = store.get(folder)?.loader;
    let started = std::time::Instant::now();
    let found = vulu_core::modscan::missing_dependencies(&store.path_of(folder), &loader);
    for m in &found {
        println!("{} (isteyen: {})", m.id, m.required_by.join(", "));
    }
    println!("{folder}: {} eksik, {} ms", found.len(), started.elapsed().as_millis());
    Ok(())
}

pub fn manual(paths: &Paths, folder: &str, dir: Option<std::path::PathBuf>) -> Result<()> {
    use vulu_core::manual;
    let dirs = dir.map_or_else(manual::download_dirs, |d| vec![d]);
    for (m, s) in manual::place(&InstanceStore::new(&paths.instances()), folder, &dirs)? {
        println!("{}: {s:?}", m.file_name);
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
    /// Girişsiz, bu adla çevrimdışı.
    pub offline: Option<String>,
}

/// Instance'ı vulu oturumu ve skinlerle açar (akış `vulu_play::launch`'ta).
pub async fn launch_instance(ctx: &Ctx, o: LaunchOpts) -> Result<()> {
    let offline = o.offline.is_some();
    let account = match o.offline {
        Some(u) => u,
        None => ctx.require_login().await?.username,
    };
    let settings = Settings::load(&ctx.paths.settings()).unwrap_or_default();
    let play = vulu_play::Play {
        net: &ctx.net,
        paths: &ctx.paths,
        settings: &settings,
        account: &account,
        offline,
        existing: if o.verify { Existing::Hash } else { Existing::Size },
        quick_play_world: o.world,
        quick_play_server: None,
        events: crate::print_events(),
    };
    let running = vulu_play::launch(&play, &o.folder).await?;
    let info = running.wait_opts(&vulu_play::RunOpts { smoke: o.smoke, ..Default::default() }).await?;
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
        check_roots(&real.data, from, to)?;
    }
    let src = migrate::Source { data: from.to_path_buf(), game: from.to_path_buf() };
    let dst = Paths::under(to);
    let steps = migrate::plan(&src, &dst)?;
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

/// --from/--to güvenlik denetimi: gerçek veriye, üstüne ya da altına, C# kökü olmayan kaynağa, iç içe yollara izin verilmez.
fn check_roots(real: &std::path::Path, from: &std::path::Path, to: &std::path::Path) -> Result<()> {
    use std::path::Component;
    for (ad, p) in [("--from", from), ("--to", to)] {
        if p.components().any(|c| c == Component::ParentDir) {
            bail!("{ad}: `..` içeren yol kabul edilmez ({})", p.display());
        }
    }
    let real = resolve_loose(real);
    let (rf, rt) = (resolve_loose(from), resolve_loose(to));
    for (ad, p) in [("--from", &rf), ("--to", &rt)] {
        if p.starts_with(&real) || real.starts_with(p) {
            bail!("{ad} gerçek launcher verisine ({}) dokunuyor: bu komut yalnız kopyalarda çalışır", real.display());
        }
    }
    if !rf.join("settings.json").is_file() && !rf.join("instances").is_dir() {
        bail!("--from bir C# launcher veri kökü gibi görünmüyor (settings.json ya da instances/ yok)");
    }
    if rt.starts_with(&rf) || rf.starts_with(&rt) {
        bail!("--from ve --to iç içe olamaz");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    struct Fx {
        _t: tempfile::TempDir,
        real: std::path::PathBuf,
        from: std::path::PathBuf,
        to: std::path::PathBuf,
    }

    fn fx() -> Fx {
        let t = tempfile::tempdir().unwrap();
        let real = t.path().join("xdg/vuluLauncher");
        let from = t.path().join("kopya");
        fs::create_dir_all(&real).unwrap();
        fs::create_dir_all(&from).unwrap();
        fs::write(from.join("settings.json"), "{}").unwrap();
        let to = t.path().join("hedef");
        Fx { _t: t, real, from, to }
    }

    #[test]
    fn ok_for_plain_copy() {
        let f = fx();
        check_roots(&f.real, &f.from, &f.to).unwrap();
    }

    #[test]
    fn dotdot_after_missing_dir_is_refused() {
        let f = fx();
        let sneaky = f._t.path().join("nope/../xdg/vuluLauncher/x");
        assert!(check_roots(&f.real, &f.from, &sneaky).is_err());
        assert!(check_roots(&f.real, &f.from, &f.to.join("a/../b")).is_err());
    }

    #[test]
    fn real_root_inside_or_equal_refused() {
        let f = fx();
        assert!(check_roots(&f.real, &f.real, &f.to).is_err());
        assert!(check_roots(&f.real, &f.from, &f.real.join("alt")).is_err());
    }

    #[test]
    fn ancestor_of_real_root_refused() {
        let f = fx();
        let parent = f.real.parent().unwrap();
        fs::write(parent.join("settings.json"), "{}").unwrap();
        assert!(check_roots(&f.real, parent, &f.to).is_err());
        assert!(check_roots(&f.real, &f.from, parent).is_err());
    }

    #[test]
    fn from_must_look_like_csharp_root() {
        let f = fx();
        fs::remove_file(f.from.join("settings.json")).unwrap();
        assert!(check_roots(&f.real, &f.from, &f.to).is_err());
        fs::create_dir(f.from.join("instances")).unwrap();
        check_roots(&f.real, &f.from, &f.to).unwrap();
    }

    #[test]
    fn nested_from_and_to_refused() {
        let f = fx();
        assert!(check_roots(&f.real, &f.from, &f.from.join("icerde")).is_err());
        assert!(check_roots(&f.real, &f.from, &f.from).is_err());
        let outer = f._t.path().join("kopya-ust");
        fs::create_dir_all(&outer).unwrap();
        assert!(check_roots(&f.real, &f.from, f.from.parent().unwrap()).is_err());
    }
}
