# F5a Dünya yedekleri — Uygulama planı

> **For agentic workers:** REQUIRED SUB-SKILL: superpowers:subagent-driven-development. Bu parça tek uygulayıcıyla
> sırayla yapılır, **inceleme parça sonunda bir kez**. Steps use checkbox (`- [ ]`) syntax.

**Goal:** Paket güncellemesinden önce otomatik dünya yedeği ve instance katmanından açılan yedek galerisi.

**Architecture:** Saf dosya mantığı `crates/vulu-core/src/backups.rs` içinde (zip, budama, listeleme, güvenli geri
yükleme, iptal); controller yeni `Cmd`'lerle bunu iş/ilerleme deseniyle çağırır; galeri yeni bir Slint katmanı.

**Tech Stack:** Rust 2024, `zip` 9 (workspace), Slint 1.19, tokio, `vulu_core::fsutil::resolve_inside`.

**Spec:** `docs/superpowers/specs/2026-12-11-f5a-world-backups-design.md`

## Global Constraints

- Konum `Paths::data/backups/<instance klasörü>/<dünya>/`; ad `<dünya>-<tür>-<yyyyMMdd-HHmmss>[-n].zip`; tür `elle` |
  `otomatik` | `geri-yukleme-oncesi`; otomatiklerden dünya başına son **5** kalır (yeniden eskiye: değiştirme zamanı, sonra ad).
- Zip `.part` olarak yazılır, sonra yeniden adlandırılır; `session.lock` atlanır; iptal/hata → `.part` silinir.
- Geri yükleme: önce mevcut dünya `geri-yukleme-oncesi` yedeklenir; zip `saves/.restore-<rastgele>` klasörüne açılır,
  `resolve_inside` dışı yollar atlanır, `level.dat` yoksa hata ve dünya değişmez; sonra eski dünya silinip staging taşınır.
