//! Kullanıcının (ya da içe aktarılan paketin) JVM argümanları. Java tanımadığı ya da çelişen tek bir argümanda hiç
//! açılmaz; başka Java'ya yazılmış paket ayarı oyunu açılmaz hale getirmesin diye uymayanlar ayıklanır.

use std::path::Path;

/// Kendi başına çöp toplayıcı seçen bayraklar; ikisi bir arada verilirse Java açılmaz.
const COLLECTORS: [&str; 7] = ["UseG1GC", "UseConcMarkSweepGC", "UseParallelGC", "UseSerialGC", "UseZGC", "UseShenandoahGC", "UseEpsilonGC"];

/// Metni argümanlara böler; tırnak içindeki boşluk bölmez (`-Dyol="a b"` tek argümandır).
pub fn split(text: &str) -> Vec<String> {
    let (mut out, mut cur, mut quote) = (Vec::new(), String::new(), None);
    for c in text.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            None if c == '"' || c == '\'' => quote = Some(c),
            None if c.is_whitespace() => out.push(std::mem::take(&mut cur)),
            _ => cur.push(c),
        }
    }
    out.push(cur);
    out.retain(|a| !a.is_empty());
    out
}

fn collector(arg: &str) -> Option<&'static str> {
    let name = arg.strip_prefix("-XX:+")?;
    COLLECTORS.into_iter().find(|c| *c == name)
}

/// Argümanlar G1 dışında bir toplayıcı seçiyor mu (o zaman launcher'ın G1 ayarları verilmez).
pub fn other_collector(args: &[String]) -> bool {
    args.iter().filter_map(|a| collector(a)).any(|c| c != "UseG1GC")
}

/// `-Xms4G` gibi boyutların MB karşılığı.
fn megabytes(v: &str) -> Option<u64> {
    let digits = v.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    let n: u64 = digits.parse().ok()?;
    match v[digits.len()..].to_ascii_lowercase().as_str() {
        "g" => n.checked_mul(1024),
        "m" => Some(n),
        "k" => Some(n / 1024),
        "" => Some(n / 1024 / 1024),
        _ => None,
    }
}

/// Java'yı açtırmayacak argümanları ayıklar: (kalanlar, atılanlar). `major`: Java'nın ana sürümü (bilinmiyorsa `None`).
pub fn fit(args: Vec<String>, major: Option<u32>, max_ram_mb: u32) -> (Vec<String>, Vec<String>) {
    let last = args.iter().rposition(|a| collector(a).is_some());
    let (mut keep, mut dropped) = (Vec::new(), Vec::new());
    // ayrı yazılan değer (`--add-opens java.base/...`) kendi bayrağıyla kalır ya da gider
    let mut value_of: Option<bool> = None;
    for (i, a) in args.into_iter().enumerate() {
        let ok = if a.starts_with('-') {
            let ok = if a.starts_with("--") {
                major.is_none_or(|m| m >= 9)
            } else if let Some(v) = a.strip_prefix("-Xms") {
                megabytes(v).is_some_and(|m| m <= max_ram_mb.into())
            } else if matches!(a.as_str(), "-d64" | "-d32" | "-Xincgc") {
                // yeni Java'dan kaldırıldı, bulunca açılmaz; 8'de de işe yaramaz
                false
            } else {
                collector(&a).is_none() || Some(i) == last
            };
            value_of = (a.starts_with("--") && !a.contains('=')).then_some(ok);
            ok
        } else {
            // bayrağı olmayan söz ana sınıfın adı sanılır
            value_of.take().unwrap_or(false)
        };
        if ok { keep.push(a) } else { dropped.push(a) }
    }
    // başka sürümün -XX bayrakları (Java 17'de CMS, Java 8'de ZGC) hata değil uyarı olsun
    if keep.iter().any(|a| a.starts_with("-XX:")) {
        keep.insert(0, "-XX:+IgnoreUnrecognizedVMOptions".into());
    }
    (keep, dropped)
}

/// Java'nın ana sürümü: kurulum klasöründeki `release` dosyasından (`JAVA_VERSION="1.8.0_51"` → 8).
pub fn major_of(java: &Path) -> Option<u32> {
    let text = std::fs::read_to_string(java.parent()?.parent()?.join("release")).ok()?;
    let v = text.lines().find_map(|l| l.strip_prefix("JAVA_VERSION="))?.trim().trim_matches('"');
    let mut parts = v.split(['.', '_', '-', '+']).map(|p| p.parse::<u32>().ok());
    match parts.next()?? {
        1 => parts.next()?,
        n => Some(n),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fitted(text: &str, major: u32) -> (String, String) {
        let (k, d) = fit(split(text), Some(major), 4096);
        (k.join(" "), d.join(" "))
    }

    #[test]
    fn quotes_keep_spaces_together() {
        assert_eq!(split(r#" -Da="C:\x y\z"  '-Db=1 2' -Dc "#), [r"-Da=C:\x y\z", "-Db=1 2", "-Dc"]);
    }

    #[test]
    fn only_what_java_accepts_is_left() {
        assert_eq!(fitted("-Xms8G -Dx=1", 8), ("-Dx=1".into(), "-Xms8G".into()));
        assert_eq!(fitted("-Xms2048M", 8).0, "-Xms2048M");
        assert_eq!(fitted("-d64 -Xincgc -Dx=1", 17), ("-Dx=1".into(), "-d64 -Xincgc".into()));
        assert_eq!(fitted("java -Dx=1 foo", 17), ("-Dx=1".into(), "java foo".into()));
        assert_eq!(fitted("--add-opens a/b=ALL-UNNAMED -Dx=1", 8), ("-Dx=1".into(), "--add-opens a/b=ALL-UNNAMED".into()));
        assert_eq!(fitted("--add-opens a/b=ALL-UNNAMED", 17).1, "");
        let (k, d) = fitted("-XX:+UseG1GC -XX:+UseParNewGC -XX:+UseConcMarkSweepGC", 8);
        assert_eq!(k, "-XX:+IgnoreUnrecognizedVMOptions -XX:+UseParNewGC -XX:+UseConcMarkSweepGC");
        assert_eq!(d, "-XX:+UseG1GC");
    }

    #[test]
    fn major_from_release_file() {
        let d = tempfile::tempdir().unwrap();
        let java = d.path().join("bin").join("javaw.exe");
        assert_eq!(major_of(&java), None);
        for (v, want) in [("1.8.0_51", 8), ("17.0.15", 17), ("25", 25)] {
            std::fs::write(d.path().join("release"), format!("OS_NAME=\"Windows\"\nJAVA_VERSION=\"{v}\"\n")).unwrap();
            assert_eq!(major_of(&java), Some(want), "{v}");
        }
    }
}
