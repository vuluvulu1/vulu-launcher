//! Oyun sürecini başlatma.

use std::process::Stdio;

use crate::args::Command;
use crate::error::{Result, io};

/// Süreci başlatır; çıktılar okunmak üzere yönlendirilir. Linux'ta NVIDIA + Wayland çökmesine karşı
/// `__GL_THREADED_OPTIMIZATIONS=0` (C# `ApplyLinuxGraphicsWorkarounds` ile aynı; kullanıcı kendi değerini verdiyse dokunulmaz).
pub fn spawn(cmd: &Command) -> Result<tokio::process::Child> {
    std::fs::create_dir_all(&cmd.cwd).map_err(|e| io(&cmd.cwd, e))?;
    let mut c = tokio::process::Command::new(&cmd.program);
    c.args(&cmd.args).current_dir(&cmd.cwd).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    if cfg!(target_os = "linux") && std::env::var_os("__GL_THREADED_OPTIMIZATIONS").is_none() {
        c.env("__GL_THREADED_OPTIMIZATIONS", "0");
    }
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    c.spawn().map_err(|e| io(&cmd.program, e))
}
