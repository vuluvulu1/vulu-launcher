#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! vulu Admin — launcher'ın yanında ayrı, sade uygulama: launcher klasörünü okur, vulu Packs paketlerini tek tıkla
//! günceller, yeni paket yayınlar, kimlerin görebileceğini değiştirir ve paketi kaldırır. Asıl yetki denetimi sunucuda.
//!
//! Oturum launcher'la ortaktır (aynı keyring kaydı ve kilit dosyası): yenileme token'ı her kullanımda döndüğü için
//! ayrı oturum iki uygulamayı birbirinden düşürürdü. Çıkış düğmesi yok (launcher'ı da çıkarırdı).
//!
//! Deneme: `VULU_ADMIN_API=http://127.0.0.1:<port>` yerel sahte sunucuya bağlanır; o zaman oturum ayrı bir keyring
//! servisinde (`vulu-admin-test`) tutulur, gerçek oturuma dokunulmaz. Deneme modunda `VULU_ADMIN_ROOT` (deneme
//! launcher kökü) zorunludur: gerçek instance'lar sahte paket kimliğiyle bağlanmasın; ayar dosyası da oraya yazılır.
//! `VULU_ADMIN_MODRINTH` Modrinth kökünü değiştirir.

mod errors;
mod state;

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use slint::{ComponentHandle, ModelRc, VecModel};
use vulu_auth::{Auth, KeyringStore};
use vulu_core::packs::{self, SharedPack};
use vulu_core::publish::{self, Form, Role};
use vulu_core::{InstanceMeta, InstanceStore, Paths};
use vulu_net::{Net, ServerConfig};

use state::{FormState, Item, RolesState};

slint::include_modules!();

/// Uygulama boyunca değişmeyenler (tokio işlerine paylaşılır).
struct Ctx {
    /// Launcher'ın veri klasörü: oturum kilidi, sunucu adresi önbelleği, admin ayarı.
    launcher: Paths,
    net: Net,
    modrinth: publish::modrinth::Modrinth,
    keyring: &'static str,
    lock: PathBuf,
    /// Deneme modunun launcher kökü (`VULU_ADMIN_ROOT`).
    test_root: Option<PathBuf>,
}

/// Yazan işin hatası; oturum düştüyse (ya da hesap artık admin değilse) giriş ekranına dönülür.
struct Fail {
    msg: String,
    relogin: bool,
}

impl From<String> for Fail {
    fn from(msg: String) -> Self {
        Self { msg, relogin: false }
    }
}

impl From<vulu_core::Error> for Fail {
    fn from(e: vulu_core::Error) -> Self {
        e.to_string().into()
    }
}

fn fail(ui: &AdminWindow, f: Fail) {
    if f.relogin {
        ui.set_login_msg(f.msg.clone().into());
        ui.set_screen(1);
    }
    set_status(ui, &f.msg, true);
}

impl Ctx {
    fn new() -> anyhow::Result<Self> {
        // launcher'ın kökü: kurulu launcher varsa yayın kökü, yoksa geliştirme kökü
        let launcher = Paths::release().filter(|p| p.data.is_dir()).or_else(Paths::dev).ok_or_else(|| anyhow::anyhow!("HOME bulunamadı"))?;
        let test_api = std::env::var("VULU_ADMIN_API").ok().filter(|s| !s.is_empty());
        let test_root = match &test_api {
            Some(_) => {
                let r = std::env::var_os("VULU_ADMIN_ROOT").filter(|s| !s.is_empty()).map(PathBuf::from);
                Some(r.ok_or_else(|| anyhow::anyhow!("Deneme modunda (VULU_ADMIN_API) VULU_ADMIN_ROOT deneme launcher kökü olarak verilmeli"))?)
            }
            None => None,
        };
        let (net, keyring, lock) = match &test_api {
            Some(base) => {
                let cfg = ServerConfig { base: base.trim_end_matches('/').into(), static_addrs: vec![], doh: vec![], relays: vec![], cache_path: None };
                (Net::with_server(cfg)?, "vulu-admin-test", std::env::temp_dir().join("vulu-admin-test.lock"))
            }
            None => (Net::with_server(ServerConfig::vulu(Some(launcher.server_address())))?, "vulu", launcher.data.join("auth.lock")),
        };
        let mr_net = Net::new()?;
        let modrinth = match std::env::var("VULU_ADMIN_MODRINTH").ok().filter(|s| !s.is_empty()) {
            Some(base) => publish::modrinth::Modrinth::with_base(mr_net, &base),
            None => publish::modrinth::Modrinth::new(mr_net),
        };
        Ok(Self { launcher, net, modrinth, keyring, lock, test_root })
    }

    fn auth(&self) -> Auth<KeyringStore> {
        Auth::new(self.net.clone(), KeyringStore::new(self.keyring)).with_lock(&self.lock)
    }

    fn settings_path(&self) -> PathBuf {
        match &self.test_root {
            Some(r) => r.join("vulu-admin.json"),
            None => self.launcher.data.join("vulu-admin.json"),
        }
    }

    /// Açılıştaki launcher kökü: deneme kökü, kayıtlı seçim ya da launcher'ın varsayılanı.
    fn initial_root(&self) -> PathBuf {
        if let Some(r) = &self.test_root {
            return r.clone();
        }
        state::AdminSettings::load(&self.settings_path()).root.filter(|r| state::looks_like_root(r)).unwrap_or_else(|| self.launcher.base.clone())
    }

