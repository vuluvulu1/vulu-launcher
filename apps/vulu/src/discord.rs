//! Discord durumu (Rich Presence). Ayrı bir iş parçacığı Discord'un yerel soketine bağlanır
//! (Linux'ta `$XDG_RUNTIME_DIR/discord-ipc-N`, Windows'ta named pipe); Discord kapalıysa 30 sn'de bir yeniden dener.
//! Launcher'da "Paket seçiyor"; oyunda paketin adı, sürümü, mod sayısı ve kendi resmi (köşede vulu logosu). Üye
//! listesinde uygulama adı yerine paketin adı görünür.

use std::sync::OnceLock;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use discord_rich_presence::activity::{Activity, Assets, Button, StatusDisplayType, Timestamps};
use discord_rich_presence::{DiscordIpc, DiscordIpcClient};

use crate::messages::{Msg, t};

/// C#'taki uygulama kimliği.
pub const APP_ID: &str = "1560770125177684048";
const LOGO_URL: &str = "https://vuluvulu.com.tr/img/logo-512.png";
const DOWNLOAD_URL: &str = "https://vuluvulu.com.tr";
const RETRY: Duration = Duration::from_secs(30);

/// Oynanan oyun.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Playing {
    pub instance: String,
    pub mc: String,
    pub loader: String,
    /// Bir sunucuya bağlanarak açıldı.
    pub on_server: bool,
    pub mods: usize,
    /// Paketin herkese açık resim adresi (girişsiz açıldığı denetlenmiş); yoksa vulu logosu.
    pub image: Option<String>,
}

/// Gösterilecek alanlar.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Shown {
    details: String,
    state: Option<String>,
    game: bool,
    image: Option<String>,
}

#[derive(Debug)]
pub enum DMsg {
    Enabled(bool),
    /// Launcher tepside (oyun açıksa "oynuyor" kalır).
    Hidden(bool),
    Playing(Option<Playing>),
}

static TX: OnceLock<Sender<DMsg>> = OnceLock::new();

/// Durumu çalışan iş parçacığına iletir (başlatılmadıysa, ör. testlerde, hiçbir şey yapmaz).
pub fn send(m: DMsg) {
    if let Some(tx) = TX.get() {
        let _ = tx.send(m);
    }
}

