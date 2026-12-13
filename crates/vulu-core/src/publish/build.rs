//! Paketin dosyaları (C# `BuildPackFilesAsync`, `ResolvePackModsAsync`, `ResolveUntrackedByHashAsync`,
//! `BuildOverridesZip`): CurseForge ve Modrinth'te bulunan içerik bağlantı olur, geri kalan seçili dosyalar zip'e girer.
//!
//! C#'tan farkları: yerel dosya kayıttaki sürümle aynı değilse (sha1 tutmuyor) bağlantı verilmez, dosya yeniden aranır;
//! takip edilmeyen dosyalar önce CurseForge parmak iziyle, sonra Modrinth'te aranır.

use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};

use vulu_net::Net;

use super::entries::{CONTENT_FOLDERS, key, relative, shared_files};
use super::modrinth::{CDN, Modrinth};
use crate::curseforge::{self, CfFile, CfMod};
use crate::instances::{InstalledContent, InstanceMeta};
use crate::packs::PackMod;
use crate::{Error, Result};

const CURSEFORGE: &str = "curseforge";

/// Ağ kaynakları: vulu API (CurseForge vekili) ve Modrinth.
pub struct Sources<'a> {
    pub net: &'a Net,
    pub modrinth: &'a Modrinth,
}

#[derive(Debug, Default)]
pub struct Built {
    pub mods: Vec<PackMod>,
    /// Zip'teki dosya sayısı (`vulu-pack.json` hariç).
    pub files: usize,
    pub zip_size: u64,
    /// Yayını durdurmayan uyarılar (ör. arama yapılamadı, dosyalar zip'e girdi).
    pub warnings: Vec<String>,
}

fn cf_cdn(url: &str) -> bool {
    crate::pack_apply::allowed_source(url) && !url.starts_with(CDN)
}

fn folder_of(file: &str) -> String {
    file.replace('\\', "/").split_once('/').map_or("mods", |(f, _)| f).to_string()
}

fn type_of_folder(rel: &str) -> Option<&'static str> {
    let folder = rel.split('/').next()?;
    CONTENT_FOLDERS.iter().find(|(f, _)| f.eq_ignore_ascii_case(folder)).map(|(_, t)| *t)
}

fn stem(rel: &str) -> String {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    name.rsplit_once('.').map_or(name, |(s, _)| s).to_string()
}

/// CurseForge dosyasından paket girdisi: indirme adresi CDN'deyse bağlantı, değilse elle indirilecek sayfa
/// (dosya pakete gömülmez; yapımcının dağıtım hakkı).
fn cf_entry(file: &CfFile, project: Option<&CfMod>, rel: &str, base: PackMod) -> PackMod {
    let url = file.download_url.clone().unwrap_or_default();
    let common = PackMod {
        source: Some(CURSEFORGE.into()),
        project_id: file.mod_id.to_string(),
        version_id: file.id.to_string(),
        file: rel.to_string(),
        sha1: file.sha1(),
        size: file.file_length,
        ..base
    };
    if !file.manual_only() && cf_cdn(&url) {
        return PackMod { url, ..common };
    }
    let manual = crate::cf_modpack::manual_of(project, file, &folder_of(rel));
    PackMod { url: manual.url, manual: true, ..common }
}

/// `dir` altında, yolun hiçbir parçası sembolik bağ olmayan düz dosya (instance dışına çıkan dosya pakete girmesin).
fn plain_file(dir: &Path, rel: &str) -> Option<PathBuf> {
    let target = crate::fsutil::resolve_inside(dir, rel)?;
    let mut p = dir.to_path_buf();
    for c in target.strip_prefix(dir).ok()?.components() {
        p.push(c);
        if std::fs::symlink_metadata(&p).ok()?.file_type().is_symlink() {
            return None;
        }
    }
    std::fs::symlink_metadata(&target).ok().filter(|m| m.is_file()).map(|_| target)
}

fn hash_all(dir: &Path, rels: Vec<String>, fingerprint: bool) -> Result<HashMap<String, (String, u32, u64)>> {
    let mut out = HashMap::new();
    for rel in rels {
        let Some(p) = crate::fsutil::resolve_inside(dir, &rel) else { continue };
        let sha1 = crate::content::file_sha1(&p)?;
        let fp = if fingerprint { curseforge::fingerprint_file(&p).map_err(|e| Error::io(&p, e))? } else { 0 };
        let size = std::fs::metadata(&p).map_err(|e| Error::io(&p, e))?.len();
        out.insert(rel, (sha1, fp, size));
    }
    Ok(out)
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(f).await.map_err(|e| Error::Invalid(format!("iş parçacığı: {e}")))?
}