    /// Yazan her işten önce: oturumu tazeler (JWT süresi dolmuş olabilir) ve hesabın hâlâ admin olduğunu doğrular.
    async fn ensure_admin(&self) -> Result<(), Fail> {
        use vulu_auth::Error as E;
        match self.auth().resume().await {
            Ok(a) if a.is_admin => Ok(()),
            Ok(a) => Err(Fail { msg: format!("{} hesabı artık admin değil.", a.username), relogin: true }),
            Err(e @ (E::NotLoggedIn | E::SessionExpired | E::Disabled)) => Err(Fail { msg: format!("Oturum düştü: {e}"), relogin: true }),
            Err(e) => Err(format!("Oturum yenilenemedi: {e}").into()),
        }
    }
}

/// Onay bekleyen iş.
enum Pending {
    /// `checked`: denetim yapıldı (onay denetim bulgusu içindi); değilse onaydan sonra denetlenir.
    /// `stale_ok`: yerel kayıt gerideyken yayın bu sunucu revizyonu için onaylandı (arada yenisi gelirse yeniden sorulur).
    Publish { folder: String, form: Box<Form>, checked: bool, stale_ok: Option<u32> },
    Delete { pack: String },
}

/// Arayüz iş parçacığındaki durum.
#[derive(Default)]
struct App {
    root: PathBuf,
    packs: Vec<SharedPack>,
    instances: Vec<InstanceMeta>,
    roles: Vec<Role>,
    rows: Vec<state::Row>,
    selected: Option<usize>,
    form: Option<FormState>,
    /// Kapatılan ya da gönderilen formun son hâli: vazgeçince ya da yayın hata verince girilenler kaybolmasın.
    draft: Option<FormState>,
    roles_dlg: Option<RolesState>,
    pending: Option<Pending>,
    busy: bool,
    errors: Vec<errors::ErrorReport>,
    error_sel: Option<usize>,
}

impl App {
    fn item(&self) -> Option<&Item> {
        self.selected.and_then(|i| self.rows.get(i)).map(|r| &r.item)
    }
    fn pack(&self, id: &str) -> Option<&SharedPack> {
        self.packs.iter().find(|p| p.id == id)
    }
    fn instance(&self, folder: &str) -> Option<&InstanceMeta> {
        self.instances.iter().find(|m| m.folder == folder)
    }
    fn store(&self) -> InstanceStore {
        InstanceStore::new(&self.root.join("instances"))
    }
}

thread_local! {
    static APP: RefCell<App> = RefCell::default();
}

fn model<T: Clone + 'static>(v: Vec<T>) -> ModelRc<T> {
    ModelRc::from(Rc::new(VecModel::from(v)))
}

fn file_name(p: &Option<PathBuf>) -> slint::SharedString {
    p.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default().into()
}

/// Durumu pencereye yansıtır (her değişiklikten sonra; az sayıda öğe).
fn render(ui: &AdminWindow) {
    APP.with(|a| {
        let a = a.borrow();
        ui.set_busy(a.busy);
        ui.set_root_dir(a.root.display().to_string().into());
        ui.set_rows(model(a.rows.iter().map(|r| Row { title: r.title.clone().into(), sub: r.sub.clone().into(), kind: r.kind }).collect()));
        ui.set_selected(a.selected.map_or(-1, |i| i as i32));
        match a.item() {
            Some(item) => {
                let (t, d) = state::detail(item, &a.packs, &a.instances, &a.roles);
                ui.set_detail_title(t.into());
                ui.set_detail_text(d.into());
                ui.set_detail_kind(match item {
                    Item::Linked { .. } => 0,
                    Item::ServerOnly { .. } => 1,
                    Item::LocalOnly { .. } => 2,
                });
            }
            None => ui.set_detail_kind(-1),
        }
        let role_rows = |on: &[bool]| model(a.roles.iter().zip(on).map(|(r, on)| RoleRow { name: r.name.clone().into(), on: *on }).collect());
        ui.set_form_open(a.form.is_some());
        if let Some(f) = &a.form {
            ui.set_form_is_new(f.update.is_none());
            ui.set_form_title(if f.update.is_some() { "Ayrıntılı yayın".into() } else { "Yeni paket".into() });
            ui.set_form_ram(f.ram as i32);
            ui.set_entries(model(
                f.entries
                    .iter()
                    .zip(&f.on)
                    .map(|(e, on)| EntryRow {
                        path: e.path.clone().into(),
                        info: format!("{} dosya · {}{}", e.files, state::size_text(e.size), e.note.map(|n| format!(" · {n}")).unwrap_or_default()).into(),
                        on: *on,
                    })
                    .collect(),
            ));
            ui.set_roles(role_rows(&f.roles_on));
            ui.set_everyone(f.everyone);
            ui.set_mirror_all(f.mirror_all);
            ui.set_cover_name(file_name(&f.cover));
            ui.set_logo_name(file_name(&f.logo));
            ui.set_icon_name(file_name(&f.icon));
        }
        ui.set_roles_open(a.roles_dlg.is_some());
        if let Some(r) = &a.roles_dlg {
            ui.set_roles(role_rows(&r.on));
            ui.set_everyone(r.everyone);
        }
        ui.set_confirm_open(a.pending.is_some());
        ui.set_errors(model(a.errors.iter().map(|e| ErrorRow { title: e.title().into(), sub: e.sub().into() }).collect()));
        ui.set_error_selected(a.error_sel.map_or(-1, |i| i as i32));
        ui.set_error_text(a.error_sel.and_then(|i| a.errors.get(i)).map(errors::ErrorReport::text).unwrap_or_default().into());
    });
}

