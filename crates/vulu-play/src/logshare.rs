//! Oyun günlüğünü (logs/latest.log) mclo.gs'ye yükleyip paylaşılabilir bağlantı verir (C# `LogShare`).
//! Kullanıcı adı (dosya yollarında) ve oturum anahtarları gizlenir; IP adreslerini mclo.gs kendisi gizler.
//! Yalnız kullanıcı onaylayınca çağrılır.

use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use vulu_net::{Net, Request};

pub const ENDPOINT: &str = "https://api.mclo.gs/1/log";
/// mclo.gs sınırı.
const MAX_LINES: usize = 25_000;
/// 10 MiB sınırının altında.
const MAX_BYTES: usize = 9 * 1024 * 1024;

static TOKEN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)(--accessToken\s+|accessToken["']?\s*[:=]\s*["']?|token:)[A-Za-z0-9._\-]{16,}"#).unwrap());

/// Günlükten kişisel bilgileri çıkarır: `/Users/<ad>`, `/home/<ad>` (adın ardından ayraç, tırnak, noktalama ya da satır
/// sonu) ve oturum anahtarları. `users`: işletim sistemi kullanıcı adı ve ev klasörünün adı (farklı olabilir).
pub fn redact(text: &str, users: &[String]) -> String {
    let mut text = text.to_string();
    for user in users.iter().filter(|u| u.chars().count() >= 2) {
        let re = Regex::new(&format!(r"(?imR)([\\/](?:Users|home)[\\/]){}([^\w~.-]|$)", regex::escape(user))).unwrap();
        text = re.replace_all(&text, "${1}<kullanıcı>${2}").into_owned();
    }
    TOKEN.replace_all(&text, "${1}<gizlendi>").into_owned()
}

/// Son satırlar sınıra sığacak kadar.
fn trim(text: &str) -> &str {
    let mut start = 0;
    let lines = text.matches('\n').count() + 1;
    if lines > MAX_LINES {
        start = text.match_indices('\n').nth(lines - MAX_LINES - 1).map_or(0, |(i, _)| i + 1);
    }
    let mut s = &text[start..];
    if s.len() > MAX_BYTES {
        let mut cut = s.len() - MAX_BYTES;
        while !s.is_char_boundary(cut) {
            cut += 1;
        }
        s = &s[cut..];
    }
    s
}

/// `application/x-www-form-urlencoded` değeri.
fn form_value(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + s.len() / 4);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'*' => out.push(b as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// İşletim sistemindeki kullanıcı adları: oturum adı ve ev klasörünün adı.
pub fn os_users() -> Vec<String> {
    let mut v: Vec<String> = ["USERNAME", "USER"].iter().filter_map(|k| std::env::var(k).ok()).collect();
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"));
    if let Some(name) = home.as_deref().map(Path::new).and_then(Path::file_name) {
        v.push(name.to_string_lossy().into_owned());
    }
    v.retain(|u| !u.trim().is_empty());
    v.dedup();
    v
}

/// Dosyanın en çok son `max` baytı (dev günlükler belleğe tümüyle alınmaz).
fn read_tail(path: &Path, max: u64) -> std::io::Result<Vec<u8>> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path)?;
    let len = f.metadata()?.len();
    if len > max {
        f.seek(SeekFrom::Start(len - max))?;
    }
    let mut buf = Vec::new();
    f.take(max).read_to_end(&mut buf)?;
    Ok(buf)
}

/// Günlüğü yükler, bağlantıyı döndürür. Hata metni kullanıcıya gösterilir.
pub async fn share(net: &Net, log: &Path, endpoint: &str, users: &[String]) -> Result<String, String> {
    let bytes = match read_tail(log, 2 * MAX_BYTES as u64) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err("Bu paketin henüz günlüğü yok. Oyunu bir kez açınca oluşur.".into());
        }
        Err(e) => return Err(format!("Günlük okunamadı: {e}")),
    };
    let text = redact(&String::from_utf8_lossy(&bytes), users);
    let text = trim(&text);
    if text.trim().is_empty() {
        return Err("Günlük boş.".into());
    }
    let body = format!("content={}", form_value(text));
    let resp = net
        .send(Request::post_bytes(endpoint, body.into(), "application/x-www-form-urlencoded"))
        .await
        .map_err(|e| format!("Günlük yüklenemedi: {e}"))?;
    let status = resp.status();
    let v: serde_json::Value = resp.json().await.unwrap_or_default();
    match (v["success"].as_bool(), v["url"].as_str()) {
        (Some(true), Some(url)) if url.starts_with("https://") => Ok(url.to_string()),
        _ => Err(format!(
            "Günlük yüklenemedi: {}",
            v["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("mclo.gs cevap vermedi ({})", status.as_u16()))
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vulu_net::testsrv::{Reply, serve_body};

    #[test]
    fn redacts_user_paths_and_tokens() {
        let log = "C:\\Users\\Ali\\AppData\\x /home/ali/.local/y --accessToken eyJhbGciOiJIUzI1NiJ9.abcdefgh token:abcdefghijklmnopqrst /home/alican/z";
        let ali = ["ali".to_string()];
        let r = redact(log, &ali);
        assert_eq!(r, "C:\\Users\\<kullanıcı>\\AppData\\x /home/<kullanıcı>/.local/y --accessToken <gizlendi> token:<gizlendi> /home/alican/z");
        assert_eq!(redact("/home/a/x", &["a".to_string()]), "/home/a/x", "tek harfli ad gizlenmez");
        let tail = "user.home=/home/ali\n\"C:\\Users\\Ali\" C:\\Users\\ali, /Users/ALIVEL~1/x";
        assert_eq!(
            redact(tail, &["ali".to_string(), "ALIVEL~1".to_string()]),
            "user.home=/home/<kullanıcı>\n\"C:\\Users\\<kullanıcı>\" C:\\Users\\<kullanıcı>, /Users/<kullanıcı>/x"
        );
        // Windows günlüğü CRLF; ad satır sonunda ya da sekmeden önce
        assert_eq!(redact("home=C:\\Users\\Ali\r\nx\t/home/ali\tz", &ali), "home=C:\\Users\\<kullanıcı>\r\nx\t/home/<kullanıcı>\tz");
    }

    #[test]
    fn keeps_last_lines_within_limits_and_encodes() {
        let many: String = (0..MAX_LINES + 10).map(|i| format!("{i}\n")).collect();
        let t = trim(&many);
        assert!(t.starts_with("11\n"), "{}", &t[..10]);
        assert_eq!(form_value("a b&ç=1"), "a+b%26%C3%A7%3D1");
    }

    #[tokio::test]
    async fn uploads_form_and_returns_url() {
        let srv = serve_body(|_, _, body| {
            assert!(body.starts_with("content="));
            assert!(body.contains("%3Cgizlendi%3E"));
            Reply::json(r#"{"success":true,"id":"abc","url":"https://mclo.gs/abc","raw":"https://api.mclo.gs/1/raw/abc"}"#)
        })
        .await;
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("latest.log");
        std::fs::write(&log, "[main/INFO] --accessToken abcdefghijklmnopqrstu\n").unwrap();
        let net = Net::new().unwrap();
        let url = share(&net, &log, &format!("http://127.0.0.1:{}/1/log", srv.port), &["ali".to_string()]).await.unwrap();
        assert_eq!(url, "https://mclo.gs/abc");
        let seen = srv.seen.lock().unwrap()[0].clone();
        assert_eq!(seen.content_type.as_deref(), Some("application/x-www-form-urlencoded"));
    }

    #[tokio::test]
    async fn missing_log_and_service_error_are_explained() {
        let net = Net::new().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let e = share(&net, &dir.path().join("yok.log"), "http://127.0.0.1:1/", &["ali".to_string()]).await.unwrap_err();
        assert!(e.contains("henüz günlüğü yok"));
        let srv = serve_body(|_, _, _| Reply::json(r#"{"success":false,"error":"Content too large"}"#)).await;
        let log = dir.path().join("l.log");
        std::fs::write(&log, "x").unwrap();
        let e = share(&net, &log, &format!("http://127.0.0.1:{}/", srv.port), &["ali".to_string()]).await.unwrap_err();
        assert_eq!(e, "Günlük yüklenemedi: Content too large");
    }
}