- Dünya/yedek adları güvenli ad denetiminden geçer (boş, `..`, `/`, `\`, Windows'ta geçersiz karakter, 120+ karakter → red).
- O instance'ın oyunu çalışırken yedekle/geri yükle kapalı (UI'da devre dışı, controller'da da reddedilir).
- Gerçek `~/.local/share/vuluLauncher` asla yazılmaz; testler geçici klasörde.
- Bütün yeni metinler `@tr` + `apps/vulu/lang/en/LC_MESSAGES/vulu.po`; `po_covers_all_tr_strings` yeşil kalır. Loş palet.
- Çalışırken yalnız etkilenen crate testleri (`cargo test -p vulu-core`, `-p vulu`); commit'ten önce bir kez tam kontrol
  (`cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo xwin check --workspace --target x86_64-pc-windows-msvc`).
  Yerel `.cargo/config.toml`'a dokunma. Commit Türkçe, Claude atfı yok, push yok.

## Review Focus

1. Yedekleme ortasında iptal ya da hata: `.part` kalmaz, eski yedekler ve dünya değişmez.
2. Bozuk / dünya olmayan / klasör dışına yazmaya çalışan zip'in geri yüklenmesi: dünya değişmez.
3. Otomatik budama yalnız `-otomatik-` yedeklerini siler; elle ve geri-yukleme-oncesi yedeklerine dokunmaz.
4. Dünyasız instance (saves yok) güncellemesi: yedek adımı sessizce geçer, güncelleme sürer.
5. Türkçe / boşluklu dünya adları (`Yeni Dünya`), aynı saniyede iki yedek (`-2` eki).

---

### Task 1: `vulu-core` yedek mantığı

**Files:** Create `crates/vulu-core/src/backups.rs`; Modify `crates/vulu-core/src/lib.rs`, `paths.rs` (`Paths::backups()`),
`crates/vulu-core/Cargo.toml` (`zip.workspace = true` gerekiyorsa).

**Interfaces (Produces):**
- `pub enum Kind { Manual, Auto, PreRestore }` (ad parçası `elle`/`otomatik`/`geri-yukleme-oncesi`).
- `pub const AUTO_KEPT: usize = 5;`
- `pub struct BackupInfo { pub file: String, pub kind: Kind, pub when: String /* yyyy-MM-dd HH:mm */, pub size: u64 }`
- `pub struct WorldInfo { pub name: String, pub size: u64, pub backups: Vec<BackupInfo> /* yeniden eskiye */ }`
- `pub fn backup_dir(paths: &Paths, instance: &str, world: &str) -> Result<PathBuf>` (adları doğrular)
- `pub fn list(paths: &Paths, instance_dir: &Path, instance: &str) -> Result<Vec<WorldInfo>>`
- `pub fn backup(world_dir: &Path, backup_dir: &Path, kind: Kind, cancel: &CancellationToken, progress: &dyn Fn(u64, u64)) -> Result<String>`
- `pub fn restore(zip: &Path, world_dir: &Path, backup_dir: &Path, cancel: &CancellationToken, progress: &dyn Fn(u64, u64)) -> Result<()>`
- `pub fn delete(backup_dir: &Path, file: &str) -> Result<()>`
- `pub fn backup_all_before_update(paths: &Paths, instance_dir: &Path, instance: &str, cancel: &CancellationToken, progress: &dyn Fn(&str)) -> Result<usize>` (yedeklenen dünya sayısı; saves yoksa 0)

- [ ] **Step 1: Failing tests** (geçici klasör, sahte dünya `level.dat` + `region/r.0.0.mca` + `session.lock`):
  `backup_zips_world_without_session_lock`, `same_second_gets_suffix`, `auto_prune_keeps_five_and_spares_manual`,
  `cancel_leaves_no_part_and_world_untouched`, `restore_replaces_world_and_saves_pre_restore`,
  `restore_rejects_zip_without_level_dat`, `restore_skips_escaping_entries`, `bad_names_rejected`,
  `list_reports_worlds_and_backups_newest_first`, `backup_all_without_saves_is_zero`, `turkish_world_name_roundtrip`.
- [ ] **Step 2:** `cargo test -p vulu-core backups` → FAIL (derleme hatası kabul).
- [ ] **Step 3:** Uygula.
- [ ] **Step 4:** `cargo test -p vulu-core` → PASS.
- [ ] **Step 5:** Commit `vulu-core: dünya yedekleri — zip, budama, güvenli geri yükleme`.

### Task 2: Paket güncellemesinden önce otomatik yedek

**Files:** Modify `apps/vulu/src/controller.rs` (`play(update=true)` yolu, `pack_apply::update` çağrısından hemen önce),
`messages.rs`, `vulu.po`.

**Interfaces (Consumes):** `backups::backup_all_before_update`. Yedek `spawn_blocking` içinde; ilerleme mevcut log/Event
yoluna "<dünya> yedekleniyor" metniyle; hata → `Update::PlayFailed("Dünyalar yedeklenemedi, paket güncellenmedi: …")`
ve güncelleme yapılmaz.

- [ ] **Step 1: Failing test:** `update_backs_up_worlds_first` (controller testi: geçici kökte dünyalı instance + yerel paket
  sunucusu ya da mevcut test yardımcısı; güncellemeden sonra `backups/<instance>/<dünya>/` altında bir `-otomatik-` zip var),
  `backup_failure_blocks_update` (yedek klasörü yazılamaz → paket dosyaları değişmedi, PlayFailed).
- [ ] **Step 2–4:** FAIL → uygula → `cargo test -p vulu` PASS.
- [ ] **Step 5:** Commit `vulu: paket güncellemesinden önce dünyalar yedeklenir`.

### Task 3: Yedek galerisi

**Files:** Create `apps/vulu/ui/backups.slint`; Modify `ui/instance.slint` ("Yedekler" satırı → "Yedekleri aç"),
`ui/main.slint` (yeni katman), `src/controller.rs`, `src/state.rs`, `src/ui.rs`, `messages.rs`, `vulu.po`.

**Interfaces:**
- `Cmd::LoadBackups(String /*folder*/)`, `Cmd::BackupWorld{folder, world}`, `Cmd::RestoreBackup{folder, world, file}`,
  `Cmd::DeleteBackup{folder, world, file}`, `Cmd::OpenBackups{folder}`; `Update::Backups{folder, worlds: Vec<WorldInfo>}`.
- Yedekle / geri yükle mevcut iş (Job) desenini kullanır: ilerleme şeridi, İptal; bitince liste yenilenir.
- Geri yükle ve Sil onay ister (iki adımlı düğme, instance silmedeki gibi).
- `state.rs`: o instance oyunu çalışırken (`play` Running/Busy) ya da başka iş sürerken yedekle/geri yükle `None`.

- [ ] **Step 1: Failing tests:** `backups_disabled_while_game_running`, `restore_needs_confirm` (state), `po_covers_all_tr_strings`.
- [ ] **Step 2–4:** FAIL → uygula → `cargo test -p vulu` PASS.
- [ ] **Step 5:** Tam kontrol (Global Constraints'teki üç komut) → yeşil. Canlı: `cargo run -p vulu` dev kökünde (gerçek veriye
  dokunmadan) bir instance'ta dünya oluşturmak gerekmez — sahte `saves/Deneme/level.dat` koyup galeriyi aç, yedekle, geri yükle;
  vulu penceresine kırpılmış görüntü `docs/measurements/f5/backups.png` (tam ekran görüntüsünü sil).
- [ ] **Step 6:** Commit `vulu: yedek galerisi — yedekle, geri yükle, sil, klasörü aç`.
