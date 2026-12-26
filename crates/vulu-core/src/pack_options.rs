//! Paketle taşınan oyun seçenekleri (C# `PackOptions`): `vulu-pack.json` → kuranın `options.txt`'si.
//! Yalnız kaynak paketleri listesi ve tuş atamaları; diğer ayarlara dokunulmaz.

use std::collections::HashMap;
use std::path::Path;


pub const FILE_NAME: &str = "vulu-pack.json";
/// Paketten en son yazılan tuşlar (kullanıcının değiştirdiğini ayırt etmek için). Paylaşılmaz.
pub const APPLIED_KEYS_FILE: &str = "vulu-pack-keys.json";
const KEY: &str = "resourcePacks";
const INCOMPATIBLE_KEY: &str = "incompatibleResourcePacks";
const MAX_KEYS: usize = 1500;

struct Data {
    resource_packs: Option<Vec<String>>,
    incompatible_resource_packs: Option<Vec<String>>,
    /// Sıra önemli (çakışma sayımı): serde_json `preserve_order` ile korunur.
    keys: Option<serde_json::Map<String, serde_json::Value>>,
}

// C# büyük/küçük harf duyarsız okur; camelCase yazar.
impl Data {
    fn parse(json: &[u8]) -> Option<Self> {
        let v: serde_json::Value = serde_json::from_slice(json).ok()?;
        let obj = v.as_object()?;
        let get = |name: &str| obj.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.clone());
        let list = |name: &str| get(name).and_then(|v| serde_json::from_value::<Option<Vec<String>>>(v).ok()).flatten();
        Some(Data {
            resource_packs: list(KEY),
            incompatible_resource_packs: list(INCOMPATIBLE_KEY),
            keys: get("keys").and_then(|v| v.as_object().cloned()),
        })
    }
}

/// Paylaşan tarafı (C# `ReadResourcePacks` + `ReadIncompatiblePacks` + `ReadKeys` + `Serialize`): instance'ın
/// `options.txt`'sinden pakete girecek `vulu-pack.json`. Kaynak paketleri yalnız `with_resource_packs` ise (klasör
/// paylaşılıyorsa); tuş atamaları her zaman. Yazacak bir şey yoksa `None`.
pub fn export(instance_dir: &Path, with_resource_packs: bool) -> Option<Vec<u8>> {
    let bytes = std::fs::read(instance_dir.join("options.txt")).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let option = |key: &str| -> Option<Vec<String>> {
        let prefix = format!("{key}:");
        let line = text.lines().find(|l| l.starts_with(&prefix))?;
        serde_json::from_str(&line[prefix.len()..]).ok()
    };
    let mut out = serde_json::Map::new();
    if with_resource_packs && let Some(packs) = option(KEY).filter(|p| !p.is_empty()) {
        out.insert(KEY.into(), packs.into());
        if let Some(inc) = option(INCOMPATIBLE_KEY) {
            out.insert(INCOMPATIBLE_KEY.into(), inc.into());
        }
    }
    // Dosyadaki sıra korunur (aynı eylem iki kez varsa ilk yerinde, son değeriyle: C# Dictionary gibi)
    let mut keys = serde_json::Map::new();
    for line in text.lines() {
        let Some(rest) = line.strip_prefix("key_") else { continue };
        let Some(colon) = line.rfind(':') else { continue };
        if colon <= 4 {
            continue;
        }
        keys.insert(rest[..colon - 4].to_string(), line[colon + 1..].into());
    }
    if !keys.is_empty() {
        out.insert("keys".into(), keys.into());
    }
    if out.is_empty() {
        return None;
    }
    serde_json::to_vec(&out).ok()
}

