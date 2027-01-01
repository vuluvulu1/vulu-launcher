use std::io::Read;
use std::sync::{Arc, Mutex};

use vulu_net::testsrv::{Reply, serve, serve_body};
use vulu_net::{Net, ServerConfig};

use super::*;
use crate::instances::InstalledContent;

fn net(port: u16) -> Net {
    Net::with_server(ServerConfig { base: format!("http://127.0.0.1:{port}"), static_addrs: vec![], doh: vec![], relays: vec![], cache_path: None })
        .unwrap()
}

fn sha1(b: &[u8]) -> String {
    use sha1::Digest;
    hex::encode(sha1::Sha1::digest(b))
}

fn put(p: &Path, b: &[u8]) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, b).unwrap();
}

fn content(source: Option<&str>, project: &str, version: &str, file: &str) -> InstalledContent {
    InstalledContent {
        source: source.map(str::to_string),
        project_id: project.into(),
        version_id: version.into(),
        title: format!("T-{project}"),
        file: file.into(),
        ..Default::default()
    }
}

/// Örnek instance: takipli CF (bağlantı, elle, sürümü değişmiş), takipli Modrinth, takip edilmeyen iki dosya, ayar.
fn instance(store: &InstanceStore) -> InstanceMeta {
    let mut meta = store.create_custom("Paket", "26.3", "fabric", Some("0.17.2")).unwrap();
    let dir = store.path_of(&meta.folder);
    put(&dir.join("mods/a.jar"), b"AAAA");
    put(&dir.join("mods/m.jar"), b"MMMM");
    put(&dir.join("mods/x.jar"), b"XLOCAL");
    put(&dir.join("mods/r.jar"), b"RRRR");
    put(&dir.join("mods/u.jar"), b"UUUU");
    put(&dir.join("mods/sub/inner.jar"), b"IN");
    put(&dir.join("resourcepacks/rp.zip"), b"RP");
    put(&dir.join("config/c.toml"), b"c=1");
    put(&dir.join("saves/w/level.dat"), b"L");
    put(&dir.join("options.txt"), b"key_key.jump:key.keyboard.j\n");
    meta.content = vec![
        content(Some("curseforge"), "10", "100", "mods/a.jar"),
        content(Some("curseforge"), "11", "110", "mods/m.jar"),
        content(Some("curseforge"), "12", "120", "mods/x.jar"),
        content(None, "P1", "V1", "mods/r.jar"),
    ];
    store.save(&meta).unwrap();
    meta
}

fn cf_file(id: u32, mod_id: u32, body: &[u8], url: Option<&str>) -> serde_json::Value {
    serde_json::json!({
        "id": id, "modId": mod_id, "displayName": format!("f{id}"), "fileName": format!("f{id}.jar"),
        "fileLength": body.len(), "downloadUrl": url, "hashes": [{"value": sha1(body), "algo": 1}]
    })
}

