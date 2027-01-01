//! Ana ekranın sağındaki kutular: hangileri açık ve hangi sırada (bütün paketlerde ortak), seçili paketin verisi ve
//! kutuların sütundaki yerleri. Yerler burada hesaplanır; arayüz yalnız kalan boşluğu bilir.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use slint::{Rgb8Pixel, SharedPixelBuffer};
use vulu_core::instances::{InstanceMeta, InstanceStore};
use vulu_core::last_run::LastRun;
use vulu_core::paths::Paths;
use vulu_core::settings::Settings;

use crate::controller::Cmd;
use crate::messages::{Msg, t};
use crate::pack_info::Row;
use crate::state::{Home, Modal, Screen};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Tech,
    Mods,
    Worlds,
    Run,
    Servers,
    Time,
    Shots,
}

impl Kind {
    /// Seçim listesindeki sıra; arayüz kutuları bu sıradaki numarayla tanır.
    pub const ALL: [Kind; 7] = [Kind::Tech, Kind::Mods, Kind::Worlds, Kind::Run, Kind::Servers, Kind::Time, Kind::Shots];
    /// Hiç seçim yapılmamışken açık olanlar.
    pub const DEFAULT: [Kind; 2] = [Kind::Tech, Kind::Mods];

    /// ui-state.json'daki adı.
    pub fn id(self) -> &'static str {
        match self {
            Kind::Tech => "tech",
            Kind::Mods => "mods",
            Kind::Worlds => "worlds",
            Kind::Run => "run",
            Kind::Servers => "servers",
            Kind::Time => "time",
            Kind::Shots => "shots",
        }
    }
}

