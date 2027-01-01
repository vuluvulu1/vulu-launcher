//! Arayüzden bağımsız durum: liste satırları, seçilenin ayrıntısı, yayın formu ve roller. Testler buradan.

use std::path::{Path, PathBuf};

use vulu_core::InstanceMeta;
use vulu_core::packs::SharedPack;
use vulu_core::publish::{self, Entry, Form, Role};

/// Sol listedeki öğe.
#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    /// Sunucudaki paket ve ona bağlı yerel instance.
    Linked { pack: String, folder: String },
    /// Yalnız sunucuda (instance'ı bu klasörde yok).
    ServerOnly { pack: String },
    /// Yayınlanmamış yerel instance (ya da paketi sunucuda silinmiş).
    LocalOnly { folder: String },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub item: Item,
    pub title: String,
    pub sub: String,
    pub kind: i32,
}

/// Paketin rolleri (sunucu adminlere `roles` alanını gönderir).
pub fn pack_roles(pack: &SharedPack) -> Vec<String> {
    pack.extra
        .get("roles")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|r| r.as_str().map(str::to_string)).collect())
        .unwrap_or_default()
}

/// Test paketi mi: bütün modları sunucuda, yalnız yayınlayan görür (sunucu adminlere `mirrorAll` alanını gönderir).
pub fn is_test(pack: &SharedPack) -> bool {
    pack.extra.get("mirrorAll").and_then(|v| v.as_bool()).unwrap_or(false)
}

/// Paketi kimlerin gördüğü.
fn who(pack: &SharedPack, roles: &[Role]) -> String {
    if is_test(pack) { "yalnızca sen (test paketi)".into() } else { roles_text(&pack_roles(pack), roles) }
}

pub fn roles_text(ids: &[String], roles: &[Role]) -> String {
    if ids.is_empty() {
        return "herkes".into();
    }
    ids.iter()
        .map(|id| roles.iter().find(|r| &r.id == id).map_or_else(|| "bilinmeyen rol".to_string(), |r| r.name.clone()))
        .collect::<Vec<_>>()
        .join(", ")
}

fn version_text(mc: &str, loader: &str, loader_version: Option<&str>) -> String {
    match loader_version.filter(|_| loader != "vanilla") {
        Some(v) => format!("{mc} {loader} {v}"),
        None => format!("{mc} {loader}"),
    }
}

/// Paketler (ada göre) ve bağlı olmayan yerel instance'lar.
pub fn rows(packs: &[SharedPack], instances: &[InstanceMeta], roles: &[Role]) -> Vec<Row> {
    let mut packs: Vec<&SharedPack> = packs.iter().collect();
    packs.sort_by_key(|p| p.name.to_lowercase());
    let mut out = Vec::new();
    for p in &packs {
        let who = who(p, roles);
        // Aynı pakete bağlı birden çok instance (ör. kaynak ve launcher'dan kurulmuş kopya): her biri ayrı satır,
        // hangisinden yayınlanacağını admin seçer
        let linked: Vec<&InstanceMeta> = instances.iter().filter(|m| m.shared_pack_id.as_deref() == Some(p.id.as_str())).collect();
        let many = if linked.len() > 1 { format!(" · {} instance bağlı", linked.len()) } else { String::new() };
        for m in &linked {
            out.push(Row {
                item: Item::Linked { pack: p.id.clone(), folder: m.folder.clone() },
                title: p.name.clone(),
                sub: format!("rev {} · yerel: {}{many} · {who}", p.revision, m.folder),
                kind: 0,
            });
        }
        if linked.is_empty() {
            out.push(Row {
                item: Item::ServerOnly { pack: p.id.clone() },
                title: p.name.clone(),
                sub: format!("rev {} · bu klasörde yok · {who}", p.revision),
                kind: 1,
            });
        }
    }
    let mut local: Vec<&InstanceMeta> = instances
        .iter()
        .filter(|m| m.shared_pack_id.as_deref().is_none_or(|id| !packs.iter().any(|p| p.id == id)))
        .collect();
    local.sort_by_key(|m| m.name.to_lowercase());
    for m in local {
        let gone = if m.shared_pack_id.is_some() { " · paketi sunucuda yok" } else { "" };
        out.push(Row {
            item: Item::LocalOnly { folder: m.folder.clone() },
            title: m.name.clone(),
            sub: format!("yayınlanmamış · {}{gone}", version_text(&m.mc_version, &m.loader, m.loader_version.as_deref())),
            kind: 2,
        });
    }
    out
}

