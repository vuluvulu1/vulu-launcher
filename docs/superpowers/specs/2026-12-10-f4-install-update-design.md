# F4 — Kurulum ve güncelleme (tasarım), 2026-12-10

Kaynak: Rust yeniden yazım raporu (F4 satırı), karar notları (`rust-kararlar.md`, "Kurulum" bölümü 2026-12-06), C#
launcher'ın kurulum/güncelleme/kaldırma kodu (`vulu-launcher-legacy`: `Shared/Releases.cs`, `Shared/InstallInfo.cs`,
`Installer/`, `Updater/`), kullanıcı kararları (2026-12-10).

## Amaç ve neden
Rust launcher'ın kullanıcıya bir dosya olarak ulaşması, kendini kurması, kendini güvenle güncellemesi ve temiz
kaldırılması. Kullanıcı kararı: **kendini kuran tek dosya** (uygulama + kurulum + güncelleyici aynı dosyada), yönetici
izni istemeyen kullanıcı klasörüne kurulur. Kurulum penceresi düzgün ve seçenekli olmalı, sakıncalı yer seçilirse uyarmalı.

**Bitti:** Linux'ta yerel güncelleme sunucusuyla (`tools/local-test.sh`) uçtan uca: tek dosyadan kurulum (pencere ve
seçenekler), kısayollar, X sürümünden Y'ye kendini güncelleme (imza doğrulamalı), bozuk imza/hash reddi, açılamayan yeni
sürümde geri dönüş, beta kanalı, kaldırma (veri varsayılan kalır). C# verisini devralma kodu gerçek verinin **kopyası**
üzerinde denendi. Windows yolu çapraz derleniyor; Windows'ta gerçek deneme F8'de, 0.31'den önce şart.

## Kullanıcı kararları (2026-12-10)
- **C# launcher'a yeni sürüm yok.** Rust launcher bitince son köprü sürümü **0.31** kullanıcıları Rust'a taşır; bu,
  geçişin son adımıdır (F8). F4'te 0.31 yapılmaz.
- **Gerçek veriye sona kadar dokunulmaz.** Devralma kodu F4'te yazılır ve gerçek verinin kopyasında denenir; gerçek
  klasör yalnızca 0.31 ile devralınır. Kullanıcı bu arada C# launcher'ı kullanmaya devam eder.
- Kalan hatalar, F3 elle denemeleri ve ertelenen küçükler Rust launcher bitince ele alınır.

## Hedefler / hedef olmayanlar / anti-hedefler
- **Hedef:** kurulum penceresi, kendini güncelleme, kaldırma, Linux tek satır kurulum, beta kanalı, Rust yayın aracı,
  C# verisini devralma (kapalı anahtarla), uygulama simgesi, yarım kurulum temizliği.
- **Hedef olmayan:** köprü sürümü 0.31 ve canlı yayın (F8); Windows'ta gerçek deneme (F8); kod imzalama sertifikası
  (Authenticode yok, SmartScreen uyarısı bilinen durum).
- **Anti-hedef:** C# besleme dosyalarına (`release.json`, `release-linux.json`) dokunmak — oraya konan Rust sürümü bugünkü
  kullanıcıların kurulumunu bozar. Gerçek veri klasörüne yazmak. İmza anahtarını yeniden üretmek.

## Tasarım

### 1. Besleme (sürüm bilgisi) ve imza
- Rust sürümleri **ayrı klasörde**: `https://vuluvulu.com.tr/releases/rs/`. Platform ve kanal başına bir dosya:
  `vulu-windows.json`, `vulu-linux.json`, `vulu-windows-beta.json`, `vulu-linux-beta.json`; her birinin yanında `.sig`.
- İçerik: `{version, notes, publishedAt, asset, sha256, size}`; asset tek çalıştırılabilir dosya (`vulu-<sürüm>.exe`,
  `vulu-<sürüm>-x86_64`). Zip yok, dosya listesi yok.
- İmza C#'takiyle **aynı anahtar ve biçim**: ECDSA P-256, SHA-256, imza base64 (P1363, r‖s); açık anahtar C#
  `Releases.ReleasePublicKey`. Besleme ham bayt olarak indirilir, imza doğrulanmadan ayrıştırılmaz. `.sig` yoksa ya da
  tutmazsa kurulmaz ve kullanıcıya C#'taki metinler söylenir.
