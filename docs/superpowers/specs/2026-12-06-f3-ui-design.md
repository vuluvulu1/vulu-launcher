# F3 — Arayüz MVP (tasarım), 2026-12-06

Kaynak: Rust yeniden yazım raporu (F3 satırı: açılış ekranı, giriş, paket listesi ve Oyna, ilerleme ve konsol, ayarlar,
duyurular, skin ve şifre, tek kopya, TR/EN), karar notları (`rust-kararlar.md`), F2 servisleri, kullanıcıyla konuşma
(2026-12-06).

## Amaç ve neden
Günlük kullanılabilir, küçük ve basit bir launcher penceresi. Kullanıcının sözleriyle: "çoğu şeyi pop up pencerelere
sıkıştıralım, ana ekranda bir sürü sekme geçişi olmasın, her şey olabildiğince basit ve kullanıcı dostu olsun, yapması
gerekeni yapsın." Eski launcher'da çok fazla seçenek ve menü vardı, yarısından fazlası hiç kullanılmadı.
**Özelliklerden ödün verilmez, yalnız sunuş sadeleşir** (CurseForge, kendi instance'ları ve içerik ekleme kalır; F5'te gelir).
Açılış ve geçiş efektleri "eğlence kısmı": abartılabilir, vulu'ya özgü olmalı.

**Bitti:** F2'nin CLI'da yaptığı her şey pencereden yapılır: giriş (sonraki açılışta şifresiz), vulu Packs paketi kurma ve
güncelleme, Oyna (skinli, ilerleme çubuğuyla), oyun çıktısı konsolda; ayarlar, hesap (skin, şifre, çıkış), duyuru; ikinci
kopya açılmaz; arayüz Türkçe ve İngilizce.

## Hedefler / hedef olmayanlar / anti-hedefler
- **Hedef:** tek ana ekran + aynı pencerede açılan katman pencereler (modal). Sabit, küçük pencere (~720×440).
- **Hedef olmayan (bu aşamada):** CurseForge arama/kurma, kendi instance'ı oluşturma, içerik ekleme, mod güncelleme/geri
  alma, eksik bağımlılık, çökme yardımcısı, yedek galerisi (F5); arkadaşlar, sunucular, radyo, Discord, elle indirilen
  dosyalar için İndirilenler izleme (F6); kurulum/güncelleme (F4). Bunların **düğmeleri yerinde durur**, "yakında" der.
- **Anti-hedef:** sekmeler, kenar menüsü, çok sayfalı ayarlar; seçenek yığını; serbest pencere boyutlandırma (kullanıcı
  kararı, 2026-11-20); açılışı uzatan efekt (ana pencere hazırsa açılış ekranı beklemez).

## Kullanıcı kararları (2026-12-06)
1. Açılır pencereler **aynı pencerenin içinde katman** (A).
2. Açılış: **ayrı açılış penceresi + ana pencere** (B). Açılış ve geçiş efektleri abartılabilir.
3. Çizici: GPU (femtovg) ve GPU'suz aynı animasyonlarla ölçülür; GPU'suz akıcıysa o, değilse GPU (uygulayıcı seçer, ölçüm
   notlara yazılır).
4. Sıra rapordaki gibi: CurseForge ve mod araçları F5'te aynı katmanların içine.

## Ekranlar
### Açılış penceresi
Çerçevesiz, küçük (~360×360), ekran ortasında (platform izin verirse). vulu logosu abartılı bir giriş animasyonu yapar
(ör. harfler sırayla düşüp zıplar, parıltı). Arkada çekirdek hazırlanır: ayarlar, keyring'den `resume()`, paket listesi.
Ana pencere hazır olunca açılış penceresi kendi çıkış animasyonunu (≤ 400 ms) oynatıp kapanır; ana pencere giriş
animasyonuyla açılır. `resume()` ağ yüzünden uzarsa açılış en fazla ~2 sn bekler (10.12.2026: imza açılışıyla en az 2,7, en fazla 3,4 sn; src/splash.rs), sonra ana pencere "bağlanıyor" durumunda açılır.