/// Kayıtlı seçim; bilinmeyen ve yinelenen adlar atlanır.
pub fn parse(saved: Option<&[String]>) -> Vec<Kind> {
    let Some(ids) = saved else { return Kind::DEFAULT.to_vec() };
    let mut out = vec![];
    for k in ids.iter().filter_map(|id| Kind::ALL.into_iter().find(|k| k.id() == id)) {
        if !out.contains(&k) {
            out.push(k);
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModLine {
    pub name: String,
    pub version: String,
    pub on: bool,
}

/// İki satırlık kayıt: ad, sağındaki değer, altındaki açıklama.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pair {
    pub name: String,
    pub value: String,
    pub detail: String,
}

/// Seçili paketin kutulardaki verisi.
#[derive(Debug, Clone, Default)]
pub struct Data {
    pub folder: String,
    pub setup: Vec<Row>,
    /// Klasörün boyutu sonradan gelir (bütün dosyalar gezilir).
    pub disk: Option<String>,
    pub mods: Vec<ModLine>,
    /// En son oynanan dört dünya ve toplam sayı.
    pub worlds: Vec<Pair>,
    pub world_count: usize,
    pub run: Option<LastRun>,
    pub seconds: u64,
    pub sessions: u32,
    pub last_played: Option<String>,
    pub shots: Vec<SharedPixelBuffer<Rgb8Pixel>>,
}

const SHOWN: usize = 4;

type Described = (Option<String>, Option<String>);

/// Jar yalnız değiştiyse yeniden açılır.
fn describe(jar: &Path, md: &std::fs::Metadata) -> Described {
    type Seen = HashMap<PathBuf, (u64, SystemTime, Described)>;
    static SEEN: OnceLock<Mutex<Seen>> = OnceLock::new();
    let seen = SEEN.get_or_init(Default::default);
    let stamp = (md.len(), md.modified().unwrap_or(UNIX_EPOCH));
    if let Some((len, time, d)) = seen.lock().unwrap().get(jar)
        && (*len, *time) == stamp
    {
        return d.clone();
    }
    let d = vulu_core::modscan::describe(jar);
    seen.lock().unwrap().insert(jar.to_path_buf(), (stamp.0, stamp.1, d.clone()));
    d
}

/// Paketin modları ada göre; eski Forge'un `mods/<sürüm>/` klasörü de sayılır.
fn mods(meta: &InstanceMeta, dir: &Path) -> Vec<ModLine> {
    let mut out = vec![];
    for sub in [dir.join("mods"), dir.join("mods").join(&meta.mc_version)] {
        for e in std::fs::read_dir(sub).into_iter().flatten().flatten() {
            let file = e.file_name().to_string_lossy().to_string();
            let low = file.to_lowercase();
            let base = low.strip_suffix(vulu_core::content::DISABLED).unwrap_or(&low);
            let Some(stem) = base.strip_suffix(".jar") else { continue };
            let Ok(md) = std::fs::metadata(e.path()) else { continue };
            // kayıttaki yol `mods/<ad>.jar`, kapalıysa ekiyle ya da eksiz olabilir
            let known = meta.content.iter().find(|c| {
                let f = c.file.replace('\\', "/").to_lowercase();
                f.strip_prefix("mods/").is_some_and(|f| f.strip_suffix(vulu_core::content::DISABLED).unwrap_or(f) == base)
            });
            let (name, version) = describe(&e.path(), &md);
            out.push(ModLine {
                name: known.map(|c| c.title.clone()).filter(|t| !t.is_empty()).or(name).unwrap_or_else(|| file.chars().take(stem.chars().count()).collect()),
                version: version.or_else(|| known.map(|c| c.version_number.clone())).unwrap_or_default(),
                on: base.len() == low.len(),
            });
        }
    }
    out.sort_by_key(|m| m.name.to_lowercase());
    out
}

/// Küçük ekran görüntüsü; dosya değişmedikçe yeniden çözülmez.
fn thumb(p: &Path, time: SystemTime) -> Option<SharedPixelBuffer<Rgb8Pixel>> {
    type Thumbs = Vec<(PathBuf, SystemTime, SharedPixelBuffer<Rgb8Pixel>)>;
    static SEEN: Mutex<Thumbs> = Mutex::new(Vec::new());
    if let Some(b) = SEEN.lock().unwrap().iter().find(|s| s.0 == p && s.1 == time) {
        return Some(b.2.clone());
    }
    let img = crate::backdrop::open(p)?;
    let small = image::imageops::thumbnail(&img, 240, (240 * img.height() / img.width().max(1)).clamp(1, 480));
    let b = SharedPixelBuffer::clone_from_slice(small.as_raw(), small.width(), small.height());
    let mut seen = SEEN.lock().unwrap();
    seen.push((p.to_path_buf(), time, b.clone()));
    if seen.len() > 24 {
        seen.remove(0);
    }
    Some(b)
}

fn shots(dir: &Path) -> Vec<SharedPixelBuffer<Rgb8Pixel>> {
    let mut all: Vec<(SystemTime, PathBuf)> = std::fs::read_dir(dir.join("screenshots"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("png")))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    all.sort_by(|a, b| b.cmp(a));
    all.iter().filter_map(|(time, p)| thumb(p, *time)).take(3).collect()
}

/// Yalnız açık kutuların verisini diskten okur: arka plan iş parçacığında çağrılır.
pub fn collect(meta: &InstanceMeta, s: &Settings, paths: &Paths, kinds: &[Kind]) -> Data {
    let dir = InstanceStore::new(&paths.instances()).path_of(&meta.folder);
    let mut d = Data { folder: meta.folder.clone(), ..Default::default() };
    for k in kinds {
        match k {
            Kind::Tech => d.setup = crate::pack_info::setup(meta, s, paths),
            Kind::Mods => d.mods = mods(meta, &dir),
            Kind::Worlds => {
                let all = vulu_core::backups::list(paths, &dir, &meta.folder).unwrap_or_default();
                let live = all.iter().filter(|w| !w.deleted);
                d.world_count = live.clone().count();
                d.worlds = live
                    .take(SHOWN)
                    .map(|w| Pair {
                        name: w.name.clone(),
                        value: crate::ui::size_label(w.size),
                        detail: w.backups.first().map_or_else(|| t(Msg::BoxNoBackup).into(), |b| t(Msg::BoxLastBackup).replace("{}", &b.when)),
                    })
                    .collect();
            }
            Kind::Run => d.run = vulu_core::last_run::load(&paths.last_run(), &meta.folder),
            Kind::Servers => {}
            Kind::Time => {
                let e = vulu_core::playtime::entry(&paths.playtime(), &meta.folder);
                (d.seconds, d.sessions) = (e.seconds, e.sessions);
                d.last_played = std::fs::metadata(dir.join("logs/latest.log")).and_then(|m| m.modified()).ok().map(vulu_core::backups::local_time);
            }
            Kind::Shots => d.shots = shots(&dir),
        }
    }
    d
}

/// "40 sn", "12 dk", "12 sa 32 dk".
fn duration(secs: u64) -> String {
    match (secs / 3600, secs / 60 % 60) {
        (0, 0) => t(Msg::BoxDurSec).replace("{}", &secs.to_string()),
        (0, m) => t(Msg::BoxDurMin).replace("{}", &m.to_string()),
        (h, m) => t(Msg::BoxDurHour).replace("{h}", &h.to_string()).replace("{m}", &m.to_string()),
    }
}

/// Sürüklenen kutu ve tutulduğu yer (kutunun üst kenarından).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Drag {
    pub kind: Kind,
    pub grab: f32,
    pub y: f32,
}

#[derive(Debug, Clone, Default)]
pub struct Boxes {
    pub kinds: Vec<Kind>,
    pub edit: bool,
    pub pick: bool,
    pub search: bool,
    pub filter: String,
    pub data: Data,
    pub drag: Option<Drag>,
    /// Paketin diskteki hâli değişmiş olabilir: artınca veri yeniden okunur.
    pub stale: u64,
    /// Son istenen okuma (paket, `stale`, Java ayarı, kutular).
    pub(crate) asked: Option<(String, u64, String, Vec<Kind>)>,
    pub(crate) servers_asked: Option<Instant>,
}

pub const GAP: f32 = 10.0;
const HEAD: f32 = 34.0;
const PAD: f32 = 6.0;
const LINE: f32 = 26.0;
const PAIR: f32 = 40.0;
pub const MOD_LINE: f32 = 25.0;
const FIELD: f32 = 34.0;
/// Mod kutusunun, sütun kaymaya başlamadan önceki en küçük boyu.
const MODS_MIN: f32 = 126.0;

/// Sunucu durumu en çok bu sıklıkta yeniden sorulur.
const SERVERS_EVERY: Duration = Duration::from_secs(300);

/// Kutunun sütundaki yeri.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Place {
    pub on: bool,
    pub y: f32,
    pub h: f32,
}