fn set_status(ui: &AdminWindow, text: &str, error: bool) {
    ui.set_status(text.into());
    ui.set_status_error(error);
}

fn set_busy(ui: &AdminWindow, busy: bool) {
    APP.with(|a| a.borrow_mut().busy = busy);
    ui.set_busy(busy);
}

/// Arka planda iş çalıştırır; sonucu arayüz iş parçacığında `done`'a verir.
fn spawn<T, F, D>(rt: &tokio::runtime::Handle, ui: &AdminWindow, fut: F, done: D)
where
    T: Send + 'static,
    F: std::future::Future<Output = T> + Send + 'static,
    D: FnOnce(&AdminWindow, T) + Send + 'static,
{
    // Düğmeler busy iken kapalı; Enter gibi yollardan da ikinci iş başlamasın
    if APP.with(|a| a.borrow().busy) {
        return;
    }
    set_busy(ui, true);
    let weak = ui.as_weak();
    rt.spawn(async move {
        let out = fut.await;
        let _ = weak.upgrade_in_event_loop(move |ui| {
            set_busy(&ui, false);
            done(&ui, out);
            render(&ui);
        });
    });
}

/// Paketleri, rolleri ve yerel instance'ları yeniden okur. `keep` verilirse o öğe seçili kalır.
fn load(rt: &tokio::runtime::Handle, ctx: &Arc<Ctx>, ui: &AdminWindow, status: Option<String>) {
    let c = ctx.clone();
    let root = APP.with(|a| a.borrow().root.clone());
    spawn(
        rt,
        ui,
        async move {
            let packs = packs::list(&c.net).await;
            let roles = publish::roles(&c.net).await;
            let instances = tokio::task::spawn_blocking(move || InstanceStore::new(&root.join("instances")).list()).await.unwrap_or_default();
            (packs, roles, instances)
        },
        move |ui, (packs, roles, instances)| {
            let mut warn = None;
            APP.with(|a| {
                let mut a = a.borrow_mut();
                // Yükleme sürerken yapılan seçim de korunsun: seçili öğe şimdi okunur
                let keep = a.item().cloned();
                match packs {
                    Ok(p) => a.packs = p,
                    Err(e) => warn = Some(format!("Paketler alınamadı: {e}")),
                }
                let old_roles = std::mem::take(&mut a.roles);
                a.roles = roles.unwrap_or_else(|e| {
                    warn.get_or_insert(format!("Roller alınamadı ({e}); paketlerin rolleri korunur."));
                    vec![]
                });
                // Taslaktaki rol seçimi kimliğe göre yeni listeye taşınır (rol silinmiş ya da sıra değişmiş olabilir)
                let new_roles = a.roles.clone();
                if let Some(d) = a.draft.as_mut() {
                    d.remap_roles(&old_roles, &new_roles);
                }
                a.instances = instances;
                a.rows = state::rows(&a.packs, &a.instances, &a.roles);
                a.selected = keep.and_then(|k| a.rows.iter().position(|r| same_item(&r.item, &k)));
            });
            match (warn, status) {
                (Some(w), _) => set_status(ui, &w, true),
                (None, Some(s)) => set_status(ui, &s, false),
                (None, None) => set_status(ui, "Hazır.", false),
            }
        },
    );
}

/// Hata listesini açar ya da yeniler; `mark` verilirse önce o hata öteki sekmeye taşınır.
fn load_errors(rt: &tokio::runtime::Handle, ctx: &Arc<Ctx>, ui: &AdminWindow, done: bool, mark: Option<String>) {
    if APP.with(|a| a.borrow().busy) {
        return;
    }
    let c = ctx.clone();
    ui.set_errors_open(true);
    ui.set_errors_done(done);
    ui.set_errors_msg("Yükleniyor…".into());
    spawn(
        rt,
        ui,
        async move {
            c.ensure_admin().await?;
            if let Some(id) = mark {
                errors::set_done(&c.net, &id, !done).await.map_err(|e| e.to_string())?;
            }
            errors::list(&c.net, done).await.map_err(|e| Fail::from(e.to_string()))
        },
        |ui, r: Result<Vec<errors::ErrorReport>, Fail>| match r {
            Ok(list) => {
                ui.set_errors_msg(if list.is_empty() { "Hata yok.".into() } else { Default::default() });
                APP.with(|a| {
                    let mut a = a.borrow_mut();
                    a.error_sel = (!list.is_empty()).then_some(0);
                    a.errors = list;
                });
            }
            Err(f) => {
                ui.set_errors_msg(f.msg.clone().into());
                if f.relogin {
                    ui.set_errors_open(false);
                }
                fail(ui, f);
            }
        },
    );
}

/// Yayından sonra öğe türü değişebilir (yerel → bağlı); aynı instance ya da paket seçili kalsın.
fn same_item(a: &Item, b: &Item) -> bool {
    let key = |i: &Item| match i {
        Item::Linked { folder, .. } | Item::LocalOnly { folder } => (Some(folder.clone()), None),
        Item::ServerOnly { pack } => (None, Some(pack.clone())),
    };
    let (fa, pa) = key(a);
    let (fb, pb) = key(b);
    (fa.is_some() && fa == fb) || (pa.is_some() && pa == pb) || a == b
}

