# F0 Hazırlık — Uygulama Planı

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Rust workspace iskeleti, Linux + Windows (cargo-xwin) derlenen Slint prototipi ve 0.30.2 başlangıç ölçümleri.

**Architecture:** Cargo workspace; kütüphane crate'leri şimdilik boş, yalnız sürüm sabiti ve bir test. `apps/vulu` Slint
(`slint-build` ile derleme anında `.slint` → Rust) + tokio iki işçi; arka plan görevi arayüze `slint::invoke_from_event_loop` ile döner.

**Tech Stack:** Rust 1.100.1 (edition 2024), slint 1.19, tokio 1.54, cargo-xwin, x86_64-pc-windows-msvc.

**Spec:** `docs/superpowers/specs/2026-12-06-f0-preparation-design.md`

## Global Constraints

- Repo: `~/proje/vulu-launcher-rs` (geçici ad), yalnız yerel; push yok; commit'lerde Claude co-author/katkıcı satırı yok.
- `~/proje/vulu-launcher` (C#) kalıcı değişmez; DEBUG yaması commit edilmez ve sonunda geri alınır.
- `~/.config/vulu-release` içindeki anahtar okunmaz, asla üretilmez (`vulu-sign` yalnız iskelet).
- Lisans `AGPL-3.0-only`; Slint ücretsiz atıflı lisans → arayüzde "Made with Slint" atfı.
- Sürüm `0.0.1`, edition 2024, MSRV = kurulu stable.
- Hedefler: `x86_64-unknown-linux-gnu`, `x86_64-pc-windows-msvc`.
- Geçici dosyalar `/tmp/claude-1000/s/824315702201/scratchpad` altında.

## Review Focus

- Türkçe karakterler (ğüşıöçİ) giriş alanında ve etiketlerde doğru çizilmeli → Task 3'te prototip metinleri ve elle kontrol.
- Wayland oturumunda pencere açılmalı (X11'e düşmeden) → Task 3 ölçümünde `WAYLAND_DISPLAY` ile çalıştırma.
- Windows ikilisi konsol penceresi açmamalı → `#![windows_subsystem = "windows"]`, Task 4'te PE alt sistemi `objdump -p` ile kontrol.
- Arka plan ilerlemesi arayüzü dondurmamalı → Task 3'teki `progress` testi + elle.
- Yazılım çizici yedeği çalışmalı (GPU yoksa) → Task 3'te `SLINT_BACKEND=winit-software` ile açılış.

---

### Task 1: Workspace iskeleti

**Files:**
- Create: `Cargo.toml`, `rust-toolchain.toml`, `.gitignore`, `README.md`, `LICENSE` (C# repodan kopya)
- Create: `crates/{vulu-net,vulu-launch,vulu-auth,vulu-core,vulu-update}/{Cargo.toml,src/lib.rs}`
- Create: `apps/vulu-cli/{Cargo.toml,src/main.rs}`, `tools/vulu-sign/{Cargo.toml,src/main.rs}`

**Interfaces:**
- Produces: `vulu_core::VERSION: &str` (= `env!("CARGO_PKG_VERSION")`); her lib crate `pub fn crate_name() -> &'static str`.

- [ ] Kök `Cargo.toml`: `members = ["crates/*", "apps/*", "tools/*"]`, `resolver = "3"`, `[workspace.package]` (version, edition, license, repository yok),
  `[profile.release]` lto="fat", codegen-units=1, strip=true, panic="abort"; `[profile.release-small]` inherits release + opt-level="s".
- [ ] Her lib'de test: `assert_eq!(crate_name(), "vulu-<ad>")`; `vulu-cli --version` → `vulu-cli 0.0.1`; `vulu-sign` anahtar yolu argümanı almadan "henüz uygulanmadı" yazıp 2 ile çıkar.
- [ ] Çalıştır: `cargo test --workspace` → hepsi PASS; `cargo clippy --workspace -- -D warnings` temiz.
- [ ] README: crate haritası (rapor bölüm 2), `apps/vulu-admin` F7 notu, derleme komutları.
- [ ] Commit: `F0: cargo workspace iskeleti`

### Task 2: (Task 3'e katlandı — Slint bağımlılığı uygulama crate'inde)

### Task 3: Slint prototipi

**Files:**
- Create: `apps/vulu/{Cargo.toml,build.rs,src/main.rs,src/model.rs}`, `apps/vulu/ui/{app.slint,theme.slint,login.slint,library.slint}`

**Interfaces:**
- Consumes: `vulu_core::VERSION`.
- Produces: `model::sample_packs() -> Vec<PackRow>` (`PackRow { name, mc_version, loader, size_mb }`), `model::progress_steps() -> impl Iterator<Item = f32>` (0.0..=1.0, 20 adım, son değer 1.0).

- [ ] Test (`model.rs`): `sample_packs().len() == 4`, ilk paket adı `"vulu resmi"`, `mc_version == "26.3"`; `progress_steps().last() == Some(1.0)` ve monoton artan.
- [ ] Arayüz: `AppWindow` (900×560, sabit boyut — kullanıcı kuralı: serbest yeniden boyutlandırma yok), `page: int` (0 giriş, 1 kütüphane).
  Giriş: kullanıcı adı + şifre (`input-type: password`), "Giriş" → page 1 (doğrulama yok). Kütüphane: solda paket listesi,
  sağda seçili paketin adı/sürümü/yükleyicisi, "Oyna" düğmesi, `ProgressIndicator`, alt satırda `vulu 0.0.1 · Made with Slint`.
  Tema: `theme.slint` içinde `global Theme { paper: #f4efe4; ink: #1d1a16; accent: #7a3b2e; muted: #6f665a; }`, serif başlık (sistem `serif`).
- [ ] `main.rs`: `#![windows_subsystem = "windows"]` (yalnız release); tokio `Builder::new_multi_thread().worker_threads(2)`;
  Oyna → tokio görevi `progress_steps()` her 100 ms'de `invoke_from_event_loop` ile `progress` ayarlar, bitince "Oyun açıldı (taslak)".
  `VULU_STARTUP_PROBE=1` ise ilk karede (`window().on_winit_window_event` yerine `slint::Timer::single_shot(0)` ile) süreç başından geçen ms'yi stderr'e yazıp çıkar → ölçüm için.
- [ ] Çalıştır: `cargo test -p vulu` PASS; `cargo run -p vulu` pencere açılır (ekran görüntüsü), `SLINT_BACKEND=winit-software` ile de.
- [ ] Commit: `F0: Slint prototipi (giriş, paket listesi, Oyna taslağı)`

### Task 4: Windows çapraz derleme

**Files:** Create: `tools/build-windows.sh`

- [ ] `cargo xwin build --profile release -p vulu -p vulu-cli --target x86_64-pc-windows-msvc` (xwin önbelleği `~/.cache/cargo-xwin`).
- [ ] Doğrula: `file target/x86_64-pc-windows-msvc/release/vulu.exe` → `PE32+ executable (GUI) x86-64`; vulu-cli için `(console)`.
- [ ] Commit: `F0: cargo-xwin ile Windows derlemesi`

### Task 5: Prototip ölçümü

- [ ] Boyut: `release` ve `release-small` için Linux ikilisi ve `.exe` (`stat -c %s`); femtovg (varsayılan) ve `renderer-software`-only özellik seti.
- [ ] Açılış: `VULU_STARTUP_PROBE=1` ile 5 sıcak çalıştırma medyanı; soğuk için `echo 3 > drop_caches` gerekmez → ilk çalıştırma ayrı yazılır.
- [ ] Bellek: pencere açık 5 dk boşta, `/proc/<pid>/smaps_rollup` Pss + RSS.

### Task 6: 0.30.2 ölçümü (geçici, commit yok)

**Files:** Modify (geçici): `~/proje/vulu-launcher/Core/Services/GameLauncher.cs` — `InstallAndBuildProcessAsync` sonrası `#if DEBUG` blokta `process.StartInfo.FileName`, `Arguments`/`ArgumentList`, ortam değişkeni farkları `LogFile`'a.

- [ ] Kullanıcıdan çalışan launcher'ı kapatmasını iste (tek kopya kilidi).
- [ ] `dotnet build -c Debug`; `VULU_PERF=<scratchpad>/perf-N.json` ile 1 soğuk + 4 sıcak açılış; sonuçların medyanı.
- [ ] vulu resmi (26.3 Fabric) ve kurulu bir Forge/NeoForge paketini aç → StartInfo satırlarını `docs/measurements/f0-startinfo/*.txt` olarak kaydet (token/UUID `<TOKEN>`/`<UUID>` ile maskelenir).
- [ ] Yamayı geri al: `git -C ~/proje/vulu-launcher checkout -- Core/Services/GameLauncher.cs`; `git status --short` boş.

### Task 7: Ölçüm notu

- [ ] `docs/measurements/f0.md`: tablo (0.30.2 ↔ prototip: boyut, açılış, bellek), yöntem, makine (Fedora 45, çekirdek, GPU), sapmalar.
- [ ] Paylaşılan not klasörüne `f0-olcumler.md` (kısa özet + repo yolu).
- [ ] Commit: `F0: başlangıç ölçümleri`
