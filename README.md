# vulu Launcher (Rust)

vulu Launcher'ın Rust ile yeniden yazımı. Hedef: tek dosya, az bellek, hızlı açılış. Masaüstü (Windows + Linux), modern Minecraft (1.13+).
Eski C# sürümü ayrı repoda kalır.

## Düzen

| Yol | İş |
|---|---|
| `crates/vulu-net` | HTTP istemcisi, DoH / sabit IP / Worker yedeği, indirme kuyruğu |
| `crates/vulu-launch` | Sürüm bilgisi, kurallar, kütüphaneler, kaynaklar, natives, argümanlar, mod yükleyiciler, Java (arayüzsüz) |
| `crates/vulu-auth` | vulu oturumu, Microsoft cihaz kodu, keyring |
| `crates/vulu-core` | Ayarlar, yollar, instance deposu, vulu Packs, API istemcisi |
| `crates/vulu-update` | İmzalı manifest, range-zip, dosya değiştirme |
| `apps/vulu` | Masaüstü uygulaması (Slint), tek ikili dosya |
| `apps/vulu-cli` | Başlıksız araç (launch / verify / publish) |
| `apps/vulu-admin` | *(F7'de eklenecek)* süssüz admin uygulaması: paket güncelleme ve yayınlama |
| `tools/vulu-sign` | Sürüm imzalayıcı — mevcut anahtarı kullanır, **asla yeni anahtar üretmez** |

## Aşamalar

F0 hazırlık · F1 başlatma motoru · F2 çekirdek servisler · F3 arayüz MVP · F4 kurulum ve güncelleme ·
F5 CurseForge ve mod araçları · F6 topluluk ve küçükler · F7 vulu Admin · F8 beta ve geçiş ·
**F9 arayüz çalışmaları** (UI/UX son hâline getirilir). Repo bütün aşamalar bitince GitHub'a gönderilir.

## Derleme

```bash
cargo test --workspace
cargo run -p vulu                       # Linux
tools/build-windows.sh                  # Windows (cargo-xwin, x86_64-pc-windows-msvc)
```

Fedora'da gerekenler: `clang lld llvm fontconfig-devel freetype-devel libxkbcommon-devel wayland-devel libX11-devel libxcb-devel mesa-libGL-devel mesa-libEGL-devel`, ayrıca `cargo install cargo-xwin`.

## Lisans

AGPL-3.0-only. Arayüz [Slint](https://slint.dev) ile, Slint'in ücretsiz (atıflı) lisansı altında yapılmıştır.