/// Yerel kayıt sunucudaki revizyonun gerisinde: eski içerik sessizce yeni revizyon olmasın, onay sorulur.
fn ask_stale(ui: &AdminWindow, folder: String, form: Form, local: u32, server: u32, checked: bool) {
    ui.set_confirm_title("Yerel kayıt eski revizyonda".into());
    ui.set_confirm_text(
        format!(
            "{} ({folder}) rev {local} kaydında, sunucuda rev {server} var (başka yerden yayınlanmış). Yerel içerik rev {} olarak yayınlanırsa sunucudaki son değişiklikler gider. Yine de yayınlansın mı?",
            form.name,
            server + 1
        )
        .into(),
    );
    ui.set_confirm_yes_text("Yine de yayınla".into());
    ui.set_confirm_danger(true);
    ui.set_issues(model(vec![]));
    APP.with(|a| a.borrow_mut().pending = Some(Pending::Publish { folder, form: Box::new(form), checked, stale_ok: Some(server) }));
    set_status(ui, "Onay bekleniyor.", false);
}

/// Yayının başı ("Güncelle" ve form): eldeki listeye göre revizyon farkı, sonra denetim; bulgu varsa onay sorulur.
fn check_then_publish(rt: &tokio::runtime::Handle, ctx: &Arc<Ctx>, ui: &AdminWindow, folder: String, form: Form, stale_ok: Option<u32>) {
    let (dir, loader, revs) = APP.with(|a| {
        let a = a.borrow();
        let m = a.instance(&folder);
        let revs = form.update.as_deref().and_then(|id| Some((m?.shared_pack_revision, a.pack(id)?.revision)));
        (a.store().path_of(&folder), m.map(|m| m.loader.clone()).unwrap_or_default(), revs)
    });
    if let Some((local, server)) = revs.filter(|(l, s)| l != s && stale_ok != Some(*s)) {
        ask_stale(ui, folder, form, local, server, false);
        return;
    }
    set_status(ui, "Denetleniyor…", false);
    let rt2 = rt.clone();
    let c = ctx.clone();
    spawn(
        rt,
        ui,
        async move { tokio::task::spawn_blocking(move || publish::check::run(&dir, &loader)).await.unwrap_or_default() },
        move |ui, issues| {
            if issues.is_empty() {
                do_publish(&rt2, &c, ui, folder, form, stale_ok);
                return;
            }
            ui.set_confirm_title("Denetimde bulgu var".into());
            ui.set_confirm_text(
                format!("{} ({folder}): {} bulgu. Kuranların oyunu etkilenebilir; yine de yayınlansın mı?", form.name, issues.len()).into(),
            );
            ui.set_confirm_yes_text("Yine de yayınla".into());
            ui.set_confirm_danger(false);
            ui.set_issues(model(issues.into_iter().map(|i| IssueRow { title: i.title.into(), detail: i.detail.into() }).collect()));
            APP.with(|a| a.borrow_mut().pending = Some(Pending::Publish { folder, form: Box::new(form), checked: true, stale_ok }));
            set_status(ui, "Onay bekleniyor.", false);
        },
    );
}

/// Yayın sonucu: yapıldı ya da sunucu bu arada ilerlemiş (onay gerekir).
enum Outcome {
    Done(Box<SharedPack>),
    Stale { local: u32, server: u32 },
}

fn do_publish(rt: &tokio::runtime::Handle, ctx: &Arc<Ctx>, ui: &AdminWindow, folder: String, form: Form, stale_ok: Option<u32>) {
    let c = ctx.clone();
    let store = APP.with(|a| a.borrow().store());
    let weak = ui.as_weak();
    let rt2 = rt.clone();
    let c2 = ctx.clone();
    let folder2 = folder.clone();
    let form2 = form.clone();
    spawn(
        rt,
        ui,
        async move {
            c.ensure_admin().await?;
            // Liste saatler önce alınmış olabilir: paket yayından hemen önce sunucudan yeniden okunur
            let meta = store.get(&folder2)?;
            match (&form.update, &meta.shared_pack_id) {
                (Some(id), _) => {
                    let Some(p) = packs::get(&c.net, id).await? else {
                        return Err(Fail::from("Paket sunucuda yok (kaldırılmış olabilir); listeyi yenile.".to_string()));
                    };
                    if p.revision != meta.shared_pack_revision && stale_ok != Some(p.revision) {
                        return Ok(Outcome::Stale { local: meta.shared_pack_revision, server: p.revision });
                    }
                }
                // Bağlı instance'tan yeni paket: liste alınamadığı için "yerel" görünmüş olabilir, bağ kopmasın
                (None, Some(id)) => {
                    if let Some(p) = packs::get(&c.net, id).await? {
                        return Err(Fail::from(format!("Bu instance zaten {} paketine bağlı; yeni paket yerine onu güncelle (listeyi yenile).", p.name)));
                    }
                }
                (None, None) => {}
            }
            let log = move |line: &str| {
                let line = line.to_string();
                let _ = weak.upgrade_in_event_loop(move |ui| set_status(&ui, &line, false));
            };
            let src = publish::Sources { net: &c.net, modrinth: &c.modrinth };
            Ok(Outcome::Done(Box::new(publish::publish(&src, &store, &folder2, form, &log).await?)))
        },
        move |ui, r: Result<Outcome, Fail>| match r {
            Ok(Outcome::Stale { local, server }) => ask_stale(ui, folder, form2, local, server, true),
            Ok(Outcome::Done(p)) => {
                APP.with(|a| {
                    let mut a = a.borrow_mut();
                    if a.draft.as_ref().is_some_and(|d| d.folder == folder) {
                        a.draft = None;
                    }
                });
                ui.set_note("".into()); // aynı not ikinci revizyona gitmesin
                load(&rt2, &c2, ui, Some(format!("{} yayınlandı (rev {}).", p.name, p.revision)));
            }
            Err(f) => fail(ui, f),
        },
    );
}

