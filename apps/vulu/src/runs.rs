//! Aynı anda açık oyunlar. En son başlatılan paket `Home::play`/`played`/`console`'dadır; o sırada açık olan ötekiler
//! `Home::others`'ta bekler. Hazırlık (indirme, dosya açma) aynı anda tek paket için yapılır.

use crate::messages::{Msg, t};
use crate::state::{Console, Home, Modal, PlayButton, Screen};

/// Arkasından başka paket başlatılan oyun.
#[derive(Debug, Clone)]
pub struct Run {
    pub folder: String,
    /// Kapandıysa yalnız çıktısı durur (çökmeye bakılabilsin).
    pub open: bool,
    pub console: Console,
}

impl Home {
    fn front_active(&self) -> bool {
        matches!(self.play, PlayButton::Busy { .. } | PlayButton::InGame)
    }

    /// Hazırlanan ya da açık herhangi bir oyun var.
    pub(crate) fn game_active(&self) -> bool {
        self.front_active() || self.others.iter().any(|r| r.open)
    }

    /// Açık oyun penceresi var.
    pub fn in_game(&self) -> bool {
        self.play == PlayButton::InGame || self.others.iter().any(|r| r.open)
    }

    /// Bu paketten başka açık oyun var.
    pub fn in_game_besides(&self, folder: &str) -> bool {
        (self.play == PlayButton::InGame && self.played != folder) || self.others.iter().any(|r| r.open && r.folder != folder)
    }

    /// Bu paketin oyunu açık.
    pub fn pack_open(&self, folder: &str) -> bool {
        // son başlatılan paket listeden gittiyse oyunu hangi pakete bakılıyorsa onun sayılır
        let front = || self.played == folder || !self.instances.iter().any(|v| v.folder == self.played);
        (self.play == PlayButton::InGame && front()) || self.others.iter().any(|r| r.open && r.folder == folder)
    }

    /// Bu paketin dosyalarına dokunulmaz: oyunu açık ya da bir oyun hazırlanıyor.
    pub(crate) fn pack_busy(&self, folder: &str) -> bool {
        matches!(self.play, PlayButton::Busy { .. }) || self.pack_open(folder)
    }

    /// Bu paket başlatılamaz (ekran, oyun, güncelleme ya da iş).
    pub(crate) fn locked_for(&self, folder: &str) -> bool {
        self.screen != Screen::Home || self.pack_busy(folder) || self.update_applying() || self.backup_job_active() || self.switch_job_active()
    }

    /// Bakılan paketin OYNA düğmesi.
    pub fn button(&self) -> PlayButton {
        let here = self.current().is_none_or(|c| self.pack_open(&c.folder));
        match &self.play {
            _ if here && self.in_game() => PlayButton::InGame,
            PlayButton::InGame => self.idle_button(),
            p => p.clone(),
        }
    }

    /// Bakılan paketin oyunu kapalıyken açık olanların adları.
    pub fn in_game_elsewhere(&self) -> Option<String> {
        if self.current().is_none_or(|c| self.pack_open(&c.folder)) {
            return None;
        }
        let names: Vec<&str> = self.instances.iter().filter(|v| self.pack_open(&v.folder)).map(|v| v.name.as_str()).collect();
        (!names.is_empty()).then(|| names.join(", "))
    }

    /// Açık oyunlarla bakılan pakete ayrılan toplam bellek (GB).
    pub fn ram_together(&self) -> u32 {
        let default = if self.settings.ram_gb > 0 { self.settings.ram_gb } else { 4 };
        let here = self.current().map(|c| c.folder.as_str());
        let all = self.instances.iter().filter(|v| Some(v.folder.as_str()) == here || self.pack_open(&v.folder));
        all.map(|v| if v.ram_gb > 0 { v.ram_gb } else { default }).sum()
    }

    /// Paket başlatılıyor: açık oyun arkaya geçer, çıktı yeni paketin olur.
    pub(crate) fn to_front(&mut self, folder: &str) {
        self.others.retain(|r| r.folder != folder);
        if self.played != folder {
            let console = std::mem::take(&mut self.console);
            if self.play == PlayButton::InGame {
                self.others.push(Run { folder: std::mem::take(&mut self.played), open: true, console });
            }
        }
        self.played = folder.into();
        self.play = PlayButton::Busy { stage: vulu_play::Stage::Java, pct: None };
    }

