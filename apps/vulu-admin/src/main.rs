#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! vulu Admin — launcher'ın yanında ayrı, sade uygulama: launcher klasörünü okur, vulu Packs paketlerini tek tıkla
//! günceller, yeni paket yayınlar, kimlerin görebileceğini değiştirir ve paketi kaldırır. Asıl yetki denetimi sunucuda.
//!
//! Oturum launcher'la ortaktır (aynı keyring kaydı ve kilit dosyası): yenileme token'ı her kullanımda döndüğü için
//! ayrı oturum iki uygulamayı birbirinden düşürürdü. Çıkış düğmesi yok (launcher'ı da çıkarırdı).
//!
//! Deneme: `VULU_ADMIN_API=http://127.0.0.1:<port>` yerel sahte sunucuya bağlanır; o zaman oturum ayrı bir keyring
//! servisinde (`vulu-admin-test`) tutulur, gerçek oturuma dokunulmaz. `VULU_ADMIN_MODRINTH` Modrinth kökünü değiştirir.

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
}

impl Ctx {
    fn new() -> anyhow::Result<Self> {
        // F8'de launcher'ın gerçek kökü değişince burası da onunla değişir (launcher `Paths::dev()` kullanıyor)
        let launcher = Paths::dev().ok_or_else(|| anyhow::anyhow!("HOME bulunamadı"))?;
        let test_api = std::env::var("VULU_ADMIN_API").ok().filter(|s| !s.is_empty());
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
        Ok(Self { launcher, net, modrinth, keyring, lock })
    }

    fn auth(&self) -> Auth<KeyringStore> {
        Auth::new(self.net.clone(), KeyringStore::new(self.keyring)).with_lock(&self.lock)
    }

    fn settings_path(&self) -> PathBuf {
        self.launcher.data.join("vulu-admin.json")
    }

    /// Yazan her işten önce: oturumu tazeler (JWT süresi dolmuş olabilir) ve hesabın hâlâ admin olduğunu doğrular.
    async fn ensure_admin(&self) -> Result<(), String> {
        match self.auth().resume().await {
            Ok(a) if a.is_admin => Ok(()),
            Ok(_) => Err("Bu hesap admin değil.".into()),
            Err(e) => Err(format!("Oturum yenilenemedi: {e}")),
        }
    }
}