/// Seçilenin ayrıntı metni.
pub fn detail(item: &Item, packs: &[SharedPack], instances: &[InstanceMeta], roles: &[Role]) -> (String, String) {
    let pack = |id: &str| packs.iter().find(|p| p.id == id);
    let inst = |f: &str| instances.iter().find(|m| m.folder == f);
    match item {
        Item::Linked { pack: id, folder } => {
            let (Some(p), Some(m)) = (pack(id), inst(folder)) else { return Default::default() };
            let mut local = if m.shared_pack_revision == p.revision {
                format!("Yerel instance ({}) bu revizyondan yayınlandı ya da kuruldu.", m.folder)
            } else {
                format!("Yerel instance ({}) rev {} kaydında; sunucuda rev {}.", m.folder, m.shared_pack_revision, p.revision)
            };
            let others: Vec<&str> = instances
                .iter()
                .filter(|o| o.shared_pack_id.as_deref() == Some(id.as_str()) && o.folder != *folder)
                .map(|o| o.folder.as_str())
                .collect();
            if !others.is_empty() {
                local.push_str(&format!(" Bu pakete bağlı başka instance da var: {}.", others.join(", ")));
            }
            let text = format!(
                "{} · rev {} · {} içerik · kimler görebilir: {}\n{local}\n\"Güncelle\" yerel instance'tan yeni revizyon yayınlar: ad, açıklama, RAM, girdiler ve roller aynen kalır.",
                version_text(&p.mc_version, &p.loader, p.loader_version.as_deref()),
                p.revision,
                p.mods.len(),
                who(p, roles),
            );
            (p.name.clone(), text)
        }
        Item::ServerOnly { pack: id } => {
            let Some(p) = pack(id) else { return Default::default() };
            let text = format!(
                "{} · rev {} · {} içerik · kimler görebilir: {}\nBu paketin instance'ı seçili launcher klasöründe yok; güncellemek için önce launcher'da kur ya da paketi yayınlandığı klasörü seç.",
                version_text(&p.mc_version, &p.loader, p.loader_version.as_deref()),
                p.revision,
                p.mods.len(),
                who(p, roles),
            );
            (p.name.clone(), text)
        }
        Item::LocalOnly { folder } => {
            let Some(m) = inst(folder) else { return Default::default() };
            let text = format!(
                "{} · {} içerik kaydı · klasör: {}\nHenüz vulu Packs'te yayınlanmamış.",
                version_text(&m.mc_version, &m.loader, m.loader_version.as_deref()),
                m.content.len(),
                m.folder
            );
            (m.name.clone(), text)
        }
    }
}

pub fn size_text(bytes: u64) -> String {
    let mb = bytes as f64 / 1024.0 / 1024.0;
    if mb >= 1.0 { format!("{mb:.1} MB") } else { format!("{} KB", bytes.div_ceil(1024)) }
}

/// Yayın formunun düzenlenen hâli.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FormState {
    pub folder: String,
    pub update: Option<String>,
    pub name: String,
    pub description: String,
    pub note: String,
    pub ram: u32,
    pub entries: Vec<Entry>,
    pub on: Vec<bool>,
    pub roles_on: Vec<bool>,
    /// Paketin rol listesinde bulunmayan (silinmiş ya da liste alınamamış) rolleri: seçimde korunur.
    pub unknown_roles: Vec<String>,
    pub everyone: bool,
    /// Güncellemede roller değiştirildi mi (değişmediyse sunucudaki kalır).
    pub roles_touched: bool,
    /// Test paketi: bütün modlar sunucuya kopyalansın.
    pub mirror_all: bool,
    pub cover: Option<PathBuf>,
    pub logo: Option<PathBuf>,
    pub icon: Option<PathBuf>,
}