fn api_handler(uploads: Arc<Mutex<Vec<Vec<u8>>>>) -> impl Fn(usize, &str, &str) -> Reply + Send + Sync + 'static {
    move |_, path, _| {
        if path == "/api/curseforge/files" {
            let files = serde_json::json!({ "data": [
                cf_file(100, 10, b"AAAA", Some("https://edge.forgecdn.net/files/100/a.jar")),
                cf_file(110, 11, b"MMMM", None),
                cf_file(120, 12, b"XOTHER", Some("https://edge.forgecdn.net/files/120/x.jar")),
            ]});
            return Reply::json(&files.to_string());
        }
        if path == "/api/curseforge/mods" {
            let mods = serde_json::json!({ "data": [
                { "id": 11, "name": "Emm", "slug": "emm", "classId": 6 },
                { "id": 13, "name": "You", "slug": "you", "classId": 6 },
            ]});
            return Reply::json(&mods.to_string());
        }
        if path == "/api/curseforge/fingerprints" {
            let m = serde_json::json!({ "data": { "exactMatches": [
                { "id": 13, "file": cf_file(130, 13, b"UUUU", Some("https://mediafilez.forgecdn.net/files/130/u.jar")) },
            ]}});
            return Reply::json(&m.to_string());
        }
        if let Some(kind) = path.strip_prefix("/api/packs/files?kind=") {
            return Reply::json(&format!(r#"{{"fileId":"{kind}-id","size":1}}"#));
        }
        if path == "/api/packs" {
            return Reply::json(r#"{"id":"p1","name":"Paket","revision":1}"#);
        }
        let _ = &uploads;
        Reply::status(404, "{}")
    }
}

fn modrinth_handler() -> impl Fn(usize, &str) -> Reply + Send + Sync + 'static {
    |_, path| {
        if path.starts_with("/versions?ids=") {
            let v = serde_json::json!([{ "id": "V1", "project_id": "P1", "name": "Ar", "version_number": "1.0", "files": [
                { "url": "https://cdn.modrinth.com/data/P1/versions/V1/r.jar", "filename": "r.jar", "primary": true, "size": 4,
                  "hashes": { "sha1": sha1(b"RRRR"), "sha512": "s512" } }
            ]}]);
            return Reply::json(&v.to_string());
        }
        if path == "/version_files" {
            let v = serde_json::json!({ sha1(b"RP"): { "id": "V2", "project_id": "P2", "name": "Erpe", "version_number": "2", "files": [
                { "url": "https://cdn.modrinth.com/data/P2/versions/V2/rp.zip", "filename": "rp.zip", "size": 2,
                  "hashes": { "sha1": sha1(b"RP") } }
            ]}});
            return Reply::json(&v.to_string());
        }
        Reply::status(404, "{}")
    }
}

fn zip_names(raw: &[u8]) -> Vec<String> {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(raw)).unwrap();
    let mut names: Vec<String> = z.file_names().map(|n| n.unwrap().to_string()).collect();
    names.sort();
    let mut opts = String::new();
    if let Ok(mut f) = z.by_name("vulu-pack.json") {
        f.read_to_string(&mut opts).unwrap();
        assert!(opts.contains("key.jump"), "{opts}");
    }
    names
}