impl Home {
    /// Teknik kutusunun satırları (veri henüz gelmediyse boş).
    pub fn box_tech(&self) -> Vec<Row> {
        let b = &self.boxes;
        if !self.box_ready() || b.data.setup.is_empty() {
            return vec![];
        }
        let mut rows = b.data.setup.clone();
        crate::ui::add_memory(&mut rows, self);
        rows.push((t(Msg::InfoDisk).into(), b.data.disk.clone().unwrap_or_else(|| "…".into())));
        rows
    }

    /// Eldeki veri seçili paketin mi.
    fn box_ready(&self) -> bool {
        self.current().is_some_and(|c| c.folder == self.boxes.data.folder)
    }

    pub fn box_run(&self) -> Vec<Row> {
        let Some(r) = self.boxes.data.run.as_ref().filter(|_| self.box_ready()) else { return vec![] };
        let result = match (r.crashed, r.code) {
            (false, _) => t(Msg::BoxRunOk).to_string(),
            (true, Some(c)) if c != 0 => t(Msg::BoxRunCode).replace("{}", &c.to_string()),
            _ => t(Msg::BoxRunBad).to_string(),
        };
        let when = vulu_core::backups::local_time(UNIX_EPOCH + Duration::from_secs(r.ended));
        let mut rows = vec![(t(Msg::BoxRunResult).into(), result), (t(Msg::BoxRunWhen).into(), when), (t(Msg::BoxRunTook).into(), duration(r.seconds))];
        if let Some((w, e)) = r.issues {
            rows.push((t(Msg::BoxRunIssues).into(), format!("{w} / {e}")));
        }
        rows
    }

    pub fn box_time(&self) -> Vec<Row> {
        let d = &self.boxes.data;
        if !self.box_ready() || (d.sessions == 0 && d.seconds == 0) {
            return vec![];
        }
        let mut rows = vec![(t(Msg::BoxTimeTotal).into(), duration(d.seconds)), (t(Msg::BoxTimeSessions).into(), d.sessions.to_string())];
        rows.extend(d.last_played.clone().map(|l| (t(Msg::BoxTimeLast).into(), l)));
        rows
    }

    pub fn box_mods(&self) -> Vec<&ModLine> {
        let q = self.boxes.filter.trim().to_lowercase();
        let ready = self.box_ready();
        self.boxes.data.mods.iter().filter(|m| ready && (q.is_empty() || m.name.to_lowercase().contains(&q))).collect()
    }

    pub fn box_worlds(&self) -> &[Pair] {
        if self.box_ready() { &self.boxes.data.worlds } else { &[] }
    }