    /// Arkadaki oyunun olayıysa onu işler.
    pub(crate) fn on_other_event(&mut self, folder: &str, e: &vulu_play::Event) -> bool {
        use vulu_play::Event;
        let Some(i) = self.others.iter().position(|r| r.open && r.folder == folder) else { return false };
        match e {
            Event::Log(l) | Event::GameLine(l) => {
                if !l.is_empty() {
                    self.others[i].console.push(l.clone());
                }
            }
            Event::Exited(info) => {
                // kapananlardan yalnız sonuncunun çıktısı saklanır
                self.others[i].open = false;
                self.others.retain(|r| r.open || r.folder == folder);
                if info.crashed {
                    self.show_crash_log(folder);
                }
            }
            // çökme kartı her oyunda aynı
            Event::Crash(_) => return false,
            _ => {}
        }
        true
    }

    /// Oyun açılamadı ya da izlenemedi.
    pub(crate) fn on_play_failed(&mut self, folder: &str, msg: String) {
        if let Some(i) = self.others.iter().position(|r| r.open && r.folder == folder) {
            self.others.remove(i);
            self.notice = Some(msg);
        } else {
            self.play = PlayButton::Error(msg);
        }
    }

    pub(crate) fn show_crash_log(&mut self, folder: &str) {
        if self.modal != Modal::Care {
            self.log_of = folder.into();
            self.console_open = true;
            self.modal = Modal::Console;
        }
    }

    /// Konsol açılıyor: bakılan paketin çıktısı, o yoksa son başlatılanınki.
    pub(crate) fn pick_log(&mut self) {
        let here = self.current().map(|c| c.folder.clone()).filter(|f| self.others.iter().any(|r| r.folder == *f));
        self.log_of = here.unwrap_or_else(|| self.played.clone());
    }

    /// Konsolda gösterilen çıktı ve paketinin adı (silindiyse boş).
    pub fn log(&self) -> (&Console, &str) {
        let other = self.others.iter().find(|r| r.folder == self.log_of);
        let folder = other.map_or(&self.played, |r| &r.folder);
        let name = self.instances.iter().find(|v| v.folder == *folder).map_or("", |v| v.name.as_str());
        (other.map_or(&self.console, |r| &r.console), name)
    }

