//! Topluluk ve Sunucular katmanlarının durumu (kim oynuyor, arkadaşlar, sunucu durumu, Katıl, sohbet) ve çizimi.
//! Yoklama: katman açıkken arayüz 3 sn'de bir `on_tick` çağırır (SSE yok, C# gibi).

use std::collections::HashMap;
use std::rc::Rc;

use slint::{ModelRc, VecModel};
use vulu_auth::community::{ChatFrom, ChatLine, ChatPage, FriendAction, Friends, Presence, ServerInfo};
use vulu_net::ping::ServerStatus;

use crate::controller::Cmd;
use crate::messages::{Msg, t};
use crate::notify::{Note, Opens};
use crate::state::{Home, Join, Modal, Screen};
use crate::{ChatRow, CommunityView, MainWindow, PersonRow, ServerRow, ServersView};

/// Arayüz yoklama aralığı.
pub const TICK: std::time::Duration = std::time::Duration::from_secs(3);
/// Kim oynuyor listesi kaç turda bir yenilenir (15 × 3 sn = 45 sn).
const PEOPLE_EVERY: u32 = 15;
/// Bellekte tutulan en çok sohbet satırı.
const CHAT_KEEP: usize = 500;

#[derive(Debug, Clone, Default)]
pub struct CommunityState {
    /// 0 kim oynuyor, 1 arkadaşlar.
    pub tab: usize,
    pub people: Vec<Presence>,
    pub friends: Friends,
    /// Bilinen gelen istekler; `None`: ilk liste gelmedi (açılışta bekleyenler için bildirim yok).
    known_requests: Option<Vec<String>>,
    pub loaded: bool,
    pub error: Option<String>,
    /// Arkadaşlık işlemi sürüyor.
    pub friend_busy: bool,
    /// Son arkadaşlık işleminin sonucu (başarılı mı, metin).
    pub friend_msg: Option<(bool, String)>,
    /// İstek gönderilince artar (ad alanı temizlenir).
    pub friend_rev: u64,
    ticks: u32,
    pub servers: Vec<ServerInfo>,
    pub servers_loaded: bool,
    pub servers_error: Option<String>,
    /// Sunucu kimliği → durum (yoksa soruluyor).
    pub status: HashMap<String, Result<ServerStatus, String>>,
    pub sel: usize,
    /// Sohbeti gösterilen sunucu.
    pub chat_for: Option<String>,
    pub chat: Vec<ChatLine>,
    pub chat_seq: u64,
    pub chat_more: bool,
    pub chat_loading: bool,
    pub chat_sending: bool,
    pub chat_msg: Option<String>,
    /// Gönderim başarılı olunca artar (yazı alanı temizlenir).
    pub draft_rev: u64,
    pub join_msg: Option<String>,
    /// Her değişiklikte artar (görünüm yalnız değişince yeniden kurulur).
    pub rev: u64,
}

/// Topluluk güncellemeleri (denetleyiciden).
#[derive(Debug, Clone)]
pub enum CommunityUpdate {
    People(Result<(Vec<Presence>, Friends), String>),
    /// Arka planda yenilenen arkadaş listesi (yeni istek var mı).
    Friends(Friends),
    /// Arkadaşlık işlemi bitti; başarılıysa yenilenen liste.
    Friend { action: FriendAction, name: String, result: Result<Friends, String> },
    Servers(Result<Vec<ServerInfo>, String>),
    Status { id: String, result: Result<ServerStatus, String> },
    Chat { id: String, from: ChatFrom, result: Result<ChatPage, String> },
    ChatSent { id: String, result: Result<(), String> },
}

/// Çevrimiçi birinin ne yaptığı ("vulu SMP · 1.21.1 Fabric · oyun.vulu").
pub fn presence_detail(p: &Presence) -> String {
    match p.state.as_str() {
        "playing" => {
            let mut parts = vec![if p.instance.is_empty() { "Minecraft".to_string() } else { p.instance.clone() }];
            let ver = [p.mc_version.as_str(), p.loader.as_str()].iter().filter(|s| !s.is_empty() && **s != "vanilla").cloned().collect::<Vec<_>>().join(" ");
            if !ver.is_empty() {
                parts.push(ver);
            }
            if !p.server.is_empty() {
                parts.push(p.server.clone());
            }
            parts.join(" · ")
        }
        "launcher" => t(Msg::PresenceLauncher).into(),
        _ => t(Msg::PresenceOnline).into(),
    }
}

impl Home {
    fn community_ready(&self) -> bool {
        self.screen == Screen::Home && self.online
    }

    /// Topluluk katmanı açıldı.
    pub(crate) fn on_community_open(&mut self) -> Option<Cmd> {
        self.community.rev += 1;
        self.community.ticks = 0;
        self.community.error = None;
        if !self.community_ready() {
            self.community.error = Some(t(Msg::CommunityOffline).into());
            return None;
        }
        Some(Cmd::LoadCommunity)
    }

    pub fn on_community_tab(&mut self, i: usize) {
        self.community.rev += 1;
        self.community.tab = i.min(1);
        self.community.friend_msg = None;
    }

