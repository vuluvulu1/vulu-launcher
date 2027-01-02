//! `Home` durumunu Slint penceresine yazar; düğme metinleri burada.

use std::cell::Cell;
use std::rc::Rc;

use slint::{Model, ComponentHandle, ModelRc, VecModel};
use vulu_play::Stage;

use crate::messages::{Msg, t};
use crate::state::{Home, Modal, PlayButton, Screen};
use crate::state::CfFileRow as StFile;
use crate::{BoxPlace, BoxesView, ModRow, PairRow, CareRow, ChangeRow, BackupRow, CfFileRow, CfRow, CfVerView, CfView, ContentGroup, ContentRowView, ContentView, CreateView, InfoRow, InstanceRow, MainWindow, PackHead, ManualRow, PackGameView, PackRow, WorldRow};
use crate::state::CfState;
use vulu_core::backups::Kind;

/// Oyna düğmesi: (tür, düğme metni, altındaki durum metni, ilerleme 0–1 ya da -1 belirsiz).
pub fn play_view(p: &PlayButton) -> (i32, String, String, f32) {
    match p {
        PlayButton::Play => (0, t(Msg::Play).into(), String::new(), -1.0),
        PlayButton::Busy { stage, pct } => {
            let base = t(match stage {
                Stage::Pack => Msg::StagePack,
                Stage::Java => Msg::StageJava,
                Stage::Loader => Msg::StageLoader,
                Stage::Files => Msg::StageFiles,
                Stage::Skins => Msg::StageSkins,
                Stage::Starting => Msg::StageStarting,
            });
            let status = match pct {
                Some(p) => format!("{base} %{p}"),
                None => base.to_string(),
            };
            (1, String::new(), status, pct.map_or(-1.0, |p| f32::from(p) / 100.0))
        }
        PlayButton::InGame => (2, t(Msg::InGame).into(), String::new(), -1.0),
        PlayButton::Error(msg) => (3, t(Msg::Retry).into(), msg.clone(), -1.0),
        PlayButton::OfflineBlocked => (4, t(Msg::Play).into(), t(Msg::OfflineBlocked).into(), -1.0),
    }
}

/// Açılışın geçen süresi: "Oyun açılıyor · 12 sn / genelde 40 sn" ve ilerleme (süre bilinmiyorsa -1).
pub fn boot_view(secs: u32, usual: Option<u32>) -> (String, f32) {
    let base = t(Msg::StageStarting);
    match usual {
        Some(u) => (
            t(Msg::BootUsual).replace("{b}", base).replace("{s}", &secs.to_string()).replace("{u}", &u.to_string()),
            (secs as f32 / u.max(1) as f32).min(0.95),
        ),
        None => (t(Msg::BootFor).replace("{b}", base).replace("{s}", &secs.to_string()), -1.0),
    }
}

/// Açılış sürerken süre yazısını saniyede bir yeniler; açılış yokken zamanlayıcı durur.
fn sync_boot(ui: &MainWindow, h: &Home) {
    thread_local! {
        static TICK: slint::Timer = slint::Timer::default();
    }
    let boot = h.boot.as_ref().filter(|_| matches!(h.button(), PlayButton::Busy { stage: Stage::Starting, .. }));
    let Some(b) = boot else {
        TICK.with(|t| t.stop());
        return;
    };
    let (status, progress) = boot_view(b.since.elapsed().as_secs() as u32, b.usual);
    ui.set_play_status(status.into());
    ui.set_play_progress(progress);
    TICK.with(|t| {
        if !t.running() {
            let w = ui.as_weak();
            t.start(slint::TimerMode::Repeated, std::time::Duration::from_secs(1), move || {
                if let Some(ui) = w.upgrade() {
                    crate::HOME.with(|h| sync_boot(&ui, &h.borrow()));
                }
            });
        }
    });
}

/// Paket güncellemesinin içeriği: (yayınlayanın notları, özet, satırlar).
pub fn changes_view(c: &vulu_core::packs::PackChanges) -> (String, String, Vec<ChangeRow>) {
    let row = |kind: i32, title: &str, detail: String| ChangeRow { kind, title: title.into(), detail: detail.into() };
    let arrow = |a: &str, b: &str| if a == b || a.is_empty() || b.is_empty() { String::new() } else { format!("{a} → {b}") };
    let mut rows = Vec::new();
    rows.extend(c.game.iter().map(|(n, a, b)| row(3, if n.is_empty() { t(Msg::ChangeLoader) } else { n }, arrow(a, b))));
    rows.extend(c.added.iter().map(|m| row(0, m, String::new())));
    rows.extend(c.updated.iter().map(|(m, a, b)| row(1, m, arrow(a, b))));
    rows.extend(c.removed.iter().map(|m| row(2, m, String::new())));
    let parts: Vec<String> = [(Msg::ChangeAdded, c.added.len()), (Msg::ChangeUpdated, c.updated.len()), (Msg::ChangeRemoved, c.removed.len())]
        .into_iter()
        .filter(|(_, n)| *n > 0)
        .map(|(m, n)| t(m).replace("{}", &n.to_string()))
        .collect();
    let summary = if !parts.is_empty() {
        parts.join(" · ")
    } else if !c.game.is_empty() {
        t(Msg::ChangeGameOnly).into()
    } else {
        t(Msg::ChangeFilesOnly).into()
    };
    (c.notes.join("\n"), summary, rows)
}

/// Güncelleme katmanı, düğmesi ve bildirim: (tür, metin, ilerleme 0–1).
/// Tür: 0 yok, 1 yeni sürüm hazır (Güncelle düğmesi), 2 oyun kapanınca, 3 iniyor, 4 başarısız (Tekrar dene), 5 bildirim (Kapat).
pub fn banner_view(h: &Home) -> (i32, String, f32) {
    if let Some(u) = &h.update {
        if u.applying {
            return (3, t(Msg::UpdateDownloading).replace("{}", &u.version), u.progress);
        }
        if let Some(e) = &u.failed {
            return (4, format!("{}: {e}", t(Msg::UpdateFailedBanner)), 0.0);
        }
        if u.waiting {
            return (2, t(Msg::UpdateWaiting).into(), 0.0);
        }
        return (1, t(Msg::UpdateAvailable).replace("{}", &u.version), 0.0);
    }
    match &h.notice {
        Some(n) => (5, n.clone(), 0.0),
        None => (0, String::new(), 0.0),
    }
}

thread_local! {
    /// Son yazılan (konsol, profil) sürümleri: pahalı alanlar yalnız değişince yeniden kurulur.
    static MEMO: Cell<(u64, u64)> = const { Cell::new((0, 0)) };
    static NAME_REV: Cell<u64> = const { Cell::new(0) };
}

/// "812 KB" / "12.3 MB" / "1.4 GB".
pub fn size_label(bytes: u64) -> String {
    let b = bytes as f64;
    if bytes < 1024 * 1024 {
        format!("{} KB", bytes.div_ceil(1024))
    } else if bytes < 1024 * 1024 * 1024 {
        format!("{:.1} MB", b / 1048576.0)
    } else {
        format!("{:.1} GB", b / 1073741824.0)
    }
}

fn kind_text(k: Kind) -> &'static str {
    t(match k {
        Kind::Manual => Msg::BackupKindManual,
        Kind::Auto => Msg::BackupKindAuto,
        Kind::PreRestore => Msg::BackupKindPre,
    })
}

static TOTAL_RAM: std::sync::LazyLock<Option<u64>> = std::sync::LazyLock::new(vulu_core::memory::total);

/// Oyuna bu kadar bellek ayırmak bilgisayara fazlaysa uyarı (0 GB: seçim yok).
fn ram_warning(gb: u32) -> slint::SharedString {
    vulu_core::memory::too_much(gb, *TOTAL_RAM).map(|t_gb| t(Msg::RamTooMuch).replace("{}", &t_gb.to_string())).unwrap_or_default().into()
}

fn size_text(n: u32) -> slint::SharedString {
    if n == 0 { "".into() } else { n.to_string().into() }
}

fn file_rows(files: &[StFile]) -> ModelRc<CfFileRow> {
    let rows: Vec<CfFileRow> = files
        .iter()
        .map(|f| CfFileRow { name: f.name.clone().into(), mc: f.mc.clone().into(), kind: f.kind, manual: f.manual_only })
        .collect();
    ModelRc::from(Rc::new(VecModel::from(rows)))
}

/// CurseForge arama/ayrıntı ekranı.
pub fn cf_view(h: &Home) -> CfView {
    cf_view_for(&h.cf, h.cf_can_install(), &[])
}

fn strings(v: &[String]) -> ModelRc<slint::SharedString> {
    ModelRc::from(Rc::new(VecModel::from(v.iter().map(|s| s.as_str().into()).collect::<Vec<slint::SharedString>>())))
}

