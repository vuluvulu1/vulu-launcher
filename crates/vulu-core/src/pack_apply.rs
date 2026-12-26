//! vulu Packs paketini instance'a uygulama (C# `InstallPackAsync`, `UpdatePackAsync`, `ApplyPackAsync`).
//!
//! Güncellemede paketten gelip artık listede olmayan ya da sürümü değişen içerik kaldırılır; kullanıcının kendi
//! eklediğine dokunulmaz (aynı proje paketle gelirse paketinki yerini alır). Paket dosyaları (config…) üzerine yazılır.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use futures_util::TryStreamExt;
use vulu_net::{CancellationToken, DownloadItem, Net};

use crate::fsutil::{make_writable, resolve_inside, zip_guard, ZIP_MAX_BYTES};
use crate::instances::{InstalledContent, InstanceMeta, InstanceStore, ManualDownload};
use crate::packs::{self, PackMod, SharedPack};
use crate::{pack_options, Error, Result};

const DISABLED: &str = ".disabled";
/// Bağlantı başına hız sınırlı olduğundan (bkz. `Net::send_download`) toplam hız eşzamanlı dosya sayısıyla artar.
const CONCURRENCY: usize = 12;
const CURSEFORGE: &str = "curseforge";

/// İlerleme ve günlük. `log` tek satırlık durum metni ve (aşamanın oranı biliniyorsa) yüzdesini alır.
pub struct Job<'a> {
    pub cancel: &'a CancellationToken,
    pub log: &'a (dyn Fn(&str, Option<u8>) + Sync),
}

impl Job<'_> {
    pub fn say(&self, text: &str) {
        (self.log)(text, None);
    }

    /// Tek dosyanın indirme ilerlemesi: metin aynı kalır, yüzde ilerler.
    pub(crate) fn bar(&self, text: String) -> impl Fn(u64, u64) + Send + Sync {
        (self.log)(&text, None);
        move |n, total| {
            if total > 0 {
                (self.log)(&text, Some((n * 100 / total).min(100) as u8));
            }
        }
    }
}

/// Toplu indirmenin ilerlemesi: "Modlar · 12/140 · 85/210 MB" ve yüzde. Yüzde değişince ya da dosya bitince bildirir.
pub(crate) struct Meter<'a> {
    job: &'a Job<'a>,
    label: &'static str,
    files: usize,
    total: u64,
    done: AtomicUsize,
    bytes: AtomicU64,
    shown: AtomicU64,
}

impl<'a> Meter<'a> {
    pub(crate) fn new(job: &'a Job<'a>, label: &'static str, sizes: impl Iterator<Item = u64>) -> Self {
        let (files, total) = sizes.fold((0, 0), |(n, sum), s| (n + 1, sum + s));
        Self { job, label, files, total, done: AtomicUsize::new(0), bytes: AtomicU64::new(0), shown: AtomicU64::new(u64::MAX) }
    }

    /// Bir dosyanın inen baytı `n` oldu; `mine` o dosyanın son bildirdiği (yeniden denemede başa döner).
    pub(crate) fn got(&self, mine: &AtomicU64, n: u64) {
        let d = n.wrapping_sub(mine.swap(n, Ordering::Relaxed));
        self.bytes.fetch_add(d, Ordering::Relaxed);
        self.show(false);
    }

    pub(crate) fn file_done(&self) {
        self.done.fetch_add(1, Ordering::Relaxed);
        self.show(true);
    }

    fn show(&self, always: bool) {
        const MB: u64 = 1024 * 1024;
        let (done, bytes) = (self.done.load(Ordering::Relaxed), self.bytes.load(Ordering::Relaxed));
        let pct = if self.total > 0 { bytes * 100 / self.total } else { done as u64 * 100 / self.files.max(1) as u64 }.min(100);
        if self.shown.swap(pct, Ordering::Relaxed) == pct && !always {
            return;
        }
        let mut text = format!("{} · {done}/{}", self.label, self.files);
        if self.total >= MB {
            text.push_str(&format!(" · {}/{} MB", bytes / MB, self.total.div_ceil(MB)));
        }
        (self.job.log)(&text, Some(pct as u8));
    }
}

/// Bırakılınca silinen geçici dosya.
struct Temp(PathBuf);

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Paketi yeni instance olarak kurar. Hata olursa yarım instance silinir.
pub async fn install(net: &Net, store: &InstanceStore, key: &str, job: &Job<'_>) -> Result<InstanceMeta> {
    let pack = resolve(net, key).await?;
    if store.find_by_pack(&pack.id).is_some() {
        return Err(Error::Invalid(format!("{} zaten kurulu.", pack.name)));
    }
    let mut meta = store.create(&pack.name, &pack.mc_version, &pack.loader, pack.loader_version.as_deref())?;
    // İşaret apply'dan önce konur; çökerse açılışta klasör süpürülür. Başarıda en son kalkar.
    let result = match store.mark_installing(&meta.folder) {
        Ok(()) => {
            job.say(&format!("{} kuruluyor...", pack.name));
            match apply(net, store, &pack, &mut meta, job).await {
                Ok(()) => store.finish_install(&meta.folder),
                Err(e) => Err(e),
            }
        }
        Err(e) => Err(e),
    };
    if let Err(e) = result {
        let _ = store.discard(&meta.folder);
        return Err(e);
    }
    Ok(meta)
}