    /// Arkadaşlık isteği gönder, kabul et, reddet/geri al ya da arkadaşlıktan çıkar.
    pub fn on_friend(&mut self, action: FriendAction, name: &str) -> Option<Cmd> {
        let name = name.trim();
        if name.is_empty() || self.community.friend_busy || !self.community_ready() {
            return None;
        }
        let c = &mut self.community;
        c.rev += 1;
        let same = |l: &[String]| l.iter().any(|n| n.eq_ignore_ascii_case(name));
        let refused = match action {
            FriendAction::Add if self.account.as_deref().is_some_and(|me| me.eq_ignore_ascii_case(name)) => Some(t(Msg::FriendSelf).to_string()),
            FriendAction::Add if same(&c.friends.friends) => Some(t(Msg::FriendAlready).replace("{}", name)),
            FriendAction::Add if same(&c.friends.outgoing) => Some(t(Msg::FriendPending).replace("{}", name)),
            _ => None,
        };
        if let Some(text) = refused {
            c.friend_msg = Some((false, text));
            return None;
        }
        c.friend_busy = true;
        c.friend_msg = None;
        Some(Cmd::Friend { action, name: name.into() })
    }

    /// Sunucular katmanı açıldı.
    pub(crate) fn on_servers_open(&mut self) -> Option<Cmd> {
        self.community.rev += 1;
        let c = &mut self.community;
        c.join_msg = None;
        c.chat_msg = None;
        c.servers_error = None;
        if !(self.screen == Screen::Home && self.online) {
            self.community.servers_error = Some(t(Msg::ServersOffline).into());
            return None;
        }
        self.community.status.clear();
        Some(Cmd::LoadServers)
    }

    pub fn on_servers_refresh(&mut self) -> Option<Cmd> {
        if self.modal != Modal::Servers {
            return None;
        }
        self.on_servers_open()
    }

    /// Katman kapanınca sohbet bırakılır (yoklama durur).
    pub(crate) fn on_community_closed(&mut self) {
        self.community.rev += 1;
        self.community.chat_for = None;
        self.community.chat.clear();
        self.community.chat_seq = 0;
        self.community.chat_loading = false;
    }

    /// Arayüz zamanlayıcısı (3 sn): açık katmanın verisini yeniler.
    pub fn on_tick(&mut self) -> Option<Cmd> {
        if !self.community_ready() {
            return None;
        }
        match self.modal {
            Modal::Community => {
                self.community.ticks += 1;
                (self.community.ticks.is_multiple_of(PEOPLE_EVERY)).then_some(Cmd::LoadCommunity)
            }
            Modal::Servers => {
                let c = &mut self.community;
                let id = c.chat_for.clone()?;
                if c.chat_loading {
                    return None;
                }
                c.chat_loading = true;
                let from = if c.chat_seq == 0 { ChatFrom::Latest } else { ChatFrom::After(c.chat_seq) };
                Some(Cmd::LoadChat { id, from })
            }
            _ => None,
        }
    }

    pub fn on_select_server(&mut self, i: usize) -> Option<Cmd> {
        self.community.rev += 1;
        let s = self.community.servers.get(i)?.clone();
        let c = &mut self.community;
        c.sel = i;
        c.join_msg = None;
        c.chat_msg = None;
        if c.chat_for.as_deref() == Some(s.id.as_str()) {
            return None;
        }
        c.chat.clear();
        c.chat_seq = 0;
        c.chat_more = false;
        if !s.chat {
            c.chat_for = None;
            return None;
        }
        c.chat_for = Some(s.id.clone());
        c.chat_loading = true;
        Some(Cmd::LoadChat { id: s.id, from: ChatFrom::Latest })
    }

    pub fn on_chat_older(&mut self) -> Option<Cmd> {
        let c = &mut self.community;
        let id = c.chat_for.clone()?;
        let oldest = c.chat.first()?.seq;
        if c.chat_loading || !c.chat_more {
            return None;
        }
        c.chat_loading = true;
        Some(Cmd::LoadChat { id, from: ChatFrom::Before(oldest) })
    }

    pub fn on_chat_send(&mut self, text: &str) -> Option<Cmd> {
        self.community.rev += 1;
        let c = &mut self.community;
        let id = c.chat_for.clone()?;
        let text = text.trim();
        if text.is_empty() || c.chat_sending {
            return None;
        }
        if text.chars().count() > 200 {
            c.chat_msg = Some(t(Msg::ChatTooLong).into());
            return None;
        }
        c.chat_sending = true;
        c.chat_msg = None;
        Some(Cmd::SendChat { id, text: text.to_string() })
    }

    /// Katıl düğmesi.
    pub fn on_join(&mut self, i: usize) -> Option<Cmd> {
        let s = self.community.servers.get(i)?.clone();
        self.community.rev += 1;
        self.community.join_msg = None;
        match self.join_with(&s.address, s.pack_id.as_deref(), &s.mc_version) {
            Ok(cmd) => cmd,
            Err(m) => {
                self.community.join_msg = Some(m);
                None
            }
        }
    }