/// Oluşturma formu.
pub fn create_view(h: &Home) -> CreateView {
    let c = h.form();
    let status = if let Some(e) = &c.error {
        e.clone()
    } else if c.loading || c.lv_loading {
        t(Msg::CfLoading).into()
    } else {
        String::new()
    };
    CreateView {
        kind: c.kind as i32,
        mc: strings(&c.mc),
        mc_sel: c.mc_sel.map_or(-1, |i| i as i32),
        lv: strings(&c.lv),
        lv_sel: c.lv_sel.map_or(-1, |i| i as i32),
        loader: c.loader as i32,
        status: status.into(),
        error: c.error.is_some(),
        busy: c.busy,
    }
}

/// Yer tutucu için baş harf.
pub fn initial(name: &str) -> String {
    name.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().collect()).unwrap_or_default()
}

/// İçerik katmanı.
pub fn content_view(h: &Home) -> ContentView {
    use crate::state::Only;
    let c = &h.content;
    let rows: Vec<ContentRowView> = h
        .content_rows()
        .iter()
        .map(|r| {
            let icon = crate::art::icon(&r.icon);
            ContentRowView {
            has_icon: icon.is_some(),
            icon: icon.unwrap_or_default(),
            initial: initial(&r.title).into(),
            update: h.update_for(r).map(|u| format!("{} → {}{}", u.from, u.to, if u.stable { "" } else { " (beta)" })).unwrap_or_default().into(),
            can_rollback: r.can_rollback,
            title: r.title.clone().into(),
            meta: r.meta.clone().into(),
            enabled: r.enabled,
            locked: r.locked,
            held: r.held,
            // kilit, güncellemeyle ilgisi olan satırlarda durur
            can_hold: r.project_id > 0 && (r.held || r.can_rollback || h.update_for(r).is_some()),
            confirm: c.confirm.as_deref() == Some(r.file.as_str()),
            picked: c.picked.as_ref().is_some_and(|p| p.contains(&r.file)),
        }})
        .collect();
    let empty = rows.is_empty() && c.filter.is_empty() && c.error.is_none() && !c.loading;
    let status = if let Some(e) = &c.error {
        e.clone()
    } else if c.loading {
        t(Msg::CfLoading).into()
    } else if rows.is_empty() && !empty {
        t(Msg::ContentNoMatch).into()
    } else {
        String::new()
    };
    let (msg_ok, msg) = c.msg.clone().unwrap_or_default();
    ContentView {
        rows: ModelRc::from(Rc::new(VecModel::from(rows))),
        tab: c.tab as i32,
        status: status.into(),
        empty,
        error: c.error.is_some(),
        msg: msg.into(),
        msg_ok,
        editable: h.content_editable(),
        can_change: h.content_can_change(),
        cf_enabled: h.content_cf_enabled(),
        cf_open: c.cf_open,
        checking: c.checking,
        has_stable_updates: h.open_updates().any(|u| u.stable),
        updates: h.content_count(Only::Updates) as i32,
        off: h.content_count(Only::Off) as i32,
        only: c.only.map_or(0, |o| match o {
            Only::Updates => 1,
            Only::Off => 2,
            Only::Group(g) => 3 + g as i32,
        }),
        groups: ModelRc::from(Rc::new(VecModel::from(h.content_groups().into_iter().enumerate().map(|(i, n)| ContentGroup { name: n.into(), count: h.content_count(Only::Group(i)) as i32 }).collect::<Vec<_>>()))),
        picked_grouped: h.content_picked_grouped(),
        confirm_picked: h.content_confirm_picked(),
        picking: c.picked.is_some(),
        picked: c.picked.as_ref().map_or(0, |p| p.len() as i32),
        all_picked: h.content_all_picked(),
    }
}

/// `present`: paketteki içerik; aramada çıkanlar "Kurulu" diye işaretlenir.
pub fn cf_view_for(c: &CfState, can_install: bool, present: &[crate::state::ContentRow]) -> CfView {
    let status = if let Some(e) = &c.error {
        e.clone()
    } else if c.loading {
        t(Msg::CfSearching).into()
    } else if c.loaded && c.rows.is_empty() {
        t(Msg::CfNoResults).into()
    } else if c.loaded {
        t(Msg::CfCount).replacen("{}", &c.total.to_string(), 1).replacen("{}", &(c.page + 1).to_string(), 1).replacen("{}", &c.pages().to_string(), 1)
    } else {
        String::new()
    };
    let rows: Vec<CfRow> = c
        .rows
        .iter()
        .map(|r| {
            let icon = crate::art::icon(&r.icon);
            CfRow {
                name: r.name.clone().into(),
                meta: r.meta.clone().into(),
                summary: r.summary.clone().into(),
                has_icon: icon.is_some(),
                icon: icon.unwrap_or_default(),
                initial: initial(&r.name).into(),
                installed: present.iter().any(|p| p.project_id != 0 && p.project_id == r.id),
            }
        })
        .collect();
    let detail_open = c.detail.is_some() || c.detail_loading || c.detail_error.is_some();
    let d = c.detail.as_ref();
    let selected_closed = d.and_then(|d| d.files.get(d.sel)).is_some_and(|f| f.manual_only);
    let (detail_name, detail_text) = match (d, c.detail_loading, &c.detail_error) {
        (Some(d), _, _) => (d.name.clone(), d.text.clone()),
        (None, true, _) => (String::new(), t(Msg::CfLoading).into()),
        (None, false, Some(e)) => (String::new(), e.clone()),
        _ => (String::new(), String::new()),
    };
    CfView {
        rows: ModelRc::from(Rc::new(VecModel::from(rows))),
        status: status.into(),
        error: c.error.is_some(),
        has_prev: c.page > 0 && !c.loading,
        has_next: c.page + 1 < c.pages() && !c.loading,
        loader: c.loader as i32,
        sort: c.sort as i32,
        detail_open,
        detail_name: detail_name.into(),
        detail_text: detail_text.into(),
        detail_note: if d.is_some_and(|d| d.manual_only) || selected_closed { t(Msg::CfManualNote).into() } else { "".into() },
        files: file_rows(d.map_or(&[], |d| d.files.as_slice())),
        file_sel: d.map_or(0, |d| d.sel as i32),
        can_install,
    }
}

/// Sürüm değiştirme ekranı.
pub fn cf_ver_view(h: &Home) -> CfVerView {
    let c = &h.cf;
    let status = if let Some(e) = &c.versions_error {
        e.clone()
    } else if c.versions_loading {
        t(Msg::CfLoading).into()
    } else if c.versions.is_empty() {
        t(Msg::CfNoVersions).into()
    } else {
        String::new()
    };
    CfVerView { files: file_rows(&c.versions), status: status.into(), error: c.versions_error.is_some(), enabled: h.cf_can_switch() }
}

/// Teknik bilgilere bellek satırını ekler (panelde değişebildiği için o anki seçimden).
pub(crate) fn add_memory(rows: &mut Vec<crate::pack_info::Row>, h: &Home) {
    let ram = h.current().map_or(0, |c| c.ram_gb);
    let general = if h.settings.ram_gb > 0 { h.settings.ram_gb } else { 4 };
    let memory = if ram > 0 { format!("{ram} GB") } else { t(Msg::InfoMemoryGeneral).replace("{}", &general.to_string()) };
    rows.insert(3.min(rows.len()), (t(Msg::InfoMemory).into(), memory));
}

/// Kutuların satırları ve yerleri. `room`: sütunun görünen boyu.
pub fn sync_boxes(ui: &MainWindow, h: &Home, room: f32) {
    let info = |v: Vec<crate::pack_info::Row>| model(v.into_iter().map(|(l, v)| InfoRow { label: l.into(), value: v.into() }));
    let pairs = |v: &[crate::boxes::Pair]| model(v.iter().map(|p| PairRow { name: p.name.as_str().into(), value: p.value.as_str().into(), detail: p.detail.as_str().into() }));
    let b = &h.boxes;
    let tech = h.box_tech();
    let mods = h.box_mods();
    let mut v = BoxesView {
        any: !b.kinds.is_empty(),
        edit: b.edit,
        pick: b.pick,
        search: b.search,
        dragging: b.drag.map_or(-1, |d| d.kind as i32),
        copy: match h.current() {
            Some(c) if !tech.is_empty() => info_text(&c.name, tech.iter()).into(),
            _ => "".into(),
        },
        mod_count: if b.data.folder.is_empty() || mods.is_empty() && b.filter.is_empty() { "".into() } else { b.data.mods.len().to_string().into() },
        world_count: if h.box_worlds().is_empty() { "".into() } else { b.data.world_count.to_string().into() },
        mods: model(mods.iter().map(|m| ModRow { name: m.name.as_str().into(), version: m.version.as_str().into(), on: m.on })),
        tech: info(tech),
        run: info(h.box_run()),
        time: info(h.box_time()),
        worlds: pairs(h.box_worlds()),
        servers: pairs(&h.box_servers()),
        shots: model(h.box_shots().iter().map(|s| slint::Image::from_rgb8(s.clone()))),
        ..Default::default()
    };
    let (places, total) = h.box_places(room);
    v.total = total;
    v.places = model(places.iter().enumerate().map(|(i, p)| {
        let y = b.drag.filter(|d| d.kind as usize == i).map_or(p.y, |d| d.y);
        BoxPlace { on: p.on, y, h: p.h }
    }));
    // aynı içerik yeniden yazılmaz: mod listesinin kaydığı yer ve animasyonlar korunur
    BOXES.with(|last| {
        let mut last = last.borrow_mut();
        if let Some(old) = last.as_ref() {
            keep(&mut v.mods, &old.mods);
            keep(&mut v.tech, &old.tech);
            keep(&mut v.run, &old.run);
            keep(&mut v.time, &old.time);
            keep(&mut v.worlds, &old.worlds);
            keep(&mut v.servers, &old.servers);
            keep(&mut v.shots, &old.shots);
            // yerler satır satır yazılır: kutu yeniden kurulmaz, kayarak yer değiştirir
            for (i, p) in v.places.iter().enumerate() {
                if old.places.row_data(i).as_ref() != Some(&p) {
                    old.places.set_row_data(i, p);
                }
            }
            v.places = old.places.clone();
        }
        *last = Some(v.clone());
    });
    ui.set_boxes(v);
}