impl FormState {
    /// Bağlı instance için: paketin sunucudaki bilgileriyle. Yeni paket için: işaretli gelen girdiler, rol seçilmemiş.
    pub fn new(meta: &InstanceMeta, dir: &Path, pack: Option<&SharedPack>, roles: &[Role]) -> Self {
        let entries = publish::entries::entries(dir, meta);
        match pack {
            Some(p) => {
                let f = publish::update_form(p, meta, "");
                let on = entries.iter().map(|e| f.includes.iter().any(|i| i.eq_ignore_ascii_case(&e.path))).collect();
                let current = pack_roles(p);
                Self {
                    folder: meta.folder.clone(),
                    update: f.update,
                    name: f.name,
                    description: f.description,
                    ram: f.ram_gb,
                    on,
                    roles_on: roles.iter().map(|r| current.contains(&r.id)).collect(),
                    unknown_roles: unknown(&current, roles),
                    // Test paketi kapatılırken kimlerin göreceği açıkça seçilmeli
                    everyone: current.is_empty() && !is_test(p),
                    roles_touched: is_test(p),
                    mirror_all: is_test(p),
                    entries,
                    ..Default::default()
                }
            }
            None => Self {
                folder: meta.folder.clone(),
                name: meta.name.chars().take(40).collect(),
                description: meta.description.clone().unwrap_or_default(),
                ram: publish::default_ram(meta),
                on: entries.iter().map(|e| e.default_on).collect(),
                roles_on: vec![false; roles.len()],
                entries,
                ..Default::default()
            },
        }
    }

    /// Rol listesi değişince seçimi kimliğe göre taşır; listede kalmayan seçili rol bilinmeyenlerde korunur.
    pub fn remap_roles(&mut self, old: &[Role], new: &[Role]) {
        let mut chosen: Vec<String> = old.iter().zip(&self.roles_on).filter(|(_, on)| **on).map(|(r, _)| r.id.clone()).collect();
        chosen.extend(std::mem::take(&mut self.unknown_roles));
        self.roles_on = new.iter().map(|r| chosen.contains(&r.id)).collect();
        self.unknown_roles = unknown(&chosen, new);
    }

    pub fn toggle_role(&mut self, i: usize) {
        if let Some(v) = self.roles_on.get_mut(i) {
            *v = !*v;
            self.roles_touched = true;
        }
    }

    pub fn set_everyone(&mut self, v: bool) {
        self.everyone = v;
        self.roles_touched = true;
    }

    /// Seçili roller; "herkes" seçiliyse boş liste. Hiçbiri seçilmemişse hata.
    pub fn chosen_roles(&self, roles: &[Role]) -> Result<Vec<String>, String> {
        if self.everyone {
            return Ok(vec![]);
        }
        let mut ids: Vec<String> = roles.iter().zip(&self.roles_on).filter(|(_, on)| **on).map(|(r, _)| r.id.clone()).collect();
        ids.extend(self.unknown_roles.iter().cloned());
        if ids.is_empty() {
            return Err("Kimler görebilir seçilmeli: \"Herkes\" ya da en az bir rol.".into());
        }
        Ok(ids)
    }

    /// Çekirdeğin formu. Yeni pakette rol seçimi zorunlu (yanlışlıkla herkese açılmasın); güncellemede dokunulmadıysa
    /// roller gönderilmez.
    pub fn to_form(&self, roles: &[Role]) -> Result<Form, String> {
        let includes: Vec<String> = self.entries.iter().zip(&self.on).filter(|(_, on)| **on).map(|(e, _)| e.path.clone()).collect();
        if includes.is_empty() {
            return Err("Pakete girecek en az bir şey seçilmeli.".into());
        }
        let roles = if self.mirror_all || self.update.is_some() && !self.roles_touched { None } else { Some(self.chosen_roles(roles)?) };
        Ok(Form {
            update: self.update.clone(),
            name: self.name.clone(),
            description: self.description.clone(),
            change_note: self.note.clone(),
            ram_gb: self.ram,
            includes,
            roles,
            mirror_all: Some(self.mirror_all),
            cover: self.cover.clone(),
            logo: self.logo.clone(),
            icon: self.icon.clone(),
        })
    }
}

/// Yalnız roller penceresi için durum (paket kimliği + seçimler).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RolesState {
    pub pack: String,
    pub on: Vec<bool>,
    pub unknown: Vec<String>,
    pub everyone: bool,
}

/// Listede olmayan rol kimlikleri (yazarken düşmesinler).
fn unknown(current: &[String], roles: &[Role]) -> Vec<String> {
    current.iter().filter(|id| !roles.iter().any(|r| &r.id == *id)).cloned().collect()
}

impl RolesState {
    pub fn new(pack: &SharedPack, roles: &[Role]) -> Self {
        let current = pack_roles(pack);
        Self {
            pack: pack.id.clone(),
            on: roles.iter().map(|r| current.contains(&r.id)).collect(),
            unknown: unknown(&current, roles),
            everyone: current.is_empty(),
        }
    }