    /// Sunucuya katıl: paketi varsa o paketin instance'ıyla (kuruluysa); paketsiz sunucuda Minecraft sürümüne uyan
    /// instance'la (seçili uyuyorsa o), sürüm bilinmiyorsa seçiliyle oyunu sunucuya bağlanarak açar.
    /// Hata metni kullanıcıya gösterilir.
    pub(crate) fn join_with(&mut self, address: &str, pack: Option<&str>, mc: &str) -> Result<Option<Cmd>, String> {
        let address = address.trim();
        let (host, _) = vulu_net::ping::split_address(address);
        if !vulu_net::ping::valid_host(&host) {
            return Err(t(Msg::JoinBadAddress).into());
        }
        let found = match pack {
            Some(pack) => self.instances.iter().position(|v| v.pack_id.as_deref() == Some(pack)).ok_or(Msg::JoinNeedPack),
            None if self.instances.is_empty() => Err(Msg::JoinNoInstance),
            None if mc.is_empty() || self.instances.get(self.selected).is_some_and(|v| v.mc == mc) => Ok(self.selected),
            None => self.instances.iter().position(|v| v.mc == mc).ok_or(Msg::JoinNoVersion),
        };
        let idx = found.map_err(|m| t(m).replace("{}", mc))?;
        if self.locked_for(&self.instances[idx].folder) {
            return Err(t(Msg::JoinBusy).into());
        }
        let before = self.selected;
        self.select(idx);
        self.join_to = Some(Join::Server(address.to_string()));
        let cmd = self.play_flow();
        if cmd.is_none() && !matches!(self.modal, Modal::UpdatePrompt | Modal::Manual) {
            self.join_to = None;
            self.select(before);
        }
        Ok(cmd)
    }

    /// Sunucu kısayolu (masaüstüne, `--join`). Sunucudan gelen değerler denetlenir: adres geçerli ana makine, paket ve
    /// sürüm yalnız `[A-Za-z0-9._-]` ve `-` ile başlamaz.
    pub fn on_server_shortcut(&mut self, i: usize) -> Option<Cmd> {
        let s = self.community.servers.get(i)?.clone();
        self.community.rev += 1;
        let plain = |v: &str| !v.is_empty() && !v.starts_with('-') && v.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
        let address = s.address.trim();
        let (host, _) = vulu_net::ping::split_address(address);
        if !vulu_net::ping::valid_host(&host) || address.starts_with('-') || s.pack_id.as_deref().is_some_and(|p| !plain(p)) {
            self.community.join_msg = Some(t(Msg::JoinBadAddress).into());
            return None;
        }
        let mut args = vec!["--join".to_string(), address.to_string()];
        if let Some(p) = &s.pack_id {
            args.extend(["--pack".to_string(), p.clone()]);
        }
        if plain(&s.mc_version) {
            args.extend(["--mc".to_string(), s.mc_version.clone()]);
        }
        Some(Cmd::Shortcut { name: s.name.clone(), args, icon_of: None })
    }

    /// Yeni arkadaş listesi; önceki listede olmayan her gelen istek için bildirim.
    fn set_friends(&mut self, friends: Friends) {
        let c = &mut self.community;
        if let Some(known) = &c.known_requests {
            for n in friends.incoming.iter().filter(|n| !known.contains(n)) {
                self.notes.push(Note { title: t(Msg::FriendRequest).into(), body: t(Msg::FriendRequestFrom).replace("{}", n), opens: Opens::Friends });
            }
        }
        c.known_requests = Some(friends.incoming.clone());
        c.friends = friends;
    }

    pub(crate) fn apply_community(&mut self, u: CommunityUpdate) {
        if let CommunityUpdate::Friends(f) = u {
            if f != self.community.friends || self.community.known_requests.is_none() {
                self.community.rev += 1;
                self.set_friends(f);
            }
            return;
        }
        if let CommunityUpdate::People(Ok((_, f))) | CommunityUpdate::Friend { result: Ok(f), .. } = &u {
            self.set_friends(f.clone());
        }
        let c = &mut self.community;
        c.rev += 1;
        match u {
            CommunityUpdate::Friends(_) => {}
            CommunityUpdate::People(Ok((people, _))) => {
                c.people = people;
                c.loaded = true;
                c.error = None;
            }
            CommunityUpdate::People(Err(e)) => c.error = Some(e),
            CommunityUpdate::Friend { action, name, result } => {
                c.friend_busy = false;
                match result {
                    Ok(friends) => {
                        let now_friend = friends.friends.iter().any(|f| f.eq_ignore_ascii_case(&name));
                        // iki taraf da istek gönderdiyse sunucu doğrudan arkadaş yapabilir: metin yeni listeye göre
                        let text = match action {
                            FriendAction::Add | FriendAction::Accept if now_friend => Some(Msg::FriendNow),
                            FriendAction::Add => Some(Msg::FriendSent),
                            _ => None,
                        };
                        c.friend_msg = text.map(|m| (true, t(m).replace("{}", &name)));
                        if action == FriendAction::Add {
                            c.friend_rev += 1;
                        }
                    }
                    Err(e) => c.friend_msg = Some((false, e)),
                }
            }
            CommunityUpdate::Servers(Ok(list)) => {
                let keep = c.servers.get(c.sel).map(|s| s.id.clone());
                c.servers = list;
                c.servers_loaded = true;
                c.servers_error = None;
                c.sel = keep.and_then(|id| c.servers.iter().position(|s| s.id == id)).unwrap_or(0);
                if c.chat_for.as_ref().is_some_and(|id| !c.servers.iter().any(|s| &s.id == id && s.chat)) {
                    c.chat_for = None;
                    c.chat.clear();
                    c.chat_seq = 0;
                }
            }
            CommunityUpdate::Servers(Err(e)) => c.servers_error = Some(e),
            CommunityUpdate::Status { id, result } => {
                c.status.insert(id, result);
            }
            CommunityUpdate::Chat { id, from, result } => {
                if c.chat_for.as_deref() != Some(id.as_str()) {
                    return;
                }
                c.chat_loading = false;
                match result {
                    Err(e) => c.chat_msg = Some(e),
                    Ok(page) => merge_chat(c, from, page),
                }
            }
            CommunityUpdate::ChatSent { id, result } => {
                c.chat_sending = false;
                if c.chat_for.as_deref() != Some(id.as_str()) {
                    return;
                }
                match result {
                    Ok(()) => c.draft_rev += 1,
                    Err(e) => c.chat_msg = Some(e),
                }
            }
        }
    }
}