    pub fn box_shots(&self) -> &[SharedPixelBuffer<Rgb8Pixel>] {
        if self.box_ready() { &self.boxes.data.shots } else { &[] }
    }

    pub fn box_servers(&self) -> Vec<Pair> {
        let c = &self.community;
        c.servers
            .iter()
            .take(SHOWN)
            .map(|s| {
                let (status, online) = crate::community::status_text(c.status.get(&s.id));
                Pair { name: s.name.clone(), value: status, detail: if online { s.address.clone() } else { String::new() } }
            })
            .collect()
    }

    /// Kutunun içeriğine göre boyu. Mod listesininki tavandır: kalan boşluğa göre kısalır.
    fn box_height(&self, k: Kind) -> f32 {
        let rows = |n: usize, h: f32| if n == 0 { LINE } else { n as f32 * h };
        HEAD + PAD
            + match k {
                Kind::Tech => rows(self.box_tech().len(), LINE),
                Kind::Run => rows(self.box_run().len(), LINE),
                Kind::Time => rows(self.box_time().len(), LINE),
                Kind::Worlds => rows(self.box_worlds().len(), PAIR),
                Kind::Servers => rows(self.box_servers().len(), PAIR),
                Kind::Shots => rows(self.box_shots().len().min(1), 52.0),
                Kind::Mods => {
                    // arama sonucu azalınca kutu küçülüp zıplamasın: boy bütün listeye göre
                    let n = if self.box_ready() { self.boxes.data.mods.len() } else { 0 };
                    rows(n, MOD_LINE) + if self.boxes.search { FIELD } else { 0.0 }
                }
            }
    }

    /// Her kutunun yeri (`Kind::ALL` sırasıyla) ve sütunun toplam boyu; `room`: sütunun görünen boyu.
    pub fn box_places(&self, room: f32) -> ([Place; 7], f32) {
        let mut out = [Place::default(); 7];
        let kinds = &self.boxes.kinds;
        let heights: Vec<f32> = kinds.iter().map(|k| self.box_height(*k)).collect();
        let others: f32 = kinds.iter().zip(&heights).filter(|(k, _)| **k != Kind::Mods).map(|(_, h)| h + GAP).sum();
        let mut y = 0.0;
        for (k, h) in kinds.iter().zip(heights) {
            let h = if *k == Kind::Mods { h.min((room - others).max(MODS_MIN)) } else { h };
            out[*k as usize] = Place { on: true, y, h };
            y += h + GAP;
        }
        (out, (y - GAP).max(0.0))
    }

    pub fn on_boxes_edit(&mut self, on: bool) {
        let b = &mut self.boxes;
        (b.edit, b.pick, b.drag) = (on, false, None);
        (b.search, b.filter) = (false, String::new());
    }

    fn save_boxes(&self) -> Option<Cmd> {
        Some(Cmd::SaveBoxes(self.boxes.kinds.iter().map(|k| k.id().to_string()).collect()))
    }

    /// Kutuyu ekler (sona) ya da kaldırır.
    pub fn on_box_toggle(&mut self, i: usize) -> Option<Cmd> {
        let k = *Kind::ALL.get(i)?;
        let kinds = &mut self.boxes.kinds;
        match kinds.iter().position(|x| *x == k) {
            Some(at) => {
                kinds.remove(at);
            }
            None => kinds.push(k),
        }
        self.save_boxes()
    }

    /// Fare `y`'de basıldı: oradaki kutu tutulur.
    pub fn on_box_grab(&mut self, y: f32, room: f32) {
        let places = self.box_places(room).0;
        self.boxes.drag = Kind::ALL.into_iter().find_map(|kind| {
            let p = places[kind as usize];
            (p.on && y >= p.y && y < p.y + p.h).then_some(Drag { kind, grab: y - p.y, y: p.y })
        });
    }

    /// Tutulan kutu fareyi izler; komşusunun ortasını geçince yer değiştirirler.
    pub fn on_box_drag(&mut self, y: f32, room: f32) {
        let Some(mut d) = self.boxes.drag else { return };
        let (places, total) = self.box_places(room);
        let h = places[d.kind as usize].h;
        d.y = (y - d.grab).clamp(0.0, (total - h).max(0.0));
        self.boxes.drag = Some(d);
        let Some(from) = self.boxes.kinds.iter().position(|k| *k == d.kind) else { return };
        // öteki kutuların, sürüklenen yokken dizildiği sıradaki yeri
        let (mut to, mut top) = (0, 0.0);
        for k in self.boxes.kinds.iter().filter(|k| **k != d.kind) {
            let p = places[*k as usize];
            if d.y > top + p.h / 2.0 {
                to += 1;
            }
            top += p.h + GAP;
        }
        if to != from {
            self.boxes.kinds.remove(from);
            self.boxes.kinds.insert(to, d.kind);
        }
    }

