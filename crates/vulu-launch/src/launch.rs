//! Oyun sürecini başlatma.

use std::process::Stdio;

use crate::args::Command;
use crate::error::{Result, io};

/// Süreci başlatır; çıktılar okunmak üzere yönlendirilir. Süreç launcher'dan bağımsız yaşar. Linux'ta NVIDIA + Wayland çökmesine karşı
/// `__GL_THREADED_OPTIMIZATIONS=0` (C# `ApplyLinuxGraphicsWorkarounds` ile aynı; kullanıcı kendi değerini verdiyse dokunulmaz).
pub fn spawn(cmd: &Command) -> Result<tokio::process::Child> {
    std::fs::create_dir_all(&cmd.cwd).map_err(|e| io(&cmd.cwd, e))?;
    let mut c = tokio::process::Command::new(&cmd.program);
    c.args(&cmd.args).current_dir(&cmd.cwd).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    // kill_on_drop yok: launcher kapanınca (tutamak düşünce) oyun sürer; duman testi oyunu kendisi kapatır.
    if cfg!(target_os = "linux") && std::env::var_os("__GL_THREADED_OPTIMIZATIONS").is_none() {
        c.env("__GL_THREADED_OPTIMIZATIONS", "0");
    }
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    c.spawn().map_err(|e| crate::error::spawn_error(&cmd.program, e))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// Launcher kapanınca (Child düşünce) oyun süreci sürmeli.
    #[tokio::test]
    async fn game_survives_when_child_handle_is_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let cmd = Command { program: "sleep".into(), args: vec!["30".into()], cwd: dir.path().into() };
        let child = spawn(&cmd).unwrap();
        let pid = child.id().unwrap();
        drop(child);
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        let alive = std::path::Path::new(&format!("/proc/{pid}")).exists()
            && !std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default().contains(") Z");
        let _ = std::process::Command::new("kill").arg(pid.to_string()).status();
        assert!(alive, "oyun süreci launcher ile birlikte öldürüldü");
    }
}