/// İçerik değişmediyse eski model kalır.
fn keep<T: PartialEq>(new: &mut ModelRc<T>, old: &ModelRc<T>) {
    if new.iter().eq(old.iter()) {
        *new = old.clone();
    }
}

fn model<T: Clone + 'static>(rows: impl Iterator<Item = T>) -> ModelRc<T> {
    ModelRc::from(Rc::new(VecModel::from(rows.collect::<Vec<_>>())))
}

thread_local! {
    static BOXES: std::cell::RefCell<Option<BoxesView>> = const { std::cell::RefCell::new(None) };
}

/// Panoya giden bilgiler (destek isterken yapıştırmak için). Klasör yolu yok: Windows kullanıcı adını taşır.
fn info_text<'a>(name: &str, rows: impl Iterator<Item = &'a crate::pack_info::Row>) -> String {
    let mut out = format!("{name}\nvulu {}\n", vulu_core::VERSION);
    for (l, v) in rows {
        out.push_str(&format!("{l}: {v}\n"));
    }
    out
}

/// Sol sütundaki kart: ad, alt satır, baş harf ve (önbellekteyse) paket görselleri.
fn instance_row(i: &crate::state::InstanceView) -> InstanceRow {
    let initial: String = i.name.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().collect()).unwrap_or_else(|| "?".into());
    let mut row = InstanceRow {
        name: i.name.clone().into(),
        meta: i.meta_line.clone().into(),
        update: i.update_available,
        facts: i.facts.clone().into(),
        initial: initial.into(),
        ..Default::default()
    };
    crate::art::fill(&i.folder, &mut row);
    row
}

/// Paket listesini ve satırların yerini yazar.
fn set_packs(ui: &MainWindow, mut rows: Vec<InstanceRow>, at: &crate::state::PackLayout) {
    rows.iter_mut().zip(&at.rows).for_each(|(r, y)| r.y = y.unwrap_or(-1.0));
    ui.set_instances(ModelRc::from(Rc::new(VecModel::from(rows))));
    ui.set_packs_h(at.height);
}

/// Listede farenin altındaki paket.
pub fn wire_packs(ui: &MainWindow) {
    let w = ui.as_weak();
    ui.on_pack_at(move |y| {
        let Some(ui) = w.upgrade() else { return -1 };
        ui.get_instances().iter().position(|r| r.y >= 0.0 && y >= r.y && y < r.y + crate::state::PACK_STEP).map_or(-1, |i| i as i32)
    });
}

/// Arka plan resmini seçili pakete (ya da giriş ekranına) ve pencere boyutuna uydurur.
pub fn sync_backdrop(ui: &MainWindow, h: &Home) {
    let Some((art, instances)) = crate::PATHS.with(|p| p.borrow().clone()) else { return };
    let scene = match h.instances.get(h.selected) {
        Some(i) if ui.get_screen() == 2 => {
            crate::backdrop::Scene::Pack { folder: i.folder.clone(), cover: crate::art::cover_path(&i.folder) }
        }
        _ => crate::backdrop::Scene::Door,
    };
    crate::backdrop::sync(ui, scene, art, instances);
}

/// Ekran kartı yalnız pencere görünürken ve oyun kapalıyken kullanılabilir.
pub fn sync_fx(ui: &MainWindow, h: &Home) {
    // Geliştirme: VULU_DEV_IN_GAME=1 → efektler oyun açıkmış gibi davranır
    let in_game = h.in_game() || (cfg!(debug_assertions) && std::env::var_os("VULU_DEV_IN_GAME").is_some());
    crate::fx::trigger::allow(ui.window().is_visible() && h.settings.pack_fx && !in_game);
}

