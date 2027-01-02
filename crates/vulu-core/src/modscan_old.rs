//! 1.12.2 ve öncesinin Forge modları: kimlik ve bağımlılık ayrı bir dosyada değil, sınıftaki `@Mod` bildirimindedir
//! (`dependencies = "required-after:redstoneflux@[2.1.0,)"`). CurseForge'da çoğu zaman yazılmadığından, eksik olan ancak
//! buradan anlaşılır; yoksa oyun hata ekranında kalır.

use std::io::{Cursor, Read, Seek};
use std::path::{Path, PathBuf};

use zip::ZipArchive;

const CLASS_MAX: u64 = 4 << 20;
const JAR_MAX: u64 = 64 << 20;

#[derive(Debug, Default, PartialEq)]
pub(crate) struct Old {
    pub ids: Vec<String>,
    /// (isteyen modun adı, istenen kimlik)
    pub requires: Vec<(String, String)>,
}

/// `mods/` ve `mods/<sürüm>/` altındaki eski biçim jar'lar.
pub(crate) fn scan(instance_dir: &Path) -> Old {
    let mut jars: Vec<PathBuf> = vec![];
    let list = |d: &Path| std::fs::read_dir(d).map(|r| r.flatten().map(|e| e.path()).collect::<Vec<_>>()).unwrap_or_default();
    for p in list(&instance_dir.join("mods")) {
        if p.is_dir() {
            jars.extend(list(&p));
        } else {
            jars.push(p);
        }
    }
    jars.retain(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("jar") || x.eq_ignore_ascii_case("zip")));
    jars.sort();
    // yüzlerce jar'ın sınıfları okunur: çekirdeklere bölünür
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get()).clamp(1, 8);
    let mut out = Old::default();
    std::thread::scope(|s| {
        let parts: Vec<_> = (0..threads)
            .map(|t| {
                let jars = &jars;
                s.spawn(move || {
                    let mut o = Old::default();
                    for p in jars.iter().skip(t).step_by(threads) {
                        if let Some(mut z) = std::fs::File::open(p).ok().and_then(|f| ZipArchive::new(std::io::BufReader::new(f)).ok()) {
                            read_jar(&mut z, 0, &mut o);
                        }
                    }
                    o
                })
            })
            .collect();
        for p in parts {
            if let Ok(o) = p.join() {
                out.ids.extend(o.ids);
                out.requires.extend(o.requires);
            }
        }
    });
    out.requires.sort();
    out
}

fn read_jar<R: Read + Seek>(zip: &mut ZipArchive<R>, depth: u32, out: &mut Old) {
    if ["META-INF/mods.toml", "META-INF/neoforge.mods.toml"].into_iter().any(|n| zip.index_for_name(n).is_some()) {
        return;
    }
    for i in 0..zip.len() {
        let Ok(mut e) = zip.by_index(i) else { continue };
        let Ok(name) = e.name().map(|n| n.to_ascii_lowercase()) else { continue };
        let (class, jar) = (name.ends_with(".class"), depth == 0 && name.ends_with(".jar"));
        if !(class && e.size() <= CLASS_MAX || jar && e.size() <= JAR_MAX) {
            continue;
        }
        let mut b = Vec::with_capacity(e.size() as usize);
        if e.by_ref().take(JAR_MAX).read_to_end(&mut b).is_err() {
            continue;
        }
        drop(e);
        if jar {
            if let Ok(mut z) = ZipArchive::new(Cursor::new(b)) {
                let mut inner = Old::default();
                read_jar(&mut z, depth + 1, &mut inner);
                out.ids.extend(inner.ids);
            }
        } else {
            read_class(&b, out);
        }
    }
}

fn contains(b: &[u8], what: &[u8]) -> bool {
    // ilk bayta göre atlayarak: on binlerce sınıf taranır
    let mut from = 0;
    while let Some(i) = b[from..].iter().position(|c| *c == what[0]) {
        if b[from + i..].starts_with(what) {
            return true;
        }
        from += i + 1;
    }
    false
}