/// Onay bekleyen iş.
enum Pending {
    Publish { folder: String, form: Box<Form> },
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
    roles_dlg: Option<RolesState>,
    pending: Option<Pending>,
    busy: bool,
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
    let keep = APP.with(|a| a.borrow().item().cloned());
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
                match packs {
                    Ok(p) => a.packs = p,
                    Err(e) => warn = Some(format!("Paketler alınamadı: {e}")),
                }
                a.roles = roles.unwrap_or_else(|e| {
                    warn.get_or_insert(format!("Roller alınamadı ({e}); yalnız \"Herkes\" seçilebilir."));
                    vec![]
                });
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

/// Denetim: bulgu varsa onay sorulur, yoksa doğrudan yayınlanır.
fn check_then_publish(rt: &tokio::runtime::Handle, ctx: &Arc<Ctx>, ui: &AdminWindow, folder: String, form: Form) {
    let (dir, loader) = APP.with(|a| {
        let a = a.borrow();
        (a.store().path_of(&folder), a.instance(&folder).map(|m| m.loader.clone()).unwrap_or_default())
    });
    set_status(ui, "Denetleniyor…", false);
    let rt2 = rt.clone();
    let c = ctx.clone();
    spawn(
        rt,
        ui,
        async move { tokio::task::spawn_blocking(move || publish::check::run(&dir, &loader)).await.unwrap_or_default() },
        move |ui, issues| {
            if issues.is_empty() {
                do_publish(&rt2, &c, ui, folder, form);
                return;
            }
            ui.set_confirm_title("Denetimde bulgu var".into());
            ui.set_confirm_text(format!("{} bulgu. Kuranların oyunu etkilenebilir; yine de yayınlansın mı?", issues.len()).into());
            ui.set_confirm_yes_text("Yine de yayınla".into());
            ui.set_confirm_danger(false);
            ui.set_issues(model(issues.into_iter().map(|i| IssueRow { title: i.title.into(), detail: i.detail.into() }).collect()));
            APP.with(|a| a.borrow_mut().pending = Some(Pending::Publish { folder, form: Box::new(form) }));
            set_status(ui, "Onay bekleniyor.", false);
        },
    );
}

fn do_publish(rt: &tokio::runtime::Handle, ctx: &Arc<Ctx>, ui: &AdminWindow, folder: String, form: Form) {
    let c = ctx.clone();
    let store = APP.with(|a| a.borrow().store());
    let weak = ui.as_weak();
    let rt2 = rt.clone();
    let c2 = ctx.clone();
    spawn(
        rt,
        ui,
        async move {
            c.ensure_admin().await?;
            let log = move |line: &str| {
                let line = line.to_string();
                let _ = weak.upgrade_in_event_loop(move |ui| set_status(&ui, &line, false));
            };
            let src = publish::Sources { net: &c.net, modrinth: &c.modrinth };
            publish::publish(&src, &store, &folder, form, &log).await.map_err(|e| e.to_string())
        },
        move |ui, r: Result<SharedPack, String>| match r {
            Ok(p) => load(&rt2, &c2, ui, Some(format!("{} yayınlandı (rev {}).", p.name, p.revision))),
            Err(e) => set_status(ui, &e, true),
        },
    );
}

fn main() -> anyhow::Result<()> {
    let ctx = Arc::new(Ctx::new()?);
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;
    let h = rt.handle().clone();
    let ui = AdminWindow::new()?;
    if cfg!(windows) {
        ui.global::<Theme>().set_serif("Georgia".into());
    }
    let root = state::AdminSettings::load(&ctx.settings_path()).root.filter(|r| state::looks_like_root(r)).unwrap_or_else(|| ctx.launcher.base.clone());
    APP.with(|a| a.borrow_mut().root = root);
    wire(&ui, &h, &ctx);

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
            ui.set_login_user(a.username.into());
            ui.set_login_msg("Bu hesap admin değil.".into());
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
        spawn(&rt, &ui, async move { c.auth().login(&user, &pass).await }, move |ui, r| {
            ui.set_login_pass("".into());
            match r {
                Ok(a) if a.is_admin => {
                    ui.set_user(a.username.into());
                    ui.set_screen(2);
                    load(&rt2, &c2, ui, None);
                }
                Ok(_) => ui.set_login_msg("Bu hesap admin değil.".into()),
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
            check_then_publish(&rt, &ctx, &ui, folder, form);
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
            let pack = pack.and_then(|id| a.pack(&id).cloned());
            let f = FormState::new(&meta, &dir, pack.as_ref(), &a.roles);
            ui.set_form_name(f.name.clone().into());
            ui.set_form_desc(f.description.clone().into());
            ui.set_form_note(ui.get_note());
            ui.set_form_msg("".into());
            a.form = Some(f);
        });
    });

    on!(on_form_close, |ui, rt, ctx| {
        APP.with(|a| a.borrow_mut().form = None);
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
                APP.with(|a| a.borrow_mut().form = None);
                check_then_publish(&rt, &ctx, &ui, folder, form);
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
                        publish::set_roles(&c.net, &pack, &ids).await.map_err(|e| e.to_string())
                    },
                    move |ui, r| match r {
                        Ok(()) => load(&rt2, &c2, ui, Some("Kimler görebilir kaydedildi.".into())),
                        Err(e) => set_status(ui, &e, true),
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

    on!(on_confirm_no, |ui, rt, ctx| {
        APP.with(|a| a.borrow_mut().pending = None);
        set_status(&ui, "Vazgeçildi.", false);
    });

    on!(on_confirm_yes, |ui, rt, ctx| {
        match APP.with(|a| a.borrow_mut().pending.take()) {
            Some(Pending::Publish { folder, form }) => do_publish(&rt, &ctx, &ui, folder, *form),
            Some(Pending::Delete { pack }) => {
                let c = ctx.clone();
                let (rt2, c2) = (rt.clone(), ctx.clone());
                set_status(&ui, "Kaldırılıyor…", false);
                spawn(
                    &rt,
                    &ui,
                    async move {
                        c.ensure_admin().await?;
                        publish::delete(&c.net, &pack).await.map_err(|e| e.to_string())
                    },
                    move |ui, r| match r {
                        Ok(()) => {
                            APP.with(|a| a.borrow_mut().selected = None);
                            load(&rt2, &c2, ui, Some("Paket kaldırıldı. Kuranların instance'ları yerinde kalır.".into()));
                        }
                        Err(e) => set_status(ui, &e, true),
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
        ui.invoke_form_close();
        assert!(!ui.get_form_open());
    }
}
