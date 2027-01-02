//! Sol sütundaki paket grupları. Grup yokken liste eskisi gibidir; paketsiz kalan grup kendiliğinden gider.

use vulu_core::ui_state::PackGroup;

use crate::controller::Cmd;
use crate::state::{Home, PACK_STEP};

/// Grup başlığının kapladığı yer.
pub const HEAD_STEP: f32 = 34.0;
/// Grup adının en çok harfi.
const NAME_MAX: usize = 24;

/// Sol sütunda grup başlığı.
#[derive(Debug, Clone, PartialEq)]
pub struct Head {
    /// `Home::groups` içindeki yeri.
    pub group: usize,
    pub y: f32,
    pub count: usize,
}

/// Yazılan grup adı: kırpılmış ve kısaltılmış; boşsa yok.
pub fn clean(name: &str) -> Option<String> {
    let s: String = name.trim().chars().take(NAME_MAX).collect();
    Some(s.trim_end().to_string()).filter(|s| !s.is_empty())
}

enum Line {
    Pack(usize),
    Head(usize),
}

impl Home {
    pub fn group_of(&self, folder: &str) -> Option<usize> {
        self.groups.iter().position(|g| g.packs.iter().any(|p| p == folder))
    }

    /// Gruptaki paketlerin `instances` içindeki aralığı (gruplar hep bitişik durur).
    fn members(&self, g: usize) -> std::ops::Range<usize> {
        let of = |i: &usize| self.group_of(&self.instances[*i].folder) == Some(g);
        let all: Vec<usize> = (0..self.instances.len()).filter(of).collect();
        all.first().map_or(0..0, |a| *a..a + all.len())
    }

    /// Grupsuz paketler önce, sonra sırayla gruplar; seçili paket aynı kalır.
    pub fn sort_by_group(&mut self) {
        let keep = self.current().map(|c| c.folder.clone());
        let groups = std::mem::take(&mut self.groups);
        self.instances.sort_by_key(|v| groups.iter().position(|g| g.packs.contains(&v.folder)).map_or(0, |g| g + 1));
        self.groups = groups;
        self.selected = self.instances.iter().position(|v| Some(&v.folder) == keep.as_ref()).unwrap_or(self.selected);
    }

    /// Listedeki başlıklar ve paketler: görünen her satır, yüksekliğiyle.
    pub fn group_heads(&self, rows: &mut [Option<f32>], height: &mut f32) -> Vec<Head> {
        let mut heads = Vec::new();
        for g in 0..self.groups.len() {
            let m = self.members(g);
            if m.is_empty() {
                continue;
            }
            heads.push(Head { group: g, y: *height, count: m.len() });
            *height += HEAD_STEP;
            for i in m {
                rows[i] = (!self.groups[g].closed).then_some(*height);
                *height += if rows[i].is_some() { PACK_STEP } else { 0.0 };
            }
        }
        heads
    }

    /// Paket listenin `y` yüksekliğine bırakıldı: geçtiği son satırın yerine ve grubuna gelir.
    pub(crate) fn drop_pack(&mut self, from: usize, y: f32) -> Option<Cmd> {
        let l = self.pack_layout();
        let old = (*l.rows.get(from)?)?;
        let half = PACK_STEP / 2.0;
        let mut lines: Vec<(f32, Line)> = l.rows.iter().enumerate().filter_map(|(i, r)| Some(((*r)?, Line::Pack(i)))).collect();
        lines.extend(l.heads.iter().map(|h| (h.y, Line::Head(h.group))));
        lines.sort_by(|a, b| a.0.total_cmp(&b.0));
        let down = y > old;
        let hit = if down { lines.iter().rev().find(|(r, _)| *r > old && *r <= y + half) } else { lines.iter().find(|(r, _)| *r < old && *r >= y - half) }?;
        // `at`: taşınmadan önceki sıraya göre önüne konacağı yer
        let (at, group) = match hit.1 {
            Line::Pack(i) => (i + usize::from(down), self.group_of(&self.instances[i].folder)),
            Line::Head(g) if down && !self.groups[g].closed => (self.members(g).start, Some(g)),
            Line::Head(g) if down => (self.members(g).end, Some(g)),
            // başlığın üstü: önceki grubun sonu
            Line::Head(g) => (self.members(g).start, l.heads.iter().map(|h| h.group).take_while(|h| *h != g).last()),
        };
        let keep = self.current().map(|c| c.folder.clone());
        let moved = self.instances.remove(from);
        let folder = moved.folder.clone();
        self.instances.insert(at - usize::from(from < at), moved);
        self.selected = self.instances.iter().position(|v| Some(&v.folder) == keep.as_ref()).unwrap_or(0);
        self.put_in(&folder, group);
        Some(self.save_packs())
    }

