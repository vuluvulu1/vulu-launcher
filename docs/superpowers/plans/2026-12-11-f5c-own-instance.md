# F5c Kendi instance'ın — Uygulama planı

> Tek uygulayıcı, görevler sırayla, görev başına commit; **inceleme parça sonunda bir kez**. Checkbox (`- [ ]`) adımlar.

**Goal:** Kendi instance'ını oluşturma ve içeriğini (mod, kaynak paketi, shader) yönetme: listele, aç-kapat, sil, CurseForge'dan ve dosyadan ekle.

**Architecture:** Sürüm katalogları `crates/vulu-launch` (ya da `vulu-core/src/catalog.rs`); içerik mantığı `crates/vulu-core/src/content.rs`;
CF içerik kurulumu `curseforge.rs`'e ek; controller yeni `Cmd`'ler; iki Slint katmanı (oluştur, içerik) + arama katmanının yeniden kullanımı.

**Spec:** `docs/superpowers/specs/2026-12-11-f5c-own-instance-design.md`. Davranış kaynağı (salt okunur):
`~/proje/vulu-launcher-legacy/Core/Services/GameLauncher.cs` (MinecraftVersionsAsync, LoaderVersionsAsync, LegacyNeoForge),
`Core/LauncherApp.Instances.cs`, `Core/Services/CurseForgeService.cs` (InstallAsync, InstallRecursiveAsync, CompatibleFilesAsync),
`Core/LauncherApp.CurseForge.cs` (PlaceManualAsync), `Core/Services/InstanceStore.cs`.

