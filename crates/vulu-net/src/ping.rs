//! Minecraft sunucu listesi protokolü (Server List Ping): el sıkışma + durum isteği, JSON cevap.
//! Oyuna giriş yapmaz; sunucu bunu oyundaki sunucu listesinin yenilenmesi gibi görür. Süre ve boyut sınırlıdır.
//! SRV kaydı çözülmez; port verilmezse 25565 (C# `ServerPing` gibi).

use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

/// 1.21.4'ün protokol numarası; yalnız "yeni bir istemci" olduğumuzu bildirmek için (oyuna girilmez).
const PROTOCOL: i32 = 769;
const MAX_RESPONSE: usize = 512 * 1024;
const MAX_MOTD_CHARS: usize = 300;

/// Sunucunun anlık durumu.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ServerStatus {
    pub players: u32,
    pub max_players: u32,
    pub version: String,
    /// Renk kodları atılmış düz metin.
    pub motd: String,
    pub ping_ms: u32,
    /// Sunucunun simgesi (`data:image/png;base64,...`, 64×64); yoksa boş.
    pub favicon: String,
}

/// `host:port` → (host, port); port yoksa ya da geçersizse 25565.
pub fn split_address(address: &str) -> (String, u16) {
    if let Some((h, p)) = address.rsplit_once(':')
        && !h.is_empty()
        && let Ok(port) = p.parse::<u16>()
        && port > 0
    {
        return (h.to_string(), port);
    }
    (address.to_string(), 25565)
}

/// Ana makine adı ya da IPv4 gibi görünüyor mu (C#'taki denetim: harf/rakam/nokta/tire, en çok 120).
pub fn valid_host(host: &str) -> bool {
    let b = host.as_bytes();
    !b.is_empty()
        && b.len() <= 120
        && b[0].is_ascii_alphanumeric()
        && b[b.len() - 1].is_ascii_alphanumeric()
        && b.iter().all(|c| c.is_ascii_alphanumeric() || *c == b'.' || *c == b'-')
}

/// Sunucuya bağlanıp durumunu sorar (en çok `timeout`).
pub async fn ping(address: &str, timeout: Duration) -> std::io::Result<ServerStatus> {
    let (host, port) = split_address(address.trim());
    if !valid_host(&host) {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "geçersiz adres"));
    }
    tokio::time::timeout(timeout, ping_inner(&host, port))
        .await
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "sunucu yanıt vermedi"))?
}

async fn ping_inner(host: &str, port: u16) -> std::io::Result<ServerStatus> {
    let mut s = TcpStream::connect((host, port)).await?;
    s.set_nodelay(true)?;
    let mut hs = Vec::new();
    write_varint(&mut hs, 0x00);
    write_varint(&mut hs, PROTOCOL);
    write_varint(&mut hs, host.len() as i32);
    hs.extend_from_slice(host.as_bytes());
    hs.extend_from_slice(&port.to_be_bytes());
    write_varint(&mut hs, 1);
    send_packet(&mut s, &hs).await?;
    let started = Instant::now();
    send_packet(&mut s, &[0x00]).await?;

    let len = read_varint(&mut s).await?;
    if len <= 0 || len as usize > MAX_RESPONSE {
        return Err(invalid("geçersiz cevap"));
    }
    let mut body = vec![0u8; len as usize];
    s.read_exact(&mut body).await?;
    let ping_ms = started.elapsed().as_millis().min(u32::MAX as u128) as u32;
    let mut cur = &body[..];
    if read_varint_slice(&mut cur)? != 0x00 {
        return Err(invalid("beklenmeyen paket"));
    }
    let n = read_varint_slice(&mut cur)?;
    if n < 0 || n as usize > cur.len() {
        return Err(invalid("geçersiz cevap"));
    }
    let json: serde_json::Value = serde_json::from_slice(&cur[..n as usize]).map_err(|_| invalid("geçersiz JSON"))?;
    Ok(parse_status(&json, ping_ms))
}

fn parse_status(j: &serde_json::Value, ping_ms: u32) -> ServerStatus {
    let num = |v: &serde_json::Value| v.as_i64().unwrap_or(0).clamp(0, u32::MAX as i64) as u32;
    let mut motd = String::new();
    flatten(&j["description"], &mut motd, 0);
    let motd: String = strip_codes(&motd).chars().take(MAX_MOTD_CHARS).collect();
    ServerStatus {
        players: num(&j["players"]["online"]),
        max_players: num(&j["players"]["max"]),
        version: strip_codes(j["version"]["name"].as_str().unwrap_or("")).chars().take(60).collect(),
        motd: motd.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n"),
        ping_ms,
        favicon: j["favicon"].as_str().filter(|f| f.starts_with("data:image/png;base64,") && f.len() <= 64 * 1024).unwrap_or("").to_string(),
    }
}

/// Metin bileşeni (string ya da {text, extra}) → düz metin.
fn flatten(v: &serde_json::Value, out: &mut String, depth: u32) {
    if depth > 16 || out.len() > MAX_MOTD_CHARS * 4 {
        return;
    }
    match v {
        serde_json::Value::String(s) => out.push_str(s),
        serde_json::Value::Array(a) => a.iter().for_each(|x| flatten(x, out, depth + 1)),
        serde_json::Value::Object(o) => {
            if let Some(serde_json::Value::String(t)) = o.get("text") {
                out.push_str(t);
            }
            if let Some(e) = o.get("extra") {
                flatten(e, out, depth + 1);
            }
        }
        _ => {}
    }
}

/// `§x` renk/biçim kodlarını atar.
fn strip_codes(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c == '§' {
            it.next();
        } else {
            out.push(c);
        }
    }
    out
}

fn invalid(msg: &str) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidData, msg.to_string())
}