/// Seçenekleri `instance_dir/options.txt`'ye işler. Bozuk JSON sessizce yok sayılır (C# gibi).
pub fn apply(instance_dir: &Path, json: &[u8]) -> std::io::Result<()> {
    let Some(data) = Data::parse(json) else { return Ok(()) };
    if data.resource_packs.is_none() && data.keys.is_none() {
        return Ok(());
    }
    let path = instance_dir.join("options.txt");
    // C# ReadAllLines gibi: UTF-8 olmayan baytlar değiştirilir, kurulum durmaz
    let mut lines: Vec<String> = match std::fs::read(&path) {
        Ok(b) => String::from_utf8_lossy(&b).lines().map(str::to_string).collect(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(e),
    };
    if let Some(packs) = &data.resource_packs {
        merge_line(&mut lines, KEY, packs);
        if let Some(inc) = &data.incompatible_resource_packs {
            merge_line(&mut lines, INCOMPATIBLE_KEY, inc);
        }
    }
    if let Some(keys) = &data.keys {
        let incoming: Vec<(String, String)> =
            keys.iter().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect();
        merge_keys(instance_dir, &mut lines, &incoming);
    }
    std::fs::write(&path, lines.join("\n") + "\n")
}

/// Oyuncunun kendi zevki ve bilgisayarı: hangi pakette olursa olsun aynı kalması beklenen ayarlar.
/// Görüş mesafesi gibi pakete göre değişenler burada yok.
const PERSONAL: [&str; 20] = [
    "lang",
    "fov",
    "gamma",
    "guiScale",
    "maxFps",
    "enableVsync",
    "mouseSensitivity",
    "mouseWheelSensitivity",
    "invertYMouse",
    "rawMouseInput",
    "autoJump",
    "toggleCrouch",
    "toggleSprint",
    "mainHand",
    "bobView",
    "narrator",
    "showSubtitles",
    "onboardAccessibility",
    "skipMultiplayerWarning",
    "tutorialStep",
];

/// Yeni kurulan pakete oyuncunun ayarlarını taşır: `from`'un `options.txt`'sindeki dil, ses, FOV gibi kişisel ayarlar
/// `to`'ya yazılır; tuşlar yalnız paketin kendisi belirlemediyse. Kaynakta oyunun yazdığı dosya yoksa bir şey yapmaz.
pub fn carry(from: &Path, to: &Path) -> std::io::Result<bool> {
    let read = |dir: &Path| std::fs::read(dir.join("options.txt")).map(|b| String::from_utf8_lossy(&b).lines().map(str::to_string).collect::<Vec<_>>());
    let Ok(source) = read(from) else { return Ok(false) };
    // sürüm satırını yalnız oyun yazar; o olmadan değerlerin biçimi bilinmez
    if !source.iter().any(|l| l.starts_with("version:")) {
        return Ok(false);
    }
    let mut lines = match read(to) {
        Ok(l) => l,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(e),
    };
    for l in &source {
        // anahtar: tuşlarda son ':'den öncesi (adında ':' olabilir), diğerlerinde ilk ':'den öncesi
        let is_key = l.starts_with("key_");
        let Some(end) = (if is_key { l.rfind(':') } else { l.find(':') }) else { continue };
        let name = &l[..=end];
        let personal = PERSONAL.contains(&&l[..end]) || l.starts_with("soundCategory_");
        if !personal && !is_key && name != "version:" {
            continue;
        }
        match lines.iter_mut().find(|t| t.starts_with(name)) {
            Some(t) if personal => *t = l.clone(),
            Some(_) => {}
            // oyun eski biçimleri sürüm satırına bakarak çevirir: dosyanın başında dursun
            None if name == "version:" => lines.insert(0, l.clone()),
            None => lines.push(l.clone()),
        }
    }
    crate::fsutil::write_atomic(&to.join("options.txt"), (lines.join("\n") + "\n").as_bytes()).map_err(std::io::Error::other)?;
    Ok(true)
}

/// En son oynanan paketin klasörü (`except` dışında).
pub fn last_played(store: &crate::instances::InstanceStore, except: &str) -> Option<std::path::PathBuf> {
    store
        .list()
        .iter()
        .filter(|m| m.folder != except)
        .map(|m| store.path_of(&m.folder))
        .filter(|d| d.join("options.txt").is_file())
        .filter_map(|d| Some((std::fs::metadata(d.join("logs/latest.log")).and_then(|m| m.modified()).ok()?, d)))
        .max_by_key(|x| x.0)
        .map(|x| x.1)
}

fn parse_keys<'a>(lines: impl Iterator<Item = &'a String>) -> HashMap<String, String> {
    let mut keys = HashMap::new();
    for line in lines {
        let Some(rest) = line.strip_prefix("key_") else { continue };
        let Some(colon) = line.rfind(':') else { continue };
        if colon <= 4 {
            continue;
        }
        keys.insert(rest[..colon - 4].to_string(), line[colon + 1..].to_string());
    }
    keys
}

