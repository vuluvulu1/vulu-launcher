//! Launcher'lardan gelen hata raporları: sunucudan okuma ve "çözüldü" işareti.

use serde::Deserialize;
use vulu_net::Net;

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ErrorReport {
    pub id: String,
    pub kind: String,
    pub message: String,
    pub context: Vec<String>,
    pub platform: String,
    pub game: String,
    pub last_version: String,
    pub versions: Vec<String>,
    pub count: u32,
    pub first_at: String,
    pub last_at: String,
}

pub async fn list(net: &Net, done: bool) -> vulu_net::Result<Vec<ErrorReport>> {
    net.api_get(if done { "/errors?status=done" } else { "/errors?status=open" }).await
}

pub async fn set_done(net: &Net, id: &str, done: bool) -> vulu_net::Result<()> {
    let body = serde_json::json!({ "status": if done { "done" } else { "open" } });
    net.api_put::<serde_json::Value>(&format!("/errors/{id}"), &body).await.map(drop)
}

/// "2027-01-02T13:45:55.000Z" → yerel "02.01.2027 16:45"
fn when(iso: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(iso).map_or_else(|_| iso.to_string(), |d| d.with_timezone(&chrono::Local).format("%d.%m.%Y %H:%M").to_string())
}

impl ErrorReport {
    fn kind_text(&self) -> &'static str {
        match self.kind.as_str() {
            "ui" => "Ekranda görünen hata",
            "log" => "Günlükteki hata",
            "crash" => "Oyun çöktü",
            "panic" => "Launcher çöktü",
            _ => "Hata",
        }
    }

    pub fn title(&self) -> String {
        self.message.lines().next().unwrap_or_default().to_string()
    }

    pub fn sub(&self) -> String {
        format!("{} kez · {} · {}", self.count, self.last_version, when(&self.last_at))
    }

    /// Ayrıntı ve panoya kopyalanan metin.
    pub fn text(&self) -> String {
        let mut s = format!(
            "{}\n\n{}\n\nGörülme: {} kez, ilk {}, son {}\nSürümler: {}\nSistem: {}\n",
            self.message,
            self.kind_text(),
            self.count,
            when(&self.first_at),
            when(&self.last_at),
            self.versions.join(", "),
            self.platform
        );
        if !self.game.is_empty() {
            s.push_str(&format!("Oyun: {}\n", self.game));
        }
        if !self.context.is_empty() {
            s.push_str(&format!("\nÖnceki kayıtlar:\n{}\n", self.context.join("\n")));
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_answer_becomes_readable_text() {
        let r: ErrorReport = serde_json::from_str(
            r#"{"id":"a","kind":"ui","message":"404\nikinci","context":["ERROR x"],"platform":"windows x86_64","game":"1.20.1 forge 47.4.0",
                "lastVersion":"0.34.0","versions":["0.33.0","0.34.0"],"count":3,"status":"open","firstAt":"2027-01-01T10:00:00.000Z","lastAt":"bozuk"}"#,
        )
        .unwrap();
        assert_eq!((r.title().as_str(), r.sub().as_str()), ("404", "3 kez · 0.34.0 · bozuk"));
        let t = r.text();
        assert!(t.contains("Sürümler: 0.33.0, 0.34.0") && t.contains("Oyun: 1.20.1 forge 47.4.0") && t.contains("ERROR x"), "{t}");
    }
}