/// Kurulu paketi son revizyona getirir. (Dünya yedeği F5'te; F4 yayınından önce şart.)
pub async fn update(net: &Net, store: &InstanceStore, key: &str, job: &Job<'_>) -> Result<InstanceMeta> {
    let pack = resolve(net, key).await?;
    let mut meta = store.find_by_pack(&pack.id).ok_or_else(|| Error::Invalid(format!("{} kurulu değil.", pack.name)))?;
    job.say(&format!("{} güncelleniyor (rev {} → {})...", pack.name, meta.shared_pack_revision, pack.revision));
    apply(net, store, &pack, &mut meta, job).await?;
    Ok(meta)
}

/// Kimlik, ad ya da slug → paketin tam bilgisi (sürümleri doğrulanmış).
async fn resolve(net: &Net, key: &str) -> Result<SharedPack> {
    let list = packs::list(net).await?;
    let id = packs::find(&list, key).map(|p| p.id.clone()).unwrap_or_else(|| key.to_string());
    let pack = packs::get(net, &id).await?.ok_or_else(|| Error::Invalid(format!("Paket bulunamadı: {key}")))?;
    packs::validate_versions(&pack)?;
    Ok(pack)
}

fn same_source(a: Option<&str>, b: Option<&str>) -> bool {
    (a == Some(CURSEFORGE)) == (b == Some(CURSEFORGE))
}

/// Paket dosyasının asıl kaynağı izinli mi: Modrinth ya da CurseForge CDN, https.
pub fn allowed_source(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("").to_ascii_lowercase();
    matches!(host.as_str(), "cdn.modrinth.com" | "edge.forgecdn.net" | "mediafilez.forgecdn.net")
}

/// İki içerik yolu aynı dosyayı mı gösteriyor (C# OrdinalIgnoreCase yalnız Windows'ta doğru).
fn same_file(a: &str, b: &str) -> bool {
    if cfg!(windows) { a.eq_ignore_ascii_case(b) } else { a == b }
}

pub(crate) fn manual_page_ok(url: &str) -> bool {
    url.strip_prefix("https://www.curseforge.com").is_some_and(|r| r.is_empty() || r.starts_with('/'))
}

/// Paketin içeriğini ve dosyalarını instance'a uygular, instance bilgisini kaydeder.
pub async fn apply(net: &Net, store: &InstanceStore, pack: &SharedPack, meta: &mut InstanceMeta, job: &Job<'_>) -> Result<()> {
    let dir = store.path_of(&meta.folder);
    // Proje başına ilk kayıt (C# GroupBy(...).First())
    let mut wanted: Vec<&PackMod> = Vec::new();
    for m in &pack.mods {
        if !wanted.iter().any(|w| w.project_id == m.project_id) {
            wanted.push(m);
        }
    }

    // Sunucudan gelen her şey önce doğrulanır; geçersiz bir girdi varsa hiçbir dosyaya dokunulmaz
    for m in &wanted {
        if resolve_inside(&dir, &m.file).is_none() {
            return Err(Error::Invalid(format!("Paket geçersiz bir dosya yolu içeriyor: {}", m.file)));
        }
        let ok = if m.manual { manual_page_ok(&m.url) } else { allowed_source(&m.url) };
        if !ok {
            return Err(Error::Invalid(format!("Paket izin verilmeyen bir adres içeriyor: {}", m.title)));
        }
    }

    // Paketten gelip artık olmayan ya da sürümü değişen içerik kaldırılır; dosyalar ancak yenileri inince silinir:
    // yarıda kesilen güncelleme oyunu eksik modla bırakmaz. Diskten kaybolan (ör. antivirüsün sildiği) yeniden iner.
    let mut kept = Vec::new();
    let mut stale: Vec<String> = Vec::new();
    for c in std::mem::take(&mut meta.content) {
        let stays = !c.from_pack
            || wanted.iter().any(|m| m.project_id == c.project_id && m.version_id == c.version_id) && content_present(&dir, &c.file);
        if stays {
            kept.push(c);
        } else {
            stale.push(c.file);
        }
    }
    meta.content = kept;

    let missing: Vec<&PackMod> = wanted
        .iter()
        .copied()
        .filter(|m| {
            !meta
                .content
                .iter()
                .any(|c| c.from_pack && c.project_id == m.project_id && same_source(c.source.as_deref(), m.source.as_deref()))
        })
        .collect();

    for m in missing.iter().filter(|m| m.manual) {
        queue_manual(&dir, meta, m);
    }
    let downloads: Vec<PackMod> = missing.iter().filter(|m| !m.manual).map(|m| (*m).clone()).collect();
    let api_base = net.server().map(|s| s.api_base()).unwrap_or_default();
    // Hazırlık klasörü: inenler önce burada toplanır, hata olursa burada kalır; yeniden denenince kaldığı yerden sürer.
    let stage = stage_dir(store, pack);
    // Paket dosyaları modlarla birlikte iner; modlar önce biterse durum satırı onu gösterir
    let overrides_url = packs::overrides_url(&api_base, &pack.id);
    let got = tokio::try_join!(
        async {
            download_staged(net, &api_base, &stage, &downloads, job).await?;
            job.say("Paket dosyaları indiriliyor...");
            Ok(())
        },
        fetch_overrides(net, &overrides_url, store, job.cancel),
    );
    let zip = match got {
        Ok(((), z)) => z,
        Err(e) => {
            remove_empty_dirs(&stage);
            let _ = std::fs::remove_dir(store.path_of(".vulu-tmp"));
            return Err(e);
        }
    };

    // Her şey indi: ancak şimdi instance'a dokunulur
    job.say("Dosyalar yerleştiriliyor...");
    for f in &stale {
        delete_content_file(&dir, f);
    }

    let mut stale_own = Vec::new();
    for m in &missing {
        // Kullanıcı aynı modu kendisi kurduysa paketinki onun yerini alır
        if let Some(i) =
            meta.content.iter().position(|c| c.project_id == m.project_id && same_source(c.source.as_deref(), m.source.as_deref()))
        {
            let own = meta.content.remove(i);
            if !same_file(&own.file, &m.file) {
                stale_own.push(own.file);
            }
        }
        meta.content.push(InstalledContent {
            source: (m.source.as_deref() == Some(CURSEFORGE)).then(|| CURSEFORGE.to_string()),
            project_id: m.project_id.clone(),
            version_id: m.version_id.clone(),
            title: m.title.clone(),
            version_number: m.version_number.clone(),
            r#type: m.r#type.clone(),
            file: m.file.clone(),
            icon_url: m.icon_url.clone(),
            from_pack: true,
            extra: Default::default(),
        });
    }

    let (st, zp, d) = (stage.clone(), zip.0.clone(), dir.clone());
    let placed = tokio::task::spawn_blocking(move || {
        for f in &stale_own {
            delete_content_file(&d, f);
        }
        crate::cf_modpack::place_staged(&st, &d)?;
        extract(&zp, &d)
    })
    .await
    .expect("yerleştirme görevi");
    drop(zip);
    let _ = std::fs::remove_dir_all(&stage);
    let _ = std::fs::remove_dir(store.path_of(".vulu-tmp"));
    placed?;

    meta.mc_version = pack.mc_version.clone();
    meta.loader = pack.loader.clone();
    meta.loader_version = pack.loader_version.clone();
    meta.description = Some(pack.description.clone());
    meta.ram_gb = pack.recommended_ram_gb;
    meta.shared_pack_id = Some(pack.id.clone());
    meta.shared_pack_revision = pack.revision;
    store.save(meta)
}