fn key_name_ok(s: &str) -> bool {
    (1..=120).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b':' | b'-'))
}

fn key_value_ok(s: &str) -> bool {
    s.strip_prefix("key.").is_some_and(|r| {
        (1..=60).contains(&r.len()) && r.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'.' | b'-'))
    })
}

/// Tuş kuralları (C# `MergeKeys`):
/// - satır yoksa paketin tuşu yazılır;
/// - satır paketten en son yazılan değerdeyse (kullanıcı dokunmamış) yeni değer yazılır;
/// - paketten hiç yazılmamışsa yalnız başka eylemle çakışıyorsa düzeltilir.
fn merge_keys(instance_dir: &Path, lines: &mut Vec<String>, incoming: &[(String, String)]) {
    const UNKNOWN: &str = "key.keyboard.unknown";
    let mut applied = read_applied(instance_dir);
    let mut current = parse_keys(lines.iter());
    let mut usage: HashMap<String, i32> = HashMap::new();
    for (k, v) in &current {
        if !k.starts_with("key.debug.") && v != UNKNOWN {
            *usage.entry(v.clone()).or_default() += 1;
        }
    }
    for (name, value) in incoming.iter().take(MAX_KEYS) {
        if !key_name_ok(name) || !key_value_ok(value) {
            continue;
        }
        let mine = current.get(name).cloned();
        let write = match &mine {
            None => true,
            Some(m) if m == value => false,
            Some(m) => match applied.get(name) {
                Some(last) => last == m,
                None => m != UNKNOWN && usage.get(m).copied().unwrap_or(0) > 1,
            },
        };
        if write {
            let line = format!("key_{name}:{value}");
            let prefix = format!("key_{name}:");
            let idx = lines.iter().position(|l| l.starts_with(&prefix) && l.rfind(':') == Some(name.len() + 4));
            match idx {
                Some(i) => lines[i] = line,
                None => lines.push(line),
            }
            if let Some(m) = &mine
                && m != UNKNOWN
            {
                *usage.entry(m.clone()).or_default() -= 1;
            }
            current.insert(name.clone(), value.clone());
        }
        if write || mine.as_deref() == Some(value.as_str()) {
            applied.insert(name.clone(), value.clone());
        }
    }
    let _ = std::fs::write(instance_dir.join(APPLIED_KEYS_FILE), serde_json::to_string(&applied).unwrap_or_default());
}