    pub fn on_box_drop(&mut self) -> Option<Cmd> {
        self.boxes.drag.take()?;
        self.save_boxes()
    }

    pub fn on_box_search(&mut self) {
        let b = &mut self.boxes;
        if !b.kinds.contains(&Kind::Mods) {
            return;
        }
        (b.search, b.filter) = (!b.search, String::new());
    }

    /// Kutunun okuna basıldı ve karşılığı bir dosya ya da klasör.
    pub fn on_box_open(&self, i: usize) -> Option<Cmd> {
        let folder = self.current()?.folder.clone();
        match Kind::ALL.get(i)? {
            Kind::Run => Some(Cmd::OpenInside { folder, sub: "logs/latest.log" }),
            Kind::Shots => Some(Cmd::OpenInside { folder, sub: "screenshots" }),
            _ => None,
        }
    }

    /// Kutuların verisi eskidiyse okunur. Pakette iş sürerken beklenir: dosyalar zaten değişiyor.
    pub fn boxes_sync(&mut self) -> Vec<Cmd> {
        let mut cmds = vec![];
        let Some(cur) = self.current() else { return cmds };
        if self.boxes.kinds.is_empty() {
            return cmds;
        }
        let java = format!("{:?}{}{}", cur.game, self.settings.java_custom, self.settings.java_path);
        let folder = cur.folder.clone();
        if self.boxes.kinds.contains(&Kind::Servers)
            && self.screen == Screen::Home
            && self.online
            && self.modal != Modal::Servers
            && self.boxes.servers_asked.is_none_or(|a| a.elapsed() > SERVERS_EVERY)
        {
            self.boxes.servers_asked = Some(Instant::now());
            cmds.push(Cmd::LoadServers);
        }
        let mut kinds = self.boxes.kinds.clone();
        kinds.sort_by_key(|k| *k as usize);
        let want = (folder, self.boxes.stale, java, kinds);
        if self.boxes.asked.as_ref() == Some(&want) || (self.job.is_some() && self.boxes.asked.as_ref().is_some_and(|a| a.0 == want.0)) {
            return cmds;
        }
        self.boxes.asked = Some(want.clone());
        cmds.push(Cmd::LoadBoxes { folder: want.0, kinds: want.3 });
        cmds
    }

    pub fn apply_boxes(&mut self, mut d: Data) {
        if self.current().is_none_or(|c| c.folder != d.folder) {
            return;
        }
        // boyut yeniden ölçülürken eskisi durur
        if d.folder == self.boxes.data.folder {
            d.disk = self.boxes.data.disk.take();
        }
        self.boxes.data = d;
    }

