//! İstasyon listeleri: türlere göre internet radyoları (radio-browser.info dizini, C# `RadioService`) ve
//! "vulu Radyo" (adminlerin yüklediği şarkılar, `GET /radio/songs`).

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Deserialize;
use vulu_net::Net;

/// vulu Radyo'nun tür kimliği.
pub const VULU: &str = "vulu";

/// Türler: (kimlik, başlık, radio-browser araması).
pub const GENRES: &[(&str, &str, &str)] = &[
    ("lofi", "Lo-fi", "tag=lofi"),
    ("chill", "Chill", "tag=chillout"),
    ("game", "Oyun müzikleri", "tag=video%20game%20music"),
    ("turkpop", "Türkçe pop", "tag=pop&countrycode=TR"),
    ("rock", "Rock", "tag=rock"),
    ("electronic", "Elektronik", "tag=electronic"),
];

/// Dizinin aynaları; biri çalışmazsa sıradaki denenir.
pub const MIRRORS: &[&str] = &[
    "https://de1.api.radio-browser.info",
    "https://nl1.api.radio-browser.info",
    "https://at1.api.radio-browser.info",
    "https://fi1.api.radio-browser.info",
];

const CACHE_FOR: Duration = Duration::from_secs(6 * 3600);

/// Çalınabilir bir istasyon ya da şarkı.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Station {
    pub id: String,
    pub name: String,
    /// Yayın adresi; vulu Radyo şarkısında yok (dosya önbellekten çalınır).
    pub url: Option<String>,
    /// Ülke ya da (şarkıda) sanatçı.
    pub country: String,
    pub bitrate: u32,
    /// İçerik türü (yalnız şarkı).
    pub content_type: String,
}

impl Station {
    pub fn is_song(&self) -> bool {
        self.url.is_none()
    }
}

/// Türün başına sabitlenen istasyonlar. HLS (.m3u8) yayınları (Kral Pop, Pal Nostalji) şimdilik yok.
fn pinned(genre: &str) -> Vec<Station> {
    match genre {
        "turkpop" => vec![Station {
            id: "pin-joyfm".into(),
            name: "Joy FM".into(),
            url: Some("https://playerservices.streamtheworld.com/api/livestream-redirect/JOY_FM128AAC.aac".into()),
            country: "Türkiye".into(),
            bitrate: 128,
            ..Default::default()
        }],
        _ => Vec::new(),
    }
}

#[derive(Debug, Deserialize, Default)]
#[serde(default)]
struct RbStation {
    stationuuid: String,
    name: String,
    url_resolved: Option<String>,
    country: Option<String>,
    codec: Option<String>,
    bitrate: u32,
    lastcheckok: u8,
}

/// "PAL Nostalji" ile "Pal Nostalji" aynı istasyon sayılır.
fn same_name(a: &str, b: &str) -> bool {
    let key = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>();
    key(a) == key(b)
}

fn usable(s: &RbStation) -> Option<String> {
    let url = s.url_resolved.as_deref()?.trim();
    let codec_ok = matches!(s.codec.as_deref(), Some("MP3" | "AAC" | "AAC+" | "OGG"));
    let scheme_ok = url.starts_with("https://") || url.starts_with("http://");
    // HLS yok
    let hls = url.to_ascii_lowercase().contains(".m3u8");
    (s.lastcheckok == 1 && codec_ok && scheme_ok && !hls && !s.name.trim().is_empty()).then(|| url.to_string())
}

/// Dizin cevabını istasyon listesine çevirir: uygunlar, aynı ad bir kez (https önde), en çok 30, sabitlenenler başta.
fn build(found: Vec<RbStation>, genre: &str) -> Vec<Station> {
    let pins = pinned(genre);
    let mut out: Vec<Station> = Vec::new();
    let mut seen: HashMap<String, usize> = HashMap::new();
    for s in found {
        let Some(url) = usable(&s) else { continue };
        if pins.iter().any(|p| same_name(&p.name, &s.name)) {
            continue;
        }
        let st = Station {
            id: s.stationuuid.clone(),
            name: s.name.trim().to_string(),
            url: Some(url),
            country: s.country.clone().unwrap_or_default(),
            bitrate: s.bitrate,
            ..Default::default()
        };
        let key = st.name.to_lowercase();
        match seen.get(&key) {
            Some(&i) => {
                if !out[i].url.as_deref().is_some_and(|u| u.starts_with("https:")) && st.url.as_deref().is_some_and(|u| u.starts_with("https:")) {
                    out[i] = st;
                }
            }
            None => {
                seen.insert(key, out.len());
                out.push(st);
            }
        }
    }
    out.truncate(30);
    let mut all = pins;
    all.extend(out);
    all
}

/// Tür listesi önbelleği (6 saat).
pub struct Directory {
    mirrors: Vec<String>,
    cache: Mutex<HashMap<String, (Instant, Vec<Station>)>>,
}

impl Default for Directory {
    fn default() -> Self {
        Self::new(MIRRORS.iter().map(|m| m.to_string()).collect())
    }
}