/// İş parçacığını başlatır (bir kez).
pub fn start(enabled: bool) {
    let (tx, rx) = channel();
    if TX.set(tx).is_ok() {
        let _ = std::thread::Builder::new().name("discord".into()).spawn(move || run(rx, enabled));
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct State {
    enabled: bool,
    hidden: bool,
    playing: Option<Playing>,
}

/// Gösterilecek durum; `None` = durum kapalı.
fn shown(s: &State) -> Option<Shown> {
    if !s.enabled {
        return None;
    }
    match &s.playing {
        Some(p) => {
            let mut parts = vec![describe(&p.mc, &p.loader)];
            if p.on_server {
                parts.insert(0, t(Msg::DiscordOnServer).to_string());
            }
            if p.mods > 0 {
                parts.push(t(Msg::FactMods).replace("{}", &p.mods.to_string()));
            }
            Some(Shown {
                details: cut(&p.instance),
                state: Some(cut(&parts.join(" · "))),
                game: true,
                // Discord uzun adresi reddeder ve bütün durumu düşürür
                image: p.image.clone().filter(|u| u.starts_with("https://") && u.len() <= 256),
            })
        }
        None if s.hidden => None,
        None => Some(Shown { details: t(Msg::DiscordMenu).to_string(), state: None, game: false, image: None }),
    }
}

/// "NeoForge 26.3"; modsuz oyunda "Minecraft 1.20.1".
fn describe(mc: &str, loader: &str) -> String {
    let name = match loader {
        "fabric" => "Fabric",
        "forge" => "Forge",
        "neoforge" => "NeoForge",
        "quilt" => "Quilt",
        _ => "Minecraft",
    };
    if mc.is_empty() { name.to_string() } else { format!("{name} {mc}") }
}

/// Discord alanları 2–128 karakter.
fn cut(s: &str) -> String {
    let mut v: String = s.chars().take(128).collect();
    while v.chars().count() < 2 {
        v.push(' ');
    }
    v
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

fn run(rx: Receiver<DMsg>, enabled: bool) {
    let mut st = State { enabled, hidden: false, playing: None };
    let mut client: Option<DiscordIpcClient> = None;
    let mut last_try: Option<Instant> = None;
    let launcher_start = now();
    let mut game_start = launcher_start;
    let mut sent: Option<Shown> = None;
    loop {
        let want = shown(&st);
        if want.is_none() {
            if let Some(mut c) = client.take() {
                let _ = c.clear_activity();
                let _ = c.close();
            }
            sent = None;
        } else if want != sent {
            if client.is_none() && last_try.is_none_or(|t| t.elapsed() >= RETRY) {
                last_try = Some(Instant::now());
                let mut c = DiscordIpcClient::new(APP_ID);
                if c.connect().is_ok() {
                    client = Some(c);
                }
            }
            if let (Some(c), Some(w)) = (client.as_mut(), want.as_ref()) {
                let start = if w.game { game_start } else { launcher_start };
                let assets = match &w.image {
                    Some(u) => Assets::new().large_image(u.as_str()).large_text(w.details.as_str()).small_image(LOGO_URL).small_text("vulu Launcher"),
                    None => Assets::new().large_image(LOGO_URL).large_text("vulu Launcher"),
                };
                let mut a = Activity::new()
                    .details(w.details.as_str())
                    .timestamps(Timestamps::new().start(start))
                    .assets(assets)
                    .buttons(vec![Button::new(t(Msg::DiscordDownload), DOWNLOAD_URL)]);
                if let Some(s) = &w.state {
                    a = a.state(s.as_str());
                }
                if w.game {
                    a = a.status_display_type(StatusDisplayType::Details);
                }
                if c.set_activity(a).is_ok() {
                    sent = want.clone();
                } else {
                    // Discord kapandı: sonraki denemede yeniden bağlanılır
                    let _ = c.close();
                    client = None;
                    sent = None;
                }
            }
        }
        match rx.recv_timeout(RETRY) {
            Ok(DMsg::Enabled(e)) => {
                // yeniden açılınca beklemeden bağlanılsın
                if e && !st.enabled {
                    last_try = None;
                }
                st.enabled = e;
            }
            Ok(DMsg::Hidden(h)) => st.hidden = h,
            Ok(DMsg::Playing(p)) => {
                if p.is_some() && st.playing.is_none() {
                    game_start = now();
                }
                st.playing = p;
            }
            // Discord yeniden başlamış olabilir: durum ara ara yeniden gönderilir (bağlantı koptuysa yeniden bağlanılır)
            Err(RecvTimeoutError::Timeout) => sent = None,
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    if let Some(mut c) = client {
        let _ = c.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(on_server: bool) -> Playing {
        Playing { instance: "vulu SMP".into(), mc: "1.21.1".into(), loader: "neoforge".into(), on_server, mods: 0, image: None }
    }

    fn view(details: &str, state: Option<&str>, game: bool) -> Option<Shown> {
        Some(Shown { details: details.into(), state: state.map(Into::into), game, image: None })
    }

    #[test]
    fn shown_follows_setting_tray_and_game() {
        crate::messages::set_lang(crate::messages::Lang::Tr);
        let mut s = State { enabled: true, hidden: false, playing: None };
        assert_eq!(shown(&s), view("Paket seçiyor", None, false));
        s.hidden = true;
        assert_eq!(shown(&s), None, "tepsideyken gizli");
        s.playing = Some(p(false));
        assert_eq!(shown(&s), view("vulu SMP", Some("NeoForge 1.21.1"), true), "oyun açıksa tepside de görünür");
        s.playing = Some(Playing { mods: 142, ..p(true) });
        assert_eq!(shown(&s).unwrap().state.as_deref(), Some("Bir sunucuda · NeoForge 1.21.1 · 142 mod"));
        // yalnız https ve makul uzunlukta resim adresi
        for (url, ok) in [("https://x/a.png".to_string(), true), ("http://x/a.png".into(), false), (format!("https://x/{}", "a".repeat(300)), false)] {
            s.playing = Some(Playing { image: Some(url), ..p(false) });
            assert_eq!(shown(&s).unwrap().image.is_some(), ok);
        }
        s.enabled = false;
        assert_eq!(shown(&s), None);
    }

    #[test]
    fn describe_and_cut() {
        assert_eq!(describe("1.20.1", "vanilla"), "Minecraft 1.20.1");
        assert_eq!(describe("", "fabric"), "Fabric");
        assert_eq!(cut("a"), "a ");
        assert_eq!(cut(&"x".repeat(200)).chars().count(), 128);
    }
}
