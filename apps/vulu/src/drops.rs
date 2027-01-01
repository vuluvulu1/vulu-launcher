//! Pencereye bırakılan dosyalar: jar açık pakete, modpack kuruluma, png (Hesap penceresinde) skin'e gider.

use std::cell::RefCell;
use std::path::PathBuf;

use slint::ComponentHandle;
use vulu_core::content::Kind;

use crate::MainWindow;
use crate::controller::Cmd;
use crate::messages::{Msg, t};
use crate::state::{Home, Modal, Screen};

thread_local! {
    /// Windows dosyaları tek tek bildirir: üstte gezenler ve bırakılanlar burada birikir.
    static OVER: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
    static DROPPED: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
}

#[derive(Debug, PartialEq, Eq)]
enum Plan {
    Modpack(PathBuf),
    Content(Kind, Vec<PathBuf>),
    Skin(PathBuf),
    /// Hesap penceresi açılır; skin ancak oraya bırakılınca değişir (yanlışlıkla bırakılan resim skin'i ezmesin).
    OpenAccount,
    Refused(Msg),
}

fn ext(p: &std::path::Path) -> String {
    p.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default()
}

impl Home {
    fn drop_plan(&self, paths: &[PathBuf]) -> Option<Plan> {
        let first = paths.first().filter(|_| self.screen == Screen::Home)?;
        let kind = ext(first);
        let here = self.modal == Modal::Content;
        let plan = match kind.as_str() {
            "jar" => self.drop_content(Kind::Mod, paths),
            "zip" if here && self.content.tab == 1 => self.drop_content(Kind::ResourcePack, paths),
            "zip" if here && self.content.tab == 2 => self.drop_content(Kind::Shader, paths),
            "zip" if here => Plan::Refused(Msg::DropZipTab),
            "zip" | "cfg" if !self.can_install() => Plan::Refused(Msg::BackupBusy),
            "zip" | "cfg" => Plan::Modpack(first.clone()),
            "png" if self.modal != Modal::Account => Plan::OpenAccount,
            "png" if self.account_busy => Plan::Refused(Msg::BackupBusy),
            "png" => Plan::Skin(first.clone()),
            _ => Plan::Refused(Msg::DropUnknown),
        };
        Some(plan)
    }

    fn drop_content(&self, kind: Kind, paths: &[PathBuf]) -> Plan {
        if self.current().is_none() {
            return Plan::Refused(Msg::DropNoPack);
        }
        if !self.content_editable() {
            return Plan::Refused(Msg::DropSharedPack);
        }
        if self.game_active() {
            return Plan::Refused(Msg::ContentGameRunning);
        }
        if !self.content_can_change() {
            return Plan::Refused(Msg::BackupBusy);
        }
        let same = ext(&paths[0]);
        Plan::Content(kind, paths.iter().filter(|p| ext(p) == same).cloned().collect())
    }

    /// Dosya pencerenin üstündeyken yazılan söz (boş: bir şey gösterilmez).
    pub fn drop_text(&self, paths: &[PathBuf]) -> String {
        match self.drop_plan(paths) {
            None => String::new(),
            Some(Plan::Modpack(_)) => t(Msg::DropModpack).into(),
            Some(Plan::Content(..)) => t(Msg::DropContent).replace("{}", self.current().map_or("", |c| &c.name)),
            Some(Plan::Skin(_)) => t(Msg::DropSkin).into(),
            Some(Plan::OpenAccount) => t(Msg::DropSkinHere).into(),
            Some(Plan::Refused(m)) => t(m).into(),
        }
    }

    /// Bırakılan dosyanın gideceği sayfayı açar.
    pub fn on_drop_open(&mut self, paths: &[PathBuf]) -> Option<Cmd> {
        match self.drop_plan(paths)? {
            Plan::Content(kind, _) => {
                let load = if self.modal == Modal::Content { None } else { self.on_modal(Modal::Content) };
                let tab = match kind {
                    Kind::Mod => 0,
                    Kind::ResourcePack => 1,
                    Kind::Shader => 2,
                };
                if self.content.tab != tab {
                    self.on_content_tab(tab);
                }
                load
            }
            Plan::OpenAccount => {
                let load = self.on_modal(Modal::Account);
                self.account_msg = Some((true, t(Msg::DropSkinHere).into()));
                load
            }
            _ => None,
        }
    }