async fn projects(net: &Net, ids: Vec<u32>) -> HashMap<u32, CfMod> {
    if ids.is_empty() {
        return HashMap::new();
    }
    // Sayfa adresi ve ad için; ulaşılamazsa genel sayfa ve dosya adı kullanılır
    curseforge::mods_by_ids(net, &ids).await.map(|v| v.into_iter().map(|m| (m.id, m)).collect()).unwrap_or_default()
}

/// Paketin içerik listesini çıkarır ve seçili girdileri `zip_path`'e yazar.
pub async fn build(
    src: &Sources<'_>,
    meta: &InstanceMeta,
    dir: &Path,
    includes: &[String],
    zip_path: &Path,
    log: &(dyn Fn(&str) + Send + Sync),
) -> Result<Built> {
    let mut built = Built::default();
    let mut seen = HashSet::new();
    let present: Vec<InstalledContent> = meta
        .content
        .iter()
        .filter(|c| !c.version_id.is_empty() && seen.insert(key(&c.file)))
        .filter(|c| plain_file(dir, &c.file).is_some())
        .map(|c| InstalledContent { file: c.file.replace('\\', "/"), ..c.clone() })
        .collect();
    let d = dir.to_path_buf();
    let rels: Vec<String> = present.iter().map(|c| c.file.clone()).collect();
    log("Dosyalar denetleniyor…");
    let local = blocking(move || hash_all(&d, rels, false)).await?;

    // Bağlantısı kurulamayan takipli içerik: zip'e girer (önce yeniden aranır)
    let mut fallback: Vec<String> = Vec::new();
    let mut linked: HashSet<String> = HashSet::new();

    // ── CurseForge içeriği ──
    let cf: Vec<&InstalledContent> = present.iter().filter(|c| c.source.as_deref() == Some(CURSEFORGE)).collect();
    if !cf.is_empty() {
        log("CurseForge bilgileri alınıyor…");
        let ids: Vec<u32> = cf.iter().filter_map(|c| c.version_id.parse().ok()).collect();
        let files: HashMap<u32, CfFile> = curseforge::files_by_ids(src.net, &ids)
            .await
            .map_err(|e| Error::Invalid(format!("CurseForge'a ulaşılamadı, paket şimdi paylaşılamıyor: {e}")))?
            .into_iter()
            .map(|f| (f.id, f))
            .collect();
        let need: Vec<u32> = files.values().filter(|f| f.manual_only() || !cf_cdn(f.download_url.as_deref().unwrap_or(""))).map(|f| f.mod_id).collect();
        let projects = projects(src.net, need).await;
        for c in cf {
            let (sha1, _, size) = &local[&c.file];
            let file = c.version_id.parse::<u32>().ok().and_then(|id| files.get(&id));
            let same = file.is_some_and(|f| match f.sha1() {
                Some(h) => h.eq_ignore_ascii_case(sha1),
                None => f.file_length == *size,
            });
            let Some(file) = file.filter(|_| same) else {
                fallback.push(c.file.clone());
                continue;
            };
            let base = PackMod {
                title: c.title.clone(),
                version_number: c.version_number.clone(),
                r#type: c.r#type.clone(),
                icon_url: c.icon_url.clone(),
                ..Default::default()
            };
            built.mods.push(cf_entry(file, projects.get(&file.mod_id), &c.file, base));
            linked.insert(key(&c.file));
        }
    }

    // ── Modrinth içeriği (yalnız yayında) ──
    let mr: Vec<&InstalledContent> = present.iter().filter(|c| c.source.as_deref() != Some(CURSEFORGE)).collect();
    if !mr.is_empty() {
        log("Modrinth bilgileri alınıyor…");
        let ids: Vec<String> = mr.iter().map(|c| c.version_id.clone()).collect();
        let versions: HashMap<String, _> = src
            .modrinth
            .versions(&ids)
            .await
            .map_err(|e| Error::Invalid(format!("Modrinth'e ulaşılamadı, paket şimdi paylaşılamıyor: {e}")))?
            .into_iter()
            .map(|v| (v.id.clone(), v))
            .collect();
        for c in mr {
            let (sha1, _, _) = &local[&c.file];
            let Some(f) = versions.get(&c.version_id).and_then(|v| v.file_with_sha1(sha1)) else {
                fallback.push(c.file.clone());
                continue;
            };
            built.mods.push(PackMod {
                source: None,
                project_id: c.project_id.clone(),
                version_id: c.version_id.clone(),
                title: c.title.clone(),
                version_number: c.version_number.clone(),
                r#type: c.r#type.clone(),
                file: c.file.clone(),
                icon_url: c.icon_url.clone(),
                url: f.url.clone(),
                sha1: f.hashes.sha1.clone().map(|h| h.to_ascii_lowercase()),
                sha512: f.hashes.sha512.clone(),
                size: f.size,
                ..Default::default()
            });
            linked.insert(key(&c.file));
        }
    }

    // ── Takip edilmeyen dosyalar: içerik klasörlerinin kendisindekiler + bağlantısı kurulamayanlar ──
    let mut candidates: Vec<String> = Vec::new();
    for (folder, _) in CONTENT_FOLDERS {
        if !includes.iter().any(|i| i.eq_ignore_ascii_case(folder)) {
            continue;
        }
        if std::fs::symlink_metadata(dir.join(folder)).is_ok_and(|m| m.file_type().is_symlink()) {
            built.warnings.push(format!("{folder} klasörü sembolik bağ; içindekiler pakete girmedi."));
            continue;
        }
        for p in shared_files(dir, folder, &linked) {
            let rel = relative(dir, &p);
            if rel.matches('/').count() == 1 {
                candidates.push(rel);
            }
        }
    }
    for rel in &fallback {
        if !candidates.iter().any(|c| key(c) == key(rel)) {
            candidates.push(rel.clone());
        }
    }
    if !candidates.is_empty() {
        log("Takip edilmeyen dosyalar aranıyor…");
        let d = dir.to_path_buf();
        let list = candidates.clone();
        let hashes = blocking(move || hash_all(&d, list, true)).await?;
        let mut left: Vec<String> = candidates.clone();
        // CurseForge'da yalnız elle inebilen dosya: önce Modrinth'te aranır (orada otomatik iner), yoksa elle girdisi
        let mut manual_later: HashMap<String, PackMod> = HashMap::new();

        let fps: Vec<u32> = hashes.values().map(|h| h.1).collect();
        // Ulaşılamazsa yayın durur: yalnız elle inebilen (dağıtımı kapalı) dosyalar zip'e gömülmesin
        let files = curseforge::match_fingerprints(src.net, &fps)
            .await
            .map_err(|e| Error::Invalid(format!("CurseForge'a ulaşılamadı, paket şimdi paylaşılamıyor; sonra tekrar dene ({e}).")))?;
        {
            // sha1 varsa sha1 tutmalı; yoksa parmak izi ve boyut
            let same = |f: &CfFile, h: &(String, u32, u64)| match f.sha1() {
                Some(s) => s == h.0,
                None => f.file_fingerprint == h.1 && f.file_length == h.2,
            };
            let hits: Vec<(String, &CfFile)> = left
                .iter()
                .filter_map(|rel| {
                    let h = hashes.get(rel)?;
                    Some((rel.clone(), files.iter().find(|f| same(f, h))?))
                })
                .collect();
            let projects = projects(src.net, hits.iter().map(|(_, f)| f.mod_id).collect()).await;
            for (rel, file) in hits {
                let project = projects.get(&file.mod_id);
                let base = PackMod {
                    title: project.map_or_else(|| file.display_name.clone(), |p| p.name.clone()),
                    version_number: file.display_name.clone(),
                    r#type: type_of_folder(&rel).unwrap_or("mod").into(),
                    icon_url: project.and_then(CfMod::icon),
                    ..Default::default()
                };
                let entry = cf_entry(file, project, &rel, base);
                if entry.manual {
                    manual_later.insert(rel, entry);
                    continue;
                }
                built.mods.push(entry);
                linked.insert(key(&rel));
                left.retain(|r| r != &rel);
            }
        }

        if !left.is_empty() {
            let sha1s: Vec<String> = left.iter().filter_map(|r| hashes.get(r).map(|h| h.0.clone())).collect();
            match src.modrinth.by_sha1(&sha1s).await {
                Ok(found) => {
                    for rel in left.clone() {
                        let Some((sha1, _, _)) = hashes.get(&rel) else { continue };
                        let Some(v) = found.get(sha1) else { continue };
                        let Some(f) = v.file_with_sha1(sha1) else { continue };
                        built.mods.push(PackMod {
                            project_id: v.project_id.clone(),
                            version_id: v.id.clone(),
                            title: if v.name.trim().is_empty() { stem(&rel) } else { v.name.clone() },
                            version_number: v.version_number.clone(),
                            r#type: type_of_folder(&rel).unwrap_or("mod").into(),
                            file: rel.clone(),
                            url: f.url.clone(),
                            sha1: Some(sha1.clone()),
                            sha512: f.hashes.sha512.clone(),
                            size: f.size,
                            ..Default::default()
                        });
                        linked.insert(key(&rel));
                        left.retain(|r| r != &rel);
                    }
                }
                Err(e) => built.warnings.push(format!("Modrinth'te arama yapılamadı, dosyalar pakete gömülecek: {e}")),
            }
        }
        for rel in left.clone() {
            if let Some(entry) = manual_later.remove(&rel) {
                built.mods.push(entry);
                linked.insert(key(&rel));
                left.retain(|r| r != &rel);
            }
        }
        let found = candidates.len() - left.len();
        if found > 0 {
            log(&format!("{found} dosya bulundu, bağlantı olarak eklendi."));
        }
    }

    // ── Aynı projeden ikinci bağlantı: kuran taraf proje başına yalnız ilkini kurar; ikinci dosya zip'e girer ──
    // Elle inen (yazarı başka yerden dağıtıma kapatmış) dosya gömülmez: pakete hiç girmez, uyarı verilir.
    let mut projects_seen: HashSet<String> = HashSet::new();
    let mut moved: Vec<(String, bool)> = Vec::new();
    built.mods.retain(|m| {
        let keep = !m.project_id.is_empty() && projects_seen.insert(m.project_id.clone());
        if !keep {
            moved.push((m.file.clone(), m.manual));
        }
        keep
    });
    for (rel, manual) in moved {
        if manual {
            built.warnings.push(format!("{rel}: aynı projeden ikinci dosya ve yalnız elle inebiliyor; pakete girmedi."));
            continue; // `linked`'de kalır: zip'e de girmez
        }
        built.warnings.push(format!("{rel}: aynı projeden ikinci dosya (ya da proje kimliği yok); pakete gömüldü."));
        linked.remove(&key(&rel));
        fallback.push(rel);
    }

    // ── Overrides zip ──
    log("Paket dosyası hazırlanıyor…");
    let d = dir.to_path_buf();
    let includes = includes.to_vec();
    let zip = zip_path.to_path_buf();
    let fallback: Vec<String> = fallback.into_iter().filter(|r| !linked.contains(&key(r))).collect();
    let files = blocking(move || write_zip(&zip, &d, &includes, &linked, &fallback)).await?;
    built.files = files;
    built.zip_size = std::fs::metadata(zip_path).map_err(|e| Error::io(zip_path, e))?.len();
    Ok(built)
}

