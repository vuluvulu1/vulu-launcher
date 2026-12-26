# Windows kod imzalama (SignPath Foundation)

> **Durum (26 Aralık 2026): başvuru reddedildi.** `vulu.exe` imzasız yayınlanıyor (`--unsigned-exe`). README'deki politika
> başlığı kaldırıldı; yeniden başvurulursa geri konmalı. Aşağısı o durum için saklanıyor.

Amaç: `vulu.exe` güvenilir bir sertifikayla imzalansın. Sertifika SignPath Foundation adına düzenlenir; Windows'ta yayıncı
olarak "SignPath Foundation" görünür. Uyarının ilk günden kaybolması kesin değildir, SmartScreen itibarı zamanla oluşur.

## 1. Başvurmadan önce

- [ ] Bu dalı `main`'e al ve GitHub'a gönder (README, PRIVACY.md ve iş akışı görünür olmalı).
- [ ] GitHub hesabında iki adımlı doğrulama açık olsun: https://github.com/settings/security
- [ ] vuluvulu.com.tr/launcher sayfasına ekle: "Code signing policy" başlığı ve README'deki SignPath cümlesi.
      Form, indirme sayfasında bunu açıkça istiyor.
- [ ] PRIVACY.md'yi oku. Sunucunun ne kadar süre ne sakladığı (IP günlükleri, sohbet) yazmıyor; ekle.
- [ ] GitHub → Actions → "Windows release build" bir kez çalışsın (imzasız çıktı yeterli).

## 2. Form: https://signpath.org/apply

| Alan | Yazılacak |
|---|---|
| Project Name | vulu Launcher |
| Repository URL | https://github.com/vuluvulu1/vulu-launcher |
| Homepage URL | https://github.com/vuluvulu1/vulu-launcher (politika başlığı ana sayfada olmalı; README bunu karşılıyor) |
| Download URL | https://vuluvulu.com.tr/launcher |
| Privacy Policy URL | https://github.com/vuluvulu1/vulu-launcher/blob/main/PRIVACY.md |
| Wikipedia URL | boş |
| Tagline | A free, open-source Minecraft: Java Edition launcher that makes modpacks easy to install and keep up to date. |
| Category | oyunla ilgili seçenek (yoksa en yakını) |
| Description | aşağıda |
| Reputation | aşağıda; gerçek sayılarla doldur |
| Maintainer Type | bireysel geliştirici |
| Build System | GitHub Actions |
| First / Last Name, Email | kendi bilgilerin |
| Company Name | boş |
| Primary Discovery Channel | sana uyan seçenek |

**Description**

> vulu Launcher is a Minecraft: Java Edition launcher for Windows and Linux, written in Rust and licensed under
> AGPL-3.0-only. It installs and updates modpacks, sets up mod loaders (Fabric, Quilt, Forge, NeoForge) and Java, repairs
> missing or damaged files and keeps world backups. Players sign in with an account on the project's own server; the
> launcher uses the open-source authlib-injector so that game sessions and skins work with that server. Game files are
> downloaded from Mojang's official servers and are not redistributed. It installs per user without administrator rights,
> includes an uninstaller, and has no ads or analytics.

**Reputation** (köşeli ayraçları doldur; bilmediğin satırı sil, tahmin yazma)

> The launcher is used by the vulu community, a Turkish Minecraft community: [N] registered accounts and [N] launcher
> downloads from vuluvulu.com.tr. Community: [Discord invite, member count]. This repository is a Rust rewrite, started in
> December 2026, of an earlier C# launcher in use since [date]: [link].

## 3. Kabul edilince

1. SignPath'te iki adımlı doğrulamayı aç, projeyi oluştur ve "GitHub.com" güvenilir derleme sistemini projeye bağla.
2. Artifact configuration alanına `.signpath/artifact-configuration.xml` içeriğini yapıştır.
3. GitHub → Settings → Secrets and variables → Actions:
   - Secret: `SIGNPATH_API_TOKEN` (depoya ya da sohbete yazma)
   - Variables: `SIGNPATH_ORGANIZATION_ID`, `SIGNPATH_PROJECT_SLUG`, `SIGNPATH_POLICY_SLUG`
4. README'deki "Status" satırını güncelle.

## 4. İmzalı sürüm çıkarma

1. Actions → "Windows release build" → `main`, sürüm numarası.
2. SignPath'ten gelen isteği onayla (iş akışı 5 saat bekler).
3. `vulu-windows-signed` çıktısını indir ve aç.
4. ```bash
   VULU_ALLOW_PUBLISH=1 VULU_RS_DIR=/srv/vulu-releases/rs \
     tools/publish-release.sh --version X --notes-file docs/surumler/X.md --windows-exe vulu-X.exe --publish
   ```

İmza dosyanın özetini değiştirir. Bu yüzden önce Authenticode imzası atılır, güncelleme beslemesi sonra yazılır; betik bu
sırayı kendisi korur. Güncelleme beslemesinin kendi imzası (vulu-sign) aynen kalır.

## Başvuruyu zorlaştırabilecekler

- **Tanınırlık:** depo 6 Aralık 2026'da açıldı, 0 yıldızı var, GitHub'dan exe 3 kez indirildi. Şartlar çalıştırılabilir
  dosyalar için doğrulanabilir tanınırlık istiyor. En olası ret nedeni bu; site ve topluluk sayıları önemli.
- **Hesap sistemi:** launcher Microsoft girişi yerine kendi hesabını ve authlib-injector'ı kullanıyor. Şartlar güvenlik
  önlemlerini aşan özellikleri yasaklıyor; inceleyen soru sorabilir. Açıklamada açıkça yazıldı, saklama.
- **Slint:** kitaplığın ticari lisans seçeneği de var. Şart, bileşenlerde ticari çift lisans istemiyor; biz GPL-3.0
  seçeneğini kullanıyoruz ama yorum SignPath'indir.

Kaynaklar (26 Aralık 2026'da okundu): https://signpath.org/terms · https://signpath.org/apply ·
https://docs.signpath.io/trusted-build-systems/github
