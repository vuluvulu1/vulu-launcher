//! Eski (C#) launcher'ın verisini ilk açılışta devralma: paketler, dünyalar, ayarlar, Java ve çekirdek dosyalar yayın
//! köküne taşınır (`vulu_core::migrate`: yerinde yeniden adlandırma, yarıda kalırsa sonraki açılışta sürer, hedefte
//! aynı ad asla ezilmez). Eski launcher ya da onun başlattığı oyun açıksa bu açılışta dokunulmaz.

use vulu_core::Paths;
use vulu_core::migrate::{self, Source};

use crate::messages::{Msg, t};

/// Devralma bitince ya da ertelenince kullanıcıya gösterilecek kısa not.
pub fn run(paths: &Paths) -> Option<String> {
    if !migrate::MIGRATION_ENABLED {
        return None;
    }
    let src = source(paths)?;
    let steps = match migrate::plan(&src, paths) {
        Ok(s) if s.is_empty() => return None,
        Ok(s) => s,
        Err(e) => {
            tracing::warn!("eski launcher verisi okunamadı: {e}");
            return None;
        }
    };
    // Köprü sürümü (C# 0.31) bu launcher'ı başlatıp hemen kapanır: kapanması birkaç saniye beklenir
    if legacy_running(&src) && !wait_legacy_exit(&src, std::time::Duration::from_secs(8)) {
        tracing::info!("eski launcher açık: devralma sonraki açılışa kaldı");
        return Some(t(Msg::TakeoverWaiting).into());
    }
    tracing::info!("eski launcher verisi devralınıyor: {} adım", steps.len());
    // eski launcher'ın kimlik dosyası ancak bu launcher'da oturum varsa silinir (yoksa bir kez giriş yapılır)
    let mut has_session = || {
        vulu_net::Net::new()
            .ok()
            .and_then(|n| vulu_auth::Auth::new(n, vulu_auth::KeyringStore::default()).current().ok().flatten())
            .is_some()
    };
    match migrate::run(&steps, paths, &mut has_session) {
        Ok(r) => {
            tracing::info!("devralındı: {} öğe; atlanan {}", r.moved.len(), r.skipped.len());
            for s in &r.skipped {
                tracing::warn!("devralmada atlandı: {s}");
            }
            (!r.moved.is_empty()).then(|| t(Msg::TakeoverDone).into())
        }
        Err(e) => {
            // biten adımlar günlükte; kalanlar sonraki açılışta
            tracing::error!("devralma yarıda kaldı: {e}");
            Some(t(Msg::TakeoverPartial).into())
        }
    }
}

/// Kaynak: yalnız yayın kökünde gerçek eski veri. Deneme için `VULU_MIGRATE_FROM` (eski verinin KOPYASI) +
/// `VULU_DATA_ROOT` birlikte verilir; geliştirme kökü hiçbir zaman gerçek eski veriye bakmaz.
fn source(paths: &Paths) -> Option<Source> {
    let root_given = std::env::var_os("VULU_DATA_ROOT").is_some();
    if let Some(from) = std::env::var_os("VULU_MIGRATE_FROM").map(std::path::PathBuf::from) {
        return (root_given && from.is_absolute()).then(|| Source { data: from.clone(), game: from });
    }
    (!root_given && Paths::release().as_ref() == Some(paths)).then(Source::detect_legacy).flatten()
}

/// Eski launcher kapanana kadar en çok `limit` kadar bekler; kapandıysa true.
fn wait_legacy_exit(src: &Source, limit: std::time::Duration) -> bool {
    let start = std::time::Instant::now();
    while start.elapsed() < limit {
        std::thread::sleep(std::time::Duration::from_millis(250));
        if !legacy_running(src) {
            return true;
        }
    }
    false
}

/// Eski launcher (ya da onun Java'sıyla açılmış oyun) çalışıyor mu.
#[cfg(target_os = "linux")]
fn legacy_running(src: &Source) -> bool {
    // eski launcher ve oyunları eski kökteki programlarla çalışır (launcher/, java/)
    let roots = [src.data.canonicalize().unwrap_or(src.data.clone()), src.game.canonicalize().unwrap_or(src.game.clone())];
    let Ok(procs) = std::fs::read_dir("/proc") else { return false };
    procs.flatten().any(|p| {
        std::fs::read_link(p.path().join("exe")).is_ok_and(|exe| roots.iter().any(|r| exe.starts_with(r)))
    })
}

/// Windows: eski launcher'ın tek kopya kilidi (`Local\vuluLauncher-<kullanıcı>`) duruyorsa açıktır. Oyun açıksa
/// kilitli dosyaların taşınması başarısız olur; o adımlar sonraki açılışta sürer.
#[cfg(windows)]
fn legacy_running(_src: &Source) -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::OpenMutexW;
    /// Standart erişim hakkı (winnt.h).
    const SYNCHRONIZE: u32 = 0x0010_0000;
    let user: String = std::env::var("USERNAME").unwrap_or_default().chars().filter(|c| c.is_alphanumeric()).collect();
    let name: Vec<u16> = format!("Local\\vuluLauncher-{user}").encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: NUL ile biten ad; tutamak açıldıysa kapatılır.
    unsafe {
        let h = OpenMutexW(SYNCHRONIZE, 0, name.as_ptr());
        if h.is_null() {
            return false;
        }
        CloseHandle(h);
        true
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
fn legacy_running(_src: &Source) -> bool {
    false
}