fn merge_chat(c: &mut CommunityState, from: ChatFrom, page: ChatPage) {
    c.chat_msg = None;
    match from {
        ChatFrom::Latest => {
            c.chat = page.messages;
            c.chat_more = page.more;
            c.chat_seq = page.seq;
        }
        ChatFrom::After(_) => {
            // Sunucu yeniden başladıysa sıra baştan: bir sonraki turda en son satırlar alınır
            if page.seq < c.chat_seq {
                c.chat.clear();
                c.chat_seq = 0;
                return;
            }
            let last = c.chat.last().map_or(0, |l| l.seq);
            let before = c.chat.len();
            c.chat.extend(page.messages.into_iter().filter(|m| m.seq > last));
            c.chat_seq = page.seq;
            // eski satırlar yüklendiyse yeni satır gelmedikçe kırpılmaz
            if c.chat.len() == before {
                return;
            }
        }
        ChatFrom::Before(_) => {
            let first = c.chat.first().map_or(u64::MAX, |l| l.seq);
            let mut older: Vec<ChatLine> = page.messages.into_iter().filter(|m| m.seq < first).collect();
            older.append(&mut c.chat);
            c.chat = older;
            c.chat_more = page.more;
            return;
        }
    }
    if c.chat.len() > CHAT_KEEP {
        let cut = c.chat.len() - CHAT_KEEP;
        c.chat.drain(..cut);
        c.chat_more = true;
    }
}

fn model<T: Clone + 'static>(v: Vec<T>) -> ModelRc<T> {
    ModelRc::from(Rc::new(VecModel::from(v)))
}

pub fn community_view(h: &Home) -> CommunityView {
    let c = &h.community;
    let me = h.account.as_deref().unwrap_or("");
    let mut people: Vec<&Presence> = c.people.iter().filter(|p| !p.username.eq_ignore_ascii_case(me)).collect();
    people.sort_by_key(|p| (!p.friend, p.state != "playing", p.username.to_lowercase()));
    // mesaj: arkadaşlara ve daha önce yazışılan kişilere (cevap yazılabilsin)
    let talked = |n: &str| h.dm.peers.iter().any(|p| p.eq_ignore_ascii_case(n));
    let unread = |n: &str| h.dm.unread.iter().find(|(p, _)| p.eq_ignore_ascii_case(n)).map_or(0, |(_, c)| *c as i32);
    let people: Vec<PersonRow> = people
        .iter()
        .map(|p| PersonRow {
            name: p.username.clone().into(),
            detail: presence_detail(p).into(),
            friend: p.friend,
            active: p.state == "playing",
            can_dm: p.friend || talked(&p.username),
            unread: unread(&p.username),
            kind: 0,
        })
        .collect();
    // arkadaşlar sekmesi: arkadaşlar ve arkadaş olmayan yazışılan kişiler
    let is_friend = |n: &str| c.friends.friends.iter().any(|f| f.eq_ignore_ascii_case(n));
    let others = h.dm.peers.iter().filter(|p| !is_friend(p) && !p.eq_ignore_ascii_case(me));
    let mut friends: Vec<PersonRow> = c
        .friends
        .friends
        .iter()
        .chain(others)
        .map(|f| {
            let friend = is_friend(f);
            let (detail, active) = match c.people.iter().find(|p| p.username.eq_ignore_ascii_case(f)) {
                Some(p) => (presence_detail(p), true),
                None => (t(Msg::PresenceOffline).to_string(), false),
            };
            PersonRow { name: f.clone().into(), detail: detail.into(), friend, active, can_dm: true, unread: unread(f), kind: 0 }
        })
        .collect();
    friends.sort_by_key(|r| (r.unread == 0, !r.active, r.name.to_lowercase()));
    // gelen istekler en üstte, gönderilenler en altta
    let request = |n: &String, kind: i32, m: Msg| PersonRow { name: n.clone().into(), detail: t(m).into(), kind, ..Default::default() };
    let friends: Vec<PersonRow> = (c.friends.incoming.iter().map(|n| request(n, 1, Msg::FriendWantsYou)))
        .chain(friends)
        .chain(c.friends.outgoing.iter().map(|n| request(n, 2, Msg::FriendWaiting)))
        .collect();
    let incoming = c.friends.incoming.len();
    let (friend_ok, friend_msg) = c.friend_msg.clone().unwrap_or_default();
    CommunityView {
        tab: c.tab as i32,
        people: model(people),
        friends: model(friends),
        incoming: incoming as i32,
        friend_busy: c.friend_busy,
        friend_msg: friend_msg.into(),
        friend_ok,
        msg: c.error.clone().unwrap_or_default().into(),
        loading: !c.loaded && c.error.is_none(),
    }
}