/// İçerik dosyası yerinde mi (kullanıcının kapattığı `.disabled` hâli de sayılır).
pub fn content_present(dir: &Path, relative: &str) -> bool {
    let Some(path) = resolve_inside(dir, relative) else { return false };
    let mut disabled = path.as_os_str().to_owned();
    disabled.push(DISABLED);
    path.is_file() || Path::new(&disabled).is_file()
}

/// vulu paketinin diskte olması gereken ama olmayan dosyaları (elle indirilecekler hariç).
pub fn missing_files(dir: &Path, meta: &InstanceMeta) -> Vec<String> {
    let waiting = |f: &str| meta.pending_manual.iter().any(|p| same_file(&format!("{}/{}", p.folder, p.file_name), f));
    meta.content.iter().filter(|c| c.from_pack && !waiting(&c.file) && !content_present(dir, &c.file)).map(|c| c.file.clone()).collect()
}

/// Paketin bu revizyonunun hazırlık klasörü: instances/.vulu-tmp/stage-<özet>
fn stage_dir(store: &InstanceStore, pack: &SharedPack) -> PathBuf {
    use sha1::Digest;
    let h = hex::encode(sha1::Sha1::digest(format!("{}#{}", pack.id, pack.revision)));
    store.path_of(".vulu-tmp").join(format!("stage-{}", &h[..16]))
}

/// Boş kalan klasörleri siler (inmiş dosyası olan kalır).
fn remove_empty_dirs(dir: &Path) {
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())) {
            remove_empty_dirs(&e.path());
        }
        let _ = std::fs::remove_dir(dir);
    }
}

/// Bağlantı koptuğunda bütün turun yinelenmesi: inenler hazırlık klasöründe durduğu için yalnız eksikler iner.
const ROUNDS: u32 = 3;

async fn download_staged(net: &Net, api_base: &str, stage: &Path, mods: &[PackMod], job: &Job<'_>) -> Result<()> {
    let mut round = 1;
    loop {
        match download_round(net, api_base, stage, mods, job).await {
            Err(Error::Net(e)) if e.is_transient() && round < ROUNDS => {
                job.say("Bağlantı koptu, kaldığı yerden sürdürülecek...");
                tokio::select! {
                    _ = job.cancel.cancelled() => return Err(vulu_net::Error::Cancelled.into()),
                    _ = tokio::time::sleep(std::time::Duration::from_secs(4 * u64::from(round))) => {}
                }
                round += 1;
            }
            r => return r,
        }
    }
}

