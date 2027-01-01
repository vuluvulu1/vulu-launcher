//! Radyo: tür seçimi, istasyon/şarkı listesi, arama, çal/durdur, sonraki/önceki, ses düzeyi. Çalar controller'da
//! (`vulu_radio::player`); burada yalnız durum. Son tür ve istasyon `ui-state.json`'da, ses düzeyi ayarlarda.

use slint::{ModelRc, SharedString, VecModel};
use vulu_core::ui_state::RadioFavorite;
use vulu_radio::player::Event;
use vulu_radio::stations::{GENRES, Station, VULU};

use crate::controller::Cmd;
use crate::messages::{Msg, t};
use crate::state::{Home, Modal};
use crate::{MainWindow, RadioRow, RadioView};

#[derive(Debug, Default, Clone)]
pub struct RadioState {
    pub genre: String,
    /// Görünen sıra: türün favorileri başta.
    pub stations: Vec<Station>,
    /// Sunucudan gelen sıra (yıldız kalkınca istasyon yerine döner).
    pub listed: Vec<Station>,
    pub favorites: Vec<RadioFavorite>,
    pub loading: bool,
    pub msg: Option<String>,
    pub search: String,
    /// Çalan (ya da en son çalınan) istasyonun listedeki yeri.
    pub current: Option<usize>,
    /// Çalan istasyonun kendisi (tür değişse de şerit gösterir).
    pub now: Option<Station>,
    pub playing: bool,
    /// Çalma isteği gitti, ses henüz başlamadı.
    pub starting: bool,
    /// Her çalış yeni numara alır; eski çalışın olayları yok sayılır.
    pub run: u64,
    pub volume: u8,
    /// Kaydedilmiş son istasyon (liste gelince seçili gösterilir).
    pub saved_station: Option<String>,
    /// Şarkı bitince sıradakini çalma isteği (olay işlenince gönderilir).
    pub followup: Option<Cmd>,
}

#[derive(Debug, Clone)]
pub enum RadioUpdate {
    Stations { genre: String, result: Result<Vec<Station>, String> },
    Player(Event),
}

impl RadioState {
    fn is_favorite(&self, id: &str) -> bool {
        self.favorites.iter().any(|f| f.genre == self.genre && f.id == id)
    }

    /// Listeyi favoriler başta olacak şekilde kurar. Dizinin bu kez vermediği favori kayıtlı adresiyle kalır;
    /// kaldırılan vulu Radyo şarkısının adresi yoktur, görünmez.
    fn arrange(&mut self) {
        let fresh = |id: &str| self.listed.iter().find(|s| s.id == id).cloned();
        let mut out: Vec<Station> = self
            .favorites
            .iter()
            .filter(|f| f.genre == self.genre)
            .filter_map(|f| {
                fresh(&f.id).or_else(|| {
                    let url = Some(f.url.clone()?);
                    Some(Station { id: f.id.clone(), name: f.name.clone(), url, country: f.country.clone(), bitrate: f.bitrate, ..Default::default() })
                })
            })
            .collect();
        out.extend(self.listed.iter().filter(|s| !self.is_favorite(&s.id)).cloned());
        self.stations = out;
    }

    /// İstasyonun listedeki yeri.
    fn place_of(&self, id: &str) -> Option<usize> {
        self.stations.iter().position(|s| s.id == id)
    }
}

fn genre_label(id: &str) -> String {
    if id == VULU { "vulu Radyo".into() } else { GENRES.iter().find(|g| g.0 == id).map_or(id.to_string(), |g| t_genre(g.1)) }
}

/// Tür başlıkları (TR/EN).
fn t_genre(label: &str) -> String {
    match label {
        "Oyun müzikleri" => t(Msg::RadioGenreGame).into(),
        "Türkçe pop" => t(Msg::RadioGenreTurkPop).into(),
        "Elektronik" => t(Msg::RadioGenreElectronic).into(),
        other => other.into(),
    }
}