    pub fn apply_box_disk(&mut self, folder: &str, size: u64) {
        if self.boxes.data.folder == folder {
            self.boxes.data.disk = Some(crate::ui::size_label(size));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home(kinds: &[Kind], mods: usize) -> Home {
        let mut h = Home { instances: vec![crate::state::InstanceView { folder: "p".into(), ..Default::default() }], ..Default::default() };
        h.boxes.kinds = kinds.to_vec();
        h.boxes.data = Data {
            folder: "p".into(),
            setup: (0..4).map(|i| (format!("ad{i}"), "x".into())).collect(),
            mods: (0..mods).map(|i| ModLine { name: format!("Mod {i}"), version: "1".into(), on: true }).collect(),
            ..Default::default()
        };
        h
    }

    #[test]
    fn saved_choice_survives_unknown_and_repeated_names() {
        assert_eq!(parse(None), Kind::DEFAULT);
        let ids = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(parse(Some(&ids(&["time", "yok", "tech", "time"]))), [Kind::Time, Kind::Tech]);
        assert_eq!(parse(Some(&[])), [], "hepsi kaldırıldıysa boş kalır");
    }

    #[test]
    fn durations_keep_the_minutes() {
        assert_eq!([40, 125, 4980, 45120].map(duration), ["40 sn", "2 dk", "1 sa 23 dk", "12 sa 32 dk"]);
    }

    #[test]
    fn mod_list_takes_the_space_left() {
        let h = home(&[Kind::Mods, Kind::Tech], 200);
        let (p, total) = h.box_places(500.0);
        assert_eq!(total, 500.0);
        assert_eq!((p[1].y, p[0].y), (0.0, p[1].h + GAP));
        assert!(!p[2].on);
        // yer kalmayınca küçülmeyi bırakır, sütun kayar
        let (p, total) = h.box_places(150.0);
        assert!(p[1].h == MODS_MIN && total > 150.0);
        // az mod: kutu içeriği kadar
        assert_eq!(home(&[Kind::Mods], 2).box_places(500.0).0[1].h, HEAD + PAD + 2.0 * MOD_LINE);
    }

    #[test]
    fn dragging_swaps_once_and_is_saved_on_drop() {
        let mut h = home(&[Kind::Tech, Kind::Mods, Kind::Run], 4);
        let room = 600.0;
        h.on_box_grab(5.0, room);
        let below = h.box_places(room).0[1].h;
        h.on_box_drag(5.0 + below / 2.0 - 1.0, room);
        assert_eq!(h.boxes.kinds, [Kind::Tech, Kind::Mods, Kind::Run]);
        for _ in 0..3 {
            h.on_box_drag(5.0 + below / 2.0 + 1.0, room);
            assert_eq!(h.boxes.kinds, [Kind::Mods, Kind::Tech, Kind::Run], "aynı yerde gidip gelmez");
        }
        h.on_box_drag(9000.0, room);
        assert_eq!(h.boxes.kinds, [Kind::Mods, Kind::Run, Kind::Tech]);
        assert!(matches!(h.on_box_drop(), Some(Cmd::SaveBoxes(v)) if v == ["mods", "run", "tech"]));
        assert!(h.on_box_drop().is_none(), "tutulmadan bırakma bir şey yazmaz");
        // kutuların dışı tutulmaz
        h.on_box_grab(9000.0, room);
        assert!(h.boxes.drag.is_none());
    }

    #[test]
    fn data_is_read_once_until_something_changes() {
        let mut h = home(&[Kind::Tech], 0);
        assert!(matches!(&h.boxes_sync()[..], [Cmd::LoadBoxes { folder, .. }] if folder == "p"));
        assert!(h.boxes_sync().is_empty());
        h.boxes.stale += 1;
        assert_eq!(h.boxes_sync().len(), 1);
        h.on_box_toggle(Kind::Mods as usize);
        assert!(matches!(&h.boxes_sync()[..], [Cmd::LoadBoxes { kinds, .. }] if kinds == &[Kind::Tech, Kind::Mods]));
        h.on_box_toggle(0);
        h.on_box_toggle(1);
        assert!(h.boxes_sync().is_empty(), "kutu yokken diske bakılmaz");
        // başka paketin geç gelen verisi gösterilmez
        h.apply_boxes(Data { folder: "eski".into(), ..Default::default() });
        assert_eq!(h.boxes.data.folder, "p");
    }

    #[test]
    fn collect_reads_the_pack_from_disk() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::under(dir.path());
        let pack = paths.instances().join("p");
        std::fs::create_dir_all(pack.join("mods/1.7.10")).unwrap();
        std::fs::write(pack.join("mods/Alfa-1.jar"), "x").unwrap();
        std::fs::write(pack.join("mods/beta.jar.disabled"), "x").unwrap();
        std::fs::write(pack.join("mods/1.7.10/eski.jar"), "x").unwrap();
        std::fs::write(pack.join("mods/not.txt"), "x").unwrap();
        let meta = InstanceMeta { folder: "p".into(), mc_version: "1.7.10".into(), ..Default::default() };
        let d = collect(&meta, &Settings::default(), &paths, &Kind::ALL);
        assert_eq!(d.mods.iter().map(|m| (m.name.as_str(), m.on)).collect::<Vec<_>>(), [("Alfa-1", true), ("beta", false), ("eski", true)]);
        assert!(d.setup.iter().any(|r| r.1 == "1.7.10"));
        assert!(d.worlds.is_empty() && d.run.is_none() && d.shots.is_empty());
        assert!(collect(&meta, &Settings::default(), &paths, &[Kind::Tech]).mods.is_empty(), "kapalı kutu okunmaz");
    }
}
