//! Oyun süreci: çıktı satırları olay olarak iletilir; pencere açılınca `Started`, kapanınca `Exited`.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result, bail};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::mpsc;

use vulu_core::crash::{self, ExitFacts};

use crate::{CrashReport, Event, Events, ExitInfo};

/// Oyun penceresinin açıldığını gösteren satırlar: 1.13+; 1.7–1.12; öncesi (ses sistemi pencereyle başlar).
const WINDOW_OPENED: [&str; 3] = ["Backend library:", "LWJGL Version:", "Starting up SoundSystem"];

/// CLI duman testi: pencere açılınca kapat, beklenen satırları denetle (180 sn sınırı).
#[derive(Debug, Clone, Default)]
pub struct RunOpts {
    pub smoke: bool,
    pub expect: Vec<String>,
    /// Açılışı durdurma: yalnız pencere açılana kadar geçerli (sonrasında süreç öldürülmez, dünya bozulmasın).
    pub cancel: tokio_util::sync::CancellationToken,
}

pub struct Running {
    child: tokio::process::Child,
    lines: mpsc::UnboundedReceiver<String>,
    events: Events,
    user: String,
    dir: PathBuf,
    started_at: SystemTime,
    /// Oyun çıktısının son satırları (çökme çözümlemesi için).
    tail: VecDeque<String>,
}

/// Çıktı olarak tutulan son satır sayısı.
const TAIL_LINES: usize = 400;

/// Oyun kapandıktan sonra çökme raporu/log/çıktıdan bulgu çıkarır; çökme sayılmıyorsa `None`.
pub fn crash_event(dir: &Path, started: SystemTime, code: Option<i32>, tail: &VecDeque<String>) -> Option<Event> {
    let inputs = crash::read_inputs(dir, started);
    let output = tail.iter().map(String::as_str).collect::<Vec<_>>().join("\n");
    let owner = vulu_core::modscan::class_owner(dir);
    let findings = crash::analyze(ExitFacts { code, jvm_crashed: inputs.jvm_crashed }, &inputs.report, &inputs.log, &output, Some(&*owner));
    if findings.is_empty() {
        return None;
    }
    let folder = dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let guilty = findings.iter().filter(|f| matches!(f.kind, crash::Kind::ModError | crash::Kind::Mixin));
    let ids: Vec<String> = guilty.flat_map(|f| f.mod_ids.clone()).collect();
    let culprits = dir.parent().map(|p| vulu_core::content::culprits(&vulu_core::InstanceStore::new(p), &folder, &ids)).unwrap_or_default();
    Some(Event::Crash(CrashReport { folder, report_name: inputs.report_name, findings, culprits }))
}

impl Running {
    pub fn spawn(cmd: &vulu_launch::args::Command, user: String, events: Events) -> Result<Self> {
        let mut child = vulu_launch::launch::spawn(cmd)?;
        if let Some(pid) = child.id() {
            vulu_core::game_marker::mark(&cmd.cwd, pid);
        }
        let stdout = BufReader::new(child.stdout.take().context("stdout yok")?);
        let stderr = BufReader::new(child.stderr.take().context("stderr yok")?);
        let (tx, lines) = mpsc::unbounded_channel::<String>();
        let tx2 = tx.clone();
        tokio::spawn(async move {
            let mut l = stdout.lines();
            while let Ok(Some(s)) = l.next_line().await {
                let _ = tx2.send(s);
            }
        });
        tokio::spawn(async move {
            let mut l = stderr.lines();
            while let Ok(Some(s)) = l.next_line().await {
                let _ = tx.send(s);
            }
        });
        Ok(Self { child, lines, events, user, dir: cmd.cwd.clone(), started_at: SystemTime::now(), tail: VecDeque::new() })
    }

    /// Oyun kapanana kadar bekler; satırları ve sonunda `Exited`'ı bildirir.
    pub async fn wait(self) -> Result<ExitInfo> {
        self.wait_opts(&RunOpts::default()).await
    }

