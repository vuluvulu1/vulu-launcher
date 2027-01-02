# F5b CurseForge — Uygulama planı

> Tek uygulayıcı, görevler sırayla, görev başına commit; **inceleme parça sonunda bir kez**. Checkbox (`- [ ]`) adımlar.

**Goal:** CurseForge modpack arama, kurma, zip içe aktarma ve sürüm değiştirme.

**Architecture:** API istemcisi ve modpack mantığı `crates/vulu-core/src/curseforge.rs` (+ gerekirse `cf_modpack.rs`);
indirme ve elle-indir akışı mevcut `pack_apply` parçalarını yeniden kullanır; controller yeni `Cmd`'ler; iki Slint katmanı.

**Tech Stack:** Rust 2024, vulu-net `Net::api_get/api_post` (vulu-api `/curseforge/*` vekili), `zip` 9, Slint 1.19, rfd.

**Spec:** `docs/superpowers/specs/2026-12-11-f5b-curseforge-design.md`. Davranış kaynağı (salt okunur):
`~/proje/vulu-launcher-legacy/Core/Services/CurseForgeService.cs`, `Core/LauncherApp.CurseForge.cs`, `ModpackFiles.cs`.

## Global Constraints
- API anahtarı launcher'da yok; yalnız vulu-api vekili. Gerçek ağ testlerde yok: testler yerel test sunucusuyla (mevcut testsrv deseni).
- Modpack sınıfı 4471; sıralama alanları downloads 6, follows 2, newest 11, updated 3, relevance → yok; sorgusuz varsayılan 2.
- Instance JSON alanları C# adlarıyla: `iconUrl`, `modpackProjectId` (`curseforge:<id>`), `modpackVersion`, `packFiles`;
  bilinmeyen alanlar korunur.
- İndirmeler yalnız `pack_apply::allowed_source` kaynaklarından, sha1 doğrulamalı; `downloadUrl` boş dosyalar elle-indir
  listesine (`pending_manual`). Zip açma `fsutil::resolve_inside` + mevcut zip bombası korumaları.
- Kurulum F4 `.installing` işaretini kullanır; sürüm değiştirmeden önce F5a `backup_all_before_update`.
- Oyun açıkken o instance'ta sürüm değiştirme kapalı; başka iş sürerken kurulum/değiştirme kapalı.
- Ekranlar işlevsel ve sade (görünüş F9'da); metinler `@tr` + `vulu.po`; `po_covers_all_tr_strings` yeşil.
- Çalışırken yalnız etkilenen crate testleri (`-p`); commit'ten önce bir kez tam kontrol (workspace test + clippy -D warnings
  + `cargo xwin check --workspace --target x86_64-pc-windows-msvc`). `.cargo/config.toml`'a dokunma. Gerçek
  `~/.local/share/vuluLauncher` asla yazılmaz. Türkçe commit, Claude atfı yok, push yok.

## Review Focus
1. Manifestte izinsiz/indirilemeyen dosyalar: kurulum durmaz, elle-indir listesine düşer.
2. Bozuk zip / manifest yok / overrides'ta klasör dışına yol: instance oluşmaz ya da yarım instance temizlenir.
3. Sürüm değiştirmede kullanıcının eklediği mod ve ayar dosyaları korunur; eski paket dosyaları silinir.
4. Ağ kopması ve iptal ortada: yarım instance kalmaz (kurulum), instance eski sürümde kalır (değiştirme).
5. Oturum yok/çevrimdışı: arama açık bir hata gösterir, çökmez.

---