fn write_varint(buf: &mut Vec<u8>, v: i32) {
    let mut v = v as u32;
    loop {
        if v & !0x7f == 0 {
            buf.push(v as u8);
            return;
        }
        buf.push((v & 0x7f | 0x80) as u8);
        v >>= 7;
    }
}

async fn send_packet(s: &mut TcpStream, data: &[u8]) -> std::io::Result<()> {
    let mut p = Vec::with_capacity(data.len() + 5);
    write_varint(&mut p, data.len() as i32);
    p.extend_from_slice(data);
    s.write_all(&p).await
}

async fn read_varint(s: &mut TcpStream) -> std::io::Result<i32> {
    let mut v: u32 = 0;
    for i in 0..5 {
        let b = s.read_u8().await?;
        v |= u32::from(b & 0x7f) << (7 * i);
        if b & 0x80 == 0 {
            return Ok(v as i32);
        }
    }
    Err(invalid("VarInt çok uzun"))
}

fn read_varint_slice(cur: &mut &[u8]) -> std::io::Result<i32> {
    let mut v: u32 = 0;
    for i in 0..5 {
        let (&b, rest) = cur.split_first().ok_or_else(|| invalid("kısa cevap"))?;
        *cur = rest;
        v |= u32::from(b & 0x7f) << (7 * i);
        if b & 0x80 == 0 {
            return Ok(v as i32);
        }
    }
    Err(invalid("VarInt çok uzun"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    /// El sıkışmayı okuyup verilen JSON'u gönderen sahte sunucu; gelen el sıkışmayı döndürür.
    async fn fake(json: &'static str) -> (u16, tokio::task::JoinHandle<Vec<u8>>) {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        let h = tokio::spawn(async move {
            let (mut s, _) = l.accept().await.unwrap();
            let n = read_varint(&mut s).await.unwrap();
            let mut hs = vec![0; n as usize];
            s.read_exact(&mut hs).await.unwrap();
            let n = read_varint(&mut s).await.unwrap();
            let mut req = vec![0; n as usize];
            s.read_exact(&mut req).await.unwrap();
            assert_eq!(req, [0]);
            let mut body = vec![0u8];
            write_varint(&mut body, json.len() as i32);
            body.extend_from_slice(json.as_bytes());
            send_packet(&mut s, &body).await.unwrap();
            hs
        });
        (port, h)
    }

    #[tokio::test]
    async fn reads_status_and_strips_colors() {
        let (port, h) = fake(
            r#"{"version":{"name":"Paper 1.21.4","protocol":769},"players":{"max":20,"online":3},
               "description":{"text":"§avulu ","extra":[{"text":"sunucusu"},"\n  ikinci satır"]}}"#,
        )
        .await;
        let st = ping(&format!("127.0.0.1:{port}"), Duration::from_secs(3)).await.unwrap();
        assert_eq!((st.players, st.max_players, st.version.as_str()), (3, 20, "Paper 1.21.4"));
        assert_eq!(st.motd, "vulu sunucusu\nikinci satır");
        let hs = h.await.unwrap();
        // paket kimliği 0, protokol 769 (VarInt 0x81 0x06), adres uzunluğu 9, "127.0.0.1", port, durum 1
        assert_eq!(&hs[..4], &[0x00, 0x81, 0x06, 9]);
        assert_eq!(&hs[4..13], b"127.0.0.1");
        assert_eq!(&hs[13..15], &port.to_be_bytes());
        assert_eq!(hs[15], 1);
    }

    #[test]
    fn favicon_only_png_data() {
        let j = |f: &str| serde_json::json!({ "favicon": f });
        assert_eq!(parse_status(&j("data:image/png;base64,AAAA"), 1).favicon, "data:image/png;base64,AAAA");
        assert_eq!(parse_status(&j("https://x/y.png"), 1).favicon, "");
        assert_eq!(parse_status(&j(&format!("data:image/png;base64,{}", "A".repeat(70_000))), 1).favicon, "", "çok büyük");
    }

    #[tokio::test]
    async fn plain_string_description() {
        let (port, _h) = fake(r#"{"version":{"name":"1.20.1"},"players":{"max":5,"online":0},"description":"Merhaba"}"#).await;
        let st = ping(&format!("127.0.0.1:{port}"), Duration::from_secs(3)).await.unwrap();
        assert_eq!(st.motd, "Merhaba");
        assert_eq!(st.favicon, "", "simgesiz sunucu");
    }

    #[tokio::test]
    async fn closed_port_and_bad_host_fail() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        drop(l);
        assert!(ping(&format!("127.0.0.1:{port}"), Duration::from_secs(3)).await.is_err());
        assert_eq!(ping("kötü adres", Duration::from_secs(1)).await.unwrap_err().kind(), std::io::ErrorKind::InvalidInput);
        assert_eq!(ping("-a.b", Duration::from_secs(1)).await.unwrap_err().kind(), std::io::ErrorKind::InvalidInput);
    }

    #[tokio::test]
    async fn silent_server_times_out() {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        let _h = tokio::spawn(async move {
            let (_s, _) = l.accept().await.unwrap();
            tokio::time::sleep(Duration::from_secs(5)).await;
        });
        let e = ping(&format!("127.0.0.1:{port}"), Duration::from_millis(300)).await.unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::TimedOut);
    }

    #[test]
    fn split_and_varint() {
        assert_eq!(split_address("a:1"), ("a".into(), 1));
        assert_eq!(split_address("a"), ("a".into(), 25565));
        let mut b = vec![];
        write_varint(&mut b, 300);
        assert_eq!(b, [0xac, 0x02]);
        assert_eq!(read_varint_slice(&mut &b[..]).unwrap(), 300);
    }
}
