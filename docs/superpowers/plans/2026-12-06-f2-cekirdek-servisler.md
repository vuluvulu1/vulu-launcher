# F2 Çekirdek servisler — Uygulama Planı

> **For agentic workers:** REQUIRED SUB-SKILL: superpowers:executing-plans. Steps use checkbox (`- [ ]`) syntax.

**Goal:** CLI'dan vulu girişi (yenileme token'ıyla), vulu Packs kurulum/güncelleme ve skinli oyun açılışı.
**Architecture:** API'ye rotasyonlu yenileme token'ı; `vulu-net` yedekli bağlantı + dayanıklı indirici; `vulu-auth`
giriş/keyring/oyun oturumu/authlib-injector; `vulu-core` yollar/ayarlar/instance deposu/paket uygulama; `vulu-cli` komutları.
**Tech Stack:** Express 5 + Mongoose (API); reqwest 0.13, tokio-util (CancellationToken), keyring 3, sha2, rpassword, base64.
**Spec:** `docs/superpowers/specs/2026-12-06-f2-cekirdek-servisler-design.md`

## Global Constraints
- Gerçek veri (`~/.local/share/vuluLauncher`) yalnız okunur; yazma `~/.local/share/vulu-rs-dev`.
- Microsoft girişi yok. Şifre hiçbir yere yazılmaz; yenileme token'ı yalnız keyring'de.
- VDS `.env` değerleri yazdırılmaz. API deploy = vulu-api main'e push (kullanıcı onayladı).
- Commit'lerde Claude satırı yok; vulu-launcher-rs push edilmez.

## Review Focus
- Yenileme token'ı yarışı: aynı token iki kez gelirse (ağ kopması) aile iptal edilir → kullanıcı yeniden giriş yapar; bu kabul edilen davranış, testte sabit.
- Yedek modda Worker'a giden istekte Authorization başlığı korunuyor mu, gövdeli istek yinelenebiliyor mu.
- Paket yolu kaçışı: `mods/../../x`, mutlak yol, `C:` içeren yol, overrides zip'inde `..` → yazılmaz (test).
- İçerik farkı: kullanıcının kendi eklediği mod paket güncellemesinde silinmez; aynı proje paketle gelirse paketinki yerini alır (test).
- Keyring yokken net hata (çökme değil).

---

### Task A: API yenileme token'ı (vulu-api)
**Files:** `models/RefreshToken.js`, `lib/refreshTokens.js`, `routes/auth.js`, `test/refreshTokens.test.js`.
- [ ] Testler (sahte depo): oluştur → yenile yeni token verir, eskisi kullanılmış olur; kullanılmış token tekrar → aile silinir, 401; süresi geçmiş → 401; `tokenVersion` farkı → 401; logout aileyi siler.
- [ ] Uygula; login'e `refresh: true`; `/auth/refresh`, `/auth/logout`; IP sınırı.
- [ ] Uçtan uca: podman mongo + yalnız auth router'ı bağlayan küçük betik.
- [ ] Commit, push (deploy), canlıda `/auth/refresh` 400/401 döndüğünü doğrula.

### Task B: vulu-net yedekli bağlantı ve dayanıklı indirici
**Files:** `crates/vulu-net/src/{server.rs,download.rs,lib.rs}`.
- [ ] Testler: doğrudan bağlantı hatası → yedek moda geçer ve sabit adresle bağlanır; HTML yanıt (`/api/`) → Worker'a yönlenir ve 10 dk orada kalır; çalışan yedek adres dosyaya yazılır, doğrudan yol yeniden çalışınca silinir; indirici geçici hatada yineler, iptal edilince durur ve `.part` bırakmaz; sha512 doğrulaması.
- [ ] Uygula: `ServerConfig`, `ServerResolver`, `Net::api()` istek yardımcısı (JSON GET/POST, Bearer), `Net::reachable(url)`.

### Task C: vulu-auth
**Files:** `crates/vulu-auth/src/{lib.rs,api.rs,store.rs,session.rs,authlib.rs}`.
- [ ] Testler: login/refresh cevap ayrıştırma ve hata metni; keyring arayüzü sahte depoyla (giriş yazar, logout siler); oyun oturumu profileId doğrulaması; 403 ownership → hata, diğer hata → skinsiz; authlib sha256 uyuşmazlığı → önbellektekine düşer; agent argümanları biçimi.

### Task D: vulu-core veri ve paketler
**Files:** `crates/vulu-core/src/{paths.rs,settings.rs,instances.rs,packs.rs,pack_apply.rs,pack_options.rs,fsutil.rs}`.
- [ ] Testler: `resolve_inside`; ZipGuard; slug klasör adı (C# örnekleri); instance.json gidiş-dönüşte bilinmeyen alan korunur; gerçek instance.json biçiminde fixture okunur; PackOptions kaynak paketi birleştirme ve tuş kuralları (dört durum); içerik farkı (silinen, sürümü değişen, kullanıcınınki); izin listesi dışı adres reddedilir; manual yalnız curseforge.com.

### Task E: CLI ve uçtan uca
**Files:** `apps/vulu-cli/src/main.rs` (komutlar ayrı modüllere bölünür).
- [ ] `login` (rpassword), `logout`, `whoami`, `pack list|install|update`, `instances`, `legacy`, `launch --instance`.
- [ ] Kullanıcı `vulu-cli login` yapar; `pack install vulu-resmi`; `launch --instance vulu-resmi --smoke` skinli açılır; yeni süreçte şifresiz `whoami`.
- [ ] Notlar `docs/olcumler/f2.md`, son inceleme.