/// Durumu pencereye yazar.
pub fn render(ui: &MainWindow, h: &Home) {
    sync_fx(ui, h);
    crate::fx::trigger::screen_changed(ui);
    // Geliştirme: VULU_DEV_SCREEN=<0|1|2> → o ekran gösterilir (oturumu kapatmadan görsel denetim)
    static DEV_SCREEN: std::sync::OnceLock<Option<i32>> = std::sync::OnceLock::new();
    let dev = *DEV_SCREEN.get_or_init(|| if cfg!(debug_assertions) { std::env::var("VULU_DEV_SCREEN").ok().and_then(|v| v.parse().ok()) } else { None });
    ui.set_screen(dev.unwrap_or(match h.screen {
        Screen::Connecting => 0,
        Screen::Login => 1,
        Screen::Home => 2,
    }));
    ui.set_login_error(h.login_error.clone().unwrap_or_default().into());
    ui.set_account(h.account.clone().unwrap_or_default().into());
    ui.set_online(h.online);
    let rows = h.instances.iter().map(|i| InstanceRow { open: h.pack_open(&i.folder) && h.in_game(), ..instance_row(i) }).collect();
    set_packs(ui, rows, &h.pack_layout());
    ui.set_pack_search(h.pack_search());
    let heads = h.pack_layout().heads;
    let heads: Vec<PackHead> = heads.iter().map(|x| PackHead { name: h.groups[x.group].name.clone().into(), count: x.count as i32, closed: h.groups[x.group].closed, y: x.y, group: x.group as i32 }).collect();
    ui.set_pack_heads(ModelRc::from(Rc::new(VecModel::from(heads))));
    ui.set_pack_groups(ModelRc::from(Rc::new(VecModel::from(h.groups.iter().map(|g| g.name.as_str().into()).collect::<Vec<slint::SharedString>>()))));
    ui.set_menu_group(h.menu_pack().and_then(|f| h.group_of(&f)).map_or(-1, |g| g as i32));
    if ui.get_pack_filter() != h.pack_filter.as_str() {
        ui.set_pack_filter(h.pack_filter.as_str().into());
    }
    ui.set_selected(h.selected as i32);
    sync_backdrop(ui, h);
    sync_boxes(ui, h, ui.get_boxes_room());
    let packs: Vec<PackRow> = h
        .packs
        .iter()
        .map(|p| {
            let (icon, cover) = (crate::art::icon(&p.icon), crate::art::icon(&p.cover));
            PackRow {
                id: p.id.clone().into(),
                name: p.name.clone().into(),
                meta: p.meta.clone().into(),
                installed: p.installed,
                has_icon: icon.is_some(),
                icon: icon.unwrap_or_default(),
                has_cover: true,
                cover: cover.unwrap_or_else(|| crate::art::scenery_image(&p.id, 320, 140)),
                initial: initial(&p.name).into(),
            }
        })
        .collect();
    ui.set_packs(ModelRc::from(Rc::new(VecModel::from(packs))));
    ui.set_job_active(h.job.is_some());
    ui.set_job_title(h.job.as_ref().map(|j| j.title.clone()).unwrap_or_default().into());
    let pct = |j: Option<&crate::state::Job>| j.and_then(|j| j.pct).map_or(-1, i32::from);
    ui.set_job_pct(pct(h.job.as_ref()));
    let install = h.install.as_ref();
    ui.set_install_active(install.is_some());
    ui.set_install_pack(install.map(|j| j.pack.clone()).unwrap_or_default().into());
    ui.set_install_title(install.map(|j| j.title.clone()).unwrap_or_default().into());
    ui.set_install_text(install.map(|j| j.text.clone()).unwrap_or_default().into());
    ui.set_install_pct(pct(install));
    ui.set_packs_error(h.packs_error.as_str().into());
    ui.set_install_error(h.install_error.clone().unwrap_or_default().into());
    ui.set_job_text(h.job.as_ref().map(|j| j.text.clone()).unwrap_or_default().into());
    ui.set_job_error(h.job_error.clone().unwrap_or_default().into());
    let cur = h.current();
    ui.set_cf(cf_view(h));
    ui.set_cf_ver(cf_ver_view(h));
    ui.set_create(create_view(h));
    ui.set_content(content_view(h));
    if ui.get_content_filter() != h.content.filter.as_str() {
        ui.set_content_filter(h.content.filter.as_str().into());
    }
    ui.set_content_cf(cf_view_for(&h.content.cf, h.content_can_change(), &h.content.rows));
    ui.set_inst_cf(cur.is_some_and(|c| c.cf_modpack));
    ui.set_inst_own(cur.is_some_and(|c| !c.shared_pack));
    ui.set_editing(h.edit.is_some());
    ui.set_edit_name_only(cur.is_some_and(|c| c.modpack));
    let g = cur.map(|c| c.game.clone()).unwrap_or_default();
    ui.set_pack_game(PackGameView {
        java: g.java_path.unwrap_or_default().into(),
        jvm: g.jvm_args.unwrap_or_default().into(),
        width: size_text(g.width),
        height: size_text(g.height),
        fullscreen: g.fullscreen.map_or(0, |f| if f { 1 } else { 2 }),
    });
    let (pack_ok, pack_msg) = h.pack_msg.clone().unwrap_or_default();
    ui.set_pack_msg(pack_msg.into());
    ui.set_pack_msg_ok(pack_ok);
    ui.set_inst_update(cur.is_some_and(|c| c.update_available) && h.online);
    let ram = cur.map_or(0, |c| c.ram_gb);
    ui.set_inst_ram(ram as i32);
    // 0: paket Ayarlar'daki değeri, o da yoksa 4 GB'ı kullanır
    let general = if h.settings.ram_gb > 0 { h.settings.ram_gb } else { 4 };
    ui.set_inst_ram_warning(ram_warning(if ram > 0 { ram } else { general }));
    // başka paketin bilgisi gösterilmez (yenisi okunana kadar boş)
    let info = cur.filter(|c| c.folder == h.info.folder).map(|c| (c, h.info.clone()));
    let (mut setup, mut contents, mut path, mut copy) = (vec![], vec![], String::new(), String::new());
    if let Some((c, i)) = info {
        (setup, contents, path) = (i.setup, i.content, i.path);
        add_memory(&mut setup, h);
        copy = info_text(&c.name, setup.iter().chain(&contents));
    }
    let rows = |v: Vec<crate::pack_info::Row>| {
        ModelRc::from(Rc::new(VecModel::from(v.into_iter().map(|(l, v)| InfoRow { label: l.into(), value: v.into() }).collect::<Vec<_>>())))
    };
    ui.set_info_setup(rows(setup));
    ui.set_info_contents(rows(contents));
    ui.set_info_path(path.into());
    ui.set_info_copy(copy.into());
    let (note, summary, rows) = cur.map(|c| changes_view(&c.changes)).unwrap_or_default();
    ui.set_change_note(note.into());
    ui.set_change_summary(summary.into());
    ui.set_change_rows(ModelRc::from(Rc::new(VecModel::from(rows))));
    let manual: Vec<ManualRow> = cur
        .map(|c| {
            c.pending_manual
                .iter()
                .map(|m| ManualRow {
                    title: m.title.clone().into(),
                    url: m.url.clone().into(),
                    file: m.file.clone().into(),
                    status: h.manual_status_of(&m.file).into(),
                })
                .collect()
        })
        .unwrap_or_default();
    ui.set_manual(ModelRc::from(Rc::new(VecModel::from(manual))));
    ui.set_manual_running(h.manual_running());
    let care: Vec<CareRow> =
        h.care.rows.iter().map(|r| CareRow { title: r.title.clone().into(), detail: r.detail.clone().into(), fix: r.fix.clone().into(), install: !r.install_ids.is_empty(), turn_off: !r.culprits.is_empty() }).collect();
    ui.set_care_rows(ModelRc::from(Rc::new(VecModel::from(care))));
    let (care_heading, care_primary) = match h.care.mode {
        crate::state::CareMode::Crash => (t(Msg::CrashHeading), t(Msg::CrashOpenConsole)),
        crate::state::CareMode::Missing => (t(Msg::MissingHeading), t(Msg::MissingPlayAnyway)),
    };
    ui.set_care_busy(h.care.busy);
    ui.set_care_can_share(h.care.mode == crate::state::CareMode::Crash);
    let (verify_ok, verify_msg) = h.verify_msg.clone().unwrap_or_default();
    ui.set_verify_msg(verify_msg.into());
    ui.set_verify_ok(verify_ok);
    ui.set_care_heading(care_heading.into());
    ui.set_care_primary(care_primary.into());
    let (care_ok, care_msg) = h.care.msg.clone().unwrap_or_default();
    ui.set_care_msg(care_msg.into());
    ui.set_care_msg_ok(care_ok);
    let worlds: Vec<WorldRow> =
        h.worlds.iter().map(|w| WorldRow { name: w.name.clone().into(), size: size_label(w.size).into(), deleted: w.deleted }).collect();
    ui.set_worlds(ModelRc::from(Rc::new(VecModel::from(worlds))));
    ui.set_world_sel(h.world_sel as i32);
    let rows: Vec<BackupRow> = h
        .worlds
        .get(h.world_sel)
        .map(|w| {
            w.backups
                .iter()
                .map(|b| BackupRow {
                    file: b.file.clone().into(),
                    when: b.when.clone().into(),
                    detail: format!("{} · {}", kind_text(b.kind), size_label(b.size)).into(),
                })
                .collect()
        })
        .unwrap_or_default();
    ui.set_backup_rows(ModelRc::from(Rc::new(VecModel::from(rows))));
    ui.set_bk_enabled(h.backups_enabled());
    ui.set_world_can_play(h.can_play_world());
    let bk_job = h.job.as_ref().filter(|j| j.backup);
    ui.set_bk_busy(bk_job.is_some());
    ui.set_bk_job_pct(pct(bk_job));
    ui.set_bk_job_text(bk_job.map(|j| j.text.clone()).unwrap_or_default().into());
    ui.set_bk_confirm_kind(h.backup_confirm.as_ref().map_or(0, |c| if c.restore { 1 } else { 2 }));
    ui.set_bk_confirm_file(h.backup_confirm.as_ref().map(|c| c.file.clone()).unwrap_or_default().into());
    let (bk_ok, bk_msg) = h.backup_msg.clone().unwrap_or_default();
    ui.set_bk_msg(bk_msg.into());
    ui.set_bk_msg_ok(bk_ok);
    let f = &h.settings;
    ui.set_s_ram(f.ram_gb as i32);
    ui.set_s_ram_warning(ram_warning(f.ram_gb));
    ui.set_s_java_custom(f.java_custom);
    ui.set_s_java_path(f.java_path.clone().into());
    ui.set_s_width(size_text(f.width));
    ui.set_s_height(size_text(f.height));
    ui.set_s_fullscreen(f.fullscreen);
    ui.set_s_language(f.language.clone().into());
    let s = &h.storage;
    let usage = s.usage.map(|u| {
        let label = |n| size_label(n);
        t(Msg::StorageUsage).replace("{a}", &label(u.instances)).replace("{b}", &label(u.game)).replace("{c}", &label(u.backups))
    });
    ui.set_storage_usage(usage.unwrap_or_else(|| t(Msg::StorageMeasuring).into()).into());
    let unused = match (&s.msg, s.usage) {
        (Some((_, m)), _) => m.clone(),
        (_, None) => String::new(),
        (_, Some(u)) if u.unused == 0 => t(Msg::StorageNothing).into(),
        (_, Some(u)) => t(Msg::StorageUnused).replace("{}", &size_label(u.unused)),
    };
    ui.set_storage_unused(unused.into());
    ui.set_storage_error(s.msg.as_ref().is_some_and(|m| !m.0));
    ui.set_storage_can_clean(!s.cleaning && s.usage.is_some_and(|u| u.unused > 0));
    ui.set_s_tray(f.tray);
    ui.set_s_minimize(f.minimize);
    ui.set_s_pack_fx(f.pack_fx);
    ui.global::<crate::Theme>().set_quantum(f.quantum);
    if h.ask_theme && !ui.get_ask_theme() {
        let pic = |p: image::RgbImage| slint::Image::from_rgb8(slint::SharedPixelBuffer::clone_from_slice(p.as_raw(), p.width(), p.height()));
        ui.set_ask_plain(pic(crate::scenery::paint("vulu-giris-1", 560, 320)));
        ui.set_ask_quantum(pic(crate::light::paint("paket-2", 560, 320)));
    } else if !h.ask_theme && ui.get_ask_theme() {
        ui.set_ask_plain(slint::Image::default());
        ui.set_ask_quantum(slint::Image::default());
    }
    ui.set_ask_theme(h.ask_theme);
    ui.set_ask_reports(h.ask_reports);
    ui.set_s_reports(f.reports == Some(true));
    ui.set_s_beta(f.beta);
    ui.set_s_presence(f.presence.clone().into());
    ui.set_s_discord(f.discord);
    ui.set_s_notify(f.notify);
    ui.set_s_can_notify(cfg!(windows));
    let (bk, bt, bp) = banner_view(h);
    ui.set_banner_kind(bk);
    ui.set_banner_text(bt.into());
    ui.set_banner_progress(bp);
    ui.set_banner_notes(h.update.as_ref().map(|u| u.notes.clone()).unwrap_or_default().into());
    ui.set_update_version(h.update.as_ref().map(|u| u.version.as_str()).unwrap_or_default().into());
    let (check_err, check_text) = match (&h.check_status, h.checking_update) {
        (_, true) => (false, t(Msg::UpdateChecking).to_string()),
        (Some((e, s)), _) => (*e, s.clone()),
        (None, _) => (false, String::new()),
    };
    ui.set_check_error(check_err);
    ui.set_check_text(check_text.into());
    ui.set_has_unseen(h.has_unseen());
    let ann = h.announcement.clone().unwrap_or_default();
    ui.set_ann_text(ann.text.into());
    ui.set_ann_author(ann.author.into());
    ui.set_ann_date(ann.date.into());
    let (ok, msg) = h.account_msg.clone().unwrap_or_default();
    ui.set_account_msg(msg.into());
    ui.set_account_ok(ok);
    ui.set_account_busy(h.account_busy);
    MEMO.with(|m| {
        let (mut console, mut skin) = m.get();
        if h.modal == Modal::Console && console != h.log().0.rev() {
            console = h.log().0.rev();
            ui.set_console_text(h.log().0.text().into());
        }
        if skin != h.profile_rev {
            skin = h.profile_rev;
            let p = h.profile.clone().unwrap_or_default();
            let img = p.skin.as_deref().and_then(|png| crate::skin::front_view(png, p.slim));
            ui.set_has_skin(img.is_some());
            ui.set_skin_slim(p.slim);
            if let Some(buf) = img {
                ui.set_skin(slint::Image::from_rgba8(buf));
            }
        }
        m.set((console, skin));
    });
    let (kind, text, mut status, progress) = play_view(&h.button());
    if kind == 0 {
        status = h.second_game_note(*TOTAL_RAM);
    }
    ui.set_game_busy(h.game_active());
    ui.set_menu_locked(h.menu_pack().is_some_and(|f| h.locked_for(&f)));
    ui.set_console_pack(h.log().1.into());
    ui.set_play_kind(kind);
    ui.set_play_text(text.into());
    ui.set_play_status(status.into());
    ui.set_play_progress(progress);
    sync_boot(ui, h);
    crate::taskbar::set(ui.window(), crate::taskbar::progress(h));
    NAME_REV.with(|r| {
        if r.get() != h.form_name.0 {
            r.set(h.form_name.0);
            ui.set_create_name(h.form_name.1.as_str().into());
        }
    });
    crate::community::render(ui, h);
    crate::dms::render(ui, h);
    crate::radio::render(ui, h);
    let (share_state, share_text) = match &h.log_share {
        crate::state::LogShare::Idle => (0, String::new()),
        crate::state::LogShare::Confirm => (1, String::new()),
        crate::state::LogShare::Busy => (2, String::new()),
        crate::state::LogShare::Done(u) => (3, u.clone()),
        crate::state::LogShare::Failed(e) => (4, e.clone()),
    };
    ui.set_share_text(share_text.into());
    ui.set_share_state(share_state);
    let modal = h.modal as i32;
    if ui.get_modal() != modal {
        ui.set_modal(modal);
        if modal != 0 {
            ui.invoke_focus_keys();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::PlayButton;
    use i_slint_backend_testing::ElementHandle;
    use slint::ComponentHandle;
    use std::cell::RefCell;
    use std::rc::Rc;
    use vulu_play::Stage;

    #[test]
    fn size_labels() {
        assert_eq!(size_label(0), "0 KB");
        assert_eq!(size_label(1500), "2 KB");
        assert_eq!(size_label(12_900_000), "12.3 MB");
        assert_eq!(size_label(1_500_000_000), "1.4 GB");
    }

    #[test]
    fn play_view_texts() {
        assert_eq!(play_view(&PlayButton::Play), (0, "OYNA".into(), String::new(), -1.0));
        assert_eq!(
            play_view(&PlayButton::Busy { stage: Stage::Files, pct: Some(42) }),
            (1, String::new(), "Dosyalar denetleniyor %42".into(), 0.42)
        );
        assert_eq!(play_view(&PlayButton::Busy { stage: Stage::Java, pct: None }).2, "Java hazırlanıyor");
        assert_eq!(play_view(&PlayButton::InGame).1, "Oyunda");
        let c = vulu_core::packs::PackChanges {
            notes: vec!["yeni harita".into()],
            added: vec!["Sodium".into()],
            updated: vec![("Iris".into(), "1.0".into(), "1.1".into()), ("Lithium".into(), "2".into(), "2".into())],
            ..Default::default()
        };
        let (note, summary, rows) = changes_view(&c);
        assert_eq!((note.as_str(), summary.as_str()), ("yeni harita", "1 yeni · 2 güncellendi"));
        assert_eq!(rows.iter().map(|r| (r.kind, r.detail.as_str())).collect::<Vec<_>>(), [(0, ""), (1, "1.0 → 1.1"), (1, "")]);
        assert_eq!(changes_view(&Default::default()).1, t(Msg::ChangeFilesOnly));
        assert_eq!(boot_view(12, None), ("Oyun açılıyor · 12 sn".into(), -1.0));
        assert_eq!(boot_view(10, Some(40)), ("Oyun açılıyor · 10 sn / genelde 40 sn".into(), 0.25));
        assert_eq!(boot_view(90, Some(40)).1, 0.95, "tahmini aşınca dolmuş görünmez");
        let e = play_view(&PlayButton::Error("Java indirilemedi".into()));
        assert_eq!((e.0, e.1.as_str(), e.2.as_str()), (3, "Tekrar dene", "Java indirilemedi"));
        assert_eq!(play_view(&PlayButton::OfflineBlocked).0, 4);
        assert!(play_view(&PlayButton::OfflineBlocked).2.contains("Minecraft sahipliği"));
    }

    #[test]
    fn search_marks_installed_content() {
        let row = |id| crate::state::CfRow { id, name: "Mod".into(), ..Default::default() };
        let mut c = CfState::default();
        c.rows = vec![row(7), row(8)];
        let present = [crate::state::ContentRow { project_id: 7, ..Default::default() }, crate::state::ContentRow::default()];
        let marks = |v: CfView| v.rows.iter().map(|r| r.installed).collect::<Vec<_>>();
        assert_eq!(marks(cf_view_for(&c, true, &present)), [true, false]);
        assert_eq!(marks(cf_view_for(&c, true, &[])), [false, false], "modpack aramasında işaret yok");
    }

    /// Etikete göre denetim (aynı etiketi taşıyan düz metinler atlanır).
    fn el(ui: &MainWindow, label: &str) -> ElementHandle {
        ElementHandle::find_by_accessible_label(ui, label)
            .find(|e| e.type_name().as_deref() != Some("Text"))
            .unwrap_or_else(|| panic!("öğe yok: {label}"))
    }

    fn window() -> MainWindow {
        i_slint_backend_testing::init_no_event_loop();
        let ui = MainWindow::new().unwrap();
        slint::select_bundled_translation("").unwrap(); // etiketler Türkçe; sistem dili İngilizce olabilir
        // aranabilir öğe ağacı pencere gösterilince kurulur
        ui.show().unwrap();
        ui
    }

    fn show_packs(ui: &MainWindow, names: &[&str]) {
        let mut h = Home::default();
        let view = |n: &&str| crate::state::InstanceView { folder: (*n).into(), name: (*n).into(), ..Default::default() };
        h.apply(crate::state::Update::Instances(names.iter().map(view).collect()));
        set_packs(ui, h.instances.iter().map(instance_row).collect(), &h.pack_layout());
        wire_packs(ui);
    }

    #[test]
    fn login_button_sends_credentials() {
        let ui = window();
        ui.set_screen(1);
        let got = Rc::new(RefCell::new(None));
        let g = got.clone();
        ui.on_login(move |u, p| *g.borrow_mut() = Some((u.to_string(), p.to_string())));
        el(&ui, "Kullanıcı adı").set_accessible_value("ali");
        el(&ui, "Şifre").set_accessible_value("gizli1");
        el(&ui, "Giriş").invoke_accessible_default_action();
        assert_eq!(*got.borrow(), Some(("ali".into(), "gizli1".into())));
    }

    #[test]
    fn language_switches_without_restart() {
        let ui = window();
        ui.set_screen(1);
        assert!(ElementHandle::find_by_accessible_label(&ui, "Sign in").next().is_none());
        slint::select_bundled_translation("en").unwrap();
        el(&ui, "Sign in");
        el(&ui, "Username");
        slint::select_bundled_translation("").unwrap();
        el(&ui, "Giriş");
    }

    /// Hata raporu sorusu: düğmeler seçimi bildirir, ayarlardaki anahtar aynı izni değiştirir.
    #[test]
    fn report_question_sends_the_choice() {
        let ui = window();
        ui.set_ask_reports(true);
        let got = Rc::new(RefCell::new(Vec::new()));
        let g = got.clone();
        ui.on_set_reports(move |v| g.borrow_mut().push(v));
        el(&ui, "Hayır").invoke_accessible_default_action();
        el(&ui, "Evet").invoke_accessible_default_action();
        assert_eq!(*got.borrow(), [false, true]);
        ui.set_ask_reports(false);
        assert!(ElementHandle::find_by_accessible_label(&ui, "Hayır").next().is_none());
    }

    /// Sohbet açıkken yazı alanı kartın dibinde durur (mesaj alanı boş yüksekliği alır).
    #[test]
    fn dm_input_sits_at_the_bottom_of_the_card() {
        let ui = window();
        ui.set_screen(2);
        ui.set_modal(13);
        let rows: Vec<crate::DmRow> = (0..3).map(|i| crate::DmRow { mine: i % 2 == 0, text: format!("mesaj {i}").into(), time: "20:41".into(), read: true }).collect();
        ui.set_dm(crate::DmView { open: true, peer: "ali".into(), can_send: true, rows: slint::ModelRc::from(std::rc::Rc::new(slint::VecModel::from(rows))), ..Default::default() });
        let field = el(&ui, "Mesaj yaz…");
        let (y, h) = (field.absolute_position().y, field.size().height);
        // kart 470 px, pencerede ortalı: alt kenarı ~505; alan altta (iç boşluk 20 px)
        assert!(y + h > 470.0, "yazı alanı yukarıda kaldı: y={y}");
    }

    /// İlk açılıştaki tema sorusu: karta tıklanınca o tema istenir.
    #[test]
    fn theme_question_cards_choose_on_click() {
        use slint::platform::{PointerEventButton, WindowEvent};
        let ui = window();
        ui.set_ask_theme(true);
        let got = Rc::new(RefCell::new(Vec::new()));
        let g = got.clone();
        ui.on_set_quantum(move |q| g.borrow_mut().push(q));
        for name in ["Normal", "Performans"] {
            let (p, s) = (el(&ui, name).absolute_position(), el(&ui, name).size());
            let position = slint::LogicalPosition::new(p.x + s.width / 2.0, p.y + s.height / 2.0);
            ui.window().dispatch_event(WindowEvent::PointerMoved { position });
            ui.window().dispatch_event(WindowEvent::PointerPressed { position, button: PointerEventButton::Left });
            ui.window().dispatch_event(WindowEvent::PointerReleased { position, button: PointerEventButton::Left });
        }
        assert_eq!(*got.borrow(), [true, false]);
    }

    /// İlk basış da işler: klavye odağı için üstte duran katmanlar (ana pencere, kaydırıcı) tıklamayı yutmamalı.
    #[test]
    fn volume_slider_reacts_to_the_first_press() {
        use slint::platform::{PointerEventButton, WindowEvent};
        let ui = window();
        ui.set_screen(2);
        ui.set_entered(true);
        ui.set_radio_level(80.0);
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(1000));
        let got = Rc::new(RefCell::new(Vec::new()));
        let g = got.clone();
        ui.on_radio_volume(move |v| g.borrow_mut().push(v));
        let s = el(&ui, "Ses düzeyi");
        let (p, size) = (s.absolute_position(), s.size());
        let at = |x: f32| slint::LogicalPosition::new(p.x + size.width * x, p.y + size.height / 2.0);
        ui.window().dispatch_event(WindowEvent::PointerPressed { position: at(0.25), button: PointerEventButton::Left });
        ui.window().dispatch_event(WindowEvent::PointerMoved { position: at(0.5) });
        ui.window().dispatch_event(WindowEvent::PointerReleased { position: at(0.5), button: PointerEventButton::Left });
        let got = got.borrow();
        assert!(got.len() >= 2 && (got[0] - 25.0).abs() < 1.0 && (got[got.len() - 1] - 50.0).abs() < 1.0, "{got:?}");
    }

    #[test]
    fn install_strip_shows_progress_and_cancels() {
        let ui = window();
        let mut h = crate::state::Home::default();
        h.screen = Screen::Home;
        h.install = Some(crate::state::Job { title: "vulu Resmî".into(), text: "Modlar indiriliyor · 3/10".into(), pct: Some(30), ..Default::default() });
        render(&ui, &h);
        assert_eq!(el(&ui, "vulu Resmî").accessible_description().unwrap(), "Modlar indiriliyor · 3/10");
        let n = Rc::new(RefCell::new(0));
        let n2 = n.clone();
        ui.on_cancel_install(move || *n2.borrow_mut() += 1);
        el(&ui, "Kurulumu iptal et").invoke_accessible_default_action();
        assert_eq!(*n.borrow(), 1);
        // aynı anda başka pakete mod iniyor: ikisi de görünür, ayrı ayrı iptal edilir
        h.job = Some(crate::state::Job { title: "i".into(), text: "Sodium".into(), pct: Some(5), ..Default::default() });
        render(&ui, &h);
        assert_eq!(el(&ui, "i").accessible_description().unwrap(), "Sodium");
        let c = Rc::new(RefCell::new(0));
        let c2 = c.clone();
        ui.on_cancel_job(move || *c2.borrow_mut() += 1);
        el(&ui, "İşi iptal et").invoke_accessible_default_action();
        assert_eq!((*n.borrow(), *c.borrow()), (1, 1));
        h.job = None;
        h.install = None;
        h.install_error = Some("bağlantı yok".into());
        render(&ui, &h);
        assert_eq!(el(&ui, "Kurulum tamamlanamadı").accessible_description().unwrap(), "bağlantı yok");
    }

    #[test]
    fn escape_closes_modal() {
        let ui = window();
        ui.set_screen(2);
        ui.invoke_open_modal(3);
        assert_eq!(ui.get_modal(), 3);
        ui.window().dispatch_event(slint::platform::WindowEvent::KeyPressed { text: slint::platform::Key::Escape.into() });
        assert_eq!(ui.get_modal(), 0);
    }

    #[test]
    fn play_disabled_while_busy() {
        let ui = window();
        ui.set_screen(2);
        show_packs(&ui, &["vulu resmi"]);
        let clicks = Rc::new(RefCell::new(0));
        let c = clicks.clone();
        ui.on_play(move || *c.borrow_mut() += 1);
        let btn = || el(&ui, "Oyna");
        btn().invoke_accessible_default_action();
        assert_eq!(*clicks.borrow(), 1);
        ui.set_play_kind(1);
        btn().invoke_accessible_default_action();
        ui.set_play_kind(2);
        btn().invoke_accessible_default_action();
        assert_eq!(*clicks.borrow(), 1);
    }

    #[test]
    fn curseforge_card_opens_search_and_rows_open_details() {
        let ui = window();
        ui.set_screen(2);
        ui.invoke_open_modal(1);
        let opened = Rc::new(RefCell::new(Vec::<String>::new()));
        let (o1, o2, o3) = (opened.clone(), opened.clone(), opened.clone());
        ui.on_cf_open(move || o1.borrow_mut().push("open".into()));
        ui.on_cf_details(move |i| o2.borrow_mut().push(format!("details {i}")));
        ui.on_cf_search(move |q, m| o3.borrow_mut().push(format!("search {q}|{m}")));
        el(&ui, "CurseForge").invoke_accessible_default_action();
        let view = CfView {
            rows: slint::ModelRc::new(slint::VecModel::from(vec![CfRow { name: "Büyük Paket".into(), meta: "ali".into(), ..Default::default() }])),
            status: "1 sonuç".into(),
            ..Default::default()
        };
        ui.set_cf(view);
        el(&ui, "Büyük Paket").invoke_accessible_default_action();
        el(&ui, "Ara").invoke_accessible_default_action();
        assert_eq!(*opened.borrow(), ["open", "details 0", "search |"]);
    }

    #[test]
    fn packs_are_reordered_by_dragging_and_selected_by_clicking() {
        use slint::platform::{PointerEventButton, WindowEvent};
        let ui = window();
        ui.set_screen(2);
        show_packs(&ui, &["a", "b", "c"]);
        let got = Rc::new(RefCell::new(Vec::<String>::new()));
        let (g1, g2) = (got.clone(), got.clone());
        ui.on_select(move |i| g1.borrow_mut().push(format!("select {i}")));
        ui.on_reorder(move |a, b| g2.borrow_mut().push(format!("{a} -> {b:.1}")));
        let first = el(&ui, "a").absolute_position();
        let at = |row: f32| slint::LogicalPosition::new(first.x + 40.0, first.y + 26.0 + row * 54.0);
        let drag = |steps: &[f32]| {
            ui.window().dispatch_event(WindowEvent::PointerMoved { position: at(steps[0]) });
            ui.window().dispatch_event(WindowEvent::PointerPressed { position: at(steps[0]), button: PointerEventButton::Left });
            steps[1..].iter().for_each(|s| ui.window().dispatch_event(WindowEvent::PointerMoved { position: at(*s) }));
            ui.window().dispatch_event(WindowEvent::PointerReleased { position: at(steps[steps.len() - 1]), button: PointerEventButton::Left });
        };
        drag(&[1.0]);
        drag(&[1.0, 1.05]);
        drag(&[0.0, 0.7, 1.4, 1.9]);
        drag(&[2.0, 1.0, -3.0]);
        drag(&[0.0, 9.0]);
        assert_eq!(*got.borrow(), ["select 1", "select 1", "0 -> 102.6", "2 -> 0.0", "0 -> 108.0"]);
    }

    #[test]
    fn group_menu_takes_a_new_name_and_headers_toggle() {
        use slint::platform::{PointerEventButton as B, WindowEvent as E};
        let ui = window();
        ui.set_screen(2);
        ui.set_entered(true);
        show_packs(&ui, &["a", "b"]);
        let got = Rc::new(RefCell::new(Vec::<String>::new()));
        let (g1, g2, g3, w) = (got.clone(), got.clone(), got.clone(), ui.as_weak());
        ui.on_pack_menu_action(move |k| g1.borrow_mut().push(format!("{k} {}", w.unwrap().get_group_name())));
        ui.on_group_toggle(move |g| g2.borrow_mut().push(format!("aç {g}")));
        let w = ui.as_weak();
        ui.on_group_action(move |g, k| g3.borrow_mut().push(format!("grup {g} {k} {}", w.unwrap().get_group_name())));
        ui.window().dispatch_event(E::WindowActiveChanged(true));
        let first = el(&ui, "a").absolute_position();
        let at = slint::LogicalPosition::new(first.x + 40.0, first.y + 80.0);
        let click = |position, button| {
            ui.window().dispatch_event(E::PointerMoved { position });
            ui.window().dispatch_event(E::PointerPressed { position, button });
            ui.window().dispatch_event(E::PointerReleased { position, button });
            i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(50));
        };
        let menu = |y: f32| slint::LogicalPosition::new(at.x + 60.0, at.y + 35.0 + y);
        let write = |t: &str| t.chars().for_each(|c| ui.window().dispatch_event(E::KeyPressed { text: c.into() }));
        click(at, B::Right);
        click(menu(32.0 * 3.0 + 16.0), B::Left); // Gruba taşı
        click(menu(92.0 + 18.0), B::Left); // ad alanı
        write("Ev");
        click(menu(92.0 + 36.0 + 16.0), B::Left);
        assert_eq!(*got.borrow(), ["4 Ev"]);
        got.borrow_mut().clear();
        let heads = vec![PackHead { name: "Sunucu".into(), count: 1, closed: false, y: 54.0, group: 2 }];
        ui.set_pack_heads(slint::ModelRc::new(slint::VecModel::from(heads)));
        click(at, B::Left);
        click(at, B::Right);
        click(menu(18.0), B::Left);
        // tıklanan yer yazı tipine göre kelimenin ortasına düşebilir
        ui.window().dispatch_event(E::KeyPressed { text: slint::platform::Key::End.into() });
        write("lar\n");
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(50));
        assert_eq!(*got.borrow(), ["aç 2", "grup 2 0 Sunucular"]);
    }

    #[test]
    fn ctrl_f_searches_packs_and_escape_leaves_the_search() {
        use slint::platform::{Key, WindowEvent as E};
        let ui = window();
        ui.set_screen(2);
        ui.set_entered(true);
        show_packs(&ui, &["a", "b"]);
        let got = Rc::new(RefCell::new(Vec::<String>::new()));
        let (g1, g2, g3, w) = (got.clone(), got.clone(), got.clone(), ui.as_weak());
        ui.on_boxes_search(move || g1.borrow_mut().push("kutu".into()));
        ui.on_pack_filter_edited(move |q| g2.borrow_mut().push(format!("ara {q}")));
        ui.on_pack_filter_done(move |ok| {
            w.unwrap().set_pack_filter("".into());
            g3.borrow_mut().push(format!("bitti {ok}"));
        });
        ui.window().dispatch_event(E::WindowActiveChanged(true));
        ui.invoke_find();
        ui.set_pack_search(true);
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(50));
        ui.invoke_find();
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(50));
        for k in ["x".into(), Key::Escape.into(), "y".into()] {
            ui.window().dispatch_event(E::KeyPressed { text: k });
        }
        assert_eq!(*got.borrow(), ["kutu", "ara x", "bitti false"], "Esc'ten sonra yazılan aramaya gitmez");
    }

    #[test]
    fn right_click_opens_the_pack_menu_and_delete_asks_first() {
        use slint::platform::{Key, PointerEventButton as B, WindowEvent as E};
        let ui = window();
        ui.set_screen(2);
        show_packs(&ui, &["a", "b"]);
        let got = Rc::new(RefCell::new(Vec::<String>::new()));
        let (g1, g2, g3) = (got.clone(), got.clone(), got.clone());
        ui.on_select(move |i| g1.borrow_mut().push(format!("select {i}")));
        ui.on_pack_menu(move |i| g2.borrow_mut().push(format!("menu {i}")));
        ui.on_pack_menu_action(move |k| g3.borrow_mut().push(format!("action {k}")));
        let first = el(&ui, "a").absolute_position();
        let second = slint::LogicalPosition::new(first.x + 40.0, first.y + 80.0);
        let click = |position, button| {
            ui.window().dispatch_event(E::PointerMoved { position });
            ui.window().dispatch_event(E::PointerPressed { position, button });
            ui.window().dispatch_event(E::PointerReleased { position, button });
            i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(50));
        };
        // satırlar menünün içinde: başlık 30 + 5, her satır 32
        let row = |n: f32| slint::LogicalPosition::new(second.x + 60.0, second.y + 35.0 + 32.0 * n + 16.0);
        click(second, B::Right);
        click(row(1.0), B::Left);
        assert_eq!(*got.borrow(), ["menu 1", "action 1"]);
        got.borrow_mut().clear();
        // Sil'e çift tıklama silmez: ikinci tıklama Vazgeç'e gelir
        click(second, B::Right);
        click(row(4.0), B::Left);
        click(row(4.0), B::Left);
        assert_eq!(*got.borrow(), ["menu 1"]);
        click(second, B::Right);
        click(row(4.0), B::Left);
        click(row(3.0), B::Left);
        assert_eq!(*got.borrow(), ["menu 1", "menu 1", "action 3"]);
        got.borrow_mut().clear();
        // Esc kapatır: ardından tıklama yine listeye gider
        click(second, B::Right);
        ui.window().dispatch_event(E::KeyPressed { text: Key::Escape.into() });
        click(second, B::Left);
        assert_eq!(*got.borrow(), ["menu 1", "select 1"]);
    }

    #[test]
    fn servers_layer_selects_and_joins() {
        use crate::{ServerRow, ServersView};
        let ui = window();
        ui.set_screen(2);
        let got = Rc::new(RefCell::new(Vec::<String>::new()));
        let (g1, g2, g3) = (got.clone(), got.clone(), got.clone());
        ui.on_modal_changed(move |m| g1.borrow_mut().push(format!("modal {m}")));
        ui.on_select_server(move |i| g2.borrow_mut().push(format!("select {i}")));
        ui.on_join_server(move |i| g3.borrow_mut().push(format!("join {i}")));
        el(&ui, "Sunucular").invoke_accessible_default_action();
        let rows = vec![
            ServerRow { name: "vulu SMP".into(), status: "3/20 · 40 ms".into(), online: true, chat: true, ..Default::default() },
            ServerRow { name: "Yaratıcı".into(), status: "Kapalı".into(), online: false, chat: false, ..Default::default() },
        ];
        ui.set_servers(ServersView { rows: slint::ModelRc::new(slint::VecModel::from(rows)), can_join: true, ..Default::default() });
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(500));
        el(&ui, "Yaratıcı").invoke_accessible_default_action();
        el(&ui, "Katıl").invoke_accessible_default_action();
        assert_eq!(*got.borrow(), ["modal 14", "select 1", "join 0"]);
    }

    #[test]
    fn keyboard_reaches_packs_play_search_and_buttons() {
        use slint::platform::{Key, WindowEvent as E};
        let ui = window();
        let w = ui.as_weak();
        ui.global::<crate::Keyboard>().on_fallback(move |k, r| w.unwrap().invoke_key_fallback(k, r));
        ui.window().set_size(slint::LogicalSize::new(1040.0, 640.0));
        show_packs(&ui, &["a", "b"]);
        ui.set_entered(true);
        ui.set_screen(2);
        let got = Rc::new(RefCell::new(Vec::<String>::new()));
        let (g1, g2, g3, w) = (got.clone(), got.clone(), got.clone(), ui.as_weak());
        ui.on_select(move |i| {
            w.unwrap().set_selected(i);
            g1.borrow_mut().push(format!("seç {i}"));
        });
        ui.on_play(move || g2.borrow_mut().push("oyna".into()));
        ui.on_modal_changed(move |m| g3.borrow_mut().push(format!("katman {m}")));
        let wait = || i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(600));
        let press = |k: slint::SharedString| {
            ui.window().dispatch_event(E::KeyPressed { text: k.clone() });
            ui.window().dispatch_event(E::KeyReleased { text: k });
            wait();
        };
        let took = || std::mem::take(&mut *got.borrow_mut());
        ui.window().dispatch_event(E::WindowActiveChanged(true));
        ui.invoke_focus_keys();
        wait();
        let w = ui.as_weak();
        ui.on_step_pack(move |by| w.unwrap().invoke_select(w.unwrap().get_selected() + by));
        press(Key::DownArrow.into());
        assert_eq!(took(), ["seç 1"]);
        press(Key::Return.into());
        assert_eq!(took(), ["oyna"]);
        ui.set_play_kind(2);
        press(Key::Return.into());
        assert!(took().is_empty(), "oyun açıkken Enter bir şey yapmaz");
        // Tab ilk düğmeye gelir, Enter ona basar; oklar paket seçmeyi sürdürür
        press(Key::Tab.into());
        press(Key::UpArrow.into());
        press(Key::Return.into());
        assert_eq!(took(), ["seç 0", "katman 1"], "sıradaki ilk düğme: Paket ekle");
        // katman açıkken alttaki ana ekran gezilmez, oklar paket seçmez, Esc kapatır
        press(Key::DownArrow.into());
        for _ in 0..40 {
            press(Key::Tab.into());
        }
        assert!(took().is_empty());
        press(Key::Escape.into());
        assert_eq!(took(), ["katman 0"]);
        // Ctrl+F açık sayfanın arama alanına gelir
        ui.invoke_open_modal(11);
        ui.set_content(ContentView { can_change: true, ..Default::default() });
        let typed = Rc::new(RefCell::new(String::new()));
        let t = typed.clone();
        ui.on_content_search(move |q| *t.borrow_mut() = q.into());
        wait();
        ui.invoke_find();
        wait();
        press("s".into());
        assert_eq!(*typed.borrow(), "s");
    }

    #[test]
    fn content_layer_buttons_follow_the_view() {
        let ui = window();
        ui.set_screen(2);
        ui.invoke_open_modal(11);
        let row = |locked| ContentRowView { title: "Sodium".into(), enabled: false, locked, confirm: false, can_rollback: false, ..Default::default() };
        let view = |editable, locked| ContentView {
            rows: slint::ModelRc::new(slint::VecModel::from(vec![row(locked)])),
            editable,
            can_change: true,
            cf_enabled: true,
            ..Default::default()
        };
        let none = |label: &str| ElementHandle::find_by_accessible_label(&ui, label).next().is_none();
        let no_switch = || ElementHandle::find_by_accessible_label(&ui, "Sodium").all(|e| e.type_name().as_deref() == Some("Text"));
        ui.set_content(view(true, false));
        let toggled = Rc::new(RefCell::new(Vec::<String>::new()));
        let (t1, t2) = (toggled.clone(), toggled.clone());
        ui.on_content_toggle(move |i| t1.borrow_mut().push(format!("toggle {i}")));
        ui.on_content_remove(move |i| t2.borrow_mut().push(format!("remove {i}")));
        el(&ui, "Sodium").invoke_accessible_default_action();
        el(&ui, "Sil").invoke_accessible_default_action();
        assert_eq!(*toggled.borrow(), ["toggle 0", "remove 0"]);
        el(&ui, "CurseForge'dan ekle");
        // kilitli öğe ve paket instance'ı: düğme yok
        ui.set_content(view(true, true));
        assert!(no_switch() && none("Sil"));
        ui.set_content(view(false, false));
        assert!(no_switch() && none("Sil") && none("CurseForge'dan ekle") && none("Bilgisayardan ekle"));
        // çoklu seçimin "Kapat"ı pencereninkiyle karışmaz
        ui.set_content(ContentView { picking: true, ..view(true, false) });
        slint::select_bundled_translation("en").unwrap();
        el(&ui, "Turn off");
        el(&ui, "Turn on");
    }

    #[test]
    fn home_boxes_edit_drag_and_choose() {
        use crate::boxes::{Data, Kind, ModLine};
        use slint::platform::{PointerEventButton as B, WindowEvent as E};
        let ui = window();
        ui.set_screen(2);
        ui.set_entered(true);
        ui.window().set_size(slint::LogicalSize::new(1040.0, 640.0));
        let mut home = Home { instances: vec![crate::state::InstanceView { folder: "p".into(), name: "Paket".into(), ..Default::default() }], ..Default::default() };
        home.screen = crate::state::Screen::Home;
        home.boxes.data = Data {
            folder: "p".into(),
            setup: vec![("Minecraft".into(), "1.21.1".into())],
            mods: (0..300).map(|i| ModLine { name: format!("Mod {i:03}"), version: "2.0".into(), on: true }).collect(),
            ..Default::default()
        };
        let h = Rc::new(RefCell::new(home));
        render(&ui, &h.borrow());
        let find = |l: &str| ElementHandle::find_by_accessible_label(&ui, l).next();
        assert!(find("Minecraft: 1.21.1").is_some());
        assert!(find("Mod 000").is_some() && find("Mod 299").is_none(), "yalnız görünen satırlar kurulur");
        assert_eq!(ui.get_boxes_room(), 640.0 - 58.0 - 50.0 - 14.0);

        let (w, h2) = (ui.as_weak(), h.clone());
        ui.on_boxes_edit(move |on| {
            h2.borrow_mut().on_boxes_edit(on);
            render(&w.unwrap(), &h2.borrow());
        });
        el(&ui, "Ana ekranı düzenle").invoke_accessible_default_action();
        assert!(find("Kaldır: Teknik").is_some());

        // Teknik kutusunu Modlar'ın altına sürükle
        let place = |f: fn(&mut Home, f32, f32)| {
            let (w, h) = (ui.as_weak(), h.clone());
            move |y: f32| {
                let ui = w.unwrap();
                let room = ui.get_boxes_room();
                f(&mut h.borrow_mut(), y, room);
                sync_boxes(&ui, &h.borrow(), room);
            }
        };
        ui.on_box_grab(place(|h, y, r| h.on_box_grab(y, r)));
        ui.on_box_drag(place(|h, y, r| h.on_box_drag(y, r)));
        let (w, h2) = (ui.as_weak(), h.clone());
        ui.on_box_drop(move || {
            h2.borrow_mut().on_box_drop();
            render(&w.unwrap(), &h2.borrow());
        });
        let at = |y: f32| slint::LogicalPosition::new(860.0, y);
        ui.window().dispatch_event(E::PointerMoved { position: at(70.0) });
        ui.window().dispatch_event(E::PointerPressed { position: at(70.0), button: B::Left });
        ui.window().dispatch_event(E::PointerMoved { position: at(300.0) });
        assert_eq!(h.borrow().boxes.drag.map(|d| d.kind), Some(Kind::Tech));
        ui.window().dispatch_event(E::PointerMoved { position: at(520.0) });
        ui.window().dispatch_event(E::PointerReleased { position: at(520.0), button: B::Left });
        assert_eq!(h.borrow().boxes.kinds, [Kind::Mods, Kind::Tech]);
        assert!(h.borrow().boxes.drag.is_none());

        // seçim listesi
        h.borrow_mut().boxes.pick = true;
        render(&ui, &h.borrow());
        let (w, h2) = (ui.as_weak(), h.clone());
        ui.on_box_toggle(move |i| {
            h2.borrow_mut().on_box_toggle(i as usize);
            render(&w.unwrap(), &h2.borrow());
        });
        let row = el(&ui, "Dünyalar");
        assert_eq!(row.accessible_checked(), Some(false));
        row.invoke_accessible_default_action();
        assert_eq!(el(&ui, "Dünyalar").accessible_checked(), Some(true));
        assert_eq!(h.borrow().boxes.kinds, [Kind::Mods, Kind::Tech, Kind::Worlds]);
    }
}