## Global Constraints
- Loader adları `vanilla|fabric|forge|neoforge|quilt`; MC listesi yalnız release; NeoForge 1.20.1 istisnası C# gibi.
- İçerik klasörleri `mods`, `resourcepacks`, `shaderpacks`; kapatma `<dosya>.disabled` (C# ile aynı), açma eki kaldırır.
- vulu Packs instance'ında (`shared_pack_id` var) içerik değişikliği reddedilir (UI'da düğme yok, core'da hata). CF modpack
  instance'ında `from_pack` / `packFiles` öğeleri kilitli; kullanıcının eklediği serbest.
- Vanilla instance'a mod kurulmaz (C# metni); kaynak paketi ve shader kurulur.
- CF sınıfları mod 6, kaynak paketi 12, shader 6552; bağımlılıklar (relationType 3 = gerekli) özyinelemeli, döngü korumalı,
  zaten kurulu olan atlanır. İzinsiz/indirilemeyen → `pending_manual`.
- İndirmeler yalnız `pack_apply::allowed_source`, sha1 + boyut; tüm yollar `fsutil::resolve_inside`.
- Oyun açıkken o instance'ta ekle/sil/aç-kapat kapalı; başka iş sürerken ekleme kapalı.
- Ekranlar işlevsel ve sade (F9); metinler `@tr` + `vulu.po`; `po_covers_all_tr_strings` yeşil.
- Çalışırken yalnız `-p` testleri; commit'ten önce bir kez tam kontrol (workspace test + clippy -D warnings + `cargo xwin check
  --workspace --target x86_64-pc-windows-msvc`). `.cargo/config.toml`'a dokunma. Gerçek `~/.local/share/vuluLauncher` yazılmaz.
  Gerçek ağ testlerde yok (yerel test sunucusu). Türkçe commit, Claude atfı yok, push yok.

## Review Focus
1. Aynı ada sahip dosya zaten varken ekleme (CF ya da yerel): sessizce üzerine yazmaz; ya aynı içerik sayılır ya da açık hata.
2. Kapalı (`.disabled`) bir modun yeniden kurulması / güncellenmesi: iki kopya oluşmaz.
3. Bağımlılık döngüsü ve zaten kurulu bağımlılık: sonsuz döngü yok, ikinci kopya yok.
4. Kilitli (paket) içerik: core katmanında da silinemez/kapatılamaz.
5. Oluşturmada geçersiz/çakışan ad ve ağ yokken sürüm listesi: açık hata, yarım instance yok.

---

### Task 1: Sürüm katalogları ve instance oluşturma
**Produces:** `minecraft_versions(net) -> Vec<String>` (release, yeniden eskiye), `loader_versions(net, loader, mc) -> Vec<String>`
(önerilen/kararlı başta), `InstanceStore::create` kullanan `create_custom(store, name, mc, loader, loader_version)` ad doğrulamalı.
- [ ] Failing tests (yerel sunucu): release süzme, her loader için doğru meta adresi ve ayrıştırma, NeoForge 1.20.1 istisnası,
  geçersiz ad / çakışan ad → hata ve klasör yok. → FAIL → uygula → `cargo test -p <crate>` PASS → commit
  `vulu-core: Minecraft ve loader sürüm listeleri, kendi instance oluşturma`.

### Task 2: İçerik listesi ve yönetimi
**Files:** Create `crates/vulu-core/src/content.rs`.
**Produces:** `ContentItem { kind: Mod|ResourcePack|Shader, file, title, enabled, locked, source, size }`,
`list(store, folder) -> Vec<ContentItem>` (klasördeki dosyalar + `content` kaydı birleşik; kayıtsız dosya da listelenir),
`set_enabled(store, folder, kind, file, on)`, `remove(store, folder, kind, file)`, `add_local(store, folder, path) -> ContentItem`
(uzantı/tür belirleme: `.jar` → mod, `.zip` → kaynak paketi, shader zip'i seçilen sekmeye göre; aynı ad varsa hata).
- [ ] Failing tests: listeleme (kayıtlı + kayıtsız, kapalı), aç-kapat gidiş-dönüş, kilitli öğe reddi, vulu Packs instance reddi,
  silme kaydı da kaldırır, aynı ad çakışması, `..` içeren ad reddi. → FAIL → uygula → PASS → commit
  `vulu-core: instance içeriği — listele, aç-kapat, sil, dosyadan ekle`.

### Task 3: CurseForge'dan içerik kurulumu
**Files:** `curseforge.rs` (arama `class_id` parametresi; `compatible_files(net, id, mc, loader, is_mod)`), `content.rs`
(`install_cf(net, store, folder, project_id, file_id: Option, job) -> (Vec<String> kurulan, Vec<ManualDownload>)`).
- [ ] Failing tests: uyumlu dosya seçimi (sürüm + loader, release önce), gerekli bağımlılık kurulur, döngü sonlanır, kurulu
  bağımlılık atlanır, kapalı kopya varken ikinci kopya yok, izinsiz → pending_manual, vanilla + mod → hata.
  → FAIL → uygula → PASS → commit `vulu-core: CurseForge'dan mod, kaynak paketi ve shader kurulumu`.

### Task 4: Arayüz
**Files:** Create `apps/vulu/ui/create_instance.slint`, `apps/vulu/ui/content.slint`; Modify `add_pack.slint` (kart açık),
`instance.slint` (İçerik satırı katmanı açar), `curseforge.slint` (içerik modu: tür sekmesi, instance'a göre süzme, Kur),
`main.slint`, `src/controller.rs`, `state.rs`, `ui.rs`, `messages.rs`, `vulu.po`.
**Cmds:** `LoadCreateOptions`, `LoaderVersions{loader, mc}`, `CreateInstance{..}`, `LoadContent(folder)`, `SetContentEnabled{..}`,
`RemoveContent{..}`, `AddLocalContent{folder, kind}` (rfd), `CfContentSearch{folder, kind, query, sort, page}`, `CfInstallContent{folder, id, file}`.
Kurulum mevcut iş şeridiyle; bitince içerik listesi yenilenir; elle-indir varsa mevcut ManualBody.
- [ ] Failing tests: state geçitleri (oyun açıkken ve iş sürerken değişiklik None; paket instance'ında düğme yok; kilitli öğede
  sil/kapat yok; silme iki adımlı), `po_covers_all_tr_strings`. → FAIL → uygula → `cargo test -p vulu` PASS.
- [ ] Tam kontrol yeşil. Canlı (dev kökü, oturum açık): Fabric instance oluştur, küçük bir mod ara ve kur (bağımlılığıyla),
  kapat-aç, sil; deneme instance'ını sonra sil. Görüntüler vulu penceresine kırpılmış `docs/measurements/f5/icerik-*.png`
  (tıklanamıyorsa testlerle doğrula ve söyle).
- [ ] Commit `vulu: kendi instance oluşturma ve içerik ekranı`.