    pub async fn wait_opts(mut self, o: &RunOpts) -> Result<ExitInfo> {
        let started_at = Instant::now();
        let mut started = false;
        let mut expect: Vec<String> = o.expect.clone();
        if o.smoke && expect.is_empty() {
            expect.push(format!("Setting user: {}", self.user));
        }
        let mut seen = vec![false; expect.len()];
        let deadline = tokio::time::sleep(Duration::from_secs(180));
        tokio::pin!(deadline);
        loop {
            tokio::select! {
                line = self.lines.recv() => match line {
                    Some(l) => {
                        for (i, e) in expect.iter().enumerate() {
                            seen[i] |= l.contains(e.as_str());
                        }
                        let opened = !started && WINDOW_OPENED.iter().any(|w| l.contains(w));
                        if self.tail.len() >= TAIL_LINES {
                            self.tail.pop_front();
                        }
                        self.tail.push_back(l.clone());
                        (self.events)(Event::GameLine(l));
                        if opened {
                            started = true;
                            (self.events)(Event::Started);
                            if o.smoke {
                                (self.events)(Event::Log(format!("duman testi: pencere açıldı ({} ms), kapatılıyor", started_at.elapsed().as_millis())));
                                tokio::time::sleep(Duration::from_secs(2)).await;
                                let _ = self.child.kill().await;
                                vulu_core::game_marker::clear(&self.dir);
                                let missing: Vec<&String> = expect.iter().zip(&seen).filter(|(_, s)| !**s).map(|(e, _)| e).collect();
                                if !missing.is_empty() {
                                    bail!("duman testi: beklenen satırlar görülmedi: {missing:?}");
                                }
                                return Ok(ExitInfo { code: None, crashed: false });
                            }
                        }
                    }
                    None => break,
                },
                _ = o.cancel.cancelled(), if !started => {
                    let _ = self.child.kill().await;
                    vulu_core::game_marker::clear(&self.dir);
                    let info = ExitInfo { code: None, crashed: false };
                    (self.events)(Event::Exited(info));
                    return Ok(info);
                }
                _ = &mut deadline, if o.smoke => {
                    let _ = self.child.kill().await;
                    vulu_core::game_marker::clear(&self.dir);
                    bail!("duman testi: 180 sn içinde pencere açılmadı");
                }
            }
        }
        let status = self.child.wait().await;
        vulu_core::game_marker::clear(&self.dir);
        let status = status?;
        if o.smoke {
            bail!("duman testi: oyun pencere açılmadan kapandı ({status})");
        }
        let info = ExitInfo::from_exit(status.code(), started);
        // Dosya okuma ve jar taraması async yolda değil, ayrı iş parçacığında
        let (dir, started_at, code, tail) = (self.dir.clone(), self.started_at, info.code, self.tail.clone());
        if let Ok(Some(ev)) = tokio::task::spawn_blocking(move || crash_event(&dir, started_at, code, &tail)).await {
            (self.events)(ev);
        }
        (self.events)(Event::Exited(info));
        Ok(info)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crash_event_from_output_and_nothing_for_clean_exit() {
        let d = tempfile::tempdir().unwrap();
        let t0 = SystemTime::now() - Duration::from_secs(30);
        let tail: VecDeque<String> = ["Mod zoomify requires yacl any".to_string(), "Currently, yacl is not installed".to_string()].into();
        let Some(Event::Crash(c)) = crash_event(d.path(), t0, Some(1), &tail) else { panic!("bulgu yok") };
        assert_eq!(c.findings[0].mod_ids, ["yacl"]);
        assert!(c.report_name.is_none());
        assert_eq!(c.folder, d.path().file_name().unwrap().to_string_lossy());
        assert!(crash_event(d.path(), t0, Some(0), &VecDeque::new()).is_none());
    }

    /// Süreç ~3 sn sürer; `opened` ise önce pencere satırını yazar. İptalin sürecin sonunu bekleyip beklemediği ölçülür.
    #[cfg(windows)]
    async fn stop(opened: bool) -> Duration {
        let d = tempfile::tempdir().unwrap();
        let script = if opened { "echo Backend library: x&ping -n 4 127.0.0.1" } else { "ping -n 4 127.0.0.1" };
        let cmd = vulu_launch::args::Command { program: "cmd.exe".into(), args: vec!["/c".into(), script.into()], cwd: d.path().into() };
        let o = RunOpts::default();
        let c = o.cancel.clone();
        let events: Events = std::sync::Arc::new(move |e| {
            if matches!(e, Event::Started) || (!opened && matches!(e, Event::GameLine(_))) {
                c.cancel();
            }
        });
        let t = Instant::now();
        let info = Running::spawn(&cmd, "x".into(), events).unwrap().wait_opts(&o).await.unwrap();
        assert!(!info.crashed);
        t.elapsed()
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn stop_works_only_until_the_window_opens() {
        assert!(stop(false).await < Duration::from_millis(2000), "pencere yokken hemen durur");
        assert!(stop(true).await > Duration::from_millis(2500), "açık oyun öldürülmez");
    }
}
