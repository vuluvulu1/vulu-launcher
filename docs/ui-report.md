# Arayüz raporu (26 Aralık 2026)

Karşılaştırılanlar: eski launcher'ın **meşale** teması, Prism, Modrinth App, CurseForge App, GDLauncher ve genel kullanılabilirlik ilkeleri. Diğer launcher'lar denenmedi; bilgiler yazılı kaynaklardan. Kural: gerekmeyen hiçbir şey eklenmez.

## İyi olan, dokunulmayacak

- Paketin dünyası tam ekran, tek büyük Oyna düğmesi. Meşalenin en güçlü yanı da buydu.
- Paketler solda adlarıyla duruyor; meşaledeki küçük simge şeridinden daha okunur.
- Reklam yok. Modrinth ve CurseForge uygulamalarında ücretsiz kullanımda var.
- Sunucular, Topluluk ve Radyo tek tık uzakta, ama Oyna'nın önüne geçmiyor.

## Yanlış yaptıklarımız

| Sorun | Neden kötü | Durum |
| --- | --- | --- |
| İlk tıklama bazen boşa gidiyordu, ses barı hiç çalışmıyordu | Tıklamanın karşılığı görünmeyince insan bozuk sanıyor | Düzeldi |
| Kurulumun aşaması ve yüzdesi görünmüyordu | 10 saniyeyi aşan işte yüzde ve iptal gerekir | Düzeldi |
| Bir kurulum bütün içerik işlerini kilitliyordu | Beklemesi gerekmeyen iş bekletiliyordu | Düzeldi |
| Çevrimdışıyken Sunucular "topluluk görünmez" diyordu | İleti yanlış yerden söz ediyor | Düzeldi |
| Ayarlar tek düz listeydi; Discord açma/kapama, seçeneklerle aynı görünüyordu | Neyin seçenek, neyin anahtar olduğu anlaşılmıyor | Deneysel dalda |
| Başlayan açılış durdurulamıyordu | Yanlış pakete basan beklemek zorunda | Deneysel dalda |
| Boş sayfalar tek satır yazı (ör. "Bu sekmede içerik yok.") | Ne yapılacağını söylemiyor | Deneysel dalda |
| Paket ayarlarında RAM seçimi resmin üstünde, "Ayarlardaki" yazısı belirsiz | Zor okunuyor, anlamı tahmin ediliyor | Deneysel dalda |

## Meşalede olup bizde olmayan

| Özellik | Öneri |
| --- | --- |
| Açılırken "12 sn / genelde 40 sn" | Deneysel dalda |
| Oynama süresi (paket adının altında) | Deneysel dalda |
| Paket güncellemesinde nelerin değiştiği | Deneysel dalda |
| Paketleri sürükleyerek sıralama | Sonra; paket sayısı artarsa |
| Sağ tık menüsü | Sonra; işlemler zaten Paket ayarları'nda |
| Modrinth'ten kurma | Senin kararın; büyük iş |
| Ctrl+K arama, bildirim merkezi, ekran görüntüsü akışı, profil ve banner, arayüz boyutu | Ekleme: bloat |

## İyi ve kötü arayüz: kullandığımız ölçüler

- Her tıklamaya hemen karşılık ver. 10 saniyeyi aşan işte yüzde ve iptal göster; yalnız "Yükleniyor…" yazma.
- Hemen geçerli olan açık/kapalı ayar anahtar olur, Kaydet düğmesi olmaz. İlgili ayarlar başlık altında toplanır.
- Yanlış basan kolayca vazgeçebilsin.
- Ekranda tek ana düğme olsun. Aynı iş iki yerde durmasın.

## Sıradaki, önerdiğim sıra

Kalmadı.

## Deneysel dal nasıl çalışır

Dal: `deneysel-arayuz`. Her değişiklik tek kayıttır; `git revert <kayıt>` yalnız onu geri alır.

- `11aba17` ayarlar ekranı
- `80799a3` Durdur düğmesi
- `d651ce1` açılış süresi
- `c8c90cc` Oyna'nın altında çubuk, mod kurulumu sol altta
- `d347f32` paket ayarlarının üstü ve boş sayfalar
- `dcd1c15` güncellemede nelerin değiştiği
- `67f5c5c` oynama süresi

Dal: `deneysel-ozellikler`.

- `0079756` dünyayı Dünyalar sekmesinden doğrudan açma
- `293bb4a` paketi kopyalama
- `7ccb5b3` yeni pakete oyun ayarlarını taşıma
- `52f8a9e` launcher'dan arkadaş ekleme
- `4a9b21c` Windows bildirimi (Ayarlar'dan kapatılır)

Dal: `deneysel-paket-ayarlari` (önceki dalın üstünde; eski launcher'la karşılaştırmadan seçilenler).

- `7ef96fc` pakete simge, arka plan ve logo
- `b690fb7` paketin adını ve sürümlerini sonradan değiştirme
- `4da8704` pakete özel Java, Java argümanları, pencere boyutu, tam ekran
- `3e58a5e` bellek uyarısı
- `e56bc18` çökme kartından modu kapatma
- `2417030` içerikte arama, birden çok modu seçme
- `184e34c` paketleri sürükleyerek sıralama
- `4e75dea` oyun açılınca küçültme (Ayarlar'da, kapalı gelir)
- `8376985` depolama: kaplanan yer ve temizlik
- `615e861` sürükleme testi ve küçük yerleşim düzeltmeleri

## Kaynaklar

- [NN/g: Progress indicators](https://nngroup.com/articles/progress-indicators)
- [NN/g: Ten usability heuristics](https://www.nngroup.com/articles/ten-usability-heuristics/)
- [Microsoft: Guidelines for app settings](https://learn.microsoft.com/en-us/windows/apps/design/app-settings/guidelines-for-app-settings)
- [Microsoft: Toggle switches](https://learn.microsoft.com/en-us/windows/apps/develop/ui/controls/toggles)
- [Minecraft launcher karşılaştırması (2024)](https://mick235711.github.io/2024/11/26/minecraft-launcher-comparison)
- [Modrinth App ve Prism (2026)](https://space-node.net/blog/modrinth-app-vs-prism-launcher-2026): sunucu satan bir firmanın yazısı