    /// Oyna düğmesinin altında: başka oyun açıkken bunun da açılabileceği, belleğin yetip yetmeyeceği.
    pub fn second_game_note(&self, total_ram: Option<u64>) -> String {
        let Some(names) = self.in_game_elsewhere().filter(|_| self.button() == PlayButton::Play) else { return String::new() };
        let tight = vulu_core::memory::too_much(self.ram_together(), total_ram).is_some();
        t(if tight { Msg::SecondGameTight } else { Msg::SecondGame }).replace("{}", &names)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controller::Cmd;
    use crate::state::{CareMode, InstanceView, Update};
    use vulu_play::{CrashReport, Event, ExitInfo, Stage};

    fn home() -> Home {
        let mut h = Home::default();
        h.apply(Update::LoggedIn { user: "ali".into(), online: true, can_offline: false });
        h.apply(Update::Instances(["a", "b", "c"].map(|f| InstanceView { folder: f.into(), name: f.to_uppercase(), ..Default::default() }).into()));
        h
    }

    fn ev(h: &mut Home, folder: &str, e: Event) {
        h.apply(Update::Play(folder.into(), e));
    }

    fn end(crashed: bool) -> Event {
        Event::Exited(ExitInfo { code: Some(i32::from(crashed)), crashed })
    }

    /// a ve b açık, b'ye bakılıyor.
    fn two() -> Home {
        let mut h = home();
        h.on_play().unwrap();
        ev(&mut h, "a", Event::Started);
        ev(&mut h, "a", Event::GameLine("a1".into()));
        h.select(1);
        assert!(matches!(h.on_play(), Some(Cmd::Play { folder, .. }) if folder == "b"));
        h
    }

    #[test]
    fn second_pack_starts_while_the_first_is_open_but_not_the_same_twice() {
        let mut h = two();
        assert!(h.pack_open("a") && matches!(h.button(), PlayButton::Busy { .. }));
        h.select(2);
        assert!(h.on_play().is_none(), "hazırlık sürerken üçüncüsü başlamaz");
        ev(&mut h, "b", Event::Started);
        for (i, open) in [(0, true), (1, true), (2, false)] {
            h.select(i);
            assert_eq!(h.button() == PlayButton::InGame, open);
            assert_eq!(h.on_play().is_some(), !open, "açık paket ikinci kez başlamaz");
        }
        assert!(h.others.len() == 2 && h.in_game_besides("c"));
    }

    #[test]
    fn each_game_keeps_its_own_state_and_log() {
        let mut h = two();
        ev(&mut h, "b", Event::Started);
        ev(&mut h, "b", Event::GameLine("b1".into()));
        ev(&mut h, "a", Event::GameLine("a2".into()));
        h.on_modal(Modal::Console);
        assert_eq!((h.log().0.text().as_str(), h.log().1), ("b1", "B"));
        h.select(0);
        h.on_modal(Modal::Console);
        assert_eq!((h.log().0.text().as_str(), h.log().1), ("a1\na2", "A"));
        h.modal = Modal::None;
        ev(&mut h, "a", end(false));
        assert!(!h.pack_open("a") && h.pack_open("b") && h.game_active() && h.modal == Modal::None);
        assert_eq!((h.button(), h.in_game_elsewhere().as_deref()), (PlayButton::Play, Some("B")));
        ev(&mut h, "b", end(false));
        assert!(!h.game_active() && h.in_game_elsewhere().is_none());
    }

    #[test]
    fn first_game_survives_the_second_ones_exit_failure_and_cancel() {
        for failed in [false, true] {
            let mut h = two();
            if failed {
                h.apply(Update::PlayFailed("b".into(), "olmadı".into()));
                assert_eq!(h.button(), PlayButton::Error("olmadı".into()));
            } else {
                assert!(h.on_cancel_play().is_some());
                ev(&mut h, "b", end(false));
            }
            assert!(h.pack_open("a") && h.game_active() && h.busy_for_update());
            h.select(0);
            assert_eq!(h.button(), PlayButton::InGame);
        }
    }

    #[test]
    fn crash_of_the_background_game_shows_its_own_log_and_card() {
        let mut h = two();
        ev(&mut h, "b", Event::Started);
        ev(&mut h, "a", end(true));
        assert_eq!((h.modal, h.log().0.text().as_str(), h.log().1), (Modal::Console, "a1", "A"));
        h.on_share_log_ask();
        assert!(matches!(h.on_share_log(true), Some(Cmd::ShareLog(f)) if f == "a"), "görünen günlük paylaşılır");
        let mut h = two();
        ev(&mut h, "b", Event::Started);
        ev(&mut h, "a", Event::Crash(CrashReport { folder: "a".into(), report_name: None, findings: vec![], culprits: vec![] }));
        ev(&mut h, "a", end(true));
        assert_eq!((h.modal, h.care.folder.as_str()), (Modal::Care, "a"));
        assert!(h.pack_open("b") && h.play == PlayButton::InGame);
        h.on_care_primary();
        assert_eq!(h.log().1, "A");
    }

    #[test]
    fn missing_mods_of_the_second_pack_can_be_fixed_or_skipped() {
        let mut h = two();
        h.apply(Update::MissingDeps { folder: "b".into(), items: vec![("yacl".into(), vec!["A".into()])], join: None });
        assert!(h.care.mode == CareMode::Missing && h.pack_open("a"));
        assert!(h.on_care_install(0).is_some());
        h.care.busy = false;
        assert!(matches!(h.on_care_primary(), Some(Cmd::PlayAnyway { folder, .. }) if folder == "b"));
        assert!(h.pack_open("a") && matches!(h.play, PlayButton::Busy { stage: Stage::Java, .. }));
    }

    #[test]
    fn note_warns_when_two_games_do_not_fit_in_memory() {
        let gb = |g: u64| Some(g << 30);
        let mut h = two();
        ev(&mut h, "b", Event::Started);
        assert_eq!(h.second_game_note(gb(64)), "", "açık pakette not yok");
        h.select(2);
        assert_eq!(h.ram_together(), 12);
        assert_eq!(h.second_game_note(gb(32)), t(Msg::SecondGame).replace("{}", "A, B"));
        assert_eq!(h.second_game_note(gb(8)), t(Msg::SecondGameTight).replace("{}", "A, B"));
    }
}