/// Seçili girdileri ve bağlantısı kurulamayan içerik dosyalarını zip'ler (bağlantı olarak gidenler hariç).
fn write_zip(zip_path: &Path, dir: &Path, includes: &[String], linked: &HashSet<String>, fallback: &[String]) -> Result<usize> {
    let file = std::fs::File::create(zip_path).map_err(|e| Error::io(zip_path, e))?;
    let mut zip = zip::ZipWriter::new(std::io::BufWriter::new(file));
    let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated).large_file(true);
    let with_packs = includes.iter().any(|i| i.eq_ignore_ascii_case("resourcepacks"));
    let options = crate::pack_options::export(dir, with_packs);
    let mut added: HashSet<String> = HashSet::new();
    if options.is_some() {
        added.insert(key(crate::pack_options::FILE_NAME)); // instance'taki eski kopya yerine güncel seçenekler
    }
    let mut count = 0;
    let mut add = |zip: &mut zip::ZipWriter<_>, path: &PathBuf| -> Result<()> {
        let rel = relative(dir, path);
        if !added.insert(key(&rel)) {
            return Ok(());
        }
        let mut f = std::fs::File::open(path).map_err(|e| Error::io(path, e))?;
        zip.start_file(rel, opts)?;
        std::io::copy(&mut f, zip).map_err(|e| Error::io(path, e))?;
        count += 1;
        Ok(())
    };
    for inc in includes {
        for p in shared_files(dir, inc, linked) {
            add(&mut zip, &p)?;
        }
    }
    for rel in fallback {
        if let Some(p) = plain_file(dir, rel) {
            add(&mut zip, &p)?;
        }
    }
    if let Some(json) = options {
        zip.start_file(crate::pack_options::FILE_NAME, opts)?;
        zip.write_all(&json).map_err(|e| Error::io(zip_path, e))?;
    }
    let mut w = zip.finish()?;
    w.flush().map_err(|e| Error::io(zip_path, e))?;
    Ok(count)
}