pub(crate) fn status_text(st: Option<&Result<ServerStatus, String>>) -> (String, bool) {
    match st {
        None => ("…".into(), false),
        Some(Ok(s)) => (format!("{}/{} · {} ms", s.players, s.max_players, s.ping_ms), true),
        Some(Err(_)) => (t(Msg::ServerDown).into(), false),
    }
}

pub fn servers_view(h: &Home) -> ServersView {
    let c = &h.community;
    let rows: Vec<ServerRow> = c
        .servers
        .iter()
        .map(|s| {
            let st = c.status.get(&s.id);
            let (status, online) = status_text(st);
            // sunucunun kendi simgesi; yoksa bağlı paketin simgesi
            let icon = st.and_then(|r| r.as_ref().ok()).and_then(|r| crate::art::favicon(&r.favicon)).or_else(|| {
                let pid = s.pack_id.as_deref()?;
                let folders: Vec<String> = h.instances.iter().filter(|i| i.pack_id.as_deref() == Some(pid)).map(|i| i.folder.clone()).collect();
                crate::art::pack_icon_of(&folders)
            });
            ServerRow { name: s.name.clone().into(), status: status.into(), online, chat: s.chat, has_icon: icon.is_some(), icon: icon.unwrap_or_default() }
        })
        .collect();
    let cur = c.servers.get(c.sel);
    let detail = cur
        .map(|s| {
            let mut lines = vec![s.address.clone()];
            if !s.description.is_empty() {
                lines.push(s.description.clone());
            }
            if let Some(Ok(st)) = c.status.get(&s.id) {
                if !st.motd.is_empty() {
                    lines.push(st.motd.clone());
                }
                if !st.version.is_empty() {
                    lines.push(st.version.clone());
                }
            }
            lines.join("\n")
        })
        .unwrap_or_default();
    let chat: Vec<ChatRow> = c
        .chat
        .iter()
        .map(|l| {
            let (who, text) = match l.kind.as_str() {
                "join" => (String::new(), t(Msg::ChatJoined).replace("{}", &l.name)),
                "leave" => (String::new(), t(Msg::ChatLeft).replace("{}", &l.name)),
                "server" => (String::new(), l.text.clone()),
                "launcher" => (format!("{} ↗", l.name), l.text.clone()),
                _ => (l.name.clone(), l.text.clone()),
            };
            ChatRow { who: who.into(), text: text.into() }
        })
        .collect();
    let error = c.servers_error.clone().or_else(|| c.join_msg.clone()).unwrap_or_default();
    ServersView {
        rows: model(rows),
        sel: c.sel as i32,
        detail: detail.into(),
        msg: error.into(),
        loading: !c.servers_loaded && c.servers_error.is_none(),
        chat_on: c.chat_for.is_some(),
        chat: model(chat),
        chat_more: c.chat_more,
        chat_msg: c.chat_msg.clone().unwrap_or_default().into(),
        chat_sending: c.chat_sending,
        can_join: cur.is_some() && !h.play_locked(),
    }
}

