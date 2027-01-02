# F1 — Oyun başlatma motoru (tasarım), 2026-12-06

Kaynak: Rust yeniden yazım raporu bölüm 3 (oyun başlatma) ve 6 (F1 satırı); F0 ölçümleri `docs/measurements/f0.md`.

## Amaç
CmlLib.Core 4.0.6 + CmlLib.Core.Installer.Forge 2.0.0'ın yaptığını Rust'ta açıkça yazmak: sürüm bilgisi, kurallar, kütüphaneler,
kaynaklar, natives, argümanlar, mod yükleyiciler ve Java. Arayüzsüz (`vulu-launch`), CLI'dan sürülür (`vulu-cli`).
**Bitti:** test matrisindeki bütün sürümler CLI'dan açılıyor; komut satırları CmlLib'inkiyle eşdeğer.

## Kullanıcı kararları (2026-12-06)
- Yalnız modern MC (1.13+); eski sürüm yolları için yer bırakılır, uygulanmaz.
- F1 dört adım: **F1a vanilla → F1b Fabric/Quilt → F1c modern Forge/NeoForge → F1d Java.** Durmadan ilerlenir, her adım sonunda kısa
  özet; ciddi karar çıkarsa durulur.
- Java: en hafif dağıtım isteniyor; uyumluluk için gerekirse Mojang. → **Varsayılan Mojang java-runtime** (sürüm JSON'undaki
  `javaVersion.component` ile bire bir, dosya başına sha1). F1d'de Adoptium JRE ile indirme/disk boyutu ölçülür; Mojang belirgin
  ağırsa kullanıcıya sorulur.
- Duman testleri gerçek oyun penceresi açıp kapatabilir.

## Yaklaşımlar
1. **Sıfırdan, CmlLib'in davranışını altın komut satırlarıyla sabitleyerek** (seçilen; rapor kararı). Her sürüm için CmlLib'in ürettiği
   argv bir C# yardımcı araçla üretilir, Rust çıktısı normalize edilip karşılaştırılır.
2. Mevcut bir Rust crate'i (ör. topluluk launcher kütüphaneleri) üstüne kurmak: Forge processor desteği ve vulu'ya özgü yerleşim
   (`minecraft_core/`, `instances/`) uymuyor, bakım belirsiz.
3. CmlLib'i süreç olarak çağırmak (.NET'i taşımak): tek dosya ve boyut hedefini bozar.

## Mimari kararları
- `vulu-launch` modülleri: `manifest` (sürüm listesi, önbellek), `version` (serde modeli + `inheritsFrom` birleştirme), `rules`,
  `library` (artifact/Maven yolu, natives sınıflayıcı, yinelenen ayıklama), `assets`, `natives`, `args` (şablon + sıra), `install`
  (plan → indirme → çıkarma), `launch` (komut kurma, süreç), `loader/{fabric,quilt,forge,neoforge}` (F1b–c), `java` (F1d).
- Ağ: `vulu-net` içinde şimdilik yalın `reqwest` (rustls) istemcisi + eşzamanlı, sha1 doğrulayan, `.part` → yeniden adlandıran
  indirme kuyruğu. DoH/sabit IP/Worker yedeği F2'de aynı istemciye eklenir.
- Plan ile uygulama ayrı: `install::plan(&Version, &Env) -> InstallPlan` (indirilecek/çıkarılacak dosyalar) saf fonksiyondur, testlenir;
  `install::apply(plan)` ağa ve diske dokunur.
- Yerleşim C# ile aynı: `<kök>/minecraft_core/{versions,libraries,assets}`, oyun klasörü ayrı. Natives klasörleri CmlLib 4 gibi
  `versions/<id>/natives/{java,jna,lwjgl,netty}`.
- Argüman sırası CmlLib gibi: (skin ajanı — F2) → sürüm JSON'unun JVM argümanları → ek JVM argümanları (CmlLib varsayılan G1 seti,
  `-Dlog4j2.formatMsgNoLookups=true`, `-Duser.language=en -Duser.country=US`, OSHI kapatma, `-Xmx`) → log4j yapılandırması →
  ana sınıf → oyun argümanları → quick play.
- Quick play desteği sürüm adına göre değil, sürüm JSON'unda `quickPlay*` argümanı var mı diye karar verilir (26.x hatasının dersi).
- Eski sürüm yerleri: `minecraftArguments`, eski natives (`natives` haritası + `extract`), `virtual`/`map_to_resources` kaynak
  dizinleri modelde okunur ama `Error::LegacyUnsupported` döner.
- Hatalar `thiserror`; CLI `anyhow`.

## Doğrulama
- Birim testleri: kurallar, Maven yolu, kalıtım birleştirme, yinelenen kütüphane, argüman şablonu, çevrimdışı UUID, natives seçimi.
- **Altın komut satırları:** `tools/cmllib-golden` (C# konsol, CmlLib 4.0.6 / Installer.Forge 2.0.0, yalnız geliştirme aracı) aynı
  kök klasörde aynı sürümü kurup argv'yi yazar. Rust testi argv'yi normalize eder (kök → `<ROOT>`, token/UUID yer tutucu) ve karşılaştırır;
  bilinçli farklar (ör. `minecraft.launcher.brand`) testte açıkça listelenir.
- Matris: 1.21.4 vanilla, 26.3 vanilla, 26.3 Fabric (vulu resmi), 1.21.1 NeoForge, 1.20.1 Forge, 1.20.1 NeoForge (eski kol),
  1.16.5 vanilla (Java 8 gerektirdiği için F1d'de).
- Duman testi (`VULU_ONLINE_TESTS=1`): sürüm açılır, "Backend library: LWJGL" (ya da eşdeğeri) görülünce süreç kapatılır.
- Test oyun dosyaları gerçek launcher verisinden ayrı: `~/.local/share/vulu-rs-dev`.

## Kapsam dışı
vulu oturumu/authlib (F2; F1'de çevrimdışı oturum), paket kurma (F2), arayüz (F3), eski sürümler (sonra).
