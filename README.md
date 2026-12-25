# vulu Launcher (Rust)

**English:** vulu Launcher is a free, open-source Minecraft: Java Edition launcher for Windows and Linux. It installs and
updates modpacks (vulu Packs, CurseForge), sets up Fabric, Quilt, Forge and NeoForge, repairs missing files and keeps world
backups. It is a single file that installs without administrator rights. Download: https://vuluvulu.com.tr/launcher ·
[Privacy policy](PRIVACY.md) · [Code signing policy](#code-signing-policy) · [Uninstall](#kaldırma--uninstall)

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
| `apps/vulu-cli` | Başlıksız araç (launch / verify / pack publish) |
| `apps/vulu-admin` | vulu Admin: paket güncelleme ve yayınlama (yalnız admin, oyunculara dağıtılmaz) |
| `tools/vulu-sign` | Sürüm imzalayıcı — mevcut anahtarı kullanır, **asla yeni anahtar üretmez** |

## Aşamalar

F0 hazırlık · F1 başlatma motoru · F2 çekirdek servisler · F3 arayüz MVP · F4 kurulum ve güncelleme ·
F5 CurseForge ve mod araçları · F6 topluluk ve küçükler · F7 vulu Admin · F8 beta ve geçiş ·
**F9 arayüz çalışmaları** (UI/UX son hâline getirilir).

**Durum (2026-12-14):** bütün aşamalar tamam; **0.31.0 yayında** (ilk yayın). Eski C# launcher'ın son sürümü 0.31.0
(köprü) kullanıcıları buraya geçirir. Ölçüm ve notlar: `docs/olcumler/f*.md`, yayın: `docs/olcumler/f8.md`.
Windows sürümü imzasız (Authenticode yok); imzalama hazırlığı: `docs/kod-imzalama.md`.

## Derleme

```bash
cargo test --workspace
cargo run -p vulu                       # Linux
cargo run -p vulu-admin                 # vulu Admin (Linux)
tools/build-windows.sh                  # Windows: vulu, vulu-cli, vulu-admin (cargo-xwin, x86_64-pc-windows-msvc)
```

Fedora'da gerekenler: `clang lld llvm fontconfig-devel freetype-devel libxkbcommon-devel wayland-devel libX11-devel libxcb-devel mesa-libGL-devel mesa-libEGL-devel`, ayrıca `cargo install cargo-xwin`.

## Yayın ve kurulum

```bash
tools/publish-release.sh --version 0.40.0 --notes-file notlar.md --local   # imzalı yerel yayın: artifacts/release/
tools/local-test.sh                                                        # http://127.0.0.1:5319
VULU_UPDATE_FEED=http://127.0.0.1:5319/latest/vulu-linux.json sh tools/install.sh
curl -fsSL https://vuluvulu.com.tr/releases/rs/install.sh | sh             # canlı kurulum (Linux)
VULU_ALLOW_PUBLISH=1 VULU_RS_DIR=/srv/vulu-releases/rs \
  tools/publish-release.sh --version X --notes-file docs/surumler/X.md --publish   # canlı yayın: VDS + GitHub
```

İndirme: Windows https://vuluvulu.com.tr/api/download/windows, Linux tek satır komut yukarıda (site: /launcher).
`--publish` yanlışlıkla çalıştırmaya karşı `VULU_ALLOW_PUBLISH=1` olmadan reddedilir. Derleme `VULU_VERSION=<sürüm>` ile yapılır
(çalışan sürümün tek kaynağı `vulu-core::VERSION`). Uçtan uca yerel deneme sonuçları: `docs/olcumler/f4.md`.

## Kaldırma · Uninstall

Windows: Ayarlar → Uygulamalar → vulu → Kaldır (Settings → Apps → vulu → Uninstall). Linux: `vulu --uninstall`.
Dünyalar ve ayarlar sen seçmedikçe silinmez (worlds and settings are kept unless you choose to delete them).

## Code signing policy

> Status: application in preparation. Releases up to 0.31.0 are not Authenticode-signed.

Free code signing provided by [SignPath.io](https://about.signpath.io), certificate by
[SignPath Foundation](https://signpath.org).

- Committers and reviewers: [vuluvulu1](https://github.com/vuluvulu1)
- Approvers: [vuluvulu1](https://github.com/vuluvulu1)
- Privacy policy: [PRIVACY.md](PRIVACY.md)

Only `vulu.exe`, built from this repository by [GitHub Actions](.github/workflows/windows-release.yml), is signed. Every
signature is approved by hand. Changes from other people are reviewed before they are merged.

## Lisans

AGPL-3.0-only. Arayüz [Slint](https://slint.dev) ile yapılmıştır; Slint burada GPL-3.0 seçeneğiyle kullanılır
(the Slint UI toolkit is used under its GPL-3.0 option).