thread_local! {
    static DRAFT_REV: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static FRIEND_REV: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Son çizilen görünümün anahtarı: (katman, değişiklik sayacı, OYNA kilitli mi, hesap).
type DrawKey = (Modal, u64, u64, bool, Option<String>);

thread_local! {
    static DRAWN: std::cell::RefCell<Option<DrawKey>> = const { std::cell::RefCell::new(None) };
}

pub fn render(ui: &MainWindow, h: &Home) {
    ui.set_friend_requests(h.community.friends.incoming.len() as i32);
    // Görünüm yalnız katman açıkken ve bir şey değişince yeniden kurulur (oyun çıktısının her satırında değil)
    let key = (h.modal, h.community.rev, h.dm.rev, h.play_locked(), h.account.clone());
    let open = matches!(h.modal, Modal::Community | Modal::Servers);
    if open && DRAWN.with(|d| d.borrow().as_ref() != Some(&key)) {
        ui.set_community(community_view(h));
        ui.set_servers(servers_view(h));
        DRAWN.with(|d| *d.borrow_mut() = Some(key));
    } else if !open {
        DRAWN.with(|d| *d.borrow_mut() = None);
    }
    DRAFT_REV.with(|r| {
        if r.get() != h.community.draft_rev {
            r.set(h.community.draft_rev);
            ui.set_chat_draft("".into());
        }
    });
    FRIEND_REV.with(|r| {
        if r.replace(h.community.friend_rev) != h.community.friend_rev {
            ui.set_friend_draft("".into());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{InstanceView, PlayButton, Update};

    fn home() -> Home {
        let mut h = Home::default();
        h.apply(Update::LoggedIn { user: "ben".into(), online: true, can_offline: false });
        h.apply(Update::Instances(vec![
            InstanceView { folder: "kendi".into(), name: "Kendi".into(), ..Default::default() },
            InstanceView { folder: "smp".into(), name: "vulu SMP".into(), pack_id: Some("p1".into()), shared_pack: true, ..Default::default() },
        ]));
        h
    }

    fn server(id: &str, pack: Option<&str>, chat: bool) -> ServerInfo {
        ServerInfo { id: id.into(), name: id.into(), address: format!("{id}.vulu:25565"), pack_id: pack.map(Into::into), chat, ..Default::default() }
    }

    fn line(seq: u64, text: &str) -> ChatLine {
        ChatLine { seq, kind: "chat".into(), name: "ali".into(), text: text.into(), ..Default::default() }
    }

    #[test]
    fn friend_requests_are_sent_answered_and_listed() {
        let mut h = home();
        let friends = |f: &[&str], i: &[&str], o: &[&str]| {
            let v = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
            Friends { friends: v(f), incoming: v(i), outgoing: v(o) }
        };
        h.apply_community(CommunityUpdate::People(Ok((vec![], friends(&["ali"], &["veli"], &["can"])))));
        let v = community_view(&h);
        let kinds: Vec<_> = (0..3).map(|i| slint::Model::row_data(&v.friends, i).unwrap()).map(|r| (r.name.to_string(), r.kind)).collect();
        assert_eq!(kinds, [("veli".to_string(), 1), ("ali".to_string(), 0), ("can".to_string(), 2)]);
        assert_eq!(v.incoming, 1);
        // kendisi, zaten arkadaş, zaten istek gönderilmiş
        for n in ["Ben", "ALI", "can"] {
            assert!(h.on_friend(FriendAction::Add, n).is_none(), "{n}");
            assert!(h.community.friend_msg.as_ref().is_some_and(|m| !m.0));
        }
        assert!(matches!(h.on_friend(FriendAction::Add, " ece "), Some(Cmd::Friend { action: FriendAction::Add, name }) if name == "ece"));
        assert!(h.on_friend(FriendAction::Accept, "veli").is_none(), "iş sürerken ikinci istek gitmez");
        h.apply_community(CommunityUpdate::Friend { action: FriendAction::Add, name: "ece".into(), result: Err("yok".into()) });
        assert_eq!((h.community.friend_rev, h.community.friend_msg.clone()), (0, Some((false, "yok".into()))));
        h.on_friend(FriendAction::Add, "ece").unwrap();
        h.apply_community(CommunityUpdate::Friend { action: FriendAction::Add, name: "ece".into(), result: Ok(friends(&["ali"], &["veli"], &["can", "ece"])) });
        assert_eq!((h.community.friend_rev, h.community.friend_busy), (1, false));
        h.on_friend(FriendAction::Accept, "veli").unwrap();
        h.apply_community(CommunityUpdate::Friend { action: FriendAction::Accept, name: "veli".into(), result: Ok(friends(&["ali", "veli"], &[], &[])) });
        assert_eq!(h.community.friend_msg, Some((true, t(Msg::FriendNow).replace("{}", "veli"))));
    }

    #[test]
    fn only_new_requests_notify_and_the_note_opens_friends() {
        let mut h = home();
        let list = |i: &[&str]| CommunityUpdate::Friends(Friends { incoming: i.iter().map(|s| s.to_string()).collect(), ..Default::default() });
        h.apply_community(list(&["eski"]));
        assert!(h.notes.is_empty(), "açılışta bekleyen istek bildirilmez");
        h.apply_community(list(&["eski", "yeni"]));
        h.apply_community(list(&["eski", "yeni"]));
        assert_eq!(h.notes.len(), 1);
        assert!(h.notes[0].body.contains("yeni") && h.notes[0].opens == Opens::Friends);
        let n = h.notes.remove(0);
        h.on_note(&n);
        assert_eq!((h.modal, h.community.tab), (Modal::Community, 1));
        h.on_note(&Note { title: "ali".into(), body: "selam".into(), opens: Opens::Dm("ali".into()) });
        assert_eq!(h.dm.peer.as_deref(), Some("ali"));
    }

    #[test]
    fn join_picks_the_pack_instance_and_passes_the_address() {
        let mut h = home();
        h.apply_community(CommunityUpdate::Servers(Ok(vec![server("a", Some("p1"), false), server("b", None, false), server("c", Some("yok"), false)])));
        match h.on_join(0) {
            Some(Cmd::Play { folder, join, .. }) => assert_eq!((folder.as_str(), join.as_ref().and_then(Join::server)), ("smp", Some("a.vulu:25565"))),
            other => panic!("{other:?}"),
        }
        assert!(matches!(h.play, PlayButton::Busy { .. }));
        // oyun açıkken ikinci Katıl yok
        assert!(h.on_join(1).is_none());
        assert_eq!(h.community.join_msg.as_deref(), Some(t(Msg::JoinBusy)));
    }

    #[test]
    fn join_without_pack_uses_selection_and_missing_pack_is_explained() {
        let mut h = home();
        h.apply_community(CommunityUpdate::Servers(Ok(vec![server("b", None, false), server("c", Some("yok"), false)])));
        assert!(h.on_join(1).is_none());
        assert_eq!(h.community.join_msg.as_deref(), Some(t(Msg::JoinNeedPack)));
        assert!(matches!(h.on_join(0), Some(Cmd::Play { ref folder, join: Some(Join::Server(_)), .. }) if folder == "kendi"));
    }

    #[test]
    fn plain_play_clears_a_pending_join() {
        let mut h = home();
        h.instances[1].update_available = true;
        h.apply_community(CommunityUpdate::Servers(Ok(vec![server("a", Some("p1"), false)])));
        assert!(h.on_join(0).is_none(), "güncelleme sorusu açılır");
        assert_eq!(h.modal, Modal::UpdatePrompt);
        assert!(matches!(h.on_update_choice(true), Some(Cmd::Play { join: Some(Join::Server(_)), update: true, .. })));
        h.apply(Update::PlayFailed(String::new(), "x".into()));
        h.modal = Modal::None;
        h.instances[1].update_available = false;
        assert!(matches!(h.on_play(), Some(Cmd::Play { join: None, .. })));
    }

    #[test]
    fn chat_polls_appends_and_loads_older() {
        let mut h = home();
        h.modal = Modal::Servers;
        h.apply_community(CommunityUpdate::Servers(Ok(vec![server("a", None, false), server("s1", None, true)])));
        assert!(h.on_tick().is_none(), "sohbetsiz sunucuda yoklama yok");
        assert!(matches!(h.on_select_server(1), Some(Cmd::LoadChat { from: ChatFrom::Latest, .. })));
        assert!(h.on_tick().is_none(), "istek sürerken ikincisi gitmez");
        let page = ChatPage { messages: vec![line(4, "a"), line(5, "b")], seq: 5, more: true };
        h.apply_community(CommunityUpdate::Chat { id: "s1".into(), from: ChatFrom::Latest, result: Ok(page) });
        assert!(matches!(h.on_tick(), Some(Cmd::LoadChat { from: ChatFrom::After(5), .. })));
        let page = ChatPage { messages: vec![line(5, "b"), line(6, "c")], seq: 6, more: false };
        h.apply_community(CommunityUpdate::Chat { id: "s1".into(), from: ChatFrom::After(5), result: Ok(page) });
        assert_eq!(h.community.chat.iter().map(|l| l.seq).collect::<Vec<_>>(), [4, 5, 6]);
        assert!(matches!(h.on_chat_older(), Some(Cmd::LoadChat { from: ChatFrom::Before(4), .. })));
        let page = ChatPage { messages: vec![line(2, "x"), line(3, "y")], seq: 6, more: false };
        h.apply_community(CommunityUpdate::Chat { id: "s1".into(), from: ChatFrom::Before(4), result: Ok(page) });
        assert_eq!(h.community.chat.iter().map(|l| l.seq).collect::<Vec<_>>(), [2, 3, 4, 5, 6]);
        assert!(!h.community.chat_more);
        // başka sunucunun geç gelen cevabı yok sayılır
        h.apply_community(CommunityUpdate::Chat { id: "a".into(), from: ChatFrom::Latest, result: Ok(ChatPage::default()) });
        assert_eq!(h.community.chat.len(), 5);
        // sunucu yeniden başladı: sıra küçüldü → baştan
        h.apply_community(CommunityUpdate::Chat { id: "s1".into(), from: ChatFrom::After(6), result: Ok(ChatPage { seq: 1, ..Default::default() }) });
        assert!(matches!(h.on_tick(), Some(Cmd::LoadChat { from: ChatFrom::Latest, .. })));
    }

    #[test]
    fn chat_send_validates_and_clears_draft_on_success() {
        let mut h = home();
        h.modal = Modal::Servers;
        h.apply_community(CommunityUpdate::Servers(Ok(vec![server("s1", None, true)])));
        h.on_select_server(0);
        assert!(h.on_chat_send("   ").is_none());
        assert!(h.on_chat_send(&"x".repeat(201)).is_none());
        assert_eq!(h.community.chat_msg.as_deref(), Some(t(Msg::ChatTooLong)));
        assert!(matches!(h.on_chat_send(" selam "), Some(Cmd::SendChat { ref text, .. }) if text == "selam"));
        assert!(h.on_chat_send("ikinci").is_none(), "gönderim sürerken");
        h.apply_community(CommunityUpdate::ChatSent { id: "s1".into(), result: Err("Çok hızlı yazıyorsun, biraz bekle.".into()) });
        assert_eq!(h.community.draft_rev, 0);
        assert_eq!(h.community.chat_msg.as_deref(), Some("Çok hızlı yazıyorsun, biraz bekle."));
        assert!(h.on_chat_send("selam").is_some());
        h.apply_community(CommunityUpdate::ChatSent { id: "s1".into(), result: Ok(()) });
        assert_eq!(h.community.draft_rev, 1);
    }

    #[test]
    fn community_refreshes_every_45_seconds_only_while_open_and_online() {
        let mut h = home();
        assert!(matches!(h.on_modal(Modal::Community), Some(Cmd::LoadCommunity)));
        let sent = (0..30).filter_map(|_| h.on_tick()).count();
        assert_eq!(sent, 2);
        h.modal = Modal::None;
        assert!((0..30).all(|_| h.on_tick().is_none()));
        h.online = false;
        assert!(h.on_modal(Modal::Community).is_none());
        assert!(h.community.error.is_some());
    }

    #[test]
    fn people_list_puts_friends_and_players_first_and_hides_me() {
        let mut h = home();
        let p = |u: &str, state: &str, friend: bool| Presence { username: u.into(), state: state.into(), friend, instance: "SMP".into(), ..Default::default() };
        h.apply_community(CommunityUpdate::People(Ok((
            vec![p("zeki", "launcher", false), p("ben", "playing", false), p("can", "playing", false), p("ayse", "launcher", true)],
            Friends { friends: vec!["ayse".into(), "deniz".into()], incoming: vec!["x".into()], outgoing: vec![] },
        ))));
        let v = community_view(&h);
        let names: Vec<String> = slint::Model::iter(&v.people).map(|r| r.name.to_string()).collect();
        assert_eq!(names, ["ayse", "can", "zeki"]);
        let friends: Vec<(String, bool)> = slint::Model::iter(&v.friends).map(|r| (r.name.to_string(), r.active)).collect();
        assert_eq!(friends, [("x".to_string(), false), ("ayse".to_string(), true), ("deniz".to_string(), false)]);
        assert!(v.incoming > 0);
    }

    #[test]
    fn presence_detail_texts() {
        let p = Presence { state: "playing".into(), instance: "SMP".into(), mc_version: "1.21.1".into(), loader: "fabric".into(), server: "oyun.vulu".into(), ..Default::default() };
        assert_eq!(presence_detail(&p), "SMP · 1.21.1 fabric · oyun.vulu");
        let v = Presence { state: "playing".into(), mc_version: "1.21.1".into(), loader: "vanilla".into(), ..Default::default() };
        assert_eq!(presence_detail(&v), "Minecraft · 1.21.1");
    }

    #[test]
    fn packless_join_matches_the_server_version_and_rejects_bad_addresses() {
        let mut h = home();
        h.instances[0].mc = "1.20.1".into();
        h.instances.push(InstanceView { folder: "yeni".into(), name: "Yeni".into(), mc: "1.21.1".into(), ..Default::default() });
        let mut srv = server("v", None, false);
        srv.mc_version = "1.21.1".into();
        let mut old = server("o", None, false);
        old.mc_version = "1.8.9".into();
        let mut bad = server("b", None, false);
        bad.address = "--demo".into();
        h.apply_community(CommunityUpdate::Servers(Ok(vec![srv, old, bad])));
        assert!(h.on_join(2).is_none());
        assert_eq!(h.community.join_msg.as_deref(), Some(t(Msg::JoinBadAddress)));
        assert!(h.on_join(1).is_none());
        assert!(h.community.join_msg.as_deref().unwrap().contains("1.8.9"));
        assert_eq!(h.selected, 0, "başarısız Katıl seçimi değiştirmez");
        assert!(matches!(h.on_join(0), Some(Cmd::Play { ref folder, .. }) if folder == "yeni"));
    }

    #[test]
    fn play_anyway_after_missing_deps_keeps_the_server() {
        let mut h = home();
        h.apply_community(CommunityUpdate::Servers(Ok(vec![server("b", None, false)])));
        assert!(h.on_join(0).is_some());
        h.apply(Update::MissingDeps { folder: "kendi".into(), items: vec![("yacl".into(), vec!["A".into()])], join: Some(Join::Server("b.vulu:25565".into())) });
        assert!(matches!(h.on_care_primary(), Some(Cmd::PlayAnyway { join: Some(Join::Server(ref s)), .. }) if s == "b.vulu:25565"));
    }

    #[test]
    fn logout_and_account_switch_forget_community_state() {
        let mut h = home();
        h.apply_community(CommunityUpdate::People(Ok((vec![Presence { username: "x".into(), ..Default::default() }], Friends::default()))));
        h.apply(Update::LoggedIn { user: "baska".into(), online: true, can_offline: false });
        assert!(h.community.people.is_empty());
        h.apply_community(CommunityUpdate::People(Ok((vec![Presence::default()], Friends::default()))));
        h.apply(Update::NeedLogin(None));
        assert!(h.community.people.is_empty());
    }

    #[test]
    fn shortcut_actions_wait_for_login_then_run() {
        use crate::single::Action;
        let mut h = Home { pending_action: Some(Action::Join { address: "oyun.vulu".into(), pack: Some("p1".into()), mc: None }), ..Default::default() };
        assert!(h.take_action().is_none() && h.pending_action.is_some(), "giriş ve liste beklenir");
        h.apply(Update::LoggedIn { user: "ben".into(), online: true, can_offline: false });
        h.apply(Update::Instances(vec![
            InstanceView { folder: "kendi".into(), name: "Kendi".into(), ..Default::default() },
            InstanceView { folder: "smp".into(), name: "vulu SMP".into(), pack_id: Some("p1".into()), shared_pack: true, ..Default::default() },
        ]));
        assert!(matches!(h.take_action(), Some(Cmd::Play { ref folder, join: Some(Join::Server(ref s)), .. }) if folder == "smp" && s == "oyun.vulu"));
        let mut h = home();
        h.pending_action = Some(Action::Play("yok".into()));
        assert!(h.take_action().is_none());
        assert!(h.notice.as_deref().unwrap().contains("yok"));
        h.pending_action = Some(Action::Play("kendi".into()));
        assert!(matches!(h.take_action(), Some(Cmd::Play { ref folder, join: None, .. }) if folder == "kendi"));
        assert!(matches!(h.on_instance_shortcut(), Some(Cmd::Shortcut { ref args, .. }) if args == &["--play", "kendi"]));
    }
}