### Giriş (ana pencerede, tek kart)
Kullanıcı adı, şifre, Giriş. Altında "Hesabın yok mu? Kayıt ol" → siteye bağlantı (kayıt siteye taşındı). Hata metni
sunucudan gelen Türkçe mesaj. Başarıda kart ana ekrana animasyonla dönüşür.

### Ana ekran
```
┌──────────────────────────────────────────────┐
│ vulu                              🔔  ⚙  (ali) │
│                                              │
│      ‹   vulu resmi   ›          ⋯           │
│          26.3 · Fabric · rev 23  [Güncelleme]│
│                                              │
│          [        OYNA        ]              │
│                                              │
│  + Paket ekle                                │
└──────────────────────────────────────────────┘
```
- Seçili instance'ın adı büyük; ‹ › ya da ada tıklayınca açılan kısa listeyle değişir (kayma efekti). Seçim hatırlanır.
- Hiç instance yoksa ortada "Paket ekle" çağrısı.
- **Oyna:** basınca düğme ilerleme çubuğuna dönüşür ("Java hazırlanıyor", "Dosyalar denetleniyor %42", "Oyun açılıyor").
  Oyun açıkken "Oyunda" (basılamaz; tek oyun). Kapanınca eski hâline döner. Hata olursa düğme hata rengine döner, metin
  gösterilir, konsol bağlantısı çıkar.
- Paket güncellemesi varsa (sunucu revizyonu > kurulu) ad altında "Güncelleme" rozeti; Oyna'ya basınca kısa bir katman:
  "Güncelle ve oyna" / "Şimdilik oyna".
- Elle indirilecek dosya varsa (`pendingManual`) Oyna önce bir katman açar: her dosya için ad, "Tarayıcıda aç", hepsi
  için "Yerine koydum, denetle" (sha1 ile; F2 `manual_in_place`). Hepsi tamamsa oyun açılır.