fn main() -> anyhow::Result<()> {
    let r = run();
    if let Err(e) = &r {
        // Windows'ta konsol yok: açılış hatası görünür olsun
        rfd::MessageDialog::new().set_title("vulu Admin").set_description(format!("vulu Admin açılamadı: {e:#}")).set_level(rfd::MessageLevel::Error).show();
    }
    r
}

fn run() -> anyhow::Result<()> {
    let ctx = Arc::new(Ctx::new()?);
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;
    let h = rt.handle().clone();
    let ui = AdminWindow::new()?;
    APP.with(|a| a.borrow_mut().root = ctx.initial_root());
    wire(&ui, &h, &ctx);

    // İş sürerken (ör. paket sunucuya yazıldı, instance kaydı henüz bağlanmadı) pencere kapanmasın
    let w = ui.as_weak();
    ui.window().on_close_requested(move || {
        if !APP.with(|a| a.borrow().busy) {
            return slint::CloseRequestResponse::HideWindow;
        }
        if let Some(ui) = w.upgrade() {
            set_status(&ui, "İş sürüyor; bitince kapatabilirsin.", true);
        }
        slint::CloseRequestResponse::KeepWindowShown
    });

    // Açılış: kayıtlı oturum
    let c = ctx.clone();
    let (h2, c2) = (h.clone(), ctx.clone());
    spawn(&h, &ui, async move { c.auth().resume().await }, move |ui, r| match r {
        Ok(a) if a.is_admin => {
            ui.set_user(a.username.into());
            ui.set_screen(2);
            load(&h2, &c2, ui, None);
        }
        Ok(a) => {
            ui.set_login_msg(
                format!("Launcher'da {} hesabı açık ve admin değil. Admin hesabıyla girersen launcher da o hesaba geçer.", a.username).into(),
            );
            ui.set_screen(1);
        }
        Err(vulu_auth::Error::NotLoggedIn) => ui.set_screen(1),
        Err(e) => {
            ui.set_login_msg(e.to_string().into());
            ui.set_screen(1);
        }
    });
    ui.run()?;
    drop(rt);
    Ok(())
}