    pub fn on_drop(&mut self, paths: &[PathBuf]) -> Option<Cmd> {
        match self.drop_plan(paths)? {
            Plan::Modpack(p) => self.on_cf_import_zip(Some(p)),
            Plan::Content(_, list) => self.on_content_add_local(list),
            Plan::Skin(p) => {
                let slim = self.profile.as_ref().is_some_and(|p| p.slim);
                self.on_account(Cmd::PickSkin { slim, path: Some(p) })
            }
            Plan::OpenAccount => None,
            Plan::Refused(m) => {
                let text = t(m).to_string();
                match self.modal {
                    Modal::Content => self.content.msg = Some((false, text)),
                    Modal::Account => self.account_msg = Some((false, text)),
                    _ => self.notice = Some(text),
                }
                None
            }
        }
    }
}

/// Dosya pencerenin üstüne geldi.
pub fn hover(ui: &MainWindow, path: PathBuf) {
    OVER.with(|o| o.borrow_mut().push(path));
    crate::HOME.with(|h| {
        if let Ok(h) = h.try_borrow() {
            ui.set_drop_text(OVER.with(|o| h.drop_text(&o.borrow())).into());
        }
    });
}

/// Dosya bırakılmadan çekildi.
pub fn leave(ui: &MainWindow) {
    OVER.with(|o| o.borrow_mut().clear());
    ui.set_drop_text("".into());
}

/// Dosya bırakıldı: hepsi gelince `files-dropped` bir kez çağrılır.
pub fn dropped(ui: &MainWindow, path: PathBuf) {
    leave(ui);
    let first = DROPPED.with(|d| {
        d.borrow_mut().push(path);
        d.borrow().len() == 1
    });
    if first {
        let w = ui.as_weak();
        slint::Timer::single_shot(std::time::Duration::from_millis(1), move || {
            if let Some(ui) = w.upgrade() {
                ui.invoke_files_dropped();
            }
        });
    }
}

pub fn take() -> Vec<PathBuf> {
    DROPPED.with(|d| std::mem::take(&mut *d.borrow_mut()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::InstanceView;

    fn home(shared: bool) -> Home {
        let v = InstanceView { folder: "p".into(), name: "Paket".into(), shared_pack: shared, ..Default::default() };
        Home { instances: vec![v], screen: Screen::Home, ..Default::default() }
    }

    fn files(names: &[&str]) -> Vec<PathBuf> {
        names.iter().map(PathBuf::from).collect()
    }

    #[test]
    fn jars_go_to_the_open_pack_together() {
        let mut h = home(false);
        let f = files(&["a.jar", "B.JAR", "not.txt"]);
        assert!(matches!(h.on_drop_open(&f), Some(Cmd::LoadContent(p)) if p == "p"));
        assert_eq!(h.modal, Modal::Content);
        let want = Cmd::AddLocalContent { folder: "p".into(), kind: Kind::Mod, paths: files(&["a.jar", "B.JAR"]) };
        assert_eq!(h.on_drop(&f), Some(want));
        // iş sürerken ikinci bırakma kuyruğa girmez, nedeni yazılır
        assert_eq!(h.on_drop(&f), None);
        assert_eq!(h.content.msg, Some((false, t(Msg::BackupBusy).into())));
    }

    #[test]
    fn vulu_packs_refuse_mods() {
        let mut h = home(true);
        let f = files(&["a.jar"]);
        assert!(h.on_drop_open(&f).is_none() && h.on_drop(&f).is_none());
        assert_eq!((h.modal, h.notice.as_deref()), (Modal::None, Some(t(Msg::DropSharedPack))));
    }

    #[test]
    fn zip_installs_a_pack_or_joins_the_open_tab() {
        let mut h = home(false);
        let f = files(&["Dost Paketi.zip"]);
        assert!(h.on_drop_open(&f).is_none());
        assert_eq!(h.on_drop(&f), Some(Cmd::CfImportZip(Some("Dost Paketi.zip".into()))));
        assert_eq!(h.install.as_ref().unwrap().title, "Dost Paketi");
        h.on_modal(Modal::Content);
        assert!(h.on_drop(&f).is_none(), "mod sekmesine zip olmaz");
        h.on_content_tab(2);
        assert!(matches!(h.on_drop(&f), Some(Cmd::AddLocalContent { kind: Kind::Shader, .. })));
    }

    #[test]
    fn png_changes_the_skin_only_in_the_account_window() {
        let mut h = home(false);
        let f = files(&["skin.png"]);
        assert!(matches!(h.on_drop_open(&f), Some(Cmd::LoadProfile)));
        assert_eq!(h.modal, Modal::Account);
        let mut h = home(false);
        assert!(h.on_drop(&f).is_none());
        h.on_modal(Modal::Account);
        assert!(matches!(h.on_drop(&f), Some(Cmd::PickSkin { path: Some(_), .. })));
        h.screen = Screen::Login;
        assert!(h.drop_text(&f).is_empty(), "giriş ekranında bir şey olmaz");
    }
}
