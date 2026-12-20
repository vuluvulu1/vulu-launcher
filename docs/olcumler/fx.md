# Paket geçişi efekti — ölçümler (2026-12-21)

Makine: Windows 11, GTX 1050 (DX12). Pencere 880×540 mantıksal (%132 ölçek, ~1162×713 fiziksel).
Bellek: Görev Yöneticisi/`tasklist` "Bellek kullanımı" (çalışma kümesi). Geliştirme (debug) derlemesi, `VULU_DEV_SCREEN=2`,
test paketleriyle (`VULU_DATA_ROOT`). Release'te ana ekran giriş istediği için ölçümler debug'da yapıldı; mutlak değerler
release'te daha düşük, farklar aynı ölçekte beklenir.

| Durum | Bellek |
|---|---|
| Boşta, efekt hiç oynamadı | 57 MB |
| Ekran kartı hazır (ısınma sonrası) | 153 MB |
| Efektten 30 sn sonra (cihaz bırakıldı) | 79 MB |

- Efektten sonra boşta değere tam dönülmüyor: ~22 MB kalıyor. Tasarım belgesinde öngörüldüğü gibi Windows, DX12/sürücü
  DLL'lerini süreç kapanana kadar bellekte tutuyor. Kabul kararı kullanıcıda (tasarım §9). Kabul edilmezse sonraki adım
  efekti kısa ömürlü ayrı bir süreçte çalıştırmak.
- Isınma: release 2,14 sn (koridor shader'ının DX12 derlemesi ~1,45 sn), debug ~5,5–6 sn. Arka planda yapılır; tıklama
  anında hazır değilse o geçiş sade oynar, sonraki vulu paketi geçişi koridordur.
- Ekran kartı çizim süresi (1920×1080'de ölçülen, t≈2,0): release 18–23 ms. Ölçek pencere boyutuna göre seçilir; 880×540
  pencerede tam çözünürlük.
- Efekt penceresi `start()`'tan 27 ms sonra açıldı, ~75 fps çizdi, 3,9 sn'de kendiliğinden kapandı (Görev 6 ölçümü).
- İkili boyutu: ölçülmedi (release derlemesi bu oturumda tamamlanmadı); Görev 5'te bağlanmadan önce 24,6 MB'tı.

## Elle denenenler

- vulu paketine ilk tıklama (ekran kartı hazır değil) → sade geçiş + arka planda ısınma. ✓
- Isınmadan sonra vulu paketine tıklama → koridor oynadı (ekran görüntüleriyle doğrulandı). ✓
- Normal pakete geçiş → sade. ✓  Aynı pakete yeniden tıklama → efekt yok. ✓
- Denenmedi: tıklama/tuşla atlama, efekt sırasında sürükleme/küçültme/Alt-Tab, %150 ölçek, "animasyonları göster"
  kapalı, ayarı "Sade"ye alma, Linux.
- Bir kez, tam ekran denetim izni penceresi açılırken launcher 0xC000007A (122) koduyla kapandı; aynı adımlar tekrarlanınca
  yeniden üretilemedi. Açık soru olarak kayıtlı.