    pub fn chosen(&self, roles: &[Role]) -> Result<Vec<String>, String> {
        let f = FormState { roles_on: self.on.clone(), unknown_roles: self.unknown.clone(), everyone: self.everyone, ..Default::default() };
        f.chosen_roles(roles)
    }
}

/// Yönetici uygulamasının kendi ayarı: seçilen launcher kökü.
#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct AdminSettings {
    #[serde(default)]
    pub root: Option<PathBuf>,
}

impl AdminSettings {
    pub fn load(path: &Path) -> Self {
        std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self).unwrap_or_default())?;
        std::fs::rename(tmp, path)
    }
}

/// Seçilen klasör launcher kökü mü (instances/ var).
pub fn looks_like_root(dir: &Path) -> bool {
    dir.join("instances").is_dir()
}

#[cfg(test)]
mod tests {
    use super::*;
    use vulu_core::instances::InstalledContent;

    fn pack(id: &str, name: &str, rev: u32, roles: &[&str]) -> SharedPack {
        let mut p = SharedPack { id: id.into(), name: name.into(), revision: rev, mc_version: "26.3".into(), loader: "fabric".into(), ..Default::default() };
        p.extra.insert("roles".into(), serde_json::json!(roles));
        p.includes = vec!["mods".into(), "CONFIG".into(), "gone".into()];
        p.recommended_ram_gb = 12;
        p.description = "d".into();
        p
    }

    fn inst(folder: &str, pack: Option<&str>) -> InstanceMeta {
        InstanceMeta {
            folder: folder.into(),
            name: format!("{folder} adı"),
            mc_version: "26.3".into(),
            loader: "fabric".into(),
            shared_pack_id: pack.map(str::to_string),
            ..Default::default()
        }
    }

    fn roles() -> Vec<Role> {
        vec![Role { id: "r1".into(), name: "Beta".into(), color: String::new() }, Role { id: "r2".into(), name: "Ekip".into(), color: String::new() }]
    }

    #[test]
    fn rows_link_packs_to_instances_and_list_the_rest() {
        let packs = [pack("p2", "Zeta", 3, &[]), pack("p1", "alfa", 7, &["r1"])];
        let insts = [inst("b", None), inst("a", Some("p1")), inst("c", Some("silinmis")), inst("a2", Some("p1"))];
        let r = rows(&packs, &insts, &roles());
        let items: Vec<_> = r.iter().map(|r| (r.title.as_str(), r.kind)).collect();
        assert_eq!(items, [("alfa", 0), ("alfa", 0), ("Zeta", 1), ("b adı", 2), ("c adı", 2)]);
        assert_eq!(r[1].item, Item::Linked { pack: "p1".into(), folder: "a2".into() });
        assert!(r[1].sub.contains("2 instance bağlı"), "{}", r[1].sub);
        let r = rows(&packs, &insts[..3], &roles());
        assert_eq!(r[0].item, Item::Linked { pack: "p1".into(), folder: "a".into() });
        assert!(r[0].sub.contains("rev 7") && r[0].sub.contains("Beta"), "{}", r[0].sub);
        assert!(r[1].sub.contains("herkes"));
        assert!(r[3].sub.contains("paketi sunucuda yok"));
        let (t, d) = detail(&r[0].item, &packs, &insts, &roles());
        assert_eq!(t, "alfa");
        assert!(d.contains("rev 0 kaydında; sunucuda rev 7"), "{d}");
        let (_, d) = detail(&Item::Linked { pack: "p1".into(), folder: "a".into() }, &packs, &insts, &roles());
        assert!(d.contains("başka instance da var: a2"), "{d}");
    }