impl Directory {
    pub fn new(mirrors: Vec<String>) -> Self {
        Self { mirrors, cache: Mutex::new(HashMap::new()) }
    }

    /// Türün istasyonları. Dizine ulaşılamazsa sabitlenenler (varsa) döner.
    pub async fn stations(&self, net: &Net, genre: &str) -> Result<Vec<Station>, String> {
        let Some((_, _, query)) = GENRES.iter().find(|g| g.0 == genre) else {
            return Err("Bilinmeyen tür.".into());
        };
        if let Some((at, list)) = self.cache.lock().unwrap().get(genre)
            && at.elapsed() < CACHE_FOR
        {
            return Ok(list.clone());
        }
        let mut last = String::from("bağlantı yok");
        for mirror in &self.mirrors {
            let url = format!("{mirror}/json/stations/search?{query}&hidebroken=true&order=clickcount&reverse=true&limit=60");
            match tokio::time::timeout(Duration::from_secs(15), net.get_json::<Vec<RbStation>>(&url)).await {
                Ok(Ok(found)) => {
                    let list = build(found, genre);
                    self.cache.lock().unwrap().insert(genre.to_string(), (Instant::now(), list.clone()));
                    return Ok(list);
                }
                Ok(Err(e)) => last = e.to_string(),
                Err(_) => last = "zaman aşımı".into(),
            }
        }
        let pins = pinned(genre);
        if pins.is_empty() { Err(format!("Radyo listesi alınamadı: {last}")) } else { Ok(pins) }
    }
}

/// vulu Radyo şarkısı.
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct Song {
    id: String,
    title: String,
    artist: String,
    content_type: String,
}

#[derive(Debug, Deserialize, Default)]
#[serde(default)]
struct SongList {
    songs: Vec<Song>,
}

/// vulu Radyo şarkıları (en yeni önce), istasyon olarak.
pub async fn songs(net: &Net) -> Result<Vec<Station>, String> {
    let list: SongList = net.api_get("/radio/songs").await.map_err(|e| e.to_string())?;
    Ok(list
        .songs
        .into_iter()
        .filter(|s| crate::songs::valid_id(&s.id))
        .map(|s| Station { id: s.id, name: s.title, url: None, country: s.artist, bitrate: 0, content_type: s.content_type })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use vulu_net::testsrv::{Reply, serve};

    const RB: &str = r#"[
        {"stationuuid":"a","name":"Lofi Girl","url_resolved":"http://a/lofi","country":"US","codec":"MP3","bitrate":128,"lastcheckok":1},
        {"stationuuid":"b","name":"lofi girl ","url_resolved":"https://a/lofi","country":"US","codec":"MP3","bitrate":128,"lastcheckok":1},
        {"stationuuid":"c","name":"Kırık","url_resolved":"https://c","codec":"MP3","lastcheckok":0},
        {"stationuuid":"d","name":"HLS","url_resolved":"https://d/x.m3u8","codec":"AAC","lastcheckok":1},
        {"stationuuid":"e","name":"Flac","url_resolved":"https://e","codec":"FLAC","lastcheckok":1},
        {"stationuuid":"f","name":"JOY FM","url_resolved":"https://f","codec":"AAC","lastcheckok":1},
        {"stationuuid":"g","name":"Dosya","url_resolved":"file:///etc/passwd","codec":"MP3","lastcheckok":1}
    ]"#;

    #[test]
    fn filters_dedupes_and_pins() {
        let list = build(serde_json::from_str(RB).unwrap(), "lofi");
        assert_eq!(list.len(), 2, "{list:?}");
        assert_eq!(list[0].url.as_deref(), Some("https://a/lofi"), "https olan kalır");
        let tr = build(serde_json::from_str(RB).unwrap(), "turkpop");
        assert_eq!(tr[0].name, "Joy FM");
        assert!(!tr.iter().skip(1).any(|s| same_name(&s.name, "Joy FM")), "sabitlenenin kopyası yok");
    }

    #[tokio::test]
    async fn falls_back_to_next_mirror_and_caches() {
        let bad = serve(|_, _| Reply::status(500, "{}")).await;
        let good = serve(|_, path| {
            assert!(path.contains("tag=lofi") && path.contains("hidebroken=true"), "{path}");
            Reply::json(RB)
        })
        .await;
        let dir = Directory::new(vec![format!("http://127.0.0.1:{}", bad.port), format!("http://127.0.0.1:{}", good.port)]);
        let net = Net::new().unwrap();
        assert_eq!(dir.stations(&net, "lofi").await.unwrap().len(), 2);
        dir.stations(&net, "lofi").await.unwrap();
        assert_eq!(good.seen.lock().unwrap().len(), 1, "ikinci istek önbellekten");
        assert!(dir.stations(&net, "yok").await.is_err());
        let none = Directory::new(vec![format!("http://127.0.0.1:{}", bad.port)]);
        assert_eq!(none.stations(&net, "turkpop").await.unwrap()[0].name, "Joy FM", "dizin yoksa sabitlenenler");
        assert!(none.stations(&net, "rock").await.is_err());
    }
}