    fn put_in(&mut self, folder: &str, group: Option<usize>) {
        self.groups.iter_mut().for_each(|g| g.packs.retain(|p| p != folder));
        if let Some(g) = group.and_then(|g| self.groups.get_mut(g)) {
            g.packs.push(folder.into());
        }
    }

    fn save_packs(&mut self) -> Cmd {
        // silinmiş paketlerin adı ve paketsiz gruplar kalmaz
        let there: std::collections::HashSet<&str> = self.instances.iter().map(|v| v.folder.as_str()).collect();
        self.groups.iter_mut().for_each(|g| g.packs.retain(|p| there.contains(p.as_str())));
        self.groups.retain(|g| !g.packs.is_empty());
        self.sort_by_group();
        Cmd::SavePacks { order: self.instances.iter().map(|v| v.folder.clone()).collect(), groups: self.groups.clone() }
    }

    /// Sağ tık menüsündeki paketi gruba alır; `None` gruptan çıkarır.
    pub fn on_menu_group(&mut self, group: Option<usize>) -> Option<Cmd> {
        let folder = self.menu_pack()?;
        if self.group_of(&folder) == group || group.is_some_and(|g| g >= self.groups.len()) {
            return None;
        }
        self.put_in(&folder, group);
        // gittiği yerin sonuna
        let keep = self.current().map(|c| c.folder.clone());
        let i = self.instances.iter().position(|v| v.folder == folder)?;
        let moved = self.instances.remove(i);
        self.instances.push(moved);
        self.selected = self.instances.iter().position(|v| Some(&v.folder) == keep.as_ref()).unwrap_or(0);
        Some(self.save_packs())
    }

    /// Sağ tık menüsündeki paketi yeni gruba alır; o adda grup varsa ona.
    pub fn on_menu_new_group(&mut self, name: &str) -> Option<Cmd> {
        let name = clean(name)?;
        self.menu_pack()?;
        let g = self.groups.iter().position(|g| g.name == name).unwrap_or_else(|| {
            self.groups.push(PackGroup { name, ..Default::default() });
            self.groups.len() - 1
        });
        self.on_menu_group(Some(g))
    }

    pub fn on_group_toggle(&mut self, g: usize) -> Option<Cmd> {
        let g = self.groups.get_mut(g)?;
        g.closed = !g.closed;
        Some(self.save_packs())
    }

    /// Aynı adda başka grup varsa ikisi birleşir.
    pub fn on_group_rename(&mut self, g: usize, name: &str) -> Option<Cmd> {
        let name = clean(name)?;
        if self.groups.get(g)?.name == name {
            return None;
        }
        if let Some(other) = self.groups.iter().position(|x| x.name == name) {
            let packs = std::mem::take(&mut self.groups[g].packs);
            self.groups[other].packs.extend(packs);
        } else {
            self.groups[g].name = name;
        }
        Some(self.save_packs())
    }

