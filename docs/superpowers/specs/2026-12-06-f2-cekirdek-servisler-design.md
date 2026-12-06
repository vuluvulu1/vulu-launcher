# F2 — Çekirdek servisler (tasarım), 2026-12-06

Kaynak: Rust yeniden yazım raporu bölüm 2 (crate'ler), 3 (kimlik), 4 (API), 5 (veri), 6 (F2 satırı); C# 0.30.2 kodu
(`Shared/ServerConnection.cs`, `LoginService`, `AuthlibInjector`, `InstanceStore`, `PackStore`, `PackOptions`,
`LauncherApp.Packs.cs`, `ZipGuard`, `Downloader.ResolveInside`).

## Amaç
Arayüzsüz çekirdek: vulu hesabıyla giriş (şifre saklanmadan), vulu Packs paketini kurma/güncelleme ve oyunu skin sistemiyle
açma. **Bitti:** `vulu-cli login` ile giriş yapılır, `vulu-cli pack install vulu-resmi` paketi test köküne kurar,
`vulu-cli launch --instance vulu-resmi --smoke` oyunu vulu oturumu ve skinlerle açar; giriş bir sonraki çalıştırmada şifre
sorulmadan yenilenir.

## Kullanıcı kararları (2026-12-06)
- `/auth/refresh` vulu-api'ye yazılır **ve VDS'e kurulur** (main'e push → GitHub Actions deploy).
- **Microsoft girişi yok** (Azure hesabı alınamadı). Kimlik tasarımında yeri bırakılır, uygulanmaz.
- Gerçek launcher verisi (`~/.local/share/vuluLauncher`) **yalnız okunur**; yazma ve indirme test kökünde
  (`~/.local/share/vulu-rs-dev`). Gerçek klasöre geçiş F4'te.

## Kapsam
1. **API: yenileme token'ı** (vulu-api).
   - `RefreshToken` modeli: `tokenHash` (SHA-256), `username`, `family`, `tokenVersion`, `expiresAt` (90 gün, TTL
     indeksi), `usedAt`, `createdAt`.
   - `POST /auth/login` gövdesinde `refresh: true` varsa cevaba `refreshToken` eklenir (eski launcher etkilenmez).
   - `POST /auth/refresh {refreshToken}`: token döner (rotasyon). Cevap `{token, refreshToken, isAdmin}`.
     Kullanılmış token tekrar gelirse aile iptal edilir (çalınmış token). Kullanıcı kapalıysa ya da `tokenVersion`
     değiştiyse (şifre değişti) 401.
   - `POST /auth/logout {refreshToken}`: ailesi silinir.
   - IP başına sınır. Mantık `lib/refreshTokens.js` içinde, depo arayüzü enjekte edilerek birim testli. Ek olarak
     podman'daki geçici MongoDB ile uçtan uca denenir.
2. **vulu-net: yedekli bağlantı ve dayanıklı indirme.**
   - `ServerConfig {host, static_addrs, doh, relays, cache_path}`. Varsayılanlar C# ile aynı:
     - DoH: 1.1.1.1, 8.8.8.8, 9.9.9.9:5053
     - sabit IP: 185.157.46.169
     - Worker: vulu-relay
     - `server-address.txt`
   - reqwest'e özel `Resolve` takılır. Normalde sistem DNS'i kullanılır. Yedek moddayken (10 dk) sırayla şunlar denenir:
     son çalışan adres, DoH, sabit IP. TLS yine alan adıyla kurulur.
   - Sunucu isteklerinde (`/api/`, `/releases/`) davranış:
     - bağlantı hatası → yedek moda geçilip bir kez yinelenir;
     - yine olmazsa ya da yanıt HTML engelleme sayfasıysa → Worker'a yönlendirilir (10 dk).
     - Çalışan adres `remote_addr()` ile öğrenilip diske yazılır (yalnız yedek yoldan gelen).
   - İndirici:
     - geçici hatalarda 3 deneme (artan bekleme);
     - `CancellationToken` ile iptal;
     - aynı yola iki iş eşzamanlı yazmaz (yol başına kilit);
     - sha512 desteği (paket dosyaları).
3. **vulu-auth: giriş ve oyun oturumu.**
   - `login(user, pass)` → JWT + refreshToken. JWT bellekte tutulur, refreshToken keyring'e yazılır (`vulu` /
     `<kullanıcı>`; crate `keyring`, Linux Secret Service, Windows Credential Manager).
   - `resume()`: keyring'deki token'la `/auth/refresh`. `logout()`.
   - Keyring yoksa açık hata verilir. Düz dosyaya yedek yazılmaz.
   - `game_session()`: `POST /users/me/game-session` → `{accessToken, profileId, apiRoot}`.
     - profileId 32 hex olmalı.
     - Metadata `GET apiRoot` (önceden getirilir).
     - 403 `ownership-required` → oyun açılmaz. Diğer hatalarda skinsiz çevrimdışı oturuma düşülür (C# gibi).
   - authlib-injector: `latest.json` → indir → SHA-256 doğrula → `<base>/authlib-injector/` önbelleği; çevrimdışıysa
     önbellektekini kullan.
   - JVM başına eklenenler: `-javaagent:<jar>=<apiRoot>` ve `-Dauthlibinjector.yggdrasil.prefetched=<base64>`.
   - Oturum: `user_type=mojang`, UUID = profileId. Worker etkinse apiRoot Worker adresine çevrilir.
4. **vulu-core: veri ve paketler.**
   - `Paths {data, base, instances, core}`. Linux'ta data = base = kök; Windows'ta oyun dosyaları exe yanında (F4).
   - `settings.json` okunur (camelCase, bilinmeyen alanlar `flatten` ile korunur).
   - Instance deposu: `instances/<klasör>/instance.json` (camelCase, bilinmeyen alanlar korunur, `.part` ile yazılır).
     Klasör adı C#'taki slug kuralıyla üretilir.
   - Paket istemcisi: `GET /packs`, `/packs/:id`, `/packs/:id/overrides`, `/packs/blob/:sha1`.
   - Paket uygulama (C# `ApplyPackAsync` birebir):
     - paketten gelen içerik farkı (silinen ya da sürümü değişen kaldırılır, `.disabled` hâli dahil);
     - elle indirilecekler `pendingManual`'a eklenir (yalnız `https://www.curseforge.com`);
     - adres izin listesi: `cdn.modrinth.com`, `edge.forgecdn.net`, `mediafilez.forgecdn.net`;
     - önce VDS aynası (`mirrored`), inmezse asıl kaynak; sha1/sha512 doğrulanır;
     - 6 eşzamanlı;
     - overrides zip'i: ZipGuard (100.000 girdi, 4 GB), `ResolveInside`, `instance.json` atlanır, `vulu-pack.json`
       PackOptions'la `options.txt`'ye işlenir (kaynak paketleri + tuş birleştirme, `vulu-pack-keys.json`);
     - instance bilgisi güncellenir.
   - Paket sürüm doğrulaması: `^[A-Za-z0-9][A-Za-z0-9._+-]{0,39}$`.
   - Eski veri okuma: CLI `legacy` komutu gerçek klasördeki `settings.json` ve instance'ları yalnızca okuyup listeler.
5. **CLI:** `login`, `logout`, `whoami`, `pack list`, `pack install <ad|id>`, `pack update <ad|id>`, `instances`,
   `legacy [--data DIR]`, `launch --instance <klasör>` (Java, yükleyici, RAM paketten; oturum + skin).

## Yaklaşımlar
- **Ağ yedeği:** (a) özel `Resolve` + istek düzeyinde yineleme (seçilen); (b) hyper bağlayıcısını sıfırdan yazmak: daha
  fazla denetim ama TLS/HTTP2 katmanını yeniden kurmak demek, gereksiz.
- **Yenileme token'ı:** (a) rotasyonlu, aile iptalli opak token (seçilen; şifre değişimiyle `tokenVersion` üzerinden
  kapanır); (b) uzun ömürlü JWT: iptal edilemez, reddedildi.
- **Gizli saklama:** keyring (rapor kararı). Düz dosya yedeği yok; Secret Service'in olmadığı nadir Linux kurulumları için
  F3'te karar verilir.

## Kapsam dışı / ertelenen
- Microsoft girişi (kullanıcı kararı).
- `credentials.json` / `microsoft.json` geçişi: dosyayı silmeyi gerektirdiği için F4'te (gerçek veriye geçişle birlikte).
- Paket güncellemesinden önce dünya yedeği (C# `AutoBackupWorlds`) F5'teki yedek galerisiyle gelir. **F4 yayınından önce
  şart**; F2'de yalnız test kökünde çalışıldığı için risk yok.
- Arkadaştan gelen paket, kapak/logo/simge indirme (arayüz işi, F3), `/launcher/bootstrap`, SSE.

## Doğrulama
- Birim testleri:
  - yenileme rotasyonu ve aile iptali (Node);
  - yedek mod geçişleri ve Worker yönlendirmesi (yerel HTTP sunucusu + çözümleyici geçersiz kılma);
  - HTML engelleme algılama; indirici yineleme ve iptali;
  - `ResolveInside`, ZipGuard, PackOptions birleştirme (C# davranışıyla aynı örnekler), içerik farkı;
  - instance.json'u bilinmeyen alanlarıyla gidiş-dönüş.
- Uçtan uca:
  - API: podman MongoDB üzerinde login → refresh → yeniden kullanım → aile iptali.
  - VDS'te canlı: `vulu-cli login` (şifreyi kullanıcı yazar) → `whoami` → yeni süreçte `resume`.
  - `pack install vulu-resmi` → `launch --smoke` (skin ajanı argv'de, "Setting user" vulu kullanıcısıyla).
