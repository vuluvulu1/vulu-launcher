# F4 Kurulum ve Güncelleme — Uygulama Planı

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Rust launcher tek dosyadan kurulur, imzalı beslemeden kendini günceller (geri dönüşlü), temiz kaldırılır; C# verisini devralma kodu kapalı anahtarla hazır.

**Architecture:** Mantık `vulu-update` (besleme, imza, kendini değiştirme, kurulum/kaldırma, platform entegrasyonu) ve `vulu-core::migrate` içinde, saf fonksiyonlar + dosya sistemi; arayüz `apps/vulu` içinde mod seçimi (`--install`, `--uninstall`, `--updated`, `--portable`) ve yeni Slint pencereleri. İmzalama `tools/vulu-sign`. Canlı yayın yok; uçtan uca deneme yerel HTTP beslemesiyle.

**Tech Stack:** Rust 2024, Slint 1.19, tokio, reqwest (vulu-net), p256 (ECDSA), sha2, winreg + mslnk (yalnız Windows), winresource (build).

**Spec:** `docs/superpowers/specs/2026-12-10-f4-install-update-design.md`

## Global Constraints
- C# beslemelerine (`releases/release.json`, `release-linux.json`) dokunulmaz; Rust beslemeleri `https://vuluvulu.com.tr/releases/rs/` altında: `vulu-windows.json`, `vulu-linux.json`, `vulu-windows-beta.json`, `vulu-linux-beta.json`, her birinin yanında `.sig`.
- Besleme alanları: `version, notes, publishedAt, asset, sha256, size`.
- İmza: ECDSA P-256 + SHA-256, base64, P1363 (r‖s, 64 bayt). Açık anahtar (C# `Releases.ReleasePublicKey`, SPKI base64): `MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAE3TeeU2nXv6fbTkri3BObKy19SbNBbWMMqC+D7e4JSDC8jiGZU62lz7Nvk1tZcKSQAh3Bx08rEv7wBW4XbTrxzQ==`.
- İmza anahtarı `~/.config/vulu-release/release-signing-key.pem` (PKCS#8 PEM) yalnız okunur; **asla üretilmez, yazdırılmaz**. Testler geçici klasörde kendi deneme anahtarını üretir.
- Yedek: GitHub `vuluvulu1/vulu-launcher` (`releases/latest/download/<besleme>`, `releases/download/v<sürüm>/<asset>`). Test beslemesi: `VULU_UPDATE_FEED`.
- Varsayılan kurulum yeri: Windows `%LOCALAPPDATA%\Programs\vulu`, Linux `~/.local/share/vulu`. Kurulum işareti: exe yanında `install.json`.
- Windows kaldırma kaydı: `HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\vulu`, `UninstallString = "<exe>" --uninstall`.
- Linux: `~/.local/share/applications/vulu.desktop`, simge `~/.local/share/icons/hicolor/256x256/apps/vulu.png`, isteğe bağlı `~/.local/bin/vulu`.
- Engelleyen yer: yazılamaz/yönetici gerektirir, boş alan < 1 GB (1 073 741 824 bayt), vulu kurulumu olmayan dolu klasör. Uyaran: eşitlenen klasör (OneDrive/Dropbox/Google Drive/iCloud), ağ sürücüsü (UNC), ASCII dışı karakter veya boşluk, Windows'ta yol > 200 karakter.
- Güncelleme denetimi: açılışta + 6 saatte bir; oyun açıkken ya da kurulum sürerken güncelleme başlamaz. Sağlık süresi 20 sn.
- Gerçek veri klasörüne (`~/.local/share/vuluLauncher`, `%LOCALAPPDATA%\vuluLauncher`) **yazılmaz**; uygulama veri kökü F4 boyunca `Paths::dev()`. Devralma yalnız `VULU_MIGRATE_FROM`/`VULU_DATA_ROOT` ile kopyada.
- Commit'lere Claude ortak yazar satırı eklenmez. Rust repo push edilmez. `cargo clippy -D warnings` ve xwin Windows check yeşil kalır (check.sh).

## Review Focus
1. Güncelleme sırasında disk dolar / klasör yazılamaz / indirme yarıda kesilir → eski sürüm çalışır halde kalmalı, `vulu.new` artığı temizlenmeli.
2. Sürüm karşılaştırma: `0.31` (iki parçalı) ile `0.31.0`, `0.32.0-beta.2` ile `0.32.0`, bozuk sürüm metni → yanlış yöne "güncelleme" olmamalı.
3. Güncelleme, oyun açıkken ya da paket kurulurken tetiklenirse → başlamamalı, şerit beklemeli.
4. Kurulum yolu Türkçe karakter/boşluk içeriyorsa → `.desktop` `Exec=` ve Windows kayıt değerleri doğru tırnaklanmalı, kısayol çalışmalı.
5. Devralma yarıda kesilirse (çökme) → yeniden çalıştırınca kaldığı yerden devam etmeli, hedefte var olan veri ezilmemeli, kaynakta veri kaybı olmamalı.

---

### Task 1: Besleme modeli, sürüm karşılaştırma, imza doğrulama

**Files:**
- Modify: `crates/vulu-update/Cargo.toml`, `crates/vulu-update/src/lib.rs`
- Create: `crates/vulu-update/src/feed.rs`, `crates/vulu-update/src/version.rs`, `crates/vulu-update/src/verify.rs`
- Create (fixture, C#'ın gerçek imzası): `crates/vulu-update/tests/data/release-linux.json`, `release-linux.json.sig` (kaynak `~/proje/vulu-launcher-legacy/artifacts/release/0.30.2/`)
- Modify: `Cargo.toml` (workspace: `p256 = { version = "0.13", features = ["ecdsa", "pkcs8", "pem"] }`)

**Interfaces:**
- Produces: `feed::Feed { version, notes, published_at, asset, sha256, size }` (serde camelCase); `feed::Channel { Stable, Beta }`; `feed::feed_name(os: Os, ch: Channel) -> &'static str`; `feed::Os { Windows, Linux }`, `Os::current()`.
- `version::Ver` (parse `0.31`, `0.31.2`, `0.32.0-beta.3`, baştaki `v` ve `+meta` atılır) `impl Ord`; `version::is_newer(remote:&str, local:&str) -> bool` (ayrıştırılamazsa `false` — C#'tan farklı, ruling değil spec: yanlış yöne güncelleme yok).
- `verify::verify(data:&[u8], sig_b64:&str) -> bool` (gömülü anahtar); `verify::verify_with(key:&p256::ecdsa::VerifyingKey, ...)`.
- `Error` (thiserror): `Signature(String)`, `Missing(String)`, `Hash`, `Net(vulu_net::Error)`, `Io`.

- [ ] **Step 1: Failing tests**
  - `golden_csharp_signature_verifies`: fixture `release-linux.json` + `.sig` → `verify` true; bir bayt değişince false; `.sig` base64 bozuksa false (panik yok).
  - `version_order`: `is_newer("0.31","0.30.2")`, `!is_newer("0.31","0.31.0")`, `is_newer("0.32.0","0.32.0-beta.2")`, `is_newer("0.32.0-beta.3","0.32.0-beta.2")`, `!is_newer("abc","0.30")`, `is_newer("v0.31.1+abc","0.31.0")`.
  - `feed_names`: `(Linux,Beta) → "vulu-linux-beta.json"`, `(Windows,Stable) → "vulu-windows.json"`.
  - `feed_parses_camel_case`: `{"version":"0.31.0","notes":"n","publishedAt":"...","asset":"vulu-0.31.0-x86_64","sha256":"ab..","size":5}`.
- [ ] **Step 2:** `cargo test -p vulu-update` → FAIL (modüller yok).
- [ ] **Step 3:** Uygula. İmza: `Signature::from_slice(64 bayt)` (P1363); SPKI `VerifyingKey::from_public_key_der`.
- [ ] **Step 4:** `cargo test -p vulu-update` → PASS.
- [ ] **Step 5:** Commit `vulu-update: besleme, sürüm karşılaştırma, imza doğrulama (C# imzasıyla altın test)`.

### Task 2: İmzalama aracı `vulu-sign`

**Files:** Modify `tools/vulu-sign/Cargo.toml`, Create `tools/vulu-sign/src/main.rs` (+ `lib.rs` test için)

**Interfaces:**
- Consumes: `vulu_update::verify::verify_with`, `feed::Feed`.
- Produces CLI: `vulu-sign sign <dosya> [--key <pem>]` → `<dosya>.sig` yazar ve hemen gömülü açık anahtarla doğrular (tutmazsa hata, dosya silinir); `vulu-sign verify <dosya>`; `vulu-sign feed --version V --notes-file F --asset <yol> --out <besleme.json>` → sha256/size hesaplar, `publishedAt` UTC, JSON yazar (imzalamaz). Varsayılan anahtar yolu Global Constraints'teki. Anahtar yoksa hata: "imza anahtarı bulunamadı" — **üretmez**.
- lib: `sign_bytes(key:&p256::ecdsa::SigningKey, data:&[u8]) -> String` (base64 P1363), `load_key(path) -> Result<SigningKey>` (PKCS#8 PEM).

- [ ] **Step 1: Failing tests:** `sign_then_verify_roundtrip` (geçici anahtar üret, imzala, `verify_with` true); `signature_is_p1363_64_bytes`; `missing_key_is_error_not_generated` (olmayan yol → Err, dosya oluşmaz); `feed_command_hashes_asset`.
- [ ] **Step 2:** FAIL. **Step 3:** Uygula. **Step 4:** PASS.
- [ ] **Step 5: Gerçek anahtarla canlı uyum:** geçici bir dosyayı gerçek anahtarla imzala ve `verify` (gömülü anahtar) ile doğrula. Beklenen: "doğrulandı". Anahtar içeriği hiçbir çıktıya yazılmaz.
- [ ] **Step 6:** Commit `vulu-sign: C# uyumlu imzalama, doğrulama ve besleme yazma`.

### Task 3: En son sürümü getirme (yedekli)

**Files:** Create `crates/vulu-update/src/fetch.rs`

**Interfaces:**
- Produces: `fetch::Latest { feed: Feed, asset_urls: Vec<String>, from_mirror: bool }`; `async fn fetch::latest(net:&vulu_net::Net, ch:Channel) -> Result<Option<Latest>>` — beta kanalında kararlı + beta okunur, yenisi döner; `fn fetch::feed_urls(ch) -> Vec<String>` (`VULU_UPDATE_FEED` varsa yalnız o; kanal adı dosya adına göre türetilir: `...json` → beta için `-beta.json`).
- `async fn fetch::download_asset(net, latest:&Latest, dest:&Path, progress) -> Result<()>` — `.part`'a indirir, boyut + sha256 doğrular, tutmazsa siler ve sonraki adresi dener.
- Hata önceliği: imza hatası ağ hatasından önce bildirilir (C# ile aynı).

- [ ] **Step 1: Failing tests** (`vulu_net::testsrv`): `verified_feed_is_returned` (geçerli imza, geçici anahtar → `verify_with` enjekte edilebilir olsun: `fetch::latest_with(net, ch, &VerifyingKey)`); `bad_signature_tries_mirror_then_errors`; `missing_sig_is_signature_error`; `beta_channel_takes_newer_of_both`; `hash_mismatch_deletes_part_file`.
- [ ] **Step 2–4:** FAIL → uygula → PASS.
- [ ] **Step 5:** Commit `vulu-update: imzalı beslemeyi yedekli getirme ve doğrulanmış indirme`.

### Task 4: Kendini değiştirme ve geri dönüş

**Files:** Create `crates/vulu-update/src/swap.rs`

**Interfaces:**
- Produces (exe yolu parametre, test edilebilir): `swap::stage_path(exe)->PathBuf` (`vulu.new`/`vulu.new.exe`), `old_path(exe)`, `health_path(exe)` (`vulu.health`);
  `fn swap::apply(exe:&Path, staged:&Path) -> Result<()>` (exe → old, staged → exe, Unix'te 0755; herhangi bir adım hata verirse geri alır);
  `fn swap::on_start(exe:&Path) -> StartState` — `enum StartState { Normal, RolledBack{from:String}, PendingHealth }`: `vulu.new` artığını siler; `old` var ve `health` yoksa ve son başlatmadan bu yana sağlık yazılmadıysa geri döner (deneme sayısı `vulu.health-try` içinde, 1 deneme hakkı);
  `fn swap::mark_healthy(exe)` — `old`, `health-try` silinir.
  Yeniden başlatma `apps/vulu`'da (`std::process::Command::new(exe).arg("--updated").arg(eski)`).

- [ ] **Step 1: Failing tests** (geçici klasörde sahte exe dosyaları): `apply_swaps_and_keeps_old`; `apply_failure_restores_original` (staged yok → exe aynen yerinde); `start_without_health_rolls_back_once`; `healthy_start_removes_old`; `leftover_new_is_removed`; `unix_mode_is_executable`.
- [ ] **Step 2–4:** FAIL → uygula → PASS.
- [ ] **Step 5:** Commit `vulu-update: yeniden adlandır-değiştir güncelleme, sağlık işareti ve geri dönüş`.

### Task 5: Kurulum yeri denetimi, kurulum ve kaldırma çekirdeği

**Files:** Create `crates/vulu-update/src/install.rs`, `crates/vulu-update/src/place.rs`

**Interfaces:**
- `place::check(dir:&Path) -> PlaceReport { blockers: Vec<Issue>, warnings: Vec<Issue> }`; `enum Issue { NotWritable, NeedsAdmin, LowSpace{free:u64}, NotEmpty, Synced(String), Network, NonAscii, Spaces, LongPath }`. Boş alan `fs4`/`statvfs` yerine `sysinfo` olmadan: Unix `libc::statvfs`, Windows `GetDiskFreeSpaceExW` (windows-sys). Eşitlenen klasör: yol bileşenlerinde `OneDrive`, `Dropbox`, `Google Drive`, `iCloudDrive` (büyük/küçük harf duyarsız) ve Windows'ta `OneDrive` ortam değişkeninin altında olmak.
- `install::InstallInfo { version, channel, desktop:bool, menu:bool, bin_link:bool }` → `install.json`.
- `fn install::install(src_exe:&Path, dir:&Path, opts:&InstallOptions, integ:&dyn Integration) -> Result<PathBuf>` (exe'yi kopyalar, `install.json` yazar, entegrasyonu çağırır; var olan kurulumda onarım).
- `fn install::uninstall(dir:&Path, delete_data:Option<&Path>, integ:&dyn Integration) -> Result<()>`.
- `trait Integration { fn add(&self, exe:&Path, info:&InstallInfo)->Result<()>; fn remove(&self)->Result<()>; }` — `NoopIntegration` testlerde.
- `fn install::installed_dir(exe:&Path) -> Option<PathBuf>` (exe yanında `install.json`).

- [ ] **Step 1: Failing tests:** `blocks_non_empty_foreign_dir`, `allows_existing_vulu_install`, `warns_turkish_and_spaces` (`/tmp/Oyunlar Ğ`), `warns_synced_onedrive`, `blocks_unwritable` (Unix: 0500 klasör), `install_writes_exe_and_info`, `reinstall_keeps_data`, `uninstall_keeps_data_by_default`, `uninstall_with_data_deletes_data_root`.
- [ ] **Step 2–4:** FAIL → uygula → PASS.
- [ ] **Step 5:** Commit `vulu-update: kurulum yeri denetimi, kurulum/onarım/kaldırma`.

### Task 6: Platform entegrasyonu (Linux masaüstü, Windows kayıt + kısayol)

**Files:** Create `crates/vulu-update/src/integ_linux.rs`, `integ_windows.rs`; Modify `Cargo.toml` (`[target.'cfg(windows)'.dependencies] winreg = "0.55", mslnk = "0.1", windows-sys` gerekli özelliklerle)

**Interfaces:**
- `LinuxIntegration { data_home: PathBuf, home: PathBuf, desktop_dir: Option<PathBuf> }` (testte geçici kökler): `vulu.desktop` (`Exec="<exe>"` tırnaklı, `Icon=vulu`, `Actions=uninstall;` + `[Desktop Action uninstall] Exec="<exe>" --uninstall`), simge PNG (gömülü `include_bytes!` logo), isteğe bağlı `~/.local/bin/vulu` sembolik bağlantı, masaüstü kısayolu (`xdg-user-dir DESKTOP`, yoksa `~/Desktop`).
- `fn desktop_exec_quote(path:&Path)->String` (Desktop Entry spec: `"`, `` ` ``, `$`, `\` kaçışı).
- `WindowsIntegration`: kayıt (DisplayName "vulu Launcher", DisplayVersion, Publisher "vulu", DisplayIcon, InstallLocation, UninstallString, NoModify/NoRepair 1, EstimatedSize KB); `.lnk` Başlat menüsü (`%APPDATA%\Microsoft\Windows\Start Menu\Programs\vulu Launcher.lnk`) ve masaüstü. Yalnız çapraz derleme + saf fonksiyon testleri (`uninstall_string` tırnaklama).

- [ ] **Step 1: Failing tests:** `desktop_file_quotes_turkish_space_path` (`/home/a/Oyun Ğ/vulu` → `Exec="/home/a/Oyun Ğ/vulu"`), `desktop_has_uninstall_action`, `remove_cleans_all_linux_files`, `uninstall_string_is_quoted` (cfg dışı saf fonksiyon).
- [ ] **Step 2–4:** FAIL → uygula → PASS; `tools/build-windows.sh` check yeşil.
- [ ] **Step 5:** Commit `vulu-update: Linux masaüstü kaydı ve Windows kaldırma kaydı/kısayolları`.

### Task 7: C# verisini devralma (kapalı)

**Files:** Create `crates/vulu-core/src/migrate.rs`; Modify `crates/vulu-core/src/lib.rs`, `paths.rs`, `apps/vulu-cli/src/commands.rs` (gizli `migrate --from --to` dev komutu)

**Interfaces:**
- `migrate::Source { data: PathBuf, game: PathBuf }` (Linux ikisi aynı kök; Windows `game` = C# kurulum klasörü), `migrate::Source::detect_legacy() -> Option<Source>` (Windows'ta kayıttan `InstallLocation`, `vuluLauncher` anahtarı — okunur).
- `fn migrate::plan(src:&Source, dst:&Paths) -> Vec<Step>`; `enum Step { MoveDir{from,to}, MoveFile{from,to}, Credentials{from} }` — taşınanlar: `settings.json`, `ui-state.json`, `server-address.txt`, `logs/` hariç; `instances/`, `java/`, `minecraft_core/`, `authlib-injector/`; `credentials.json` anahtarlığa.
- `fn migrate::run(steps, dst:&Paths, journal:&Path, store_token:&mut dyn FnMut(&str)->Result<()>) -> Result<Report>` — her adım sonrası `migrate.journal`'a yazılır; yeniden çağrıda biten adımlar atlanır; hedefte aynı ad varsa **ezilmez**, `Report.skipped`'e girer; taşıma `rename`, farklı dosya sisteminde kopyala+doğrula+sil.
- `pub const MIGRATION_ENABLED: bool = false;` — `apps/vulu` yalnız `VULU_MIGRATE_FROM=<kopya>` + `VULU_DATA_ROOT=<hedef>` ile çağırır (F8'de açılır).

- [ ] **Step 1: Failing tests:** `plan_lists_csharp_layout`, `run_moves_and_journals`, `rerun_after_crash_resumes` (journal yarım bırakılır, ikinci `run` kalanları yapar), `existing_target_is_not_overwritten`, `credentials_go_to_store_then_file_removed`, `microsoft_json_untouched`.
- [ ] **Step 2–4:** FAIL → uygula → PASS.
- [ ] **Step 5: Kopyada canlı deneme:** `cp -a ~/.local/share/vuluLauncher` → scratchpad kopyası (yalnız `settings.json`, `ui-state.json`, bir instance ve `credentials.json` yoksa sahte), `vulu-cli migrate --from <kopya> --to <hedef>` (Task 7'de eklenen gizli dev komutu, anahtarlık yerine dosyaya yazan test deposu). Beklenen: rapor, hedefte dosyalar, kaynakta yalnız atlananlar. Gerçek klasör `ls -la` öncesi/sonrası aynı.
- [ ] **Step 6:** Commit `vulu-core: C# verisini devralma (yarıda kalırsa devam eder, kapalı anahtar)`.

### Task 8: Yarım kurulum temizliği

**Files:** Modify `crates/vulu-core/src/pack_apply.rs`, `instances.rs`; `apps/vulu/src/controller.rs` (startup)

**Interfaces:** `instances::INSTALLING_MARKER = ".installing"`; kurulum başında instance klasörüne yazılır, başarıda silinir; `InstanceStore::list()` işaretlileri listelemez; `InstanceStore::sweep_unfinished() -> Vec<String>` açılışta çağrılır ve işaretli klasörleri siler.

- [ ] **Step 1: Failing tests:** `marked_instance_is_hidden_and_swept`, `successful_install_removes_marker`.
- [ ] **Step 2–4:** FAIL → uygula → PASS.
- [ ] **Step 5:** Commit `vulu-core: çökme sonrası yarım instance açılışta temizlenir`.

### Task 9: Uygulama modları, kurulum ve kaldırma pencereleri, simge

**Files:** Create `apps/vulu/src/modes.rs`, `apps/vulu/ui/setup.slint`, `apps/vulu/ui/uninstall.slint`, `apps/vulu/assets/vulu.png`, `apps/vulu/assets/vulu.ico` (kaynak: legacy `docs/logo-512.png`, `Launcher/logo.ico`); Modify `main.rs`, `build.rs`, `Cargo.toml` (`[target.'cfg(windows)'.build-dependencies] winresource = "0.1"`), `lang/en/LC_MESSAGES/vulu.po`, `messages.rs`

**Interfaces:**
- `modes::Mode { Run{updated_from:Option<String>}, Install{quiet:bool}, Uninstall, Portable }`; `fn modes::decide(args:&[String], exe:&Path) -> Mode` — `--install [--quiet]`, `--uninstall`, `--portable`, `--updated <v>`; bayraksız: `install::installed_dir(exe)` varsa Run, yoksa Install (debug derlemede ve `cargo run` hedef klasöründe Portable).
- `SetupWindow` (720×440, loş palet, F3 widget'ları): yer alanı + Gözat (rfd klasör seçici), üç onay kutusu (masaüstü, menü, kurulunca aç), canlı `place::check` sonucu (engelleyiciler kırmızı + Kur düğmesi kapalı, uyarılar kehribar), ilerleme, bitti ekranı.
- `UninstallWindow`: "Oyun verilerimi de sil" (varsayılan kapalı), Kaldır/Vazgeç; launcher açıksa (tek kopya kilidi alınamıyor) "önce kapat" metni.
- Windows'ta çalışan exe'nin kendini silmesi: kaldırma sonunda exe `%TEMP%`'e kopyalanır ve `--finish-uninstall <dir>` ile başlatılır; o kopya 2 sn bekleyip klasörü siler (`modes` içinde, Ruling ile kaydedilir).
- Simge: Windows exe kaynağı (build.rs winresource, yalnız windows hedefinde), Slint `Window { icon: @image-url("../assets/vulu.png"); }`.
- Tüm yeni metinler `@tr(...)` + `vulu.po` (TR/EN); `po_covers_all_tr_strings` yeşil kalır.

- [ ] **Step 1: Failing tests:** `decide_modes` (bayraklar, kurulu/kurulmamış exe), `setup_blocks_install_on_blocker` (Slint testing backend: engelleyici varken Kur `enabled=false`), `uninstall_default_keeps_data`, `po_covers_all_tr_strings`.
- [ ] **Step 2–4:** FAIL → uygula → PASS.
- [ ] **Step 5: Canlı (Linux):** `target/release/vulu` dosyasını scratchpad'e kopyala, çalıştır → kurulum penceresi; `XDG_DATA_HOME`/`HOME` scratchpad'e yönlendirilmiş geçici köke kur (gerçek menüye dokunmamak için); `.desktop` içeriğini ve exe'yi doğrula; vulu penceresi kırpılmış ekran görüntüsü `docs/measurements/f4/install.png`.
- [ ] **Step 6:** Commit `vulu: kendini kuran tek dosya — kurulum ve kaldırma pencereleri, uygulama simgesi`.

### Task 10: Güncelleme arayüzü ve akışı

**Files:** Modify `apps/vulu/src/controller.rs`, `state.rs`, `ui.rs`, `main.rs`, `ui/main.slint`, `ui/settings.slint`, `crates/vulu-core/src/settings.rs`, `vulu.po`, `messages.rs`

**Interfaces:**
- `Settings.update_channel: Option<String>` (`"beta"`/yok; C# alanı yok, `extra` korunur), `SettingsForm.beta: bool`.
- `Cmd::CheckUpdate`, `Cmd::ApplyUpdate`; `Update::UpdateAvailable{version, notes}`, `Update::UpdateProgress(f32)`, `Update::UpdateFailed(String)`, `Update::RolledBack(String)`.
- `Home::update: Option<UpdateOffer>`; `Home::on_apply_update() -> Option<Cmd>` — `play` Running/Busy ya da kurulum işi sürüyorsa `None` ve şerit "oyun kapanınca" der.
- Akış: başlangıçta `swap::on_start` → `RolledBack` ise bildirim; ana pencere göründükten 20 sn içinde `swap::mark_healthy`; `--updated` ile gelindiyse "vulu X sürümüne güncellendi" kısa bildirimi. Kurulu değilse (Portable) güncelleme denetimi kapalı.
- Denetim: açılışta + `tokio::time::interval(6 sa)`; `fetch::latest(net, channel)`; daha yeni değilse sessiz.
- Uygulama: `download_asset` → `swap::apply` → yeni süreci `--updated <eski>` ile başlat → `slint::quit_event_loop` (çıkış yolu F3'teki `Shutdown::run` ile).

- [ ] **Step 1: Failing tests:** `update_waits_while_game_running`, `update_waits_while_install_job`, `beta_setting_roundtrip_keeps_unknown_fields`, `rolled_back_shows_notice`, `portable_never_checks` (controller, testsrv beslemesiyle `update_available_from_local_feed`).
- [ ] **Step 2–4:** FAIL → uygula → PASS.
- [ ] **Step 5:** Commit `vulu: kendini güncelleme — şerit, beta kanalı, sağlık işareti ve geri dönüş bildirimi`.

### Task 11: Yayın araçları ve uçtan uca yerel deneme

**Files:** Create `tools/publish-release.sh`, `tools/local-test.sh`, `tools/install.sh`, `docs/measurements/f4.md`, `docs/measurements/f4/*.png`; Modify `README.md`, `.gitignore` (`artifacts/`)

**Interfaces:**
- `publish-release.sh --version V --notes-file F [--beta] (--local|--publish)`: `cargo test --workspace`, Linux release + `tools/build-windows.sh` release, asset adları `vulu-V-x86_64` / `vulu-V.exe`, `vulu-sign feed` + `vulu-sign sign` her besleme için, `artifacts/release/V/` ve `artifacts/release/latest/`; `--beta` yalnız `-beta` beslemelerini yazar, kararlı sürüm ikisini de yazar. `--publish` VDS `releases/rs/` (scp) + `gh release create v<V> --repo vuluvulu1/vulu-launcher` — **F4'te çalıştırılmaz**, betikte `--publish` F8'e kadar `VULU_ALLOW_PUBLISH=1` olmadan reddedilir.
- `local-test.sh`: `python3 -I -m http.server 5319 --bind 127.0.0.1 --directory artifacts/release`.
- `install.sh` (POSIX sh): `VULU_UPDATE_FEED` ya da canlı besleme → `asset`, `sha256` (python3 olmadan: `sed`), indir, `sha256sum -c`, `chmod +x`, `"$tmp" --install --quiet`.

- [ ] **Step 1: Uçtan uca (Linux, yerel besleme, geçici `HOME`/`XDG_DATA_HOME`), her biri `docs/measurements/f4.md`'ye çıktısıyla:**
  1. `publish-release.sh --version 0.40.0 --local` ve `0.40.1 --local` (deneme numaraları, F8'de yayın numarası seçilir).
  2. `install.sh` ile 0.40.0 kur → `.desktop`, exe, `install.json`.
  3. 0.40.0'ı aç → şerit "0.40.1 hazır" → Güncelle → yeni süreç 0.40.1, `vulu.old` sağlıktan sonra silindi.
  4. `.sig`'i boz → "imzası geçersiz", kurulum yok. `sha256`'yı boz (yeniden imzalı besleme) → indirilen silinir.
  5. Geri dönüş: açılınca hemen çıkan sahte 0.40.2 (`VULU_DEV_CRASH_ON_START=1` ile derlenmiş ya da ortamla) → sonraki açılışta 0.40.1'e dönüldü bildirimi.
  6. Beta: `0.40.2-beta.1 --beta` → kararlı kanalda görünmez, beta açılınca görünür.
  7. `vulu --uninstall` → veri kaldı; "verileri de sil" ile ikinci deneme → veri kökü silindi.
  8. Gerçek `~/.local/share/vuluLauncher` ve gerçek menü klasörü öncesi/sonrası değişmedi (`find -newer` boş).
- [ ] **Step 2:** `docs/measurements/f4.md`: sonuçlar, boyutlar, "Windows'ta denenmedi" listesi, F8'e kalanlar (0.31 köprüsü, canlı yayın, Windows denemesi, devralmayı açma).
- [ ] **Step 3:** check.sh → CHECK-OK. Commit `F4: yayın araçları, Linux tek satır kurulum, uçtan uca yerel deneme notları`.