impl Home {
    /// Radyo katmanı açıldı: liste yoksa kaydedilen (yoksa vulu Radyo) tür yüklenir.
    pub(crate) fn on_radio_open(&mut self) -> Option<Cmd> {
        if self.radio.stations.is_empty() && !self.radio.loading {
            let g = if self.radio.genre.is_empty() { VULU.to_string() } else { self.radio.genre.clone() };
            return self.on_radio_genre(&g);
        }
        None
    }

    pub fn on_radio_genre(&mut self, genre: &str) -> Option<Cmd> {
        if genre != VULU && !GENRES.iter().any(|g| g.0 == genre) {
            return None;
        }
        self.radio.genre = genre.to_string();
        self.radio.loading = true;
        self.radio.msg = None;
        self.radio.stations.clear();
        self.radio.listed.clear();
        self.radio.current = None;
        self.radio.search.clear();
        Some(Cmd::RadioStations(genre.to_string()))
    }

    pub fn on_radio_search(&mut self, q: &str) {
        self.radio.search = q.trim().to_lowercase();
    }

    /// Aramaya uyan istasyonların listedeki yerleri.
    pub fn radio_visible(&self) -> Vec<usize> {
        let q = &self.radio.search;
        (0..self.radio.stations.len())
            .filter(|&i| q.is_empty() || self.radio.stations[i].name.to_lowercase().contains(q) || self.radio.stations[i].country.to_lowercase().contains(q))
            .collect()
    }

    /// Görünen listedeki `row`. satırı çalar.
    pub fn on_radio_pick(&mut self, row: usize) -> Option<Cmd> {
        let i = *self.radio_visible().get(row)?;
        self.radio_play_at(i)
    }

    /// Görünen listedeki `row`. satırın yıldızı; çalan istasyon çalmayı sürdürür.
    pub fn on_radio_star(&mut self, row: usize) -> Option<Cmd> {
        let i = *self.radio_visible().get(row)?;
        let r = &mut self.radio;
        let s = r.stations[i].clone();
        let current = r.current.map(|c| r.stations[c].id.clone());
        if r.is_favorite(&s.id) {
            let genre = r.genre.clone();
            r.favorites.retain(|f| f.genre != genre || f.id != s.id);
        } else {
            r.favorites.push(RadioFavorite { genre: r.genre.clone(), id: s.id, name: s.name, url: s.url, country: s.country, bitrate: s.bitrate });
        }
        r.arrange();
        r.current = current.and_then(|id| r.place_of(&id));
        Some(Cmd::SaveRadioFavorites(r.favorites.clone()))
    }

    fn radio_play_at(&mut self, i: usize) -> Option<Cmd> {
        let st = self.radio.stations.get(i)?.clone();
        if st.is_song() && !self.online {
            self.radio.msg = Some(t(Msg::RadioOffline).into());
            return None;
        }
        self.radio.run += 1;
        self.radio.current = Some(i);
        self.radio.now = Some(st.clone());
        self.radio.playing = false;
        self.radio.starting = true;
        self.radio.msg = None;
        Some(Cmd::RadioPlay { run: self.radio.run, station: st, genre: self.radio.genre.clone() })
    }

    /// Şeritteki ve katmandaki ▶/■.
    pub fn on_radio_toggle(&mut self) -> Option<Cmd> {
        if self.radio.playing || self.radio.starting {
            return self.radio_stop();
        }
        if let Some(i) = self.radio.current {
            return self.radio_play_at(i);
        }
        if self.radio.stations.is_empty() {
            // liste yok: katman açılır, tür yüklenir
            self.modal = Modal::Radio;
            return self.on_radio_open();
        }
        self.radio_play_at(0)
    }

    pub(crate) fn radio_stop(&mut self) -> Option<Cmd> {
        self.radio.run += 1;
        self.radio.playing = false;
        self.radio.starting = false;
        Some(Cmd::RadioStop(self.radio.run))
    }

