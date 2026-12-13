//! İndirilen yeni sürümü yerine koymadan önce çalıştırıp sınar: `<exe> --self-test` sürümünü yazıp 0 ile çıkmalı.
//! Yükleyici/glibc/mimari hatası ya da başlatılamayan ikili, değiştirmeden önce yakalanır.
use std::path::Path;
use std::time::Duration;

/// Windows yeni sürümü çalıştırmadı (Akıllı Uygulama Denetimi, grup ilkesi ya da virüs koruması): hata metni bununla başlar.
pub const BLOCKED: &str = "windows engelledi";

/// Sınamanın en uzun süresi.
pub const TIMEOUT: Duration = Duration::from_secs(10);

/// `staged --self-test` çalıştırılır: çıkış kodu 0 ve çıktının kırpılmışı `expected` olmalı.
/// Unix'te önce çalıştırılabilir yapılır. Hata metni günlük içindir.
pub async fn check(staged: &Path, expected: &str, timeout: Duration) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(staged, std::fs::Permissions::from_mode(0o755))
            .map_err(|e| format!("izin verilemedi: {e}"))?;
    }
    let mut last = String::new();
    // ETXTBSY (26): dosyayı yazan başka bir evrenin çatalı hâlâ tutuyor olabilir; kısa süre sonra geçer.
    for _ in 0..5 {
        let child = tokio::process::Command::new(staged)
            .arg("--self-test")
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn();
        let child = match child {
            Ok(c) => c,
            Err(e) if e.raw_os_error() == Some(26) => {
                last = e.to_string();
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            }
            Err(e) if matches!(e.raw_os_error(), Some(4551 | 1260 | 225)) => return Err(format!("{BLOCKED}: {e}")),
            Err(e) => return Err(format!("başlatılamadı: {e}")),
        };
        let out = match tokio::time::timeout(timeout, child.wait_with_output()).await {
            Err(_) => return Err("zaman aşımı".into()),
            Ok(Err(e)) => return Err(format!("çalıştırılamadı: {e}")),
            Ok(Ok(o)) => o,
        };
        if !out.status.success() {
            return Err(format!("çıkış kodu {}", out.status));
        }
        let got = String::from_utf8_lossy(&out.stdout).trim().to_string();
        return if got == expected {
            Ok(())
        } else {
            Err(format!("sürüm uyuşmuyor: beklenen {expected}, gelen {got:?}"))
        };
    }
    Err(format!("başlatılamadı: {last}"))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn script(dir: &Path, body: &str) -> std::path::PathBuf {
        let p = dir.join("vulu.new");
        std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
        p
    }
    const T: Duration = Duration::from_secs(5);

    #[tokio::test]
    async fn correct_version_passes() {
        let d = tempfile::tempdir().unwrap();
        let p = script(d.path(), "echo 1.2.3");
        check(&p, "1.2.3", T).await.unwrap();
    }

    #[tokio::test]
    async fn wrong_version_fails() {
        let d = tempfile::tempdir().unwrap();
        let p = script(d.path(), "echo 1.0.0");
        assert!(check(&p, "1.2.3", T).await.is_err());
    }

    #[tokio::test]
    async fn nonzero_exit_fails() {
        let d = tempfile::tempdir().unwrap();
        let p = script(d.path(), "echo 1.2.3; exit 3");
        assert!(check(&p, "1.2.3", T).await.is_err());
    }

    #[tokio::test]
    async fn non_executable_garbage_fails() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("vulu.new");
        std::fs::write(&p, "ikili degil").unwrap();
        assert!(check(&p, "1.2.3", T).await.is_err());
    }

    #[tokio::test]
    async fn hang_times_out() {
        let d = tempfile::tempdir().unwrap();
        let p = script(d.path(), "sleep 30");
        let t = std::time::Instant::now();
        assert!(check(&p, "1.2.3", Duration::from_millis(300)).await.is_err());
        assert!(t.elapsed() < Duration::from_secs(5));
    }
}