async fn download_round(net: &Net, api_base: &str, stage: &Path, mods: &[PackMod], job: &Job<'_>) -> Result<()> {
    if mods.is_empty() {
        return Ok(());
    }
    let meter = Meter::new(job, "Modlar", mods.iter().map(|m| m.size));
    // Sahipli kopyalar: başvuru taşıyan akış tokio::spawn içinde "FnOnce is not general enough" hatası veriyor
    let mut mods = mods.to_vec();
    // büyükler önce: sona kalan tek büyük dosya bütün kurulumu bekletmesin
    mods.sort_by_key(|m| std::cmp::Reverse(m.size));
    futures_util::stream::iter(mods.into_iter().map(Ok::<PackMod, Error>))
        .map_ok(|m| {
            let path = resolve_inside(stage, &m.file).expect("yukarıda doğrulandı");
            let meter = &meter;
            async move {
                let mine = AtomicU64::new(0);
                download_mod(net, api_base, &m, path, job, |n| meter.got(&mine, n)).await?;
                meter.file_done();
                Ok::<_, Error>(())
            }
        })
        .try_buffer_unordered(CONCURRENCY)
        .try_collect::<Vec<()>>()
        .await?;
    Ok(())
}

/// Önce vulu aynası (varsa), inmezse asıl kaynak; sha1/sha512/boyut doğrulanır.
pub(crate) async fn download_mod(
    net: &Net,
    api_base: &str,
    m: &PackMod,
    path: PathBuf,
    job: &Job<'_>,
    got: impl Fn(u64) + Send + Sync,
) -> Result<()> {
    let cancel = job.cancel;
    let item = |url: String| DownloadItem {
        url,
        path: path.clone(),
        sha1: m.sha1.clone().filter(|s| !s.is_empty()),
        size: (m.size > 0).then_some(m.size),
        sha512: m.sha512.clone().filter(|s| !s.is_empty()),
    };
    let name = if m.title.is_empty() { m.file.as_str() } else { m.title.as_str() };
    if m.mirrored
        && let Some(blob) = packs::blob_url(api_base, m.sha1.as_deref())
    {
        match net.download_all_cancel(vec![item(blob)], 1, vulu_net::Existing::Hash, cancel, |n, _| got(n)).await {
            Ok(()) => return Ok(()),
            Err(vulu_net::Error::Cancelled) => return Err(vulu_net::Error::Cancelled.into()),
            Err(e) => job.say(&format!("{name}: vulu sunucusundan inmedi ({e}), asıl kaynağından deneniyor.")),
        }
    }
    net.download_all_cancel(vec![item(m.url.clone())], 1, vulu_net::Existing::Hash, cancel, |n, _| got(n)).await?;
    Ok(())
}

/// Elle indirilecek dosyayı bekleyenlere ekler (yerinde ve sağlamsa eklemez).
pub(crate) fn queue_manual(dir: &Path, meta: &mut InstanceMeta, m: &PackMod) {
    if let (Some(path), Some(sha1)) = (resolve_inside(dir, &m.file), m.sha1.as_deref())
        && let Ok(bytes) = std::fs::read(path)
    {
        use sha1::Digest;
        if hex::encode(sha1::Sha1::digest(&bytes)).eq_ignore_ascii_case(sha1) {
            return;
        }
    }
    meta.pending_manual.retain(|p| p.file_id.as_deref() != Some(m.version_id.as_str()) && p.project_id.as_deref() != Some(m.project_id.as_str()));
    let folder = m.file.split_once('/').map_or("mods", |(f, _)| f).to_string();
    let file_name = m.file.rsplit('/').next().unwrap_or(&m.file).to_string();
    meta.pending_manual.push(ManualDownload {
        title: m.title.clone(),
        url: m.url.clone(),
        folder,
        file_name,
        sha1: m.sha1.as_ref().map(|s| s.to_ascii_lowercase()),
        length: m.size,
        project_id: Some(m.project_id.clone()),
        file_id: Some(m.version_id.clone()),
        r#type: m.r#type.clone(),
        icon_url: m.icon_url.clone(),
        extra: Default::default(),
    });
}

/// Elle indirilecek dosya yerinde ve (verilmişse) sha1'i tutuyor mu.
pub fn manual_in_place(dir: &Path, m: &ManualDownload) -> bool {
    let Some(path) = resolve_inside(dir, &format!("{}/{}", m.folder, m.file_name)) else { return false };
    let Ok(bytes) = std::fs::read(path) else { return false };
    match m.sha1.as_deref() {
        Some(expected) => {
            use sha1::Digest;
            hex::encode(sha1::Sha1::digest(&bytes)).eq_ignore_ascii_case(expected)
        }
        None => true,
    }
}

pub(crate) fn delete_content_file(dir: &Path, relative: &str) {
    let Some(path) = resolve_inside(dir, relative) else { return };
    let mut disabled = path.as_os_str().to_owned();
    disabled.push(DISABLED);
    for p in [path, PathBuf::from(disabled)] {
        make_writable(&p);
        let _ = std::fs::remove_file(&p);
    }
}