### Task 1: CurseForge istemcisi
**Files:** Create `crates/vulu-core/src/curseforge.rs`; Modify `lib.rs`.
**Produces:** `CfMod`, `CfFile` (id, displayName, fileName, fileLength, downloadUrl, hashes, releaseType, gameVersions,
dependencies), `Sort` enum, `search(net, query, mc, loader, sort, offset) -> (Vec<CfMod>, total)`, `modpack(net, id)`,
`description(net, id)`, `files(net, id)`, `files_by_ids(net, ids)`, `mods_by_ids(net, ids)`; sınıf 4471 denetimi.
- [ ] Failing tests (yerel sunucu): sorgu parametreleri (classId, gameVersion, modLoaderType, sortField), sayfalama toplamı,
  modpack olmayan proje reddi, 401 → anlaşılır hata. → FAIL → uygula → `cargo test -p vulu-core` PASS → commit
  `vulu-core: CurseForge istemcisi (vulu-api vekili)`.

### Task 2: Modpack kurulumu ve zip içe aktarma
**Files:** Create `crates/vulu-core/src/cf_modpack.rs`; Modify `instances.rs` (C# alanları), `pack_apply.rs` (gerekirse ortak yardımcılar).
**Produces:** `install_modpack(net, store, project_id, file_id: Option, job) -> InstanceMeta`, `import_zip(net, store, zip_path, job) -> InstanceMeta`
(manifest okuma, loader çözme, dosya listesi `files_by_ids`, indirme, overrides açma, `packFiles` yazma, `.installing`).
- [ ] Failing tests: manifest + overrides'lı örnek zip'ten instance (alanlar, içerik, packFiles), izinsiz dosya → pending_manual,
  manifest yok → hata ve klasör yok, overrides'ta `../` → atlanır, iptal → yarım instance yok, C# alan adlarıyla JSON gidiş-dönüş.
  → FAIL → uygula → PASS → commit `vulu-core: CurseForge modpack kurulumu ve zip içe aktarma`.

### Task 3: Sürüm değiştirme
**Files:** `cf_modpack.rs`.
**Produces:** `switch_version(net, store, paths, folder, file_id, job)` — önce `backups::backup_all_before_update`, sonra yeni
manifest; eski `packFiles` içinde olup yenide olmayanlar silinir, yeni dosyalar indirilir, overrides yazılır, `modpackVersion`/`packFiles` güncellenir; kullanıcı dosyalarına dokunulmaz. Hata/iptal → instance eski hâlinde (yeni dosyalar önce geçici yere indirilir, sonra yerleştirilir).
- [ ] Failing tests: kullanıcı modu korunur, eski paket modu silinir, iptal ortada → eski hâl, yedek alındı.
  → FAIL → uygula → PASS → commit `vulu-core: CurseForge modpack sürüm değiştirme`.

### Task 4: Arayüz
**Files:** Create `apps/vulu/ui/curseforge.slint`; Modify `add_pack.slint` (kart artık açık), `instance.slint` (CurseForge
instance'ında "Sürüm" satırı), `main.slint`, `src/controller.rs`, `state.rs`, `ui.rs`, `messages.rs`, `vulu.po`.
**Cmds:** `CfSearch{query, mc, loader, sort, page}`, `CfDetails(id)`, `CfInstall{id, file}`, `CfImportZip` (rfd seçici),
`CfVersions(folder)`, `CfSwitch{folder, file}`; Updates: `CfResults`, `CfDetails`, `CfVersions`, hata metinleri. Kurulum ve
değiştirme mevcut iş (Job) şeridiyle; bitince instance listesi yenilenir ve yeni instance seçilir; elle-indir varsa mevcut
ManualBody açılır.
- [ ] Failing tests: state geçitleri (iş sürerken Kur/Değiştir None, oyun açıkken Değiştir None), sonuç sayfalaması,
  `po_covers_all_tr_strings`. → FAIL → uygula → `cargo test -p vulu` PASS.
- [ ] Tam kontrol yeşil. Canlı (dev kökü, gerçek veri değil, oturum açık): bir modpack ara, ayrıntıyı aç; küçük bir modpack
  kur (uzun sürerse iptal yolunu dene); vulu penceresine kırpılmış görüntüler `docs/measurements/f5/curseforge-*.png`.
- [ ] Commit `vulu: CurseForge arama, modpack kurma, zip içe aktarma, sürüm değiştirme`.