    /// Sonraki (+1) / önceki (-1); liste başa/sona sarar.
    pub fn on_radio_step(&mut self, dir: i32) -> Option<Cmd> {
        let n = self.radio.stations.len();
        if n == 0 {
            return None;
        }
        let i = match self.radio.current {
            Some(c) => (c as i64 + dir as i64).rem_euclid(n as i64) as usize,
            None => 0,
        };
        self.radio_play_at(i)
    }

    /// Ses düzeyi (0–100); kısa bir beklemeden sonra ayarlara yazılır.
    pub fn on_radio_volume(&mut self, v: f32) -> Option<Cmd> {
        self.radio.volume = v.round().clamp(0.0, 100.0) as u8;
        Some(Cmd::RadioVolume(self.radio.volume))
    }

    pub(crate) fn apply_radio(&mut self, u: RadioUpdate) -> Option<Cmd> {
        let r = &mut self.radio;
        match u {
            RadioUpdate::Stations { genre, result } => {
                if genre != r.genre {
                    return None;
                }
                r.loading = false;
                match result {
                    Ok(list) => {
                        r.listed = list;
                        r.arrange();
                        if r.stations.is_empty() {
                            r.msg = Some(if genre == VULU { t(Msg::RadioNoSongs) } else { t(Msg::RadioNoStations) }.into());
                        }
                        // çalan bu listedeyse yeri; değilse kaydedilen istasyon seçili görünür
                        let want = r.now.as_ref().map(|s| s.id.clone()).or_else(|| r.saved_station.clone());
                        r.current = want.and_then(|id| r.place_of(&id));
                    }
                    Err(e) => r.msg = Some(e),
                }
                None
            }
            RadioUpdate::Player(e) => match e {
                Event::Playing(run) if run == r.run => {
                    r.starting = false;
                    r.playing = true;
                    None
                }
                Event::Ended(run) if run == r.run => {
                    r.playing = false;
                    r.starting = false;
                    // şarkı bitti: sıradaki; yayın kapandı: söylenir
                    if r.now.as_ref().is_some_and(Station::is_song) && r.current.is_some() {
                        self.on_radio_step(1)
                    } else {
                        r.msg = Some(t(Msg::RadioStreamEnded).into());
                        None
                    }
                }
                Event::Failed(run, msg) if run == r.run => {
                    r.playing = false;
                    r.starting = false;
                    r.msg = Some(msg);
                    None
                }
                _ => None,
            },
        }
    }
}

fn view(h: &Home) -> RadioView {
    let r = &h.radio;
    let mut genres: Vec<SharedString> = vec!["vulu Radyo".into()];
    let mut ids: Vec<SharedString> = vec![VULU.into()];
    for g in GENRES {
        genres.push(t_genre(g.1).into());
        ids.push(g.0.into());
    }
    let rows: Vec<RadioRow> = h
        .radio_visible()
        .into_iter()
        .map(|i| {
            let s = &r.stations[i];
            let mut detail = s.country.clone();
            if s.bitrate > 0 {
                if !detail.is_empty() {
                    detail.push_str(" · ");
                }
                detail.push_str(&format!("{} kbps", s.bitrate));
            }
            RadioRow { name: s.name.clone().into(), detail: detail.into(), current: r.current == Some(i), star: r.is_favorite(&s.id) }
        })
        .collect();
    RadioView {
        genres: ModelRc::new(VecModel::from(genres)),
        genre_ids: ModelRc::new(VecModel::from(ids)),
        genre: r.genre.clone().into(),
        rows: ModelRc::new(VecModel::from(rows)),
        loading: r.loading,
        msg: r.msg.clone().unwrap_or_default().into(),
        playing: r.playing || r.starting,
        now: now_text(h).into(),
        volume: r.volume as f32,
    }
}

/// Şeritte görünen: "Çalan · tür" ya da "Radyo".
fn now_text(h: &Home) -> String {
    let r = &h.radio;
    match &r.now {
        Some(s) if r.starting => format!("{} · {}", s.name, t(Msg::RadioConnecting)),
        Some(s) if r.playing => s.name.clone(),
        _ => genre_label_or_radio(r),
    }
}