#[tokio::test]
async fn publishes_links_manual_entries_and_zip_then_links_instance() {
    let tmp = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(tmp.path());
    let meta = instance(&store);
    let api = serve_body(api_handler(Default::default())).await;
    let mr = serve(modrinth_handler()).await;
    let net = net(api.port);
    net.set_token(Some("jwt".into()));
    let modrinth = modrinth::Modrinth::with_base(Net::new().unwrap(), &format!("http://127.0.0.1:{}", mr.port));
    let src = Sources { net: &net, modrinth: &modrinth };
    let form = Form {
        name: "  Paket ".into(),
        description: "Açıklama".into(),
        ram_gb: 5,
        includes: vec!["config".into(), "mods".into(), "resourcepacks".into(), "saves".into(), "../x".into(), "MODS".into()],
        roles: Some(vec![]),
        ..Default::default()
    };
    let lines = Mutex::new(Vec::<String>::new());
    let pack = publish(&src, &store, &meta.folder, form, &|l| lines.lock().unwrap().push(l.to_string())).await.unwrap();
    assert_eq!((pack.id.as_str(), pack.revision), ("p1", 1));

    let seen = api.seen.lock().unwrap().clone();
    let upload = seen.iter().find(|s| s.path == "/api/packs/files?kind=overrides").unwrap();
    assert_eq!(upload.auth.as_deref(), Some("Bearer jwt"));
    assert_eq!(zip_names(&upload.raw), ["config/c.toml", "mods/sub/inner.jar", "mods/x.jar", "vulu-pack.json"]);
    assert!(!seen.iter().any(|s| s.path.contains("kind=cover") || s.path.contains("kind=logo")));

    let body: serde_json::Value = serde_json::from_str(&seen.iter().find(|s| s.path == "/api/packs").unwrap().body).unwrap();
    assert_eq!(body["name"], "Paket");
    assert_eq!(body["recommendedRamGb"], 8, "geçersiz RAM → varsayılan");
    assert_eq!(body["includes"], serde_json::json!(["config", "mods", "resourcepacks"]));
    assert_eq!((body["mcVersion"].as_str(), body["loaderVersion"].as_str()), (Some("26.3"), Some("0.17.2")));
    assert_eq!(body["overridesFileId"], "overrides-id");
    assert!(body.get("id").is_none() && body.get("clearLogo").is_none());
    assert_eq!(body["roles"], serde_json::json!([]));
    let mods = body["mods"].as_array().unwrap();
    let by_file = |f: &str| mods.iter().find(|m| m["file"] == f).unwrap_or_else(|| panic!("{f}: {mods:#?}"));
    assert_eq!(mods.len(), 5, "{mods:#?}");
    let a = by_file("mods/a.jar");
    assert_eq!((a["url"].as_str(), a["source"].as_str(), a["manual"].as_bool()), (Some("https://edge.forgecdn.net/files/100/a.jar"), Some("curseforge"), Some(false)));
    assert_eq!(a["sha1"], sha1(b"AAAA"));
    let m = by_file("mods/m.jar");
    assert_eq!((m["url"].as_str(), m["manual"].as_bool()), (Some("https://www.curseforge.com/minecraft/mc-mods/emm/download/110"), Some(true)));
    let r = by_file("mods/r.jar");
    assert_eq!((r["url"].as_str(), r["sha512"].as_str(), r["source"].as_str()), (Some("https://cdn.modrinth.com/data/P1/versions/V1/r.jar"), Some("s512"), None));
    let u = by_file("mods/u.jar");
    assert_eq!((u["projectId"].as_str(), u["versionId"].as_str(), u["title"].as_str()), (Some("13"), Some("130"), Some("You")));
    let rp = by_file("resourcepacks/rp.zip");
    assert_eq!((rp["type"].as_str(), rp["versionId"].as_str()), (Some("resourcepack"), Some("V2")));

    let after = store.get(&meta.folder).unwrap();
    assert_eq!((after.shared_pack_id.as_deref(), after.shared_pack_revision), (Some("p1"), 1));
    // Yalnız bağlantı olarak gidenler "paketten": sürümü tutmayan x.jar zip'e girdi
    let from_pack: Vec<_> = after.content.iter().filter(|c| c.from_pack).map(|c| c.file.as_str()).collect();
    assert_eq!(from_pack, ["mods/a.jar", "mods/m.jar", "mods/r.jar"]);
    assert_eq!(after.description.as_deref(), Some("Açıklama"));
    assert!(lines.lock().unwrap().iter().any(|l| l.contains("rev 1")));
}

#[test]
fn temp_zip_is_removed_on_drop() {
    let z = TempZip::new();
    std::fs::write(&z.0, b"x").unwrap();
    let p = z.0.clone();
    drop(z);
    assert!(!p.exists());
}

#[tokio::test]
async fn update_sends_id_roles_and_images() {
    let tmp = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(tmp.path());
    let mut meta = instance(&store);
    meta.content.clear();
    meta.shared_pack_id = Some("p1".into());
    store.save(&meta).unwrap();
    let cover = tmp.path().join("kapak.PNG");
    std::fs::write(&cover, b"png").unwrap();
    let api = serve_body(api_handler(Default::default())).await;
    let mr = serve(modrinth_handler()).await;
    let net = net(api.port);
    let modrinth = modrinth::Modrinth::with_base(Net::new().unwrap(), &format!("http://127.0.0.1:{}", mr.port));
    let src = Sources { net: &net, modrinth: &modrinth };
    let form = Form {
        update: Some("p1".into()),
        name: "Paket".into(),
        ram_gb: 12,
        includes: vec!["config".into()],
        roles: Some(vec!["r1".into(), "r1".into()]),
        cover: Some(cover),
        ..Default::default()
    };
    publish(&src, &store, &meta.folder, form, &|_| {}).await.unwrap();
    let seen = api.seen.lock().unwrap().clone();
    let body: serde_json::Value = serde_json::from_str(&seen.iter().find(|s| s.path == "/api/packs").unwrap().body).unwrap();
    assert_eq!((body["id"].as_str(), body["recommendedRamGb"].as_u64()), (Some("p1"), Some(12)));
    assert_eq!(body["roles"], serde_json::json!(["r1"]));
    assert_eq!((body["coverFileId"].as_str(), body["coverExt"].as_str()), (Some("cover-id"), Some(".png")));
    assert_eq!(seen.iter().find(|s| s.path == "/api/packs/files?kind=cover").unwrap().raw, b"png");
    // config seçiliydi, mods değil: takipsiz dosyalar aranmadı
    assert!(!seen.iter().any(|s| s.path == "/api/curseforge/fingerprints"));
}

