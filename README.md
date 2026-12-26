<div align="center">

<img src="crates/vulu-update/assets/vulu.png" width="104" height="104" alt="vulu logosu" />

# vulu Launcher

Minecraft'ı kurmayı, modlamayı ve oynamayı tek bir uygulamada toplayan launcher.<br>
Tek dosya, yönetici izni istemez. Rust ile yazıldı.

<a href="https://github.com/vuluvulu1/vulu-launcher/releases/latest"><img src="https://img.shields.io/github/v/release/vuluvulu1/vulu-launcher?label=s%C3%BCr%C3%BCm&color=e89a3c&labelColor=17140f" alt="Sürüm"></a>
<a href="https://vuluvulu.com.tr/launcher"><img src="https://img.shields.io/badge/dynamic/json?url=https%3A%2F%2Fvuluvulu.com.tr%2Fapi%2Fstats&query=%24.downloads.total&label=indirme&color=b8742a&labelColor=17140f" alt="İndirme"></a>
<a href="LICENSE"><img src="https://img.shields.io/badge/lisans-AGPL--3.0-8a5a2b?labelColor=17140f" alt="Lisans: AGPL-3.0"></a>
<img src="https://img.shields.io/badge/Windows%20%C2%B7%20Linux-x86__64-5f4326?labelColor=17140f" alt="Windows ve Linux, x86_64">

**[Windows için indir](https://vuluvulu.com.tr/api/download/windows)** · **[Linux'a kur](#kurulum)** · [vuluvulu.com.tr](https://vuluvulu.com.tr/launcher)

<br>

<img src="docs/gorseller/ana-ekran.jpg" alt="Ana ekran: solda paketler, ortada seçili paketin manzarası ve Oyna düğmesi, altta radyo" width="92%" />

</div>

<br>

> **English:** vulu Launcher is a free, open-source Minecraft: Java Edition launcher for Windows and Linux. It installs and
> updates modpacks (vulu Packs, CurseForge), sets up Fabric, Quilt, Forge and NeoForge, repairs missing files and keeps world
> backups. It is a single file that installs without administrator rights.
> [Download](https://vuluvulu.com.tr/launcher) · [Privacy policy](PRIVACY.md) · [Code signing policy](#code-signing-policy) · [Uninstall](#kaldırma--uninstall)

## Kurulum

**Windows:** [`vulu.exe`](https://vuluvulu.com.tr/api/download/windows) dosyasını indirip çalıştır. SmartScreen uyarırsa:
*Ek bilgi → Yine de çalıştır*.

**Linux:** terminale yapıştır.

```bash
curl -fsSL https://vuluvulu.com.tr/releases/rs/install.sh | sh
```

Oynamak için bir vulu hesabı gerekir: [kayıt ol](https://vuluvulu.com.tr/kayit) ve e-postana gelen bağlantıyı aç. Bazı
hesapları bir adminin onaylaması gerekebilir.

Launcher kendini günceller. Güncellemeler imzalıdır; imzası tutmayan sürüm kurulmaz, sorunlu sürümden eskisine dönülür.

## Neler var

**Oyun**
- Vanilla, Fabric, Quilt, Forge ve NeoForge; Minecraft 1.13 ve sonrası
- Doğru Java sürümü kendiliğinden iner
- Eksik ya da bozuk dosyaları onarır; oyun çökerse olası nedeni söyler
- Dünya yedekleri, oyun konsolu ve masaüstü kısayolları

**Paketler**
- vulu Packs: ekibin hazırladığı paketleri tek tıkla kur ve güncelle
- CurseForge'dan modpack, mod, kaynak paketi ve shader
- Modları tek tek ya da topluca güncelle, beğenmezsen geri al

**Topluluk**
- Sunucular, kimin oynadığı ve oyun içi sohbet
- Arkadaşlar ve uçtan uca şifreli mesajlar
- Skin yükleme ve Discord durumu

**Arayüz**
- Seçili paketin manzarası bütün pencereyi kaplar
- Tam ekran, internet radyosu ve vulu Radyo
- Türkçe ve İngilizce

## Kaldırma · Uninstall

Windows: Ayarlar → Uygulamalar → vulu → Kaldır (Settings → Apps → vulu → Uninstall). Linux: `vulu --uninstall`.
Dünyalar ve ayarlar sen seçmedikçe silinmez (worlds and settings are kept unless you choose to delete them).

## Geliştirme

```bash
cargo run -p vulu
cargo test --workspace
```

Klasör düzeni, gereken paketler, Windows derlemesi ve yayın adımları: [docs/gelistirme.md](docs/gelistirme.md).
Eski C# sürümü: [vulu-launcher-legacy](https://github.com/vuluvulu1/vulu-launcher-legacy).

## Code signing policy

> Status: application in preparation. Releases up to 0.31.0 are not Authenticode-signed.

Free code signing provided by [SignPath.io](https://about.signpath.io), certificate by
[SignPath Foundation](https://signpath.org).

- Committers and reviewers: [vuluvulu1](https://github.com/vuluvulu1)
- Approvers: [vuluvulu1](https://github.com/vuluvulu1)
- Privacy policy: [PRIVACY.md](PRIVACY.md)

Only `vulu.exe`, built from this repository by [GitHub Actions](.github/workflows/windows-release.yml), is signed. Every
signature is approved by hand. Changes from other people are reviewed before they are merged.

## Teşekkürler

- **[Slint](https://slint.dev)**: arayüzün çizildiği kütüphane. Burada GPL-3.0 seçeneğiyle kullanılır
  (the Slint UI toolkit is used under its GPL-3.0 option).
- **[authlib-injector](https://github.com/yushijinhun/authlib-injector)**: vulu hesabının ve skinlerin oyunda çalışmasını
  sağlayan Java ajanı (AGPL-3.0). Launcher'a gömülü değildir, gerektiğinde resmî adresinden iner.
- **[CurseForge](https://www.curseforge.com/minecraft)** ve **[Modrinth](https://modrinth.com)**: paketlerdeki içeriklerin
  kaynağı. İçerikler yapımcılarına aittir.

## Lisans

[AGPL-3.0](LICENSE). Launcher'ı kullanabilir, değiştirebilir ve dağıtabilirsin; değiştirilmiş bir sürümü dağıtan, kaynak
kodunu da aynı lisansla açmalıdır. "vulu" adı ve VL logosu lisansa dahil değildir.

Minecraft, Mojang Studios'un ticari markasıdır. vulu Launcher resmî bir Minecraft ürünü değildir; Mojang ya da Microsoft ile
bağlantılı değildir.
