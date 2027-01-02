//! Discord durumu (Rich Presence). Ayrı bir iş parçacığı Discord'un yerel soketine bağlanır
//! (Linux'ta `$XDG_RUNTIME_DIR/discord-ipc-N`, Windows'ta named pipe); Discord kapalıysa 30 sn'de bir yeniden dener.
//! Launcher'da "Paket seçiyor"; oyunda başlık paketin adıdır, altında sürümü ve mod sayısı, yanında kendi resmi.
//! Başlığı değiştirmeyen Discord'da paketin adı alt satıra geçer.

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
    /// Oyunun açıldığı an (Unix saniyesi).
    pub since: i64,
    /// Paketin herkese açık resim adresi (girişsiz açıldığı denetlenmiş); yoksa vulu logosu.
    pub image: Option<String>,
}

/// Gösterilecek alanlar.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Shown {
    /// Oynanan paketin adı (başlık); launcher'dayken yok.
    pack: Option<String>,
    details: String,
    since: Option<i64>,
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
                pack: Some(cut(&p.instance)),
                details: cut(&parts.join(" · ")),
                since: Some(p.since),
                // Discord uzun adresi reddeder ve bütün durumu düşürür
                image: p.image.clone().filter(|u| u.starts_with("https://") && u.len() <= 256),
            })
        }
        None if s.hidden => None,
        None => Some(Shown { pack: None, details: t(Msg::DiscordMenu).to_string(), since: None, image: None }),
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

/// Discord'a gönderilecek etkinlik. `titled`: Discord başlığı değiştirebiliyor; değilse paketin adı alt satırda
/// ve üye listesinde durur.
fn activity(w: &Shown, titled: bool, launcher_start: i64) -> Activity<'_> {
    let a = Activity::new().timestamps(Timestamps::new().start(w.since.unwrap_or(launcher_start)));
    let Some(pack) = w.pack.as_deref() else {
        let assets = Assets::new().large_image(LOGO_URL).large_text("vulu Launcher");
        return a.details(w.details.as_str()).assets(assets).buttons(vec![Button::new(t(Msg::DiscordDownload), DOWNLOAD_URL)]);
    };
    let a = a.assets(Assets::new().large_image(w.image.as_deref().unwrap_or(LOGO_URL)).large_text(pack));
    if titled {
        a.name(pack).details(w.details.as_str())
    } else {
        a.details(pack).state(w.details.as_str()).status_display_type(StatusDisplayType::Details)
    }
}

/// Durumu gönderir. Discord cevabında kabul ettiği etkinliği döndürür: başlık değişmediyse öteki düzenle yeniden gönderilir.
fn publish(c: &mut DiscordIpcClient, w: &Shown, launcher_start: i64) -> Result<(), discord_rich_presence::error::Error> {
    c.set_activity(activity(w, true, launcher_start))?;
    let (_, reply) = c.recv()?;
    if !title_kept(&reply, w) {
        c.set_activity(activity(w, false, launcher_start))?;
        c.recv()?;
    }
    Ok(())
}

fn title_kept(reply: &serde_json::Value, w: &Shown) -> bool {
    w.pack.as_deref().is_none_or(|p| reply["data"]["name"].as_str().is_some_and(|n| n.trim() == p.trim()))
}

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

fn run(rx: Receiver<DMsg>, enabled: bool) {
    let mut st = State { enabled, hidden: false, playing: None };
    let mut client: Option<DiscordIpcClient> = None;
    let mut last_try: Option<Instant> = None;
    let launcher_start = now();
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
                if publish(c, w, launcher_start).is_ok() {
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
        Playing { instance: "vulu SMP".into(), mc: "1.21.1".into(), loader: "neoforge".into(), on_server, mods: 0, since: 7, image: None }
    }

    fn view(pack: Option<&str>, details: &str) -> Option<Shown> {
        Some(Shown { pack: pack.map(Into::into), details: details.into(), since: pack.map(|_| 7), image: None })
    }

    #[test]
    fn shown_follows_setting_tray_and_game() {
        crate::messages::set_lang(crate::messages::Lang::Tr);
        let mut s = State { enabled: true, hidden: false, playing: None };
        assert_eq!(shown(&s), view(None, "Paket seçiyor"));
        s.hidden = true;
        assert_eq!(shown(&s), None, "tepsideyken gizli");
        s.playing = Some(p(false));
        assert_eq!(shown(&s), view(Some("vulu SMP"), "NeoForge 1.21.1"), "oyun açıksa tepside de görünür");
        s.playing = Some(Playing { mods: 142, ..p(true) });
        assert_eq!(shown(&s).unwrap().details, "Bir sunucuda · NeoForge 1.21.1 · 142 mod");
        // yalnız https ve makul uzunlukta resim adresi
        for (url, ok) in [("https://x/a.png".to_string(), true), ("http://x/a.png".into(), false), (format!("https://x/{}", "a".repeat(300)), false)] {
            s.playing = Some(Playing { image: Some(url), ..p(false) });
            assert_eq!(shown(&s).unwrap().image.is_some(), ok);
        }
        s.enabled = false;
        assert_eq!(shown(&s), None);
    }

    #[test]
    fn pack_name_is_the_title_and_the_launcher_is_not_mentioned() {
        let mut s = State { enabled: true, hidden: false, playing: Some(Playing { instance: "Kale".into(), ..p(false) }) };
        let w = shown(&s).unwrap();
        let json = |titled| serde_json::to_value(activity(&w, titled, 1)).unwrap();
        let a = json(true);
        assert_eq!((a["name"].as_str(), a["details"].as_str()), (Some("Kale"), Some("NeoForge 1.21.1")));
        assert_eq!(a["timestamps"]["start"], 7);
        let b = json(false);
        assert!(b["name"].is_null() && b["details"] == "Kale" && b["state"] == "NeoForge 1.21.1");
        for v in [&a, &b] {
            assert!(v["buttons"].as_array().is_none_or(Vec::is_empty) && v["assets"]["large_text"] == "Kale" && v["assets"]["small_image"].is_null());
            assert!(!v.to_string().contains("vulu Launcher"), "{v}");
        }
        assert!(title_kept(&serde_json::json!({"data": {"name": "Kale"}}), &w));
        assert!(!title_kept(&serde_json::json!({"data": {"name": "vulu Launcher"}}), &w));
        assert!(!title_kept(&serde_json::json!({"data": null}), &w));
        s.playing = None;
        assert!(title_kept(&serde_json::json!({}), &shown(&s).unwrap()), "launcher'dayken başlık uygulamanın adıdır");
    }

    #[test]
    fn describe_and_cut() {
        assert_eq!(describe("1.20.1", "vanilla"), "Minecraft 1.20.1");
        assert_eq!(describe("", "fabric"), "Fabric");
        assert_eq!(cut("a"), "a ");
        assert_eq!(cut(&"x".repeat(200)).chars().count(), 128);
    }
}
