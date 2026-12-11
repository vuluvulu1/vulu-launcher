//! `Home` durumunu Slint penceresine yazar; düğme metinleri burada.

use std::cell::Cell;
use std::rc::Rc;

use slint::{ModelRc, VecModel};
use vulu_play::Stage;

use crate::messages::{Msg, t};
use crate::state::{Home, Modal, PlayButton, Screen};
use crate::{BackupRow, InstanceRow, MainWindow, ManualRow, PackRow, WorldRow};
use vulu_core::backups::Kind;

/// Oyna düğmesi: (tür, düğme metni, altındaki durum metni, ilerleme 0–1 ya da -1 belirsiz).
pub fn play_view(p: &PlayButton) -> (i32, String, String, f32) {
    match p {
        PlayButton::Play => (0, t(Msg::Play).into(), String::new(), -1.0),
        PlayButton::Busy { stage, pct } => {
            let base = t(match stage {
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

/// Güncelleme şeridi: (tür, metin, ilerleme 0–1).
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

fn size_text(n: u32) -> slint::SharedString {
    if n == 0 { "".into() } else { n.to_string().into() }
}

/// Durumu pencereye yazar.
pub fn render(ui: &MainWindow, h: &Home) {
    ui.set_screen(match h.screen {
        Screen::Connecting => 0,
        Screen::Login => 1,
        Screen::Home => 2,
    });
    ui.set_login_error(h.login_error.clone().unwrap_or_default().into());
    ui.set_account(h.account.clone().unwrap_or_default().into());
    ui.set_online(h.online);
    let rows: Vec<InstanceRow> = h
        .instances
        .iter()
        .map(|i| InstanceRow { name: i.name.clone().into(), meta: i.meta_line.clone().into(), update: i.update_available })
        .collect();
    ui.set_instances(ModelRc::from(Rc::new(VecModel::from(rows))));
    ui.set_selected(h.selected as i32);
    let packs: Vec<PackRow> = h
        .packs
        .iter()
        .map(|p| PackRow { id: p.id.clone().into(), name: p.name.clone().into(), meta: p.meta.clone().into(), installed: p.installed })
        .collect();
    ui.set_packs(ModelRc::from(Rc::new(VecModel::from(packs))));
    ui.set_job_active(h.job.is_some());
    ui.set_job_pack(h.job.as_ref().map(|j| j.pack.clone()).unwrap_or_default().into());
    ui.set_job_text(h.job.as_ref().map(|j| j.text.clone()).unwrap_or_default().into());
    ui.set_job_error(h.job_error.clone().unwrap_or_default().into());
    let cur = h.current();
    ui.set_inst_update(cur.is_some_and(|c| c.update_available) && h.online);
    ui.set_inst_ram(cur.map_or(0, |c| c.ram_gb as i32));
    let manual: Vec<ManualRow> = cur
        .map(|c| {
            c.pending_manual
                .iter()
                .map(|m| ManualRow { title: m.title.clone().into(), url: m.url.clone().into(), file: m.file.clone().into() })
                .collect()
        })
        .unwrap_or_default();
    ui.set_manual(ModelRc::from(Rc::new(VecModel::from(manual))));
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
    let bk_job = h.job.as_ref().filter(|j| j.backup);
    ui.set_bk_busy(bk_job.is_some());
    ui.set_bk_job_text(bk_job.map(|j| j.text.clone()).unwrap_or_default().into());
    ui.set_bk_confirm_kind(h.backup_confirm.as_ref().map_or(0, |c| if c.restore { 1 } else { 2 }));
    ui.set_bk_confirm_file(h.backup_confirm.as_ref().map(|c| c.file.clone()).unwrap_or_default().into());
    let (bk_ok, bk_msg) = h.backup_msg.clone().unwrap_or_default();
    ui.set_bk_msg(bk_msg.into());
    ui.set_bk_msg_ok(bk_ok);
    let f = &h.settings;
    ui.set_s_ram(f.ram_gb as i32);
    ui.set_s_java_custom(f.java_custom);
    ui.set_s_java_path(f.java_path.clone().into());
    ui.set_s_width(size_text(f.width));
    ui.set_s_height(size_text(f.height));
    ui.set_s_fullscreen(f.fullscreen);
    ui.set_s_language(f.language.clone().into());
    ui.set_s_tray(f.tray);
    ui.set_s_beta(f.beta);
    let (bk, bt, bp) = banner_view(h);
    ui.set_banner_kind(bk);
    ui.set_banner_text(bt.into());
    ui.set_banner_progress(bp);
    ui.set_banner_notes(h.update.as_ref().map(|u| u.notes.clone()).unwrap_or_default().into());
    ui.set_banner_notes_open(h.update.as_ref().is_some_and(|u| u.notes_open));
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
        if h.modal == Modal::Console && console != h.console.rev() {
            console = h.console.rev();
            ui.set_console_text(h.console.text().into());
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
    let (kind, text, status, progress) = play_view(&h.play);
    ui.set_play_kind(kind);
    ui.set_play_text(text.into());
    ui.set_play_status(status.into());
    ui.set_play_progress(progress);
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
        let e = play_view(&PlayButton::Error("Java indirilemedi".into()));
        assert_eq!((e.0, e.1.as_str(), e.2.as_str()), (3, "Tekrar dene", "Java indirilemedi"));
        assert_eq!(play_view(&PlayButton::OfflineBlocked).0, 4);
        assert!(play_view(&PlayButton::OfflineBlocked).2.contains("Minecraft sahipliği"));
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
        // aranabilir öğe ağacı pencere gösterilince kurulur
        ui.show().unwrap();
        ui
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
        ui.set_instances(slint::ModelRc::new(slint::VecModel::from(vec![InstanceRow {
            name: "vulu resmi".into(),
            meta: "26.3".into(),
            update: false,
        }])));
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
}