fn wire(ui: &AdminWindow, rt: &tokio::runtime::Handle, ctx: &Arc<Ctx>) {
    macro_rules! on {
        ($cb:ident, |$ui:ident, $rt:ident, $ctx:ident $(, $arg:ident : $t:ty)*| $body:block) => {{
            let w = ui.as_weak();
            let $rt = rt.clone();
            let $ctx = ctx.clone();
            ui.$cb(move |$($arg: $t),*| {
                let Some($ui) = w.upgrade() else { return };
                let _ = (&$rt, &$ctx);
                $body
                render(&$ui);
            });
        }};
    }

    on!(on_login, |ui, rt, ctx| {
        let (user, pass) = (ui.get_login_user().trim().to_string(), ui.get_login_pass().to_string());
        if user.is_empty() || pass.is_empty() {
            ui.set_login_msg("Kullanıcı adı ve şifre gerekli.".into());
            return;
        }
        ui.set_login_msg("".into());
        let c = ctx.clone();
        let (rt2, c2) = (rt.clone(), ctx.clone());
        // Admin olmayan hesap kaydedilmez: launcher'daki oturum yerinde kalır
        spawn(&rt, &ui, async move { c.auth().login_admin_only(&user, &pass, true).await }, move |ui, r| {
            ui.set_login_pass("".into());
            match r {
                Ok(a) if a.is_admin => {
                    ui.set_user(a.username.into());
                    ui.set_screen(2);
                    load(&rt2, &c2, ui, None);
                }
                Ok(_) => ui.set_login_msg("Bu hesap admin değil; launcher'daki oturum değişmedi.".into()),
                Err(e) => ui.set_login_msg(e.to_string().into()),
            }
        });
    });

    on!(on_refresh, |ui, rt, ctx| {
        load(&rt, &ctx, &ui, None);
    });

    on!(on_select, |ui, rt, ctx, i: i32| {
        APP.with(|a| {
            let mut a = a.borrow_mut();
            a.selected = usize::try_from(i).ok().filter(|i| *i < a.rows.len());
        });
        ui.set_note("".into());
    });

    on!(on_change_root, |ui, rt, ctx| {
        let (rt2, c2) = (rt.clone(), ctx.clone());
        let settings = ctx.settings_path();
        spawn(
            &rt,
            &ui,
            async move { rfd::AsyncFileDialog::new().set_title("Launcher klasörünü seç").pick_folder().await.map(|f| f.path().to_path_buf()) },
            move |ui, picked: Option<PathBuf>| {
                let Some(dir) = picked else { return };
                if !state::looks_like_root(&dir) {
                    set_status(ui, "Bu klasörde instances/ yok; launcher'ın veri klasörünü seç.", true);
                    return;
                }
                if let Err(e) = (state::AdminSettings { root: Some(dir.clone()) }).save(&settings) {
                    set_status(ui, &format!("Ayar kaydedilemedi: {e}"), true);
                }
                APP.with(|a| {
                    let mut a = a.borrow_mut();
                    a.root = dir;
                    a.selected = None;
                    a.draft = None; // başka kökte aynı adlı instance'a eski taslak uygulanmasın
                });
                load(&rt2, &c2, ui, None);
            },
        );
    });

    on!(on_update_now, |ui, rt, ctx| {
        let job = APP.with(|a| {
            let a = a.borrow();
            let Some(Item::Linked { pack, folder }) = a.item() else { return None };
            let (p, m) = (a.pack(pack)?, a.instance(folder)?);
            Some((folder.clone(), publish::update_form(p, m, ui.get_note().as_str())))
        });
        if let Some((folder, form)) = job {
            check_then_publish(&rt, &ctx, &ui, folder, form, None);
        }
    });

    on!(on_open_form, |ui, rt, ctx| {
        APP.with(|a| {
            let mut a = a.borrow_mut();
            let (folder, pack) = match a.item() {
                Some(Item::Linked { pack, folder }) => (folder.clone(), Some(pack.clone())),
                Some(Item::LocalOnly { folder }) => (folder.clone(), None),
                _ => return,
            };
            let Some(meta) = a.instance(&folder).cloned() else { return };
            let dir = a.store().path_of(&folder);
            // Aynı instance'ın yarım kalan formu varsa ondan devam edilir
            let draft = a.draft.take().filter(|d| d.folder == folder && d.update == pack);
            let f = match draft {
                Some(d) => d,
                None => {
                    let pack = pack.and_then(|id| a.pack(&id).cloned());
                    let mut f = FormState::new(&meta, &dir, pack.as_ref(), &a.roles);
                    f.note = ui.get_note().to_string();
                    f
                }
            };
            ui.set_form_name(f.name.clone().into());
            ui.set_form_desc(f.description.clone().into());
            ui.set_form_note(f.note.clone().into());
            ui.set_form_msg("".into());
            a.form = Some(f);
        });
    });

    on!(on_form_close, |ui, rt, ctx| {
        APP.with(|a| {
            let mut a = a.borrow_mut();
            if let Some(f) = a.form.as_mut() {
                f.name = ui.get_form_name().to_string();
                f.description = ui.get_form_desc().to_string();
                f.note = ui.get_form_note().to_string();
            }
            a.draft = a.form.take();
        });
    });

    on!(on_form_ram_set, |ui, rt, ctx, g: i32| {
        APP.with(|a| {
            if let Some(f) = a.borrow_mut().form.as_mut() {
                f.ram = g.max(0) as u32;
            }
        });
    });

    on!(on_toggle_entry, |ui, rt, ctx, i: i32| {
        APP.with(|a| {
            if let Some(v) = a.borrow_mut().form.as_mut().and_then(|f| f.on.get_mut(i as usize)) {
                *v = !*v;
            }
        });
    });

    on!(on_toggle_role, |ui, rt, ctx, i: i32| {
        APP.with(|a| {
            let mut a = a.borrow_mut();
            if let Some(f) = a.form.as_mut() {
                f.toggle_role(i as usize);
            } else if let Some(v) = a.roles_dlg.as_mut().and_then(|r| r.on.get_mut(i as usize)) {
                *v = !*v;
            }
        });
    });

    on!(on_set_everyone, |ui, rt, ctx, v: bool| {
        APP.with(|a| {
            let mut a = a.borrow_mut();
            if let Some(f) = a.form.as_mut() {
                f.set_everyone(v);
            } else if let Some(r) = a.roles_dlg.as_mut() {
                r.everyone = v;
            }
        });
    });

    on!(on_set_mirror_all, |ui, rt, ctx, v: bool| {
        APP.with(|a| {
            if let Some(f) = a.borrow_mut().form.as_mut() {
                f.mirror_all = v;
            }
        });
    });

    on!(on_pick_image, |ui, rt, ctx, kind: slint::SharedString| {
        let kind = kind.to_string();
        spawn(
            &rt,
            &ui,
            async move {
                rfd::AsyncFileDialog::new()
                    .set_title("Resim seç")
                    .add_filter("Resimler", &["png", "jpg", "jpeg", "webp"])
                    .pick_file()
                    .await
                    .map(|f| f.path().to_path_buf())
            },
            move |ui, picked: Option<PathBuf>| {
                let Some(p) = picked else { return };
                let image = match kind.as_str() {
                    "cover" => publish::Image::Cover,
                    "logo" => publish::Image::Logo,
                    _ => publish::Image::Icon,
                };
                if let Err(e) = publish::check_image(image, &p) {
                    ui.set_form_msg(e.to_string().into());
                    return;
                }
                ui.set_form_msg("".into());
                APP.with(|a| {
                    if let Some(f) = a.borrow_mut().form.as_mut() {
                        match image {
                            publish::Image::Cover => f.cover = Some(p),
                            publish::Image::Logo => f.logo = Some(p),
                            publish::Image::Icon => f.icon = Some(p),
                        }
                    }
                });
            },
        );
    });

    on!(on_form_submit, |ui, rt, ctx| {
        let r = APP.with(|a| {
            let mut a = a.borrow_mut();
            let roles = a.roles.clone();
            let f = a.form.as_mut()?;
            f.name = ui.get_form_name().to_string();
            f.description = ui.get_form_desc().to_string();
            f.note = ui.get_form_note().to_string();
            Some((f.folder.clone(), f.to_form(&roles)))
        });
        match r {
            Some((folder, Ok(form))) => {
                APP.with(|a| {
                    let mut a = a.borrow_mut();
                    a.draft = a.form.take();
                });
                check_then_publish(&rt, &ctx, &ui, folder, form, None);
            }
            Some((_, Err(e))) => ui.set_form_msg(e.into()),
            None => {}
        }
    });

    on!(on_open_roles, |ui, rt, ctx| {
        APP.with(|a| {
            let mut a = a.borrow_mut();
            let id = match a.item() {
                Some(Item::Linked { pack, .. } | Item::ServerOnly { pack }) => pack.clone(),
                _ => return,
            };
            let Some(p) = a.pack(&id) else { return };
            a.roles_dlg = Some(RolesState::new(p, &a.roles));
            ui.set_form_msg("".into());
        });
    });

    on!(on_roles_close, |ui, rt, ctx| {
        APP.with(|a| a.borrow_mut().roles_dlg = None);
    });

    on!(on_roles_save, |ui, rt, ctx| {
        if APP.with(|a| a.borrow().busy) {
            return;
        }
        let r = APP.with(|a| {
            let a = a.borrow();
            let r = a.roles_dlg.as_ref()?;
            Some((r.pack.clone(), r.chosen(&a.roles)))
        });
        match r {
            Some((pack, Ok(ids))) => {
                APP.with(|a| a.borrow_mut().roles_dlg = None);
                let c = ctx.clone();
                let (rt2, c2) = (rt.clone(), ctx.clone());
                set_status(&ui, "Kaydediliyor…", false);
                spawn(
                    &rt,
                    &ui,
                    async move {
                        c.ensure_admin().await?;
                        Ok::<_, Fail>(publish::set_roles(&c.net, &pack, &ids).await?)
                    },
                    move |ui, r| match r {
                        Ok(()) => load(&rt2, &c2, ui, Some("Kimler görebilir kaydedildi.".into())),
                        Err(f) => fail(ui, f),
                    },
                );
            }
            Some((_, Err(e))) => ui.set_form_msg(e.into()),
            None => {}
        }
    });

    on!(on_delete_pack, |ui, rt, ctx| {
        APP.with(|a| {
            let mut a = a.borrow_mut();
            let id = match a.item() {
                Some(Item::Linked { pack, .. } | Item::ServerOnly { pack }) => pack.clone(),
                _ => return,
            };
            let name = a.pack(&id).map(|p| p.name.clone()).unwrap_or_default();
            ui.set_confirm_title("Paketi kaldır".into());
            ui.set_confirm_text(
                format!("{name} vulu Packs'ten kaldırılsın mı? Kuranların instance'ları yerinde kalır; paket listeden ve güncellemelerden çıkar. Geri alınamaz.").into(),
            );
            ui.set_confirm_yes_text("Kaldır".into());
            ui.set_confirm_danger(true);
            ui.set_issues(model(vec![]));
            a.pending = Some(Pending::Delete { pack: id });
        });
    });

    on!(on_open_errors, |ui, rt, ctx, done: bool| {
        load_errors(&rt, &ctx, &ui, done, None);
    });

    on!(on_errors_close, |ui, rt, ctx| {
        ui.set_errors_open(false);
    });

    on!(on_select_error, |ui, rt, ctx, i: i32| {
        APP.with(|a| a.borrow_mut().error_sel = usize::try_from(i).ok());
    });

    on!(on_mark_error, |ui, rt, ctx| {
        let id = APP.with(|a| {
            let a = a.borrow();
            a.error_sel.and_then(|i| a.errors.get(i)).map(|e| e.id.clone())
        });
        if let Some(id) = id {
            let done = ui.get_errors_done();
            load_errors(&rt, &ctx, &ui, done, Some(id));
        }
    });

    on!(on_confirm_no, |ui, rt, ctx| {
        APP.with(|a| a.borrow_mut().pending = None);
        set_status(&ui, "Vazgeçildi.", false);
    });

    on!(on_confirm_yes, |ui, rt, ctx| {
        if APP.with(|a| a.borrow().busy) {
            return; // onay kaybolmasın: iş bitince yeniden basılır
        }
        match APP.with(|a| a.borrow_mut().pending.take()) {
            Some(Pending::Publish { folder, form, checked: true, stale_ok }) => do_publish(&rt, &ctx, &ui, folder, *form, stale_ok),
            Some(Pending::Publish { folder, form, checked: false, stale_ok }) => check_then_publish(&rt, &ctx, &ui, folder, *form, stale_ok),
            Some(Pending::Delete { pack }) => {
                let c = ctx.clone();
                let (rt2, c2) = (rt.clone(), ctx.clone());
                set_status(&ui, "Kaldırılıyor…", false);
                spawn(
                    &rt,
                    &ui,
                    async move {
                        c.ensure_admin().await?;
                        Ok::<_, Fail>(publish::delete(&c.net, &pack).await?)
                    },
                    move |ui, r| match r {
                        Ok(()) => {
                            APP.with(|a| a.borrow_mut().selected = None);
                            load(&rt2, &c2, ui, Some("Paket kaldırıldı. Kuranların instance'ları yerinde kalır.".into()));
                        }
                        Err(f) => fail(ui, f),
                    },
                );
            }
            None => {}
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use slint::Model;

    fn ctx() -> Arc<Ctx> {
        let cfg = ServerConfig { base: "http://127.0.0.1:9".into(), static_addrs: vec![], doh: vec![], relays: vec![], cache_path: None };
        let d = std::env::temp_dir();
        Arc::new(Ctx {
            launcher: Paths::under(&d),
            net: Net::with_server(cfg).unwrap(),
            modrinth: publish::modrinth::Modrinth::with_base(Net::new().unwrap(), "http://127.0.0.1:9"),
            keyring: "vulu-admin-test",
            lock: d.join("vulu-admin-ui-test.lock"),
            test_root: None,
        })
    }

    #[test]
    fn select_open_form_and_require_audience() {
        i_slint_backend_testing::init_no_event_loop();
        let tmp = tempfile::tempdir().unwrap();
        let store = InstanceStore::new(&tmp.path().join("instances"));
        let meta = store.create_custom("Yerel", "26.3", "fabric", Some("0.17.2")).unwrap();
        let dir = store.path_of(&meta.folder);
        std::fs::create_dir_all(dir.join("mods")).unwrap();
        std::fs::write(dir.join("mods/a.jar"), b"a").unwrap();
        let mut pack = SharedPack { id: "p1".into(), name: "Paket".into(), revision: 4, ..Default::default() };
        pack.extra.insert("roles".into(), serde_json::json!([]));

        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let ui = AdminWindow::new().unwrap();
        wire(&ui, rt.handle(), &ctx());
        APP.with(|a| {
            let mut a = a.borrow_mut();
            a.root = tmp.path().to_path_buf();
            a.packs = vec![pack];
            a.instances = store.list();
            a.roles = vec![Role { id: "r1".into(), name: "Beta".into(), color: String::new() }];
            a.rows = state::rows(&a.packs, &a.instances, &a.roles);
        });
        render(&ui);
        assert_eq!(ui.get_rows().row_count(), 2);
        assert_eq!(ui.get_detail_kind(), -1);

        ui.invoke_select(0);
        assert_eq!((ui.get_detail_kind(), ui.get_detail_title().as_str()), (1, "Paket"));
        ui.invoke_open_roles();
        assert!(ui.get_roles_open() && ui.get_everyone());
        ui.invoke_roles_close();
        assert!(!ui.get_roles_open());

        ui.invoke_select(1);
        assert_eq!(ui.get_detail_kind(), 2);
        ui.invoke_open_form();
        assert!(ui.get_form_open() && ui.get_form_is_new());
        assert_eq!(ui.get_form_name().as_str(), "Yerel");
        assert_eq!(ui.get_entries().row_count(), 1);
        assert!(ui.get_entries().row_data(0).unwrap().on);
        ui.invoke_form_submit();
        assert!(ui.get_form_msg().contains("Kimler görebilir"), "{}", ui.get_form_msg());
        assert!(ui.get_form_open());
        ui.invoke_toggle_entry(0);
        ui.invoke_set_everyone(true);
        ui.invoke_form_submit();
        assert!(ui.get_form_msg().contains("en az bir"));
        ui.set_form_desc("yazılan açıklama".into());
        ui.invoke_form_close();
        assert!(!ui.get_form_open());
        // Kapatılan formdaki girilenler kaybolmaz; "Herkes" kutusu son değeri gösterir
        ui.invoke_open_form();
        assert_eq!(ui.get_form_desc().as_str(), "yazılan açıklama");
        assert!(ui.get_everyone());
        ui.invoke_set_everyone(false);
        ui.invoke_set_mirror_all(true);
        ui.invoke_form_close();
        ui.invoke_open_form();
        assert!(ui.get_mirror_all());
        ui.invoke_form_close();
        ui.invoke_select(0);
        ui.invoke_open_roles();
        assert!(ui.get_everyone(), "roller penceresi paketin değerini göstermeli");
        ui.invoke_roles_close();
    }

    #[test]
    fn errors_are_listed_and_selected() {
        i_slint_backend_testing::init_no_event_loop();
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let ui = AdminWindow::new().unwrap();
        wire(&ui, rt.handle(), &ctx());
        let e = |m: &str| errors::ErrorReport { message: m.into(), ..Default::default() };
        APP.with(|a| a.borrow_mut().errors = vec![e("ilk"), e("ikinci")]);
        ui.invoke_select_error(1);
        assert_eq!((ui.get_errors().row_count(), ui.get_error_selected()), (2, 1));
        assert!(ui.get_error_text().starts_with("ikinci"));
        ui.invoke_open_errors(true);
        assert!(ui.get_errors_open() && ui.get_errors_done() && ui.get_busy());
        ui.invoke_errors_close();
        assert!(!ui.get_errors_open());
    }

    #[test]
    fn stale_local_revision_asks_before_update() {
        i_slint_backend_testing::init_no_event_loop();
        let tmp = tempfile::tempdir().unwrap();
        let store = InstanceStore::new(&tmp.path().join("instances"));
        let mut meta = store.create_custom("Yerel", "26.3", "fabric", Some("0.17.2")).unwrap();
        meta.shared_pack_id = Some("p1".into());
        meta.shared_pack_revision = 5;
        store.save(&meta).unwrap();
        let pack = SharedPack { id: "p1".into(), name: "Paket".into(), revision: 8, includes: vec!["mods".into()], ..Default::default() };

        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let ui = AdminWindow::new().unwrap();
        wire(&ui, rt.handle(), &ctx());
        APP.with(|a| {
            let mut a = a.borrow_mut();
            a.root = tmp.path().to_path_buf();
            a.packs = vec![pack];
            a.instances = store.list();
            a.rows = state::rows(&a.packs, &a.instances, &a.roles);
        });
        ui.invoke_select(0);
        assert_eq!(ui.get_detail_kind(), 0);
        ui.invoke_update_now();
        assert!(ui.get_confirm_open() && !ui.get_busy());
        assert!(ui.get_confirm_text().contains("rev 5") && ui.get_confirm_text().contains("rev 8"), "{}", ui.get_confirm_text());
        ui.invoke_confirm_no();
        assert!(!ui.get_confirm_open());
    }
}