    #[test]
    fn update_form_keeps_pack_values_and_roles_unless_touched() {
        let d = tempfile::tempdir().unwrap();
        for p in ["mods/a.jar", "config/x.toml", "kubejs/s.js"] {
            std::fs::create_dir_all(d.path().join(p).parent().unwrap()).unwrap();
            std::fs::write(d.path().join(p), b"x").unwrap();
        }
        let meta = InstanceMeta { content: vec![InstalledContent::default()], ..inst("a", Some("p1")) };
        let p = pack("p1", "alfa", 7, &["r2"]);
        let mut f = FormState::new(&meta, d.path(), Some(&p), &roles());
        let on: Vec<_> = f.entries.iter().zip(&f.on).map(|(e, o)| (e.path.as_str(), *o)).collect();
        assert_eq!(on, [("config", true), ("kubejs", false), ("mods", true)]);
        assert_eq!((f.ram, f.roles_on.clone(), f.everyone), (12, vec![false, true], false));
        let form = f.to_form(&roles()).unwrap();
        assert_eq!((form.update.as_deref(), form.roles.clone()), (Some("p1"), None));
        assert_eq!(form.includes, ["config", "mods"]);
        f.toggle_role(0);
        assert_eq!(f.to_form(&roles()).unwrap().roles, Some(vec!["r1".to_string(), "r2".to_string()]));
        f.set_everyone(true);
        assert_eq!(f.to_form(&roles()).unwrap().roles, Some(vec![]));

        // Rol listesi değişince seçim kimliğe göre kalır
        f.everyone = false;
        let mut g = f.clone();
        let new = vec![Role { id: "r2".into(), name: "Ekip".into(), color: String::new() }, Role { id: "r3".into(), name: "Yeni".into(), color: String::new() }];
        g.remap_roles(&roles(), &new);
        assert_eq!(g.roles_on, [true, false]);
        assert_eq!(g.to_form(&new).unwrap().roles, Some(vec!["r2".to_string(), "r1".to_string()]));
    }

    #[test]
    fn test_pack_needs_no_audience_until_it_is_opened() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("mods")).unwrap();
        std::fs::write(d.path().join("mods/a.jar"), b"x").unwrap();
        let mut f = FormState::new(&inst("yeni", None), d.path(), None, &roles());
        assert!(!f.mirror_all);
        f.mirror_all = true;
        let form = f.to_form(&roles()).unwrap();
        assert_eq!((form.roles, form.mirror_all), (None, Some(true)));

        let mut p = pack("p1", "alfa", 1, &[]);
        p.extra.insert("mirrorAll".into(), true.into());
        assert!(rows(std::slice::from_ref(&p), &[], &roles())[0].sub.contains("yalnızca sen"));
        let mut f = FormState::new(&inst("a", Some("p1")), d.path(), Some(&p), &roles());
        assert!(f.mirror_all && !f.everyone);
        f.mirror_all = false;
        assert!(f.to_form(&roles()).unwrap_err().contains("Kimler görebilir"));
        f.set_everyone(true);
        let form = f.to_form(&roles()).unwrap();
        assert_eq!((form.roles, form.mirror_all), (Some(vec![]), Some(false)));
    }

    #[test]
    fn new_pack_requires_explicit_audience_and_something_to_ship() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("mods")).unwrap();
        std::fs::write(d.path().join("mods/a.jar"), b"x").unwrap();
        std::fs::write(d.path().join("options.txt"), b"x").unwrap();
        let meta = inst("yeni", None);
        let mut f = FormState::new(&meta, d.path(), None, &roles());
        assert_eq!(f.on, [true, false]);
        assert!(f.update.is_none() && f.name == "yeni adı" && f.ram == 8);
        assert!(f.to_form(&roles()).unwrap_err().contains("Kimler görebilir"));
        f.toggle_role(1);
        assert_eq!(f.to_form(&roles()).unwrap().roles, Some(vec!["r2".to_string()]));
        f.on = vec![false, false];
        assert!(f.to_form(&roles()).unwrap_err().contains("en az bir"));
    }

    #[test]
    fn roles_state_and_settings_round_trip() {
        let p = pack("p1", "alfa", 1, &[]);
        let mut s = RolesState::new(&p, &roles());
        assert!(s.everyone);
        assert_eq!(s.chosen(&roles()).unwrap(), Vec::<String>::new());
        s.everyone = false;
        assert!(s.chosen(&roles()).is_err());
        s.on[0] = true;
        assert_eq!(s.chosen(&roles()).unwrap(), ["r1"]);
        // Rol listesi alınamadıysa ya da rol silinmişse paketin rolleri düşmez
        let p = pack("p1", "alfa", 1, &["r2", "eski"]);
        let mut s = RolesState::new(&p, &[]);
        assert!(!s.everyone);
        assert_eq!(s.chosen(&[]).unwrap(), ["r2", "eski"]);
        s.everyone = true;
        assert!(s.chosen(&[]).unwrap().is_empty());

        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("x/vulu-admin.json");
        assert!(AdminSettings::load(&path).root.is_none());
        AdminSettings { root: Some("/k".into()) }.save(&path).unwrap();
        assert_eq!(AdminSettings::load(&path).root.as_deref(), Some(Path::new("/k")));
        assert!(!looks_like_root(d.path()));
    }
}
