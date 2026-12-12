# F7 — vulu Admin (kısa tasarım)

Onay: kullanıcı 2026-12-13 "Onaylı, uygula" (Karar 1: admin Modrinth'e bakar). Ekranlar işlevsel ve sade (görünüş F9'da). Parça başına tek inceleme, F7 sonunda genel inceleme.
Davranış kaynağı (salt okunur, `~/proje/vulu-launcher-legacy`): `Core/LauncherApp.Packs.cs` (ShareInfoAsync,
PublishPackAsync, BuildPackFilesAsync, ResolvePackModsAsync, ResolveUntrackedByHashAsync, BuildOverridesZip, SharedFiles,
DeletePackAsync), `Core/Services/PackCheck.cs`, `Core/Services/PackStore.cs` (PublishAsync), `Core/Services/PackOptions.cs`;
vulu-api `routes/packs.js` (`POST /packs/files?kind=`, `POST /packs`, `PUT /packs/:id/roles`, `DELETE /packs/:id`),
`GET /admin/roles`.

Kullanıcı kararı (2026-12-06): launcher'ın yanında ayrı, sade bir "vulu Admin" uygulaması; launcher klasörünü okur ve
vulu Packs paketlerini tek tıkla günceller. Diğer admin işleri web'de. Rapordaki F7 satırı: paket güncelleme ve yayınlama tek
tıkla (`PublishPackAsync`, `PackCheck` mantığı), aynı crate'ler. Bitti sayılır: bir vulu paketi admin uygulamasından güncellendi.

Kapsam: paketle ilgili admin işlerinin hepsi (güncelle, yeni yayınla, kimler görebilir, kaldır), çünkü web'de paket yönetimi
yok (`vulu-web` Admin sayfası yalnız geri bildirim sayıyor). Kapsam dışı: kullanıcı/rol yönetimi, duyuru, radyo şarkısı yükleme,
sunucu listesi (web'de ya da sonra); arkadaşa paket gönderme (çıktı).

## F7a — Yayın çekirdeği (`vulu-core::publish`, arayüzsüz)

1. **Paylaşılabilir girdiler:** instance klasörünün üst düzey girdileri; hiç paylaşılmayanlar (`saves`, `logs`, `instance.json`
   …) C#'taki `NeverShared` listesi, varsayılan işaretliler `SharedByDefault` (config, kubejs, mods, resourcepacks, shaderpacks
   …). Her girdi için dosya sayısı ve boyut (bağlantı olarak gidecek içerik ve `.disabled`/`.part` sayılmaz).
2. **Denetim (PackCheck):** aynı modun iki dosyası, eksik zorunlu bağımlılık (`modscan` zaten var), aynı dünya oluşturma
   dosyasını değiştiren modlar (`data/minecraft/worldgen|dimension…json`). En çok 12 bulgu. Yalnız okur.
3. **Paket dosyaları:**
   - CurseForge içeriği (`instance.json` content, source curseforge): `/curseforge/files` ile dosya bilgisi; CDN adresi varsa
     bağlantı (sha1, boyut), CurseForge üçüncü taraf indirmeyi yasaklıyorsa `manual: true` + proje sayfası (dosya pakete
     gömülmez). CurseForge'a ulaşılamazsa yayın durur (C# gibi).
   - Modrinth içeriği (Karar 1): yalnız admin, `api.modrinth.com/v2/versions?ids=` ile sürüm dosyasını bulur (ad eşleşen,
     yoksa birincil); `cdn.modrinth.com` bağlantısı + sha1/sha512/boyut. Modrinth'te artık olmayan sürümün dosyası zip'e girer.
     Takip edilmeyen dosyalar için CurseForge'da bulunamayanlar `POST /v2/version_files` (sha1) ile Modrinth'te de aranır.
   - Takip edilmeyen dosyalar (mods/resourcepacks/shaderpacks'in kendisindeki, content'te olmayan): önce CurseForge parmak izi
     (`/curseforge/fingerprints`, MurmurHash2 — 9/10/13/32 baytları atılır, tohum 1) ile aranır; bulunan bağlantı olur.
     Bulunamayan dosya zip'e girer.
   - Overrides zip: seçili girdilerin kalan dosyaları + bağlantısı bulunamayan içerik + `vulu-pack-options.json` (açık kaynak
     paketleri, uyumsuz işaretliler, tuş atamaları; launcher bunu zaten uyguluyor). 200 MB sınırı. Geçici dosya her durumda silinir.