#[tokio::test]
async fn test_pack_flag_is_sent_only_when_set() {
    let tmp = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(tmp.path());
    let mut meta = instance(&store);
    meta.content.clear();
    meta.shared_pack_id = Some("p1".into());
    store.save(&meta).unwrap();
    let api = serve_body(api_handler(Default::default())).await;
    let mr = serve(modrinth_handler()).await;
    let net = net(api.port);
    let modrinth = modrinth::Modrinth::with_base(Net::new().unwrap(), &format!("http://127.0.0.1:{}", mr.port));
    let src = Sources { net: &net, modrinth: &modrinth };
    let form = |update: Option<&str>, mirror_all| Form { update: update.map(Into::into), name: "P".into(), includes: vec!["config".into()], mirror_all, ..Default::default() };
    for f in [form(Some("p1"), None), form(None, Some(true)), form(Some("p1"), Some(false))] {
        publish(&src, &store, &meta.folder, f, &|_| {}).await.unwrap();
    }
    let sent: Vec<_> = api.seen.lock().unwrap().iter().filter(|s| s.path == "/api/packs").map(|s| serde_json::from_str::<serde_json::Value>(&s.body).unwrap()).collect();
    let fields: Vec<_> = sent.iter().map(|b| (b.get("mirrorAll").cloned(), b.get("roles").cloned())).collect();
    assert_eq!(fields, [(None, None), (Some(true.into()), Some("author".into())), (Some(false.into()), None)]);
}

#[tokio::test]
async fn refuses_bad_forms_before_any_request() {
    let tmp = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(tmp.path());
    let meta = instance(&store);
    let api = serve(|_, _| Reply::json("{}")).await;
    let net = net(api.port);
    let modrinth = modrinth::Modrinth::with_base(Net::new().unwrap(), "http://127.0.0.1:9");
    let src = Sources { net: &net, modrinth: &modrinth };
    let big = tmp.path().join("b.webp");
    std::fs::write(&big, vec![0u8; 4 * 1024 * 1024 + 1]).unwrap();
    let cases = [
        (Form { name: " ".into(), ..Default::default() }, "Paket adı"),
        (Form { name: "x".repeat(41), ..Default::default() }, "Paket adı"),
        (Form { name: "ş".repeat(40), description: "a".repeat(601), ..Default::default() }, "Açıklama"),
        (Form { name: "😀".repeat(21), roles: Some(vec![]), ..Default::default() }, "Paket adı"),
        (Form { name: "a".into(), update: Some("baska".into()), ..Default::default() }, "güncellenemez"),
        (Form { name: "a".into(), ..Default::default() }, "kimlerin görebileceği"),
        (Form { name: "a".into(), roles: Some(vec![]), logo: Some(big.clone()), ..Default::default() }, "4 MB"),
        (Form { name: "a".into(), roles: Some(vec![]), cover: Some(tmp.path().join("k.gif")), ..Default::default() }, "PNG"),
    ];
    for (form, want) in cases {
        let err = publish(&src, &store, &meta.folder, form, &|_| {}).await.unwrap_err().to_string();
        assert!(err.contains(want), "{err} ≠ {want}");
    }
    assert_eq!(api.hits(), 0);
}