    /// Grubu dağıtır: paketler listede kalır.
    pub fn on_group_remove(&mut self, g: usize) -> Option<Cmd> {
        self.groups.get_mut(g)?.packs.clear();
        Some(self.save_packs())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{InstanceView, Update};

    fn home() -> Home {
        let mut h = Home::default();
        h.apply(Update::Instances(["a", "b", "c", "d", "e"].map(|f| InstanceView { folder: f.into(), name: f.into(), ..Default::default() }).into()));
        for (i, name) in [(1, "Sunucu"), (3, " Sunucu "), (4, "Tek kişilik")] {
            let f = ["a", "b", "c", "d", "e"][i];
            h.on_pack_menu(h.instances.iter().position(|v| v.folder == f).unwrap());
            h.on_menu_new_group(name).unwrap();
        }
        h
    }

    fn order(h: &Home) -> String {
        h.instances.iter().map(|v| v.folder.as_str()).collect()
    }

    fn groups(h: &Home) -> Vec<(String, String)> {
        h.groups.iter().map(|g| (g.name.clone(), h.instances.iter().filter(|v| g.packs.contains(&v.folder)).map(|v| v.folder.as_str()).collect())).collect()
    }

    fn named(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }

    #[test]
    fn groups_stand_under_the_ungrouped_packs_and_empty_ones_vanish() {
        let mut h = home();
        assert_eq!((order(&h), groups(&h)), ("acbde".into(), named(&[("Sunucu", "bd"), ("Tek kişilik", "e")])));
        let l = h.pack_layout();
        assert_eq!(l.rows, [0.0, 54.0, 142.0, 196.0, 284.0].map(Some));
        assert_eq!((l.heads.len(), l.heads[0].y, l.heads[0].count, l.height), (2, 108.0, 2, 338.0));
        h.on_pack_menu(4);
        assert!(h.on_menu_new_group("  ").is_none());
        assert!(matches!(h.on_menu_group(None), Some(Cmd::SavePacks { groups, .. }) if groups.len() == 1));
        assert_eq!(order(&h), "acebd");
        // liste yenilenince sıra korunur, silinen paket grupta görünmez
        h.apply(Update::Instances(["d", "a", "c"].map(|f| InstanceView { folder: f.into(), ..Default::default() }).into()));
        assert_eq!((order(&h), h.pack_layout().heads[0].count), ("acd".into(), 1));
    }

    #[test]
    fn closed_group_hides_its_packs_but_search_finds_them() {
        let mut h = home();
        h.select(3);
        h.on_group_toggle(0).unwrap();
        assert_eq!(h.current().unwrap().folder, "d", "seçili paket aynı kalır");
        let l = h.pack_layout();
        assert_eq!(l.rows, [Some(0.0), Some(54.0), None, None, Some(176.0)]);
        h.select(1);
        assert_eq!(h.pack_beside(1), Some(4));
        let more = ("fghijkl").chars().map(|c| InstanceView { folder: c.into(), name: c.into(), ..Default::default() });
        h.instances.extend(more);
        h.sort_by_group();
        h.pack_filter = "b".into();
        let l = h.pack_layout();
        assert!(l.heads.is_empty() && l.height == PACK_STEP, "aramada başlık yok, kapalı gruptaki de bulunur");
    }

    #[test]
    fn dragging_moves_packs_between_groups() {
        // a c | Sunucu: b d | Tek kişilik: e   (yerler 0 54 | 108: 142 196 | 250: 284)
        let moved = |from: usize, y: f32| {
            let mut h = home();
            h.drop_pack(from, y).map(|_| (order(&h), groups(&h)))
        };
        assert_eq!(moved(0, 54.0), Some(("cabde".into(), named(&[("Sunucu", "bd"), ("Tek kişilik", "e")]))));
        assert_eq!(moved(0, 100.0), Some(("cabde".into(), named(&[("Sunucu", "abd"), ("Tek kişilik", "e")]))), "başlığın altına: grubun başına");
        assert_eq!(moved(0, 142.0), Some(("cbade".into(), named(&[("Sunucu", "bad"), ("Tek kişilik", "e")]))));
        assert_eq!(moved(2, 90.0), Some(("acbde".into(), named(&[("Sunucu", "d"), ("Tek kişilik", "e")]))), "başlığın üstüne: gruptan çıkar");
        assert_eq!(moved(4, 250.0), Some(("acbde".into(), named(&[("Sunucu", "bde")]))), "son paketi giden grup kalkar");
        assert!(moved(1, 60.0).is_none() && moved(9, 0.0).is_none());
        let mut h = home();
        h.on_group_toggle(1);
        h.drop_pack(0, 250.0).unwrap();
        assert_eq!(groups(&h)[1].1, "ea", "kapalı gruba bırakılan sona eklenir");
    }

    #[test]
    fn groups_are_renamed_merged_and_dissolved() {
        let mut h = home();
        assert!(h.on_group_rename(0, "Sunucu").is_none() && h.on_group_rename(0, " ").is_none() && h.on_group_rename(7, "x").is_none());
        h.on_group_rename(0, &"x".repeat(40)).unwrap();
        assert_eq!(h.groups[0].name.len(), NAME_MAX);
        h.on_group_rename(0, "Tek kişilik").unwrap();
        assert_eq!(groups(&h), named(&[("Tek kişilik", "bde")]));
        h.on_group_remove(0).unwrap();
        assert!(h.groups.is_empty() && h.pack_layout().heads.is_empty());
    }
}