4. **Yükleme:** `POST /packs/files?kind=overrides|cover|logo|icon` (gövde dosyanın kendisi, akıtılarak; `vulu-net`'e dosya
   gövdeli POST eklenir), sonra `POST /packs` (güncellemede `id`, yeni pakette yok). Sonra instance.json: `sharedPackId`,
   `sharedPackRevision`, `description`, content `fromPack = true` (geçici dosya + yeniden adlandırma, var olan yazıcıyla).
5. **Diğer:** `GET /admin/roles`, `PUT /packs/:id/roles`, `DELETE /packs/:id`.
6. **Deneme:** `vulu-cli pack publish <instance> [--update] [--note "…"] [--dry-run]` — `--dry-run` paket JSON'unu ve zip
   içeriğini yazar, hiçbir şey yüklemez. Testler sahte yerel sunucuyla (`vulu-net` test-server).

## F7b — vulu Admin uygulaması (`apps/vulu-admin`, Slint, tek pencere)

1. **Oturum:** launcher'ın oturumunu paylaşır (aynı keyring kaydı ve aynı kilit dosyası; yenileme token'ı dönüşümlü olduğu için
   ayrı oturum iki uygulamayı birbirinden düşürürdü). Launcher'da giriş yoksa kendi giriş formu; hesap admin değilse "Bu hesap
   admin değil" ve iş yapılmaz (asıl yetki denetimi sunucuda). Çıkış düğmesi yok (launcher'ı da çıkarırdı).
2. **Launcher klasörü:** launcher'ın kullandığı kök (`Paths`, launcher'la aynı seçim); "Klasörü değiştir" ile başka kök
   seçilebilir (ör. eski C# klasörü), seçim admin'in kendi küçük ayar dosyasında tutulur.
3. **Ana ekran:** solda liste — sunucudaki paketler (ad, rev, kimler görebilir) ve bunlara bağlı yerel instance'lar
   (`sharedPackId`); altta bağlı olmayan yerel instance'lar. Sağda seçilenin ayrıntısı.
4. **Tek tıkla güncelle:** bağlı instance'ta "Güncelle": paketin sunucudaki adı, açıklaması, RAM'i, girdileri (`includes`)
   ve rolleri aynen kullanılır; yalnız isteğe bağlı güncelleme notu sorulur. Önce denetim: bulgu varsa listelenir ve
   "Yine de yayınla" sorulur. İlerleme satırı (hazırlanıyor / yükleniyor / bitti, rev N).
5. **Ayrıntılı yayın / yeni paket:** ad (1–40), açıklama (≤600), not (≤1000), önerilen RAM, girdi seçimi (boyutlarıyla),
   kapak/logo/simge (PNG/JPG/WEBP, ≤8 MB; seçilmezse eskisi kalır), kimler görebilir (roller).
6. **Kaldır:** onay sorulur ("Kuranların instance'ları yerinde kalır").
7. Pencere ~720×480, launcher'ın loş paleti (`theme.slint` kopyası değil, aynı renk değerleri), TR metin (EN F9'a).

## Kararlar (benim aldıklarım)

- Admin uygulaması kendi güncelleme kanalına girmez; oyunculara dağıtılmaz, `cargo build -p vulu-admin --release` ile
  (Windows: `tools/build-windows.sh` genişletilir) yerelde derlenir.
- Yeni pakette rol seçilmezse `roles: []` (herkese açık) **gönderilmez**; yeni paket "kimler görebilir" seçimi zorunlu
  tutulur ki yanlışlıkla herkese açılmasın.
- Logo/simge "kaldır" seçeneği yok (yalnız değiştir); yanlışlıkla silinmesin.
- Canlı sunucuya yazan hiçbir şey (yayın, rol, silme) onay olmadan denenmez; bütün denemeler yerel sahte sunucuyla. F7
  sonunda gerçek bir güncellemeyi (ör. vulu-resmi) sen istersen birlikte yaparız.

## Karar 1 — Modrinth içeriği (kullanıcıya soruldu)

vulu-resmi'de 24 içerik Modrinth'ten (105'i CurseForge). Launcher'da Modrinth yok; ama yayınlarken bunların bağlantıya
dönmesi için Modrinth sürüm bilgisi gerekiyor.

**Karar (2026-12-13): admin uygulaması yayınlarken Modrinth'e bakar**; içerik bugünkü gibi bağlantı kalır. Launcher'da
Modrinth yine yok.
