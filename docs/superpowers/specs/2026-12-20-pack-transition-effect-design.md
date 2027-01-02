# Paket geçişi efekti: "vulu exclusive" malikâne koridoru (tasarım)

Onay: bekleniyor. Yol (geçici efekt penceresi) ve bellek ölçütü (ölç, sonra karar ver) kullanıcı tarafından 2026-12-20 seçildi. Görsel kaynak: `.superpowers/brainstorm/paket-gecisi-v3.html`, efekt **J · Malikâne koridoru**
(`fs-J` shader'ı, zaman çizelgesi, renkler). Bu sayfa taslaktır, depoya girmez; davranışın ve görünümün tek referansıdır.

## Amaç ve neden

Launcher C#/Avalonia'dan Rust/Slint'e taşındı; arayüz bilerek sade. Kullanıcının isteği: arayüzün kendisi minimalist
kalsın, ama geçiş ve efekt anlarında "aşırı görsel" olsun. Bunun ilk ve en önemli anı **bir vulu paketine geçiş**:
vulu sunucusundan gelen paylaşımlı bir pakete (bugünkü kodda `InstanceView::shared_pack == true`) geçildiğinde, bütün
launcher penceresini kaplayan, 3,9 saniyelik bir "vulu exclusive" sahnesi oynar. Diğer paketlerde kısa ve sade bir geçiş
olur. Efektler temaya bağlıdır: bugünkü tema "vulu" (sıcak, eskimiş, kraliyet havası); ileride eklenecek temalar (ör. neon)
kendi efektini getirir.

## Hedefler

- Seçimle bir vulu paketine geçince J koridor efekti oynar; taslaktaki görünüm ve zamanlama korunur.
- vulu olmayan paketlerde 0,3 sn sade geçiş (Slint içinde, ekran kartı gerekmez).
- **Boşta bellek düşük kalır:** launcher işlemci (yazılım) çizicisinde kalır. Ekran kartı yalnız efekt sırasında (ve önceden
  ısıtmada) kullanılır; efektten sonra kalan miktar ölçülür (bölüm 9).
- Efekt her an tıklama ya da tuşla atlanabilir; arayüzü bekletmez.
- Ekran kartı yoksa ya da hata verirse launcher çökmez; sade geçiş oynar.

## Hedef dışı

- Neon ya da başka temaların efektleri (yapı buna hazır olacak, efektin kendisi yok).
- Ses.
- Başka ekranların (topluluk, ayarlar, kurulum) geçişleri.
- Launcher'ın genel olarak ekran kartı çizicisine geçmesi.

## Kaçınılacaklar (çalışsa bile başarısızlık sayılır)

- Boşta bellek ya da işlemci kullanımının kalıcı olarak artması.
- Tıklamadan sonra efekt başlamadan önce fark edilir bir donma (hedef: tıklamadan efektin ilk karesine 150 ms'den az).
- Efektin her seçimde tekrar tekrar oynayıp sinir bozması.
- Pencereden taşan, yanlış hizalanan ya da arkasında boş/siyah kare bırakan bir efekt penceresi.

## Kısıtlar

- Slint 1.19 (winit arka ucu, varsayılan yazılım çizici; `gpu` özelliği isteğe bağlı femtovg). Rust 2024.
- `winit 0.30.13` Slint üzerinden zaten derleniyor; `wgpu` ise yalnız `Cargo.lock`'ta (i-slint-core'un isteğe bağlı
  bağımlılığı), uygulamada derlenmiyor. Yeni bağımlılık olarak `wgpu 30` (kilitteki sürüm) eklenir. Arka uçlar kırpılır:
  Windows yalnız DX12, Linux Vulkan + GL. Eklenen ikili boyutu ölçülüp `docs/measurements/fx.md`'ye yazılır. winit türleri
  Slint'in `slint::winit_030` yeniden dışa aktarımından alınır ki iki ayrı winit derlenmesin.
- Slint'in winit erişimi (`CustomApplicationHandler`, `WinitWindowAccessor`, `invoke_from_active_event_loop`) yalnız
  `unstable-winit-030` özelliğiyle açılır. Bu da kararsız bir API, ama `unstable-wgpu-30`'dan çok daha dar.
- Birincil platform Windows. Linux'ta X11 desteklenir; Wayland'de bir pencereyi başka bir pencerenin üstüne konumlamak
  mümkün olmadığı için Wayland'de her zaman sade geçiş oynar.
- Çeviri: yeni arayüz metinleri `@tr(...)` ile, `apps/vulu/lang/en/LC_MESSAGES/vulu.po`'ya eklenir; var olan anahtarlar
  değişmez.

## Yaklaşımlar

1. **Geçici efekt penceresi (seçilen).** Launcher yazılım çizicisinde kalır. vulu paketine geçişte launcher'ın eski ve yeni
   görüntüsü `Window::take_snapshot()` ile alınır, launcher'ın tam üstünde kenarsız ayrı bir pencere açılır, efekt orada
   kendi wgpu cihazıyla çizilir; bitince pencere kapanır, bir süre sonra cihaz bırakılır. Artısı: boşta bellek düşük kalır,
   Slint'in kararsız wgpu özelliğine bağlanılmaz (yalnız daha dar `unstable-winit-030` gerekir). Eksisi: ek pencere yönetimi; ilk kullanımda cihaz hazırlama gecikmesi
   (önceden ısıtmayla gizlenir); pencere sürüklenirse hizalama (efekt biter).
2. **Bütün launcher ekran kartında.** Slint `femtovg-wgpu` çizicisi + `unstable-wgpu-30`; efekt rendering notifier ile
   bir dokuya çizilip arayüzde `Image` olarak gösterilir. Artısı: tek pencere, daha sade kurulum. Eksisi: boşta bellek sürekli
   ~100 MB artar (F3 ölçümü: 27 → ~119 MB, Linux), Slint'in kararsız API'sine bağlanılır; F3'te alınan "varsayılan yazılım
   çizici" kararını geri alır.
3. **Efekti işlemcide hesaplamak** (Rust'ta kare kare, yarım çözünürlük). Elendi: koridor sahnesi işlemcide saniyede birkaç
   kareyi geçmez.

Kullanıcı 2026-12-20'de 1'i seçti.

## Tasarım

### 1. Ne zaman oynar

Karar tek bir saf fonksiyonda (test edilebilir), girdi: önceki ve yeni seçili paket, ayarlar, sistem durumu.

- Yeni paket `shared_pack` ve önceki seçimden farklı → **koridor**; değilse → **sade**.
- Aynı vulu paketine son 10 dakika içinde zaten koridor oynadıysa → sade. *(Kurucunun kararı: tekrar tekrar sinir
  bozmasın diye. Süre sabit, ayar değil.)*
- Ayarlarda "Paket geçiş efekti" kapalıysa → sade. Yeni ayar `Settings::pack_fx: Option<bool>`, yoksa açık sayılır;
  Ayarlar penceresine tek bir onay kutusu eklenir. *(Kurucunun kararı.)*
- Windows'ta "Windows'ta animasyonları göster" kapalıysa (`SPI_GETCLIENTAREAANIMATION`) → sade.
- Wayland, ekran kartı yok, cihaz oluşturulamadı ya da önceki denemede hata alındı → sade (o oturum boyunca bir daha
  denenmez).
- Pencere küçültülmüşse ya da görünür değilse → hiçbir şey oynamaz, yalnız seçim değişir.
- İlk açılıştaki otomatik seçim ve paket listesi yenilenirken oluşan seçim değişiklikleri efekt tetiklemez; yalnız
  kullanıcının tıklamasıyla gelen seçim (`on_select`).

### 2. Akış (koridor)

1. `on_select` geldiğinde, durum değiştirilmeden **önce** ana pencerenin görüntüsü alınır (eski kare).
2. Seçim uygulanır ve arayüz yeni pakete göre yazılır (`render`). Yeni kare hemen değil, arayüzdeki kısa animasyonlar
   (ör. paket kartının arka plan geçişi) bittikten sonra, ~250 ms sonra alınır; efekt yeni kareye ancak ~2,9. saniyede
   ihtiyaç duyar. Görüntüler fiziksel piksel boyutundadır (ölçek katsayısı dahil). Koridor oynarken sade geçiş (bölüm 7)
   oynamaz.
3. Efekt penceresi istenir: launcher'ın iç alanıyla aynı konum ve boyutta, kenarsız, görev çubuğunda görünmeyen, ana pencerenin
   sahipliğinde (ana pencere öne gelince onunla gelir). İlk kare çizilene kadar gizli kalır; böylece boş/siyah kare görünmez.
4. Efekt 3,9 sn oynar. Altta launcher zaten yeni paketi gösterir; efekt bitince pencere kapanır ve aradaki fark görünmez
   (son kare yeni görüntünün kendisidir).
5. Efekt penceresi açılınca klavye odağını alır. İçindeki herhangi bir tıklama ya da tuş → efekt hemen biter, pencere
   kapanır, odak ana pencereye döner. Efekt sırasında seçim değiştirilemez (tıklama ve tuşlar efekt penceresine gider).
6. Ana pencere taşınır, boyutlanır ya da küçültülürse, ya da odak ne efekt penceresinde ne ana pencerede kalacak şekilde
   başka bir uygulamaya geçerse → efekt hemen biter. *(5 ve 6 kurucunun kararı.)*

### 3. Pencere ve olay döngüsü

- Slint'in winit arka ucu `with_custom_application_handler(...)` ile kurulur; bizim işleyicimiz `ActiveEventLoop`'a erişir
  ve efekt penceresini oradan açar, olaylarını (tıklama, tuş, yeniden çizim) kendisi işler, Slint'e iletmez.
- Pencere `slint::winit_030::invoke_from_active_event_loop` ile doğrudan `ActiveEventLoop` alınarak açılır; ara kuyruk
  gerekmez.
- Kare zamanlaması: efekt penceresi kendi `request_redraw` döngüsüyle ekran yenileme hızında çizer (`PresentMode::Fifo`).
- Ana pencerenin konumu/boyutu Slint'in winit penceresine erişimle (`WinitWindowAccessor`) alınır.

### 4. Ekran kartı

- `wgpu 30`, varsayılan arka uçlar (Windows: DX12, yoksa Vulkan; Linux: Vulkan, yoksa GL). Güç tercihi: düşük güç.
- Cihaz ilk ihtiyaçta oluşturulur. **Önceden ısıtma:** fare bir vulu paketinin kartının üstüne geldiğinde (Slint tarafında
  bir `hover` geri çağrısı) cihaz, shader'lar ve sabit dokular arka planda hazırlanır; böylece tıklamada yalnız iki görüntü
  yüklenir. Son efektten 30 sn sonra cihaz ve her şey bırakılır. *(Kurucunun kararı.)*
- Shader: taslaktaki GLSL (`fs-J` + ortak yardımcılar) WGSL'e elle taşınır, `apps/vulu/src/fx/koridor.wgsl`.
  Girdiler: çözünürlük, zaman, eski kare, yeni kare, yazı maskesi, yazının kabartma dokusu.
- Taslaktaki pahalı kısım (yazı kabartması için her pikselde çok sayıda maske örneği) önceden hesaplanır: yazı maskesinden
  bir kez bulanık yükseklik ve normal dokusu üretilir (işlemcide, ısıtma sırasında).
- **Uyarlanır çözünürlük:** kare aralığı ekran yenilemesine bağlı olduğu için ölçüt, ekran kartının çizim süresidir (zaman
  damgası sorguları; desteklenmiyorsa uyarlama yapılmaz). Isıtma sırasında koridorun en pahalı anı (yazı ve meşaleler,
  t ≈ 2,0) birkaç kez çizdirilip ölçülür: 10 ms'yi aşarsa %75, 18 ms'yi aşarsa %50 çözünürlükte çizilip pencereye
  büyütülür. *(Kurucunun kararı; eşikler ölçümden sonra ayarlanabilir.)*

### 5. "vulu exclusive" yazısı

- Yazı maskesi depoda hazır bir görsel olarak durur: `apps/vulu/assets/fx/vulu-exclusive.png` (yalnız alfa, 1760×1080),
  `include_bytes!` ile gömülü. "vulu" uygulamanın logo yazı tipiyle, "exclusive" el yazısı bir yazı tipiyle, taslaktaki
  yerleşimle (iki satır, ortada) üretilir. Yazı tipi dosyası depoya girmez, yalnız çıktısı.
- Shader maskeyi pencerenin yüksekliğine göre, en-boy oranını koruyarak ortalar; geniş pencerede yazı gerilmez, koridorun
  kendisi en-boy oranından bağımsız çizilir. "vulu" ve "exclusive" maskenin kendi koordinatlarında y = 0,505 sınırıyla
  ayrılır. *(Kurucunun kararı.)*

### 6. Zaman çizelgesi (taslakla aynı)

| Zaman (sn) | Olay |
|---|---|
| 0–0,7 | Eski pencere çift kapı gibi ortadan ayrılıp kameraya doğru açılır, arkada karanlık koridor |
| 0,75 → | Meşaleler yakından uzağa sırayla tutuşur (parlama + kıvılcım), koridor aydınlanır; kamera hızlanır |
| 1,0–3,5 | Gül yaprakları kameraya doğru savrulur, ışıkta toz |
| 1,2–1,62 | "vulu" derinlikten hızlanarak gelir |
| 1,62 | Çarpma: ekran parlaması, güçlü sarsıntı, renk kayması, şok dalgası, bütün meşaleler alev alır, altın kıvılcım yağmuru |
| 1,92 | "exclusive" sağdan altın kesikle girer, hafif sarsıntı |
| 2,35–2,95 | Koridor sonundaki kapı aralanır, ışık hüzmeleri |
| 2,62–2,95 | Yazının içinden geçilir |
| 2,95–3,35 | Kapı açılır, ışık patlar |
| ~3,4 | Kapıdan geçilir; ekran yeni pencerenin kendisi |
| 3,9 | Efekt penceresi kapanır |

### 7. Sade geçiş

`home.slint` içinde paket sahnesi (sağ taraf) seçim değiştiğinde 300 ms'de opaklık 0→1 ve 8 px aşağıdan yukarı kayma ile
gelir (ease-out). Ekran kartı gerekmez. Koridorun yerine geçen her durumda bu oynar.

### 8. Tema bağlantısı

Efekt seçimi temaya bağlı bir eşleme üzerinden yapılır: `vulu` teması → koridor. Yeni tema eklenince kendi shader'ını ve
zaman çizelgesini bu eşlemeye ekler. Bugün yalnız bir tema var; eşleme şimdilik tek satırlık.

### 9. Ölçüm (birleştirmeden önce, bu Windows PC'de)

`docs/measurements/fx.md`'ye yazılır:
- Efekt sırasında kare süresi (ortalama, en kötü %5), 880×540 ve tam ekranlı pencerede.
- Efekt sırasında işlemci kullanımı.
- Bellek: boşta, efekt sırasında, efektten 30 sn sonra (cihaz bırakıldıktan sonra). Windows'ta sürücü dosyaları cihaz
  bırakılsa da süreç kapanana kadar bellekte kalabilir; bu yüzden sabit bir eşik yok. Ölçüm kullanıcıya gösterilir,
  kabul edilebilirliğine kullanıcı karar verir (2026-12-20). Kabul edilmezse sonraki adım efekti kısa ömürlü ayrı bir
  süreçte çalıştırmaktır (bu tasarımın kapsamı dışında).
- Yalnız üstüne gelinip tıklanmayan durumda (önceden ısıtma) bellek: ısıtılan cihaz, fare vulu paketinden ayrıldıktan
  30 sn sonra kullanılmadıysa bırakılır.
- Tıklamadan ilk kareye süre; önceden ısıtmalı ve ısıtmasız.

### 10. Testler

- Karar fonksiyonu (bölüm 1'in her kuralı) için birim testleri.
- WGSL shader'ı ekran kartı gerektirmeden doğrulama testinden geçer (`naga`, kilitteki sürüm, yalnız geliştirme
  bağımlılığı).
- Elle: Windows'ta vulu paketine geçiş, atlama, hızlı ardışık tıklama, pencere taşıma, küçültme, ayarı kapatma,
  "animasyonları göster" kapalı; Linux X11'de bir kez.

## Kurucuya kalanlar

- WGSL'e taşıma ayrıntıları ve taslaktaki sabitlerin aynen korunması.
- Slint/winit API'lerinin tam adları ve pencere sahipliği bayraklarının platforma göre ayarı.
- Görüntü alma ve doku yüklemenin hangi iş parçacığında yapılacağı (hedef: tıklamadan ilk kareye < 150 ms).
- Yazı maskesi görselinin üretilmesi (taslaktaki tuval çizimi temel alınabilir).