- Yedek yol: GitHub `vuluvulu1/vulu-launcher` releases (`latest/download/<besleme>`), aynı doğrulamayla. Test için
  `VULU_UPDATE_FEED` (yerel adres; yine imzalı olmak zorunda).
- Sürüm karşılaştırma: `0.x.y` sayısal; beta kanalında `0.x.y-beta.N` (beta < aynı numaralı kararlı).
- **Beta kanalı:** ayarlarda "Beta sürümleri al" (varsayılan kapalı). Açıkken hem beta hem kararlı besleme okunur,
  yenisi alınır (böylece beta kullanıcısı kararlı sürüm çıkınca geride kalmaz).

### 2. Kendini güncelleme
- Açılışta ve sonra 6 saatte bir arka planda denetlenir. Yeni sürüm varsa ana ekranda göze batmayan bir şerit:
  "vulu 0.x.y hazır — Güncelle" (notlar tıklanınca). Oyun açıkken güncelleme başlatılmaz.
- Akış (tek dosya): `vulu.new`'a indir → boyut + SHA-256 → çalışan dosyayı `vulu.old` yap (Windows çalışan exe'nin
  adının değişmesine izin verir) → `vulu.new`'i yerine taşı → yeni sürümü `--updated <eski-sürüm>` ile başlat → eski
  süreç çıkar.
- **Geri dönüş:** yeni sürüm açılıp ana pencereyi gösterince `vulu.old`'u siler. Yeni sürüm 20 sn içinde "sağlıklı"
  işaretini yazmazsa (çöktü/açılmadı) bir sonraki başlatmada `vulu.old` geri konur ve kullanıcıya "güncelleme açılamadı,
  önceki sürüme dönüldü" denir. Yarım kalan `vulu.new` açılışta silinir.
- Linux'ta çalıştırma izni (0755) korunur.

### 3. Kurulum (aynı dosya)
- Dosya bir kurulumun içinden çalışmıyorsa (yanında `install.json` yoksa) kurulum penceresi açılır. `--portable`
  bayrağıyla kurulmadan çalışır (geliştirme ve deneme için).
- Pencere (F3 temasında, loş palet, 720×440): kurulum yeri (Gözat), masaüstü kısayolu, Başlat menüsü / uygulama menüsü,
  "kurulunca aç". Varsayılan yer: Windows `%LOCALAPPDATA%\Programs\vulu`, Linux `~/.local/share/vulu`.
- **Sakıncalı yer uyarıları** (seçim değiştikçe canlı; engelleyen ve uyaran olarak ikiye ayrılır):
  - Engeller: yazma izni yok / yönetici gerektirir (Program Files, sistem klasörleri), boş alan < 1 GB, içinde başka
    dosyalar olan klasör (vulu kurulumu değilse).
  - Uyarır: OneDrive/Dropbox/Google Drive gibi eşitlenen klasör, ağ sürücüsü (UNC/eşlenmiş), Türkçe karakter veya
    boşluk içeren yol (Java ve bazı modlarla sorun), çok uzun yol (Windows 260 sınırına yakın).
- Kurulumun yazdıkları: çalıştırılabilir dosya, `install.json` (sürüm, kanal, kısayol seçimleri), kısayollar;
  Windows'ta HKCU `...\Uninstall\vulu` kaydı (`UninstallString = "<exe>" --uninstall`, simge, sürüm, boyut); Linux'ta
  `~/.local/share/applications/vulu.desktop` ve simge (`~/.local/share/icons/hicolor/256x256/apps/vulu.png`), isteğe
  bağlı `~/.local/bin/vulu` bağlantısı.
- Var olan kuruluma yeniden kurulum = onarım/sürüm değiştirme (veri korunur).

### 4. Kaldırma
- `vulu --uninstall` (Windows "Uygulamalar"dan, Linux menü kaydının "Kaldır" eyleminden). Küçük pencere:
  "Oyun verilerimi de sil (instance'lar, dünyalar, ayarlar)" **varsayılan kapalı**. Launcher açıksa önce kapatılması
  istenir.
- Silinenler: çalıştırılabilir dosya, `install.json`, `vulu.old/new`, kısayollar, kayıt/desktop dosyası. Windows'ta
  çalışan exe kendini silemediği için silme, geçici klasöre kopyalanan bir yardımcı çağrıyla ya da yeniden başlatmada
  silme işaretiyle yapılır.

