//! Testler için küçük HTTP sunucusu: her isteğe verilen kapanışın cevabını döner, gelen istekleri kaydeder.

use std::sync::{Arc, Mutex};

use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[derive(Debug, Clone)]
pub struct Seen {
    pub method: String,
    pub path: String,
    pub auth: Option<String>,
    pub content_type: Option<String>,
    pub body: String,
    /// Gövdenin baytları (ikili gövdeler için).
    pub raw: Vec<u8>,
}

pub struct Reply {
    pub status: u16,
    pub content_type: &'static str,
    pub body: Vec<u8>,
}

impl Reply {
    pub fn json(body: &str) -> Self {
        Self { status: 200, content_type: "application/json", body: body.as_bytes().to_vec() }
    }
    pub fn html(body: &str) -> Self {
        Self { status: 200, content_type: "text/html", body: body.as_bytes().to_vec() }
    }
    pub fn status(status: u16, body: &str) -> Self {
        Self { status, content_type: "application/json", body: body.as_bytes().to_vec() }
    }
}

pub struct Server {
    pub port: u16,
    pub seen: Arc<Mutex<Vec<Seen>>>,
}

impl Server {
    pub fn hits(&self) -> usize {
        self.seen.lock().unwrap().len()
    }
}

/// `127.0.0.1:<rastgele>` üzerinde dinler. `handler(istek_sırası, yol)`.
pub async fn serve<F>(handler: F) -> Server
where
    F: Fn(usize, &str) -> Reply + Send + Sync + 'static,
{
    serve_body(move |i, path, _| handler(i, path)).await
}

/// `serve` gibi; işleyici istek gövdesini de alır.
pub async fn serve_body<F>(handler: F) -> Server
where
    F: Fn(usize, &str, &str) -> Reply + Send + Sync + 'static,
{
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let s = seen.clone();
    let handler = Arc::new(handler);
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else { return };
            let s = s.clone();
            let handler = handler.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 16 * 1024];
                let mut n = 0;
                // Başlıkların sonuna kadar oku
                loop {
                    let Ok(m) = sock.read(&mut buf[n..]).await else { return };
                    if m == 0 {
                        return;
                    }
                    n += m;
                    if buf[..n].windows(4).any(|w| w == b"\r\n\r\n") || n == buf.len() {
                        break;
                    }
                }
                let end = buf[..n].windows(4).position(|w| w == b"\r\n\r\n").map_or(n, |p| p + 4);
                let head = String::from_utf8_lossy(&buf[..end]).into_owned();
                let len: usize = head
                    .lines()
                    .find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length: ").map(|v| v.trim().parse().unwrap_or(0)))
                    .unwrap_or(0);
                let mut body = buf[end..n].to_vec();
                while body.len() < len {
                    let mut more = vec![0u8; len - body.len()];
                    let Ok(m) = sock.read(&mut more).await else { return };
                    if m == 0 {
                        break;
                    }
                    body.extend_from_slice(&more[..m]);
                }
                let raw = body;
                let body = String::from_utf8_lossy(&raw).into_owned();
                let method = head.split_whitespace().next().unwrap_or("").to_string();
                let content_type = head
                    .lines()
                    .find_map(|l| l.to_ascii_lowercase().strip_prefix("content-type: ").map(|v| v.trim().to_string()));
                let path = head.split_whitespace().nth(1).unwrap_or("/").to_string();
                let auth = head
                    .lines()
                    .find_map(|l| l.strip_prefix("authorization: ").or_else(|| l.strip_prefix("Authorization: ")))
                    .map(str::to_string);
                let idx = {
                    let mut v = s.lock().unwrap();
                    v.push(Seen { method, path: path.clone(), auth, content_type, body: body.clone(), raw });
                    v.len() - 1
                };
                let r = handler(idx, &path, &body);
                let head = format!(
                    "HTTP/1.1 {} X\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    r.status,
                    r.content_type,
                    r.body.len()
                );
                let _ = sock.write_all(head.as_bytes()).await;
                let _ = sock.write_all(&r.body).await;
            });
        }
    });
    Server { port, seen }
}