fn genre_label_or_radio(r: &RadioState) -> String {
    match &r.now {
        Some(s) => s.name.clone(),
        None if !r.genre.is_empty() => genre_label(&r.genre),
        None => t(Msg::Radio).into(),
    }
}

thread_local! {
    static DRAWN: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

pub fn render(ui: &MainWindow, h: &Home) {
    // şerit her zaman; liste yalnız katman açıkken ve değişince
    ui.set_radio_now(now_text(h).into());
    ui.set_radio_playing(h.radio.playing || h.radio.starting);
    ui.set_radio_level(f32::from(h.radio.volume));
    if h.modal == Modal::Radio {
        let r = &h.radio;
        let key = format!(
            "{}|{}|{}|{}|{:?}|{}|{}|{}|{:?}|{}|{}|{:?}",
            r.genre,
            r.stations.len(),
            r.favorites.len(),
            r.loading,
            r.msg,
            r.search,
            r.playing,
            r.starting,
            r.current,
            r.volume,
            r.run,
            crate::messages::lang()
        );
        if DRAWN.with(|d| d.borrow().as_deref() != Some(key.as_str())) {
            ui.set_radio(view(h));
            DRAWN.with(|d| *d.borrow_mut() = Some(key));
        }
    } else {
        DRAWN.with(|d| *d.borrow_mut() = None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::Update;

    fn st(id: &str, song: bool) -> Station {
        Station { id: id.into(), name: format!("İstasyon {id}"), url: (!song).then(|| format!("https://x/{id}")), ..Default::default() }
    }

    fn home() -> Home {
        let mut h = Home::default();
        h.apply(Update::LoggedIn { user: "ben".into(), online: true, can_offline: false });
        h
    }

    #[test]
    fn open_loads_vulu_then_plays_and_steps() {
        let mut h = home();
        h.modal = Modal::Radio;
        assert!(matches!(h.on_radio_open(), Some(Cmd::RadioStations(ref g)) if g == VULU));
        h.apply_radio(RadioUpdate::Stations { genre: VULU.into(), result: Ok(vec![st("a", true), st("b", true)]) });
        assert!(matches!(h.on_radio_pick(1), Some(Cmd::RadioPlay { run: 1, ref station, .. }) if station.id == "b"));
        h.apply_radio(RadioUpdate::Player(Event::Playing(1)));
        assert!(h.radio.playing);
        // şarkı bitti → sıradaki (başa sarar)
        assert!(matches!(h.apply_radio(RadioUpdate::Player(Event::Ended(1))), Some(Cmd::RadioPlay { ref station, .. }) if station.id == "a"));
        // eski çalışın olayı yok sayılır
        h.apply_radio(RadioUpdate::Player(Event::Failed(1, "eski".into())));
        assert!(h.radio.msg.is_none() && h.radio.starting);
        assert!(matches!(h.on_radio_toggle(), Some(Cmd::RadioStop(3))));
        assert!(!h.radio.playing && !h.radio.starting);
        assert!(matches!(h.on_radio_step(-1), Some(Cmd::RadioPlay { ref station, .. }) if station.id == "b"));
    }

    #[test]
    fn stream_end_and_failure_are_reported_and_search_filters() {
        let mut h = home();
        h.on_radio_genre("lofi");
        h.apply_radio(RadioUpdate::Stations { genre: "rock".into(), result: Ok(vec![st("x", false)]) });
        assert!(h.radio.stations.is_empty(), "başka türün cevabı yok sayılır");
        h.apply_radio(RadioUpdate::Stations { genre: "lofi".into(), result: Ok(vec![st("a", false), st("b", false)]) });
        h.on_radio_search("  B ");
        assert_eq!(h.radio_visible(), [1]);
        assert!(matches!(h.on_radio_pick(0), Some(Cmd::RadioPlay { ref station, .. }) if station.id == "b"));
        assert!(h.apply_radio(RadioUpdate::Player(Event::Ended(1))).is_none(), "yayın bitince sıradakine geçilmez");
        assert!(h.radio.msg.is_some());
        h.on_radio_pick(0);
        h.apply_radio(RadioUpdate::Player(Event::Failed(2, "Ses çıkışı bulunamadı.".into())));
        assert_eq!(h.radio.msg.as_deref(), Some("Ses çıkışı bulunamadı."));
        assert!(h.on_radio_genre("yok").is_none());
    }

    #[test]
    fn favorites_lead_their_genre_and_outlive_the_directory() {
        let ids = |h: &Home| h.radio.stations.iter().map(|s| s.id.clone()).collect::<Vec<_>>();
        let list = |r: &[&str]| Ok(r.iter().map(|i| st(i, false)).collect());
        let mut h = home();
        h.on_radio_genre("lofi");
        h.apply_radio(RadioUpdate::Stations { genre: "lofi".into(), result: list(&["a", "b", "c"]) });
        h.on_radio_pick(0);
        let Some(Cmd::SaveRadioFavorites(saved)) = h.on_radio_star(2) else { panic!("kaydedilmeli") };
        assert_eq!((saved.len(), saved[0].id.as_str(), saved[0].genre.as_str()), (1, "c", "lofi"));
        assert_eq!(ids(&h), ["c", "a", "b"]);
        assert_eq!(h.radio.current, Some(1), "çalan istasyon aynı kalır");
        // arama açıkken yıldız görünen satıra gider
        h.on_radio_search("B");
        h.on_radio_star(0);
        h.on_radio_search("");
        assert_eq!(ids(&h), ["c", "b", "a"]);
        // başka türde görünmez
        h.on_radio_genre("rock");
        h.apply_radio(RadioUpdate::Stations { genre: "rock".into(), result: list(&["x"]) });
        assert_eq!(ids(&h), ["x"]);
        // dizin artık c'yi vermiyor: kayıtlı adresiyle kalır
        h.on_radio_genre("lofi");
        h.apply_radio(RadioUpdate::Stations { genre: "lofi".into(), result: list(&["a", "b"]) });
        assert_eq!(ids(&h), ["c", "b", "a"]);
        assert_eq!(h.radio.stations[0].url.as_deref(), Some("https://x/c"));
        // yıldız kalkınca kendi yerine döner
        h.on_radio_star(1);
        assert_eq!(ids(&h), ["c", "a", "b"]);
    }

    #[test]
    fn removed_songs_do_not_linger_as_favorites() {
        let mut h = home();
        h.on_radio_genre(VULU);
        h.apply_radio(RadioUpdate::Stations { genre: VULU.into(), result: Ok(vec![st("a", true), st("b", true)]) });
        h.on_radio_star(1);
        h.on_radio_genre(VULU);
        h.apply_radio(RadioUpdate::Stations { genre: VULU.into(), result: Ok(vec![st("a", true)]) });
        assert_eq!(h.radio.stations.len(), 1);
    }

    #[test]
    fn logout_stops_radio() {
        let mut h = home();
        h.on_radio_genre("lofi");
        h.apply_radio(RadioUpdate::Stations { genre: "lofi".into(), result: Ok(vec![st("a", false)]) });
        h.on_radio_pick(0);
        h.apply(Update::NeedLogin(None));
        assert!(matches!(h.take_followup(), Some(Cmd::RadioStop(2))));
        assert!(!h.radio.playing && !h.radio.starting && h.radio.now.is_none());
    }

    #[test]
    fn songs_need_online_and_saved_station_is_selected() {
        let mut h = home();
        h.online = false;
        h.radio.saved_station = Some("b".into());
        h.on_radio_genre(VULU);
        h.apply_radio(RadioUpdate::Stations { genre: VULU.into(), result: Ok(vec![st("a", true), st("b", true)]) });
        assert_eq!(h.radio.current, Some(1));
        assert!(h.on_radio_pick(0).is_none());
        assert!(h.radio.msg.is_some());
    }
}