fn read_class(b: &[u8], out: &mut Old) {
    let annotated = contains(b, b"fml/common/Mod;");
    // `package-info`: `@API(provides = "CoFHLib")` da bağımlılığı karşılar
    let api = contains(b, b"fml/common/API;");
    // çekirdek modlar kimliklerini kodla verir: o sınıftaki her kısa söz kimlik olabilir (yanlış uyarı çıkmasın)
    let container = contains(b, b"fml/common/DummyModContainer");
    if !annotated && !container && !api {
        return;
    }
    let Some((pool, end)) = strings(b) else { return };
    if container {
        out.ids.extend(pool.iter().flatten().filter(|s| (2..=64).contains(&s.len()) && !s.contains(['/', ';', '(', ' '])).cloned());
    }
    // bildirimdeki `ad = "metin"` çifti: [adın sırası]['s'][metnin sırası]
    // kodun içinde de rastgele eşleşebilir: kimlikte hepsi sayılır (fazlası yalnız uyarıyı azaltır)
    let values = |key: &str| -> Vec<String> {
        let Some(k) = pool.iter().position(|s| s.as_deref() == Some(key)) else { return vec![] };
        let [hi, lo] = (k as u16).to_be_bytes();
        let at = b[end..].windows(5).filter(|w| w[..3] == [hi, lo, b's']);
        at.filter_map(|w| pool.get(u16::from_be_bytes([w[3], w[4]]) as usize)?.clone()).filter(|v| !v.trim().is_empty()).collect()
    };
    if api {
        out.ids.extend(values("provides"));
    }
    if !annotated {
        return;
    }
    let ids = values("modid");
    // bildirim sınıfın sonundadır: son eşleşme gerçeğidir
    let Some(id) = ids.last().cloned() else { return };
    let label = values("name").pop().unwrap_or(id);
    for deps in values("dependencies") {
        out.requires.extend(required(&deps).into_iter().map(|d| (label.clone(), d)));
    }
    out.ids.extend(ids);
}

/// `required-after:a@[1,);after:b;required:c` → a, c
fn required(deps: &str) -> Vec<String> {
    deps.split(';')
        .filter_map(|d| {
            let (kind, target) = d.trim().split_once(':')?;
            let id = target.split('@').next()?.trim();
            (kind.trim().starts_with("required") && !kind.contains("server") && !id.is_empty() && id != "*").then(|| id.to_string())
        })
        .collect()
}

/// Sınıfın sabit havuzundaki metinler (sırasıyla) ve havuzun bittiği yer.
fn strings(b: &[u8]) -> Option<(Vec<Option<String>>, usize)> {
    let u16_at = |i: usize| Some(u16::from_be_bytes([*b.get(i)?, *b.get(i + 1)?]));
    if b.get(..4)? != [0xca, 0xfe, 0xba, 0xbe] {
        return None;
    }
    let count = u16_at(8)? as usize;
    let (mut out, mut i) = (vec![None; count.max(1)], 10);
    let mut n = 1;
    while n < count {
        let tag = *b.get(i)?;
        i += 1;
        match tag {
            1 => {
                let len = u16_at(i)? as usize;
                out[n] = Some(String::from_utf8_lossy(b.get(i + 2..i + 2 + len)?).into_owned());
                i += 2 + len;
            }
            3 | 4 | 9..=12 | 17 | 18 => i += 4,
            5 | 6 => {
                i += 8;
                n += 1;
            }
            7 | 8 | 16 | 19 | 20 => i += 2,
            15 => i += 3,
            _ => return None,
        }
        n += 1;
    }
    Some((out, i.min(b.len())))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// `@Mod(modid, dependencies)` taşıyan en küçük sınıf.
    pub(crate) fn mod_class(id: &str, deps: &str) -> Vec<u8> {
        let mut b = vec![0xca, 0xfe, 0xba, 0xbe, 0, 0, 0, 52, 0, 8];
        for s in ["Lnet/minecraftforge/fml/common/Mod;", "modid", id, "dependencies", deps] {
            b.push(1);
            b.extend((s.len() as u16).to_be_bytes());
            b.extend(s.as_bytes());
        }
        b.extend([5, 0, 0, 0, 0, 0, 0, 0, 1]); // long: havuzda iki yer tutar
        b.extend([0, 1, 0, 2, 0, 2, b's', 0, 3, 0, 4, b's', 0, 5]);
        b
    }

    #[test]
    fn mod_annotation_gives_id_and_required_mods() {
        let mut o = Old::default();
        read_class(&mod_class("cofhcore", "required-after:forge@[14.23,);required-after:redstoneflux@[2.1.0,2.2.0);after:jei;required-server:x"), &mut o);
        assert_eq!(o.ids, ["cofhcore"]);
        assert_eq!(o.requires, [("cofhcore".to_string(), "forge".to_string()), ("cofhcore".into(), "redstoneflux".into())]);
        // bozuk sınıf çökertmez
        let c = mod_class("a", "required:b");
        for n in 0..c.len() {
            read_class(&c[..n], &mut Old::default());
        }
    }
}
