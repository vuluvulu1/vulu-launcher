# F5a — Dünya yedekleri (kısa tasarım)

Onay: kullanıcı 2026-12-11 "olduğu gibi onayladı" (karar listesi dahil). F5 dört parçaya bölündü: F5a yedekler →
F5b CurseForge → F5c kendi instance'ın → F5d bakım. İş akışı: parça sonunda tek inceleme.

## Neden

Rust launcher paketleri bugün dünyaları yedeklemeden güncelliyor; C#'ta güncellemeden önce otomatik yedek vardı
(F2 notu: "F4 yayınından önce şart"). Ayrıca instance ekranında "Yedekler: yakında" duruyor.

## Hedefler

1. **Paket güncellemesinden önce otomatik yedek:** instance'taki her dünya (`saves/<dünya>`) zip'lenir; her dünyanın
   yalnız son **5** otomatik yedeği kalır. Yedek başarısızsa güncelleme yapılmaz, neden gösterilir.
2. **Yedek galerisi:** instance katmanındaki "Yedekler" satırı galeriyi açar: dünyalar (ad, boyut) ve her dünyanın
   yedekleri (tarih, tür: elle / otomatik / geri yükleme öncesi, boyut). Düğmeler: Yedekle, Geri yükle, Sil, Klasörü aç.
3. **Güvenli geri yükleme:** önce dünyanın şimdiki hâli "geri-yukleme-oncesi" olarak yedeklenir; yedek ayrı bir klasöre
   açılır, `level.dat` yoksa reddedilir, ancak sonra eski dünyanın yerine konur. Klasör dışına çıkan zip yolları atlanır.
4. **Oyun açıkken** o instance için yedekleme ve geri yükleme kapalıdır (yazılan dünyadan bozuk zip çıkabilir).

## Kapsam dışı

Instance kopyalama ve Modrinth (mrpack) dışa aktarma (C#'ta aynı dosyada; Modrinth kapsamdan çıktı).

## Kararlar (C# ile aynı, devralma uyumu için)

- Konum: veri kökü altında `backups/<instance klasörü>/<dünya>/`. Ad: `<dünya>-<tür>-<yyyyMMdd-HHmmss>[-n].zip`,
  tür `elle` | `otomatik` | `geri-yukleme-oncesi`. Böylece C# verisi devralınınca (F8) eski yedekler galeride görünür
  (`backups/` devralma dışlama listesinde değil, taşınır).
- Zip `.part` olarak yazılır, bitince yeniden adlandırılır; `session.lock` atlanır; hızlı sıkıştırma.
- Dünya adı ve yedek adı güvenli ad denetiminden geçer (yol ayırıcı, `..`, Windows'ta geçersiz karakter yok).
- Uzun yedekleme ve geri yükleme ilerleme çubuklu bir iş olarak çalışır, iptal edilebilir (iptalde `.part` silinir,
  dünya değişmez).
- Arayüz: 720×440 pencere; galeri ayrı bir katman (instance katmanından açılır), loş palet, F3 bileşenleri; bütün metinler
  `@tr` + `vulu.po`.

## Kurucuya kalanlar

Galeri yerleşiminin ayrıntısı, zip kütüphanesi kullanımı (workspace'teki `zip` 9), iş/ilerleme bağlantısı mevcut
controller deseniyle.