/// Paket dosyalarının zip'ini geçici klasöre indirir (açmaz); bozuk zip burada yakalanır.
async fn fetch_overrides(net: &Net, url: &str, store: &InstanceStore, cancel: &CancellationToken) -> Result<Temp> {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let tmp_dir = store.path_of(".vulu-tmp");
    std::fs::create_dir_all(&tmp_dir).map_err(|e| Error::io(&tmp_dir, e))?;
    let zip_path = tmp_dir.join(format!(
        "pack-{}-{}.zip",
        std::process::id(),
        N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let item = DownloadItem { url: url.to_string(), path: zip_path.clone(), sha1: None, size: None, sha512: None };
    let zip = Temp(zip_path);
    net.download_all_cancel(vec![item], 1, vulu_net::Existing::Hash, cancel, |_, _| {}).await?;
    let f = std::fs::File::open(&zip.0).map_err(|e| Error::io(&zip.0, e))?;
    zip_guard(&mut zip::ZipArchive::new(std::io::BufReader::new(f))?, ZIP_MAX_BYTES)?;
    Ok(zip)
}

/// Overrides zip'ini açar: ZipGuard, kök dışı yollar atlanır, `instance.json` yazılmaz, `vulu-pack.json` → options.txt.
pub fn extract(zip_path: &Path, dir: &Path) -> Result<()> {
    let file = std::fs::File::open(zip_path).map_err(|e| Error::io(zip_path, e))?;
    let mut zip = zip::ZipArchive::new(std::io::BufReader::new(file))?;
    zip_guard(&mut zip, ZIP_MAX_BYTES)?;
    std::fs::create_dir_all(dir).map_err(|e| Error::io(dir, e))?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i)?;
        let Ok(name) = entry.name().map(|n| n.to_string()) else { continue };
        if name.ends_with('/') {
            continue;
        }
        // Özel dosyalar çözülmüş yola göre tanınır (`./instance.json`, `x/../vulu-pack.json`)
        let Some(path) = resolve_inside(dir, &name) else { continue };
        let rel = path.strip_prefix(dir).unwrap_or(&path).to_string_lossy().replace('\\', "/");
        if rel.eq_ignore_ascii_case(crate::instances::META_FILE) {
            continue;
        }
        if rel == pack_options::FILE_NAME {
            let mut json = Vec::new();
            std::io::Read::read_to_end(&mut entry, &mut json).map_err(|e| Error::io(zip_path, e))?;
            pack_options::apply(dir, &json).map_err(|e| Error::io(&dir.join("options.txt"), e))?;
            continue;
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| Error::io(parent, e))?;
        }
        make_writable(&path);
        let mut out = std::fs::File::create(&path).map_err(|e| Error::io(&path, e))?;
        std::io::copy(&mut entry, &mut out).map_err(|e| Error::io(&path, e))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::io::Write;
    use std::sync::Arc;
    use vulu_net::ServerConfig;
    use vulu_net::testsrv::{Reply, serve};

    fn sha1(b: &[u8]) -> String {
        use sha1::Digest;
        hex::encode(sha1::Sha1::digest(b))
    }

    fn zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, body) in entries {
            w.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            w.write_all(body).unwrap();
        }
        w.finish().unwrap().into_inner()
    }

    fn pmod(project: &str, version: &str, file: &str, body: &[u8]) -> PackMod {
        PackMod {
            project_id: project.into(),
            version_id: version.into(),
            title: project.into(),
            file: file.into(),
            url: format!("https://cdn.modrinth.com/data/{project}/{version}.jar"),
            sha1: Some(sha1(body)),
            size: body.len() as u64,
            mirrored: true,
            ..Default::default()
        }
    }

    fn content(project: &str, version: &str, file: &str, from_pack: bool) -> InstalledContent {
        InstalledContent {
            project_id: project.into(),
            version_id: version.into(),
            file: file.into(),
            from_pack,
            r#type: "mod".into(),
            ..Default::default()
        }
    }

    /// Paket sunucusu: `/api/packs`, `/api/packs/<id>`, blob'lar (sha1 → gövde) ve overrides zip'i.
    async fn pack_server(pack: SharedPack, blobs: HashMap<String, Vec<u8>>, overrides: Vec<u8>) -> u16 {
        let pack = Arc::new(pack);
        let srv = serve(move |_, path| {
            let id = &pack.id;
            if path == "/api/packs" {
                Reply::json(&serde_json::to_string(&vec![pack.as_ref()]).unwrap())
            } else if path == format!("/api/packs/{id}") {
                Reply::json(&serde_json::to_string(pack.as_ref()).unwrap())
            } else if path == format!("/api/packs/{id}/overrides") {
                Reply { status: 200, content_type: "application/zip", body: overrides.clone() }
            } else if let Some(b) = path.strip_prefix("/api/packs/blob/").and_then(|s| blobs.get(s)) {
                Reply { status: 200, content_type: "application/octet-stream", body: b.clone() }
            } else {
                Reply::status(404, r#"{"error":"yok"}"#)
            }
        })
        .await;
        let port = srv.port;
        std::mem::forget(srv);
        port
    }

    fn net(port: u16) -> Net {
        Net::with_server(ServerConfig {
            base: format!("http://127.0.0.1:{port}"),
            static_addrs: vec![],
            doh: vec![],
            relays: vec![],
            cache_path: None,
        })
        .unwrap()
    }

    fn job(cancel: &CancellationToken) -> Job<'_> {
        Job { cancel, log: &|_, _| {} }
    }

    fn base_pack(mods: Vec<PackMod>) -> SharedPack {
        SharedPack {
            id: "p1".into(),
            name: "Deneme Paketi".into(),
            mc_version: "1.21.1".into(),
            loader: "fabric".into(),
            loader_version: Some("0.16.0".into()),
            recommended_ram_gb: 6,
            revision: 5,
            mods,
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn update_diffs_content_and_keeps_users_own_mods() {
        let tmp = tempfile::tempdir().unwrap();
        let store = InstanceStore::new(tmp.path());
        let mut meta = store.create("Deneme Paketi", "1.21.1", "fabric", Some("0.16.0")).unwrap();
        let dir = store.path_of(&meta.folder);
        let put = |rel: &str| {
            let p = dir.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b"eski").unwrap();
        };
        for f in ["mods/a-1.jar", "mods/b-1.jar", "mods/c-1.jar.disabled", "mods/kendi.jar", "mods/P-1.JAR"] {
            put(f);
        }
        meta.content = vec![
            content("A", "1", "mods/a-1.jar", true),
            content("B", "1", "mods/b-1.jar", true),
            content("C", "1", "mods/c-1.jar", true),
            content("U", "1", "mods/kendi.jar", false),
            content("P", "0", "mods/P-1.JAR", false),
        ];
        meta.shared_pack_id = Some("p1".into());
        store.save(&meta).unwrap();

        let mods = vec![
            pmod("A", "1", "mods/a-1.jar", b"eski"),
            pmod("B", "2", "mods/b-2.jar", b"bee iki"),
            pmod("P", "1", "mods/p-1.jar", b"paketin p'si"),
            pmod("N", "1", "mods/n-1.jar", b"yeni"),
        ];
        let blobs: HashMap<_, _> =
            [b"bee iki".as_slice(), b"paketin p'si", b"yeni"].iter().map(|b| (sha1(b), b.to_vec())).collect();
        let overrides = zip(&[
            ("config/ayar.toml", b"x=1"),
            ("../kacis.txt", b"kotu"),
            ("instance.json", b"{}"),
            ("vulu-pack.json", br#"{"resourcePacks":["file/paket.zip"]}"#),
        ]);
        let port = pack_server(base_pack(mods), blobs, overrides).await;
        let cancel = CancellationToken::new();
        let meta = update(&net(port), &store, "p1", &job(&cancel)).await.unwrap();

        let exists = |rel: &str| dir.join(rel).exists();
        assert!(exists("mods/a-1.jar"), "aynı sürüm kalır");
        assert!(!exists("mods/b-1.jar") && exists("mods/b-2.jar"), "sürümü değişen yenilenir");
        assert!(!exists("mods/c-1.jar.disabled"), "paketten çıkan (kapatılmış hâli dahil) silinir");
        assert!(exists("mods/kendi.jar"), "kullanıcının modu kalır");
        assert!(exists("mods/p-1.jar"), "paket aynı projeyi getirince onunki yerini alır");
        if !cfg!(windows) {
            assert!(!exists("mods/P-1.JAR"), "Linux'ta harf farkı ayrı dosya: kullanıcınınki silinir");
        }
        assert_eq!(std::fs::read(dir.join("mods/n-1.jar")).unwrap(), b"yeni");
        assert_eq!(std::fs::read_to_string(dir.join("config/ayar.toml")).unwrap(), "x=1");
        assert!(!tmp.path().join("kacis.txt").exists(), "zip'teki .. yolu yazılmaz");
        assert!(std::fs::read_to_string(dir.join("options.txt")).unwrap().contains("file/paket.zip"));
        assert!(!tmp.path().join(".vulu-tmp").exists());

        let mut projects: Vec<(&str, bool)> = meta.content.iter().map(|c| (c.project_id.as_str(), c.from_pack)).collect();
        projects.sort();
        assert_eq!(projects, [("A", true), ("B", true), ("N", true), ("P", true), ("U", false)]);
        let saved = store.get(&meta.folder).unwrap();
        assert_eq!((saved.shared_pack_revision, saved.ram_gb), (5, 6));
        assert_eq!(saved.content.len(), 5, "instance.json zip'ten değil, paketten güncellenir");
    }

    #[tokio::test]
    async fn bad_urls_and_paths_are_rejected_before_touching_files() {
        let tmp = tempfile::tempdir().unwrap();
        let store = InstanceStore::new(tmp.path());
        let cancel = CancellationToken::new();
        let cases = [
            PackMod { url: "https://evil.example/x.jar".into(), ..pmod("X", "1", "mods/x.jar", b"x") },
            PackMod { url: "http://cdn.modrinth.com/x.jar".into(), ..pmod("X", "1", "mods/x.jar", b"x") },
            pmod("X", "1", "mods/../../x.jar", b"x"),
            pmod("X", "1", "C:/x.jar", b"x"),
            PackMod { manual: true, url: "https://curseforge.com.evil/x".into(), ..pmod("X", "1", "mods/x.jar", b"x") },
        ];
        for bad in cases {
            let port = pack_server(base_pack(vec![bad.clone()]), HashMap::new(), zip(&[])).await;
            let err = install(&net(port), &store, "p1", &job(&cancel)).await.unwrap_err();
            assert!(matches!(err, Error::Invalid(_)), "{bad:?}: {err}");
            assert!(store.list().is_empty(), "yarım instance kalmaz: {bad:?}");
        }
    }

    #[tokio::test]
    async fn manual_curseforge_file_goes_to_pending_and_mirror_failure_falls_back() {
        let tmp = tempfile::tempdir().unwrap();
        let store = InstanceStore::new(tmp.path());
        let manual = PackMod {
            manual: true,
            source: Some("curseforge".into()),
            url: "https://www.curseforge.com/minecraft/mc-mods/x/download/123".into(),
            ..pmod("M", "123", "resourcepacks/m.zip", b"m")
        };
        // Ayna yok (blob 404) ve asıl kaynak dışarıda: kurulum hata verir, instance silinir
        let unmirrored = pmod("Z", "1", "mods/z.jar", b"z");
        let port = pack_server(base_pack(vec![manual.clone(), unmirrored]), HashMap::new(), zip(&[])).await;
        let cancel = CancellationToken::new();
        let logs = std::sync::Mutex::new(Vec::<String>::new());
        let log = |s: &str, _: Option<u8>| logs.lock().unwrap().push(s.to_string());
        let res = install(&net(port), &store, "Deneme Paketi", &Job { cancel: &cancel, log: &log }).await;
        assert!(res.is_err());
        assert!(logs.lock().unwrap().iter().any(|l| l.contains("asıl kaynağından deneniyor")), "{:?}", logs.lock().unwrap());
        assert!(store.list().is_empty());
        assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 0, "hatada işaretli klasör de silinir");

        let port = pack_server(base_pack(vec![manual]), HashMap::new(), zip(&[])).await;
        let meta = install(&net(port), &store, "deneme-paketi", &job(&cancel)).await.unwrap();
        assert!(
            !store.path_of(&meta.folder).join(crate::instances::INSTALLING_MARKER).exists(),
            "başarılı kurulumda işaret kalmaz"
        );
        assert!(store.try_load(&meta.folder).is_some());
        assert_eq!(meta.pending_manual.len(), 1);
        let p = &meta.pending_manual[0];
        assert_eq!((p.folder.as_str(), p.file_name.as_str()), ("resourcepacks", "m.zip"));
        assert_eq!(meta.content[0].source.as_deref(), Some("curseforge"));
        // İkinci kurulum reddedilir
        let err = install(&net(port), &store, "p1", &job(&cancel)).await.unwrap_err();
        assert!(err.to_string().contains("zaten kurulu"), "{err}");
    }

    /// Güncelleme yarıda kesilirse eski modlar yerinde kalır; yeniden denenince yalnız eksik dosya iner.
    #[tokio::test]
    async fn failed_update_keeps_old_files_and_resumes() {
        let tmp = tempfile::tempdir().unwrap();
        let store = InstanceStore::new(tmp.path());
        let mut meta = store.create("Deneme Paketi", "1.21.1", "fabric", Some("0.16.0")).unwrap();
        let dir = store.path_of(&meta.folder);
        std::fs::create_dir_all(dir.join("mods")).unwrap();
        std::fs::write(dir.join("mods/a-1.jar"), b"eski").unwrap();
        meta.content = vec![content("A", "1", "mods/a-1.jar", true)];
        meta.shared_pack_id = Some("p1".into());
        store.save(&meta).unwrap();
        // B'nin kopyası yok ve asıl adresi de yok: güncelleme düşer
        let mods = vec![pmod("A", "2", "mods/a-2.jar", b"yeni a"), pmod("B", "1", "mods/b-1.jar", b"bee")];
        let a = (sha1(b"yeni a"), b"yeni a".to_vec());
        let port = pack_server(base_pack(mods.clone()), HashMap::from([a.clone()]), zip(&[])).await;
        let cancel = CancellationToken::new();
        assert!(update(&net(port), &store, "p1", &job(&cancel)).await.is_err());
        assert_eq!(std::fs::read(dir.join("mods/a-1.jar")).unwrap(), b"eski", "eski mod silinmez");
        assert!(!dir.join("mods/a-2.jar").exists(), "iki sürüm yan yana kalmaz");
        assert_eq!(store.get(&meta.folder).unwrap().shared_pack_revision, 0);

        // İkinci deneme: A sunucuda artık yok ama hazırlık klasöründe duruyor
        let port = pack_server(base_pack(mods), HashMap::from([(sha1(b"bee"), b"bee".to_vec())]), zip(&[])).await;
        let pack = packs::get(&net(port), "p1").await.unwrap().unwrap();
        let kept = stage_dir(&store, &pack).join("mods/a-2.jar").exists();
        let r = update(&net(port), &store, "p1", &job(&cancel)).await;
        assert!(kept, "inen dosya hazırlıkta bekler");
        r.unwrap();
        assert!(!dir.join("mods/a-1.jar").exists());
        assert_eq!(std::fs::read(dir.join("mods/a-2.jar")).unwrap(), b"yeni a");
        assert_eq!(std::fs::read(dir.join("mods/b-1.jar")).unwrap(), b"bee");
        assert!(!tmp.path().join(".vulu-tmp").exists());
    }

    /// Diskten kaybolan paket dosyası (antivirüs) fark edilir ve aynı revizyonda yeniden iner.
    #[tokio::test]
    async fn vanished_pack_file_is_reported_and_restored() {
        let tmp = tempfile::tempdir().unwrap();
        let store = InstanceStore::new(tmp.path());
        let port = pack_server(
            base_pack(vec![pmod("A", "1", "mods/a.jar", b"mod"), pmod("B", "1", "mods/b.jar", b"kapali")]),
            HashMap::from([(sha1(b"mod"), b"mod".to_vec()), (sha1(b"kapali"), b"kapali".to_vec())]),
            zip(&[]),
        )
        .await;
        let cancel = CancellationToken::new();
        let meta = install(&net(port), &store, "p1", &job(&cancel)).await.unwrap();
        let dir = store.path_of(&meta.folder);
        std::fs::rename(dir.join("mods/b.jar"), dir.join("mods/b.jar.disabled")).unwrap();
        assert!(missing_files(&dir, &meta).is_empty(), "kapatılan mod eksik sayılmaz");
        std::fs::remove_file(dir.join("mods/a.jar")).unwrap();
        assert_eq!(missing_files(&dir, &meta), ["mods/a.jar"]);
        let meta = update(&net(port), &store, "p1", &job(&cancel)).await.unwrap();
        assert!(missing_files(&dir, &meta).is_empty());
        assert!(dir.join("mods/a.jar").exists() && !dir.join("mods/b.jar").exists());
    }

    #[tokio::test]
    async fn successful_install_removes_marker() {
        let tmp = tempfile::tempdir().unwrap();
        let store = InstanceStore::new(tmp.path());
        let body = b"mod";
        let port = pack_server(
            base_pack(vec![pmod("A", "1", "mods/a-1.jar", body)]),
            HashMap::from([(sha1(body), body.to_vec())]),
            zip(&[]),
        )
        .await;
        let cancel = CancellationToken::new();
        let meta = install(&net(port), &store, "p1", &job(&cancel)).await.unwrap();
        let dir = store.path_of(&meta.folder);
        assert!(!dir.join(crate::instances::INSTALLING_MARKER).exists());
        assert!(dir.join("mods/a-1.jar").exists());
        assert_eq!(store.list().len(), 1);
        assert!(store.sweep_unfinished().is_empty());
        assert!(dir.exists(), "başarılı kurulum süpürülmez");
    }

    #[test]
    fn extract_never_overwrites_instance_json() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("inst");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("instance.json"), "asil").unwrap();
        let zp = tmp.path().join("o.zip");
        std::fs::write(&zp, zip(&[("INSTANCE.JSON", b"zip"), ("instance.json", b"zip"), ("a/b.txt", b"ok")])).unwrap();
        extract(&zp, &dir).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("instance.json")).unwrap(), "asil");
        assert_eq!(std::fs::read_to_string(dir.join("a/b.txt")).unwrap(), "ok");
    }

    #[test]
    fn extract_checks_resolved_paths_for_special_files() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("inst");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("instance.json"), "asil").unwrap();
        let zp = tmp.path().join("o.zip");
        std::fs::write(
            &zp,
            zip(&[
                ("./instance.json", b"zip"),
                ("x/../instance.json", b"zip"),
                ("./vulu-pack.json", br#"{"resourcePacks":["file/p.zip"]}"#),
            ]),
        )
        .unwrap();
        extract(&zp, &dir).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("instance.json")).unwrap(), "asil");
        assert!(!dir.join("vulu-pack.json").exists(), "seçenek dosyası düz dosya olarak yazılmaz");
        assert!(std::fs::read_to_string(dir.join("options.txt")).unwrap().contains("file/p.zip"));
    }

    #[test]
    fn same_file_is_case_sensitive_off_windows() {
        assert!(same_file("mods/a.jar", "mods/a.jar"));
        assert_eq!(same_file("mods/Sodium.jar", "mods/sodium.jar"), cfg!(windows));
    }

    #[test]
    fn manual_file_counts_only_with_matching_hash() {
        let tmp = tempfile::tempdir().unwrap();
        let m = ManualDownload { folder: "mods".into(), file_name: "x.jar".into(), sha1: Some(sha1(b"dogru")), ..Default::default() };
        assert!(!manual_in_place(tmp.path(), &m));
        std::fs::create_dir_all(tmp.path().join("mods")).unwrap();
        std::fs::write(tmp.path().join("mods/x.jar"), b"yanlis").unwrap();
        assert!(!manual_in_place(tmp.path(), &m));
        std::fs::write(tmp.path().join("mods/x.jar"), b"dogru").unwrap();
        assert!(manual_in_place(tmp.path(), &m));
        let escape = ManualDownload { folder: "..".into(), file_name: "..".into(), sha1: None, ..Default::default() };
        assert!(!manual_in_place(tmp.path(), &escape));
    }

    #[test]
    fn source_allowlist() {
        assert!(allowed_source("https://cdn.modrinth.com/data/x.jar"));
        assert!(allowed_source("https://edge.forgecdn.net/files/1/2/x.jar"));
        assert!(allowed_source("https://MEDIAFILEZ.forgecdn.net/x"));
        for bad in ["http://cdn.modrinth.com/x", "https://cdn.modrinth.com.evil/x", "https://evil/cdn.modrinth.com", ""] {
            assert!(!allowed_source(bad), "{bad}");
        }
        assert!(manual_page_ok("https://www.curseforge.com/minecraft/x"));
        assert!(!manual_page_ok("https://www.curseforge.com.evil/x"));
    }
}