fn read_applied(instance_dir: &Path) -> HashMap<String, String> {
    std::fs::read(instance_dir.join(APPLIED_KEYS_FILE))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// Paketin listesi öne, kullanıcının kendi eklediklerini arkaya.
fn merge_line(lines: &mut Vec<String>, key: &str, incoming: &[String]) {
    let mut packs: Vec<String> = Vec::new();
    for p in incoming {
        if !p.trim().is_empty() && p.chars().count() <= 300 && !p.chars().any(char::is_control) && !packs.contains(p) {
            packs.push(p.clone());
        }
        if packs.len() == 200 {
            break;
        }
    }
    let prefix = format!("{key}:");
    let idx = lines.iter().position(|l| l.starts_with(&prefix));
    let own: Vec<String> =
        idx.and_then(|i| serde_json::from_str::<Vec<String>>(&lines[i][prefix.len()..]).ok()).unwrap_or_default();
    let merged: Vec<String> = packs.iter().cloned().chain(own.into_iter().filter(|p| !packs.contains(p))).collect();
    let line = format!("{prefix}{}", serde_json::to_string(&merged).unwrap_or_default());
    match idx {
        Some(i) => lines[i] = line,
        None => lines.push(line),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts(dir: &Path) -> String {
        std::fs::read_to_string(dir.join("options.txt")).unwrap()
    }

    #[test]
    fn export_reads_packs_and_ordered_keys_and_round_trips() {
        let src = tempfile::tempdir().unwrap();
        std::fs::write(
            src.path().join("options.txt"),
            "fov:0.5\nresourcePacks:[\"vanilla\",\"file/a.zip\"]\nincompatibleResourcePacks:[\"file/a.zip\"]\n\
             key_key.jump:key.keyboard.space\nkey_key.attack:key.mouse.left\nkey_key.jump:key.keyboard.j\n",
        )
        .unwrap();
        let json = export(src.path(), true).unwrap();
        let v: serde_json::Value = serde_json::from_slice(&json).unwrap();
        assert_eq!(v["resourcePacks"], serde_json::json!(["vanilla", "file/a.zip"]));
        assert_eq!(v["incompatibleResourcePacks"], serde_json::json!(["file/a.zip"]));
        let keys: Vec<_> = v["keys"].as_object().unwrap().iter().map(|(k, v)| (k.clone(), v.as_str().unwrap().to_string())).collect();
        assert_eq!(keys, [("key.jump".into(), "key.keyboard.j".into()), ("key.attack".into(), "key.mouse.left".into())]);
        assert!(!String::from_utf8_lossy(&json).contains("fov"));

        // Paylaşılmayan kaynak paketleri girmez; yalnız tuşlar
        let v: serde_json::Value = serde_json::from_slice(&export(src.path(), false).unwrap()).unwrap();
        assert!(v.get("resourcePacks").is_none() && v["keys"].is_object());

        // Kuranda uygulanınca aynı satırlar
        let dst = tempfile::tempdir().unwrap();
        apply(dst.path(), &json).unwrap();
        let o = opts(dst.path());
        assert!(o.contains("resourcePacks:[\"vanilla\",\"file/a.zip\"]") && o.contains("key_key.jump:key.keyboard.j"), "{o}");
    }

    #[test]
    fn personal_settings_move_to_a_new_pack_but_the_packs_own_choices_stay() {
        let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        assert!(!carry(a.path(), b.path()).unwrap(), "kaynak yok");
        std::fs::write(a.path().join("options.txt"), "lang:tr_tr\n").unwrap();
        assert!(!carry(a.path(), b.path()).unwrap(), "oyunun yazmadığı dosya");
        std::fs::write(
            a.path().join("options.txt"),
            "version:4325\r\nlang:tr_tr\nfov:0.5\nrenderDistance:32\nresourcePacks:[\"file/a.zip\"]\nsoundCategory_master:0.3\n\
             key_key.jump:key.keyboard.j\nkey_key.sneak:key.keyboard.c\nkey_mod:open:key.keyboard.o\n",
        )
        .unwrap();
        // boş paket
        assert!(carry(a.path(), b.path()).unwrap());
        let o = opts(b.path());
        assert!(o.starts_with("version:4325\nlang:tr_tr\n") && o.contains("key_mod:open:key.keyboard.o"), "{o}");
        assert!(!o.contains("renderDistance") && !o.contains("resourcePacks"), "{o}");
        // kendi seçenekleriyle gelen paket
        std::fs::write(b.path().join("options.txt"), "version:100\nlang:en_us\nrenderDistance:8\nkey_key.jump:key.keyboard.space\n").unwrap();
        carry(a.path(), b.path()).unwrap();
        assert_eq!(
            opts(b.path()),
            "version:100\nlang:tr_tr\nrenderDistance:8\nkey_key.jump:key.keyboard.space\nfov:0.5\nsoundCategory_master:0.3\nkey_key.sneak:key.keyboard.c\nkey_mod:open:key.keyboard.o\n"
        );
    }

    #[test]
    fn settings_come_from_the_last_played_pack() {
        let d = tempfile::tempdir().unwrap();
        let store = crate::instances::InstanceStore::new(d.path());
        let mk = |n: &str, played_ago: Option<u64>| {
            let m = store.create(n, "1.21.1", "vanilla", None).unwrap();
            let dir = store.path_of(&m.folder);
            std::fs::write(dir.join("options.txt"), "version:1\n").unwrap();
            if let Some(s) = played_ago {
                std::fs::create_dir_all(dir.join("logs")).unwrap();
                let f = std::fs::File::create(dir.join("logs/latest.log")).unwrap();
                f.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(s)).unwrap();
            }
            m.folder
        };
        let (_, near, new) = (mk("eski", Some(900)), mk("yakin", Some(60)), mk("yeni", None));
        assert_eq!(last_played(&store, &new), Some(store.path_of(&near)));
        assert_eq!(last_played(&store, &near), Some(store.path_of("eski")));
    }

    #[test]
    fn export_without_options_or_content_is_none() {
        let d = tempfile::tempdir().unwrap();
        assert!(export(d.path(), true).is_none());
        std::fs::write(d.path().join("options.txt"), "fov:0.5\nresourcePacks:[]\n").unwrap();
        assert!(export(d.path(), true).is_none());
    }

    #[test]
    fn resource_packs_go_first_and_other_lines_stay() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("options.txt"), "fov:0.5\r\nresourcePacks:[\"vanilla\",\"file/benim.zip\"]\nsoundCategory_master:0.3\n").unwrap();
        apply(d.path(), br#"{"resourcePacks":["file/paket.zip","vanilla"],"incompatibleResourcePacks":["file/paket.zip"]}"#).unwrap();
        assert_eq!(
            opts(d.path()),
            "fov:0.5\nresourcePacks:[\"file/paket.zip\",\"vanilla\",\"file/benim.zip\"]\nsoundCategory_master:0.3\nincompatibleResourcePacks:[\"file/paket.zip\"]\n"
        );
        // Bozuk JSON ve boş veri dosyaya dokunmaz
        apply(d.path(), b"{bozuk").unwrap();
        apply(d.path(), b"{}").unwrap();
        assert!(opts(d.path()).starts_with("fov:0.5\n"));
    }

    #[test]
    fn non_utf8_options_file_does_not_stop_install() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("options.txt"), b"lastServer:caf\xe9\nfov:0.5\n").unwrap();
        apply(d.path(), br#"{"resourcePacks":["vanilla"]}"#).unwrap();
        let o = opts(d.path());
        assert!(o.starts_with("lastServer:caf"), "{o}");
        assert!(o.contains("fov:0.5\n") && o.contains("resourcePacks:[\"vanilla\"]"), "{o}");
    }

    #[test]
    fn key_rules_respect_user_choices() {
        let d = tempfile::tempdir().unwrap();
        // jump: kullanıcı kendi seçmiş, çakışmıyor → kalır
        // drop: q ile inventory çakışıyor, paketten hiç yazılmamış → düzeltilir
        // zoom: satır yok → yazılır
        std::fs::write(
            d.path().join("options.txt"),
            "key_key.jump:key.keyboard.j\nkey_key.drop:key.keyboard.q\nkey_key.inventory:key.keyboard.q\n",
        )
        .unwrap();
        apply(
            d.path(),
            br#"{"keys":{"key.jump":"key.keyboard.space","key.drop":"key.keyboard.x","key.zoom":"key.keyboard.c","bad name":"key.keyboard.a","key.ok":"KEY.Bad"}}"#,
        )
        .unwrap();
        let o = opts(d.path());
        assert!(o.contains("key_key.jump:key.keyboard.j\n"), "{o}");
        assert!(o.contains("key_key.drop:key.keyboard.x\n"), "{o}");
        assert!(o.contains("key_key.zoom:key.keyboard.c\n"), "{o}");
        assert!(!o.contains("bad name") && !o.contains("key.ok"), "{o}");

        // Paket tuşu değiştirir: kullanıcının dokunmadığı (son yazılan değerdeki) satır güncellenir,
        // kullanıcının sonradan değiştirdiği satır korunur.
        let o2 = o.replace("key_key.drop:key.keyboard.x", "key_key.drop:key.keyboard.z");
        std::fs::write(d.path().join("options.txt"), o2).unwrap();
        apply(d.path(), br#"{"keys":{"key.drop":"key.keyboard.y","key.zoom":"key.keyboard.v"}}"#).unwrap();
        let o = opts(d.path());
        assert!(o.contains("key_key.drop:key.keyboard.z\n"), "kullanıcının seçimi kalır: {o}");
        assert!(o.contains("key_key.zoom:key.keyboard.v\n"), "dokunulmamış satır güncellenir: {o}");
        let applied: serde_json::Value =
            serde_json::from_slice(&std::fs::read(d.path().join(APPLIED_KEYS_FILE)).unwrap()).unwrap();
        assert_eq!(applied["key.zoom"], "key.keyboard.v");
        assert_eq!(applied["key.drop"], "key.keyboard.x", "yazılmayan tuşun son değeri değişmez");
    }
}