#[tokio::test]
async fn curseforge_outage_stops_publish_without_upload() {
    let tmp = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(tmp.path());
    let meta = instance(&store);
    let api = serve(|_, path| if path.starts_with("/api/curseforge/") { Reply::status(502, r#"{"error":"kapalı"}"#) } else { Reply::json("{}") }).await;
    let net = net(api.port);
    let modrinth = modrinth::Modrinth::with_base(Net::new().unwrap(), "http://127.0.0.1:9");
    let src = Sources { net: &net, modrinth: &modrinth };
    let form = Form { name: "a".into(), roles: Some(vec![]), ..Default::default() };
    let err = publish(&src, &store, &meta.folder, form, &|_| {}).await.unwrap_err();
    assert!(err.to_string().contains("CurseForge'a ulaşılamadı"), "{err}");
    assert!(!api.seen.lock().unwrap().iter().any(|s| s.path.starts_with("/api/packs")));
    assert!(store.get(&meta.folder).unwrap().shared_pack_id.is_none());
}

#[tokio::test]
async fn roles_set_roles_and_delete_paths() {
    let api = serve(|i, _| if i == 0 { Reply::json(r##"[{"id":"r1","name":"Beta","color":"#9c704c","members":2}]"##) } else { Reply::json("{}") }).await;
    let net = net(api.port);
    assert_eq!(roles(&net).await.unwrap()[0].name, "Beta");
    set_roles(&net, "p 1", &["r1".into()]).await.unwrap();
    delete(&net, "p1").await.unwrap();
    let seen = api.seen.lock().unwrap().clone();
    assert_eq!((seen[1].method.as_str(), seen[1].path.as_str(), seen[1].body.as_str()), ("PUT", "/api/packs/p%201/roles", r#"{"roles":["r1"]}"#));
    assert_eq!((seen[2].method.as_str(), seen[2].path.as_str()), ("DELETE", "/api/packs/p1"));
}

/// Takip edilmeyen iki dosya CurseForge'da yalnız elle inebiliyor: Modrinth'te bulunan bağlantı olur, bulunmayan elle
/// girdisi kalır. Takipli içerikle aynı projeye düşen dosya ikinci bağlantı olmaz, zip'e girer.
#[tokio::test]
async fn manual_matches_prefer_modrinth_and_duplicate_projects_are_zipped() {
    let tmp = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(tmp.path());
    let mut meta = store.create_custom("P", "26.3", "fabric", Some("0.17.2")).unwrap();
    let dir = store.path_of(&meta.folder);
    put(&dir.join("mods/a.jar"), b"AAAA");
    put(&dir.join("mods/q.jar"), b"QQQQ");
    put(&dir.join("mods/w.jar"), b"WWWW");
    put(&dir.join("mods/a2.jar"), b"A2A2");
    put(&dir.join("mods/w2.jar"), b"W2W2");
    meta.content = vec![content(Some("curseforge"), "10", "100", "mods/a.jar")];
    store.save(&meta).unwrap();
    let api = serve_body(|_, path, _| match path {
        "/api/curseforge/files" => Reply::json(&serde_json::json!({ "data": [cf_file(100, 10, b"AAAA", Some("https://edge.forgecdn.net/files/100/a.jar"))] }).to_string()),
        "/api/curseforge/mods" => Reply::json(&serde_json::json!({ "data": [{ "id": 21, "name": "Ve", "slug": "ve", "classId": 6 }] }).to_string()),
        "/api/curseforge/fingerprints" => Reply::json(
            &serde_json::json!({ "data": { "exactMatches": [
                { "file": cf_file(200, 20, b"QQQQ", None) },
                { "file": cf_file(210, 21, b"WWWW", None) },
                { "file": cf_file(211, 21, b"W2W2", None) },
                { "file": cf_file(101, 10, b"A2A2", Some("https://edge.forgecdn.net/files/101/a2.jar")) },
            ]}})
            .to_string(),
        ),
        p if p.starts_with("/api/packs/files") => Reply::json(r#"{"fileId":"f"}"#),
        "/api/packs" => Reply::json(r#"{"id":"p9","name":"P","revision":1}"#),
        _ => Reply::status(404, "{}"),
    })
    .await;
    let mr = serve(|_, path| {
        if path == "/version_files" {
            let v = serde_json::json!({ sha1(b"QQQQ"): { "id": "VQ", "project_id": "PQ", "name": "Ku", "files": [
                { "url": "https://cdn.modrinth.com/data/PQ/versions/VQ/q.jar", "size": 4, "hashes": { "sha1": sha1(b"QQQQ") } }
            ]}});
            return Reply::json(&v.to_string());
        }
        Reply::status(404, "{}")
    })
    .await;
    let net = net(api.port);
    let modrinth = modrinth::Modrinth::with_base(Net::new().unwrap(), &format!("http://127.0.0.1:{}", mr.port));
    let src = Sources { net: &net, modrinth: &modrinth };
    let form = Form { name: "P".into(), includes: vec!["mods".into()], roles: Some(vec![]), ..Default::default() };
    publish(&src, &store, &meta.folder, form, &|_| {}).await.unwrap();
    let seen = api.seen.lock().unwrap().clone();
    let body: serde_json::Value = serde_json::from_str(&seen.iter().find(|s| s.path == "/api/packs").unwrap().body).unwrap();
    let mods = body["mods"].as_array().unwrap();
    let get = |f: &str| mods.iter().find(|m| m["file"] == f).cloned();
    assert_eq!(get("mods/q.jar").unwrap()["url"], "https://cdn.modrinth.com/data/PQ/versions/VQ/q.jar");
    // Elle inen aynı projeden iki dosya: biri bağlantı olur, öteki ne bağlantı ne zip (gömülmez)
    let w = get("mods/w.jar").or_else(|| get("mods/w2.jar")).unwrap();
    assert_eq!(w["manual"].as_bool(), Some(true));
    assert!(get("mods/w.jar").is_none() || get("mods/w2.jar").is_none(), "{mods:#?}");
    assert!(get("mods/a2.jar").is_none(), "aynı projeden ikinci bağlantı: {mods:#?}");
    let zip = seen.iter().find(|s| s.path == "/api/packs/files?kind=overrides").unwrap();
    assert_eq!(zip_names(&zip.raw), ["mods/a2.jar"]);
}

#[tokio::test]
async fn failed_publish_leaves_instance_untouched() {
    let tmp = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(tmp.path());
    let mut meta = instance(&store);
    meta.content.clear();
    store.save(&meta).unwrap();
    let before = std::fs::read(store.path_of(&meta.folder).join("instance.json")).unwrap();
    let api = serve(|_, path| if path == "/api/packs" { Reply::status(400, r#"{"error":"Sürüm bilgisi eksik."}"#) } else { Reply::json(r#"{"fileId":"f"}"#) }).await;
    let net = net(api.port);
    let modrinth = modrinth::Modrinth::with_base(Net::new().unwrap(), "http://127.0.0.1:9");
    let src = Sources { net: &net, modrinth: &modrinth };
    let form = Form { name: "a".into(), includes: vec!["config".into()], roles: Some(vec![]), ..Default::default() };
    let err = publish(&src, &store, &meta.folder, form, &|_| {}).await.unwrap_err();
    assert_eq!(err.to_string(), "Sürüm bilgisi eksik.");
    assert_eq!(std::fs::read(store.path_of(&meta.folder).join("instance.json")).unwrap(), before);
}

#[cfg(unix)]
#[tokio::test]
async fn symlinked_content_is_neither_linked_nor_zipped() {
    let tmp = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    put(&outside.path().join("secret.jar"), b"SECRET");
    let store = InstanceStore::new(tmp.path());
    let mut meta = store.create_custom("S", "26.3", "fabric", Some("0.17.2")).unwrap();
    let dir = store.path_of(&meta.folder);
    put(&dir.join("config/c.toml"), b"c");
    std::fs::create_dir_all(dir.join("mods")).unwrap();
    std::os::unix::fs::symlink(outside.path().join("secret.jar"), dir.join("mods/x.jar")).unwrap();
    meta.content = vec![content(Some("curseforge"), "12", "120", "mods/x.jar")];
    store.save(&meta).unwrap();
    let modrinth = modrinth::Modrinth::with_base(Net::new().unwrap(), "http://127.0.0.1:9");
    let api = serve(|_, _| Reply::status(500, "{}")).await;
    let net = net(api.port);
    let src = Sources { net: &net, modrinth: &modrinth };
    let zip = tmp.path().join("o.zip");
    let built = prepare(&src, &meta, &dir, &["config".into(), "mods".into()], &zip, &|_| {}).await.unwrap();
    assert!(built.mods.is_empty());
    assert_eq!(zip_names(&std::fs::read(&zip).unwrap()), ["config/c.toml"]);
    assert_eq!(api.hits(), 0, "bağ olan içerik için CurseForge'a hiç sorulmadı");
}

#[tokio::test]
async fn fingerprint_outage_stops_publish_and_sha1less_records_match_by_fingerprint() {
    let tmp = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(tmp.path());
    let meta = store.create_custom("P", "26.3", "fabric", Some("0.17.2")).unwrap();
    let dir = store.path_of(&meta.folder);
    put(&dir.join("mods/kapali.jar"), b"KAPALI");
    let modrinth = modrinth::Modrinth::with_base(Net::new().unwrap(), "http://127.0.0.1:9");
    let form = || Form { name: "P".into(), includes: vec!["mods".into()], roles: Some(vec![]), ..Default::default() };

    // Parmak izi araması hata verirse takip edilmeyen dosya gömülmez, yayın durur
    let api = serve(|_, path| if path == "/api/curseforge/fingerprints" { Reply::status(502, "{}") } else { Reply::json("{}") }).await;
    let net1 = net(api.port);
    let err = publish(&Sources { net: &net1, modrinth: &modrinth }, &store, &meta.folder, form(), &|_| {}).await.unwrap_err();
    assert!(err.to_string().contains("CurseForge'a ulaşılamadı"), "{err}");
    assert!(!api.seen.lock().unwrap().iter().any(|s| s.path.starts_with("/api/packs")));

    // sha1'i olmayan kayıt parmak izi ve boyutla eşleşir; yalnız elle inebiliyorsa elle girdisi olur, zip'e girmez
    let fp = crate::curseforge::fingerprint(b"KAPALI");
    let api = serve_body(move |_, path, _| match path {
        "/api/curseforge/fingerprints" => Reply::json(
            &serde_json::json!({ "data": { "exactMatches": [{ "file": {
                "id": 300, "modId": 30, "displayName": "k", "fileName": "kapali.jar", "fileLength": 6, "downloadUrl": null,
                "hashes": [], "fileFingerprint": fp
            }}]}})
            .to_string(),
        ),
        "/api/curseforge/mods" => Reply::json(r#"{"data":[{"id":30,"name":"Kapalı","slug":"kapali","classId":6}]}"#),
        p if p.starts_with("/api/packs/files") => Reply::json(r#"{"fileId":"f"}"#),
        "/api/packs" => Reply::json(r#"{"id":"p3","name":"P","revision":1}"#),
        _ => Reply::status(404, "{}"),
    })
    .await;
    let net2 = net(api.port);
    let mr = serve(|_, _| Reply::json("{}")).await;
    let modrinth = modrinth::Modrinth::with_base(Net::new().unwrap(), &format!("http://127.0.0.1:{}", mr.port));
    publish(&Sources { net: &net2, modrinth: &modrinth }, &store, &meta.folder, form(), &|_| {}).await.unwrap();
    let seen = api.seen.lock().unwrap().clone();
    let body: serde_json::Value = serde_json::from_str(&seen.iter().find(|s| s.path == "/api/packs").unwrap().body).unwrap();
    assert_eq!(body["mods"][0]["manual"].as_bool(), Some(true), "{body:#}");
    let zip = seen.iter().find(|s| s.path == "/api/packs/files?kind=overrides").unwrap();
    assert!(!zip_names(&zip.raw).iter().any(|n| n.contains("kapali")));
}

#[test]
fn includes_take_the_on_disk_spelling() {
    let tmp = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(tmp.path());
    let meta = store.create_custom("P", "26.3", "fabric", Some("0.17.2")).unwrap();
    let dir = store.path_of(&meta.folder);
    put(&dir.join("config/a.toml"), b"a");
    put(&dir.join("KubeJS/s.js"), b"s");
    let form = Form { name: "P".into(), includes: vec!["Config".into(), "kubejs".into(), "yok".into()], roles: Some(vec![]), ..Default::default() };
    let f = normalize(&meta, &dir, form).unwrap();
    assert_eq!(f.includes, ["config", "KubeJS", "yok"]);
}