- Çevrimdışı: ağ yok ama keyring'de hesap varsa üstte ince "Çevrimdışı" şeridi; paket ekleme/güncelleme kapalı.
  **Yalnız Minecraft sahipliği doğrulanmış hesap çevrimdışı oynar** (kullanıcı kararı 2026-12-06, C# kuralı:
  Minecraft'a sahip olmayan biri çevrimdışı oynayamasın). Her çevrimiçi açılışta `GET /users/me` okunur;
  `minecraft.uuid` varsa bu bilgi hesap adıyla `ui-state.json`'a yazılır, yoksa silinir. Ağ yokken bilgi varsa Oyna
  skinsiz çevrimdışı oturumla açar; yoksa düğme kapalı, altında "Çevrimdışı oynamak için Minecraft sahipliği doğrulanmış
  olmalı. İnternete bağlanınca tekrar dene." Hiç çevrimiçi açılış olmadıysa bilgi yoktur (kapalı).
- Sunucu oyun oturumunda `ownership-required` (403) dönerse oyun açılmaz; sunucunun "Ayarlar → Hesap" diyen metni yerine
  launcher kendi metnini gösterir: "Bu sunucuda oynamak için Minecraft hesabının vulu hesabına bağlı olması gerekiyor."
  (Rust launcher'da Microsoft bağlama yok; bağlama eski launcher'dan yapılmış hesaplar geçer.)

### Katmanlar (aynı pencerede; arka plan kararır, kart büyüyerek belirir; Esc ve dışa tıklama kapatır)
- **Paket ekle:** üç kart: vulu Packs (liste: ad, sürüm, yükleyici, içerik sayısı, kurulu/güncel durumu; Kur düğmesi,
  kurulumda ilerleme ve iptal), CurseForge (yakında), Kendi instance'ım (yakında).
- **Instance (⋯):** başlık + bölümler: İçerik (yakında), Yedekler (yakında), Paketi güncelle (varsa), Klasörü aç, RAM
  (bu instance için; boş = ayarlardaki), Sil (onaylı; instance klasörü silinir).
- **Ayarlar (⚙):** yalnız beş şey: RAM (4/8/12/16 GB), Java (otomatik / kendi Java yolu), oyun penceresi (boyut ya da tam
  ekran), dil (Türkçe/English), tepsi (kapatınca tepside kalsın; varsayılan kapalı). Sürüm numarası ve "Made with Slint"
  atfı (lisans gereği) burada.
- **Hesap (ad):** skin önizlemesi (PNG'den önden çizim), "Skin yükle" (dosya seç → 64×64/64×32 PNG, Klasik/İnce),
  "Varsayılana dön", "Şifreyi değiştir" (mevcut + yeni ×2), "Çıkış yap".
- **Duyuru (🔔):** sunucudaki tek duyuru (`GET /announcements`). Görülmemişse zil üstünde nokta; görülen kimlik saklanır.
- **Konsol:** oyun çıktısının son ~2000 satırı, "Kopyala", "Günlük klasörü". Oyun çökerse (sıfır dışı çıkış, pencere
  açılmadan kapanma) kendiliğinden açılır.

## Efektler
- Açılış penceresi: abartılı logo animasyonu (serbest; vulu'ya özgü). Ana pencere girişi: içerik aşağıdan kayıp belirir.
- Giriş → ana ekran: kart küçülüp başlığa dönüşür, ana ekran açılır.
- Instance değişimi: ad ve bilgiler yana kayar. Katmanlar: arka plan kararma + ölçek/opaklık. Oyna → ilerleme çubuğu
  biçim değiştirerek. Kurulum bitince küçük kutlama (ör. parçacık/konfeti).
- Hepsi Slint `animate`/durumlarıyla; çizicide akıcılık ölçülür. Hareket azaltma ayarı yok (seçenek eklenmez).

## Mimari
- **Yapı:** `apps/vulu` içinde `ui/*.slint` (yalnız gösterim) + `src/` (denetleyici). Arayüz iş parçacığı Slint olay
  döngüsü; tokio çalışma zamanı ayrı iş parçacıklarında. Arayüz → çekirdek: `tokio::sync::mpsc` komutları (Login, Play,
  InstallPack…). Çekirdek → arayüz: `slint::invoke_from_event_loop` ile durum güncellemesi. İş mantığı F2 crate'lerinde;
  `vulu-cli`'deki `launch_instance` / `pack_install` akışları ortak bir modüle (ör. `vulu-core` ya da yeni
  `apps/vulu/src/core`) taşınır ki CLI ve pencere aynı kodu kullansın.
- **Görünüm/çekirdek ayrımı:** "sonradan düzenleriz" — görünüm değişiklikleri yalnız `.slint` dosyalarına dokunmalı.
  Tasarım değişkenleri (`theme.slint`) tek yerde.
- **Veri kökü:** F3'te de test kökü (`~/.local/share/vulu-rs-dev`); gerçek klasör F4'te.
- **Ayarlar:** `settings.json` (C# alan adlarıyla: `defaultRamGb`, `javaMode`, `customJavaPath`, `gameWidth`,
  `gameHeight`, `fullscreen`, `language`, `closeToTray`); bilinmeyen alanlar korunur (F2 `Settings` genişletilir, yazma
  eklenir). Arayüz durumu (seçili instance, görülen duyuru) ayrı `ui-state.json`.
- **Dil:** Slint `@tr()` + gömülü çeviriler (kaynak dil Türkçe, `en` çevirisi). Dil değişince yeniden başlatmadan geçer.
  Çekirdekten gelen hata metinleri de anahtar üzerinden çevrilir; sunucunun Türkçe mesajları olduğu gibi gösterilir.
- **Tek kopya:** veri kökünde kilit dosyası + yerel soket (Unix soketi / Windows adlandırılmış boru). İkinci kopya
  çalışana "göster" der ve çıkar; çalışan pencereyi öne getirmeyi dener (Wayland izin vermezse dikkat ister).
- **Tepsi:** seçenek açıksa pencere kapatılınca tepside kalır (Linux StatusNotifierItem, Windows bildirim alanı). Varsayılan
  kapalı. Seçenek kapalıyken kapatmak uygulamayı kapatır (oyun açıksa oyun sürer).
- **API değişikliği:** `POST /users/me/password` şifre değişince `tokenVersion`'ı artırıyor → launcher'ın yenileme token'ı
  da geçersiz olur. Gövdede `refresh: true` gelirse cevaba yeni `refreshToken` eklenir (eski launcher etkilenmez);
  launcher yenisini keyring'e yazar. vulu-api'ye yazılır ve deploy edilir.
- **Skin önizlemesi:** PNG'den baş, gövde, kollar, bacakların ön yüzü (ve şapka katmanı) küçük bir resimde birleştirilir,
  en yakın komşu ile büyütülür; Slint `Image`. Klasik/İnce kol genişliği.

## Ölçüm (F0 yöntemiyle, notlara)
- Açılış: süreç başı → açılış penceresinin ilk karesi; → ana pencerenin ilk karesi.
- Bellek: ana ekran açık, 5 dk boşta (Pss/RSS), iki çizici.
- Akıcılık: katman açma/kapama, instance kayması, ilerleme çubuğu sırasında kare süreleri (iki çizici).
- Boyut: Linux ve Windows release ikilisi.

## Yaklaşımlar
- **Katman pencereler:** (a) aynı pencerede katman (seçilen: efektler mümkün, Wayland konum sorunu yok); (b) ayrı işletim
  sistemi pencereleri (Wayland konum vermiyor, animasyon yok) — elendi.
- **Açılış:** (a) tek pencere, logo başlığa dönüşür; (b) ayrı açılış penceresi + ana pencere (seçilen, kullanıcı tercihi;
  Wayland'de iki pencerenin aynı yerde açılmaması kabul).
- **Gezinme:** (a) tek ana ekran + katmanlar (seçilen); (b) kenar menülü sayfalar — kullanıcının anti-hedefi.
- **Sıra:** (a) F3 iskelet + günlük kullanım, CurseForge F5 (seçilen); (b) CurseForge F3'e — F3 iki katına uzar.

## Uygulayıcıya bırakılanlar
- Efektlerin ayrıntısı (süreler, eğriler, logo animasyonunun kendisi) — "abartılabilir, vulu'ya özgü".
- Renkler ve yazı tipleri: mevcut `theme.slint` (Kütüphane'nin sade hali) başlangıç; cila sonra.
- Çizici seçimi (ölçüme göre).
- Tepsi kütüphanesi (Linux'ta saf Rust StatusNotifierItem tercih edilir; GTK bağımlılığı istenmez).
- Pencere tam ölçüsü (~720×440 civarı).

## Okuyucu kontrolünden sonra verilen kararlar (benim kararım)
- **Windows:** F3'te Windows tarafı (adlandırılmış boru, bildirim alanı, öne getirme) çapraz derlenir, çalıştırılmadan
  yazılır ve notlarda "Windows'ta denenmedi" diye işaretlenir. Windows'ta gerçek deneme F4 yayınından önce şart.
- **Oynama süresi / durum bildirimi:** F3'te gönderilmez. `PUT /users/me/playtime` toplamları değiştiriyor; dev
  kökündeki yerel toplamla göndermek C# launcher'ın biriktirdiğini silerdi. Gerçek veri köküne geçilen F4'te (sunucu
  toplamıyla birleştirerek) eklenir; durum (kim oynuyor) F6.