### 5. Linux tek satır kurulum
- `curl -fsSL https://vuluvulu.com.tr/releases/rs/install.sh | sh`: beslemeyi okur, dosyayı indirir, SHA-256'yı
  beslemedekiyle karşılaştırır, `vulu --install --quiet` ile kurar (penceresiz, varsayılan seçenekler). İmza
  doğrulaması betikte yapılmaz (sh'de ECDSA yok); HTTPS + hash, sonraki her güncelleme ise imzalı.
- Ayrıca doğrudan indirme: dosya indirilip çalıştırılınca kurulum penceresi açılır.

### 6. Yayın aracı
- `tools/publish-release.sh` (Rust): testler, Linux + Windows derlemesi, beslemeleri yazma ve imzalama
  (`vulu-cli sign`, anahtar `~/.config/vulu-release/release-signing-key.pem`, okunur, **asla üretilmez**), `--local`
  ile yerel klasöre ve yerel sunucuya, `--publish` ile VDS `releases/rs/` + GitHub release. **F4'te yalnız `--local`
  çalıştırılır**; `--publish` yolu yazılır ama canlıda F8'de denenir (repo push'u da o zaman).
- `tools/local-test.sh`: yerel HTTP sunucusu + `VULU_UPDATE_FEED` ile uçtan uca güncelleme denemesi.

### 7. C# verisini devralma (yazılır, kapalı)
- `vulu-core::migrate`: C# veri kökünü (Linux `~/.local/share/vuluLauncher`, Windows `%LOCALAPPDATA%\vuluLauncher` +
  C# kurulum klasöründeki `instances/java/minecraft_core`) Rust düzenine taşır: ayarlar ve ui-state (alan adları zaten
  C# ile aynı), instance'lar, Java, çekirdek dosyalar; `credentials.json` → anahtarlık (sonra dosya silinir);
  `microsoft.json` dokunulmadan bırakılır (MS girişi yok). Taşıma yerinde yeniden adlandırma ile (kopya değil); yarıda
  kalırsa kaldığı yerden devam eder (adım günlüğü).
- **Anahtar kapalı:** derleme sabiti / ortam değişkeni olmadan gerçek köke uygulanmaz. Testler ve canlı deneme
  `VULU_DATA_ROOT` ile gerçek verinin kopyası üzerinde. Açılması 0.31 ile (F8).

### 8. Küçükler
- **Uygulama simgesi:** C# launcher'ın marka simgesi; Windows exe kaynağına gömülür (build.rs), Linux'ta desktop
  dosyası ve pencere simgesi.
- **Yarım kurulum temizliği:** paket kurulurken instance klasörüne `.installing` işareti; açılışta işareti kalanlar
  (çökme/öldürme sonrası) silinir. (F3 incelemesinden ertelenen.)
- Ayarlara "Güncellemeler" satırı: sürüm, "Şimdi denetle", beta anahtarı.

## Yaklaşımlar
- **Tek dosya (seçilen, kullanıcı kararı 2026-12-06):** kurulum, güncelleyici ve uygulama aynı exe; ayrı Updater
  süreci yok, yeniden adlandır-değiştir yeterli. Daha az parça, daha az kırılma noktası.
- Ayrı kurulum + güncelleyici (C#'taki gibi): üç program, zip ve dosya listesi; Rust'ta gereksiz karmaşa.
- MSI/AppImage gibi platform paketleri: yönetici izni ya da ek araç gerektirir, kendini güncellemeyle çakışır.

## Kurucuya kalanlar
Pencere yerleşimi ve metinler (F3 dili ve loş palet içinde), denetim aralığının ince ayarı, Windows'ta kendini silme
yönteminin seçimi (iki yoldan biri), `install.json` alanlarının tam listesi.

## Riskler ve notlar
- Windows'ta gerçek deneme yok (bu bilgisayar Fedora); kayıt, kısayol, çalışan exe'yi yeniden adlandırma çapraz derleme
  ve birim testleriyle sınırlı. F8'de Windows denemesi 0.31'den önce şart.
- İmza uyumu: Rust doğrulayıcısı C# imzalayıcının ürettiği gerçek bir imzayla (altın örnek `artifacts/release/0.30.2`)
  test edilir; Rust imzalayıcının ürettiği imza da C#'ın doğrulayacağı biçimde olmalı (0.31 köprüsü bunu okuyacak).
