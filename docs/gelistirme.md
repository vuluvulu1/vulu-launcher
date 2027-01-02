# Geliştirme

vulu Launcher Rust ile yazıldı; arayüzü [Slint](https://slint.dev). Ölçümler ve aşama notları `measurements/`, sürüm notları
`releases/` klasöründe; Windows imzalama hazırlığı: [code-signing.md](code-signing.md).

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
  tools/publish-release.sh --version X --notes-file docs/releases/X.md --publish   # canlı yayın: VDS + GitHub
```

İndirme: Windows https://vuluvulu.com.tr/api/download/windows, Linux tek satır komut yukarıda (site: /launcher).
`--publish` yanlışlıkla çalıştırmaya karşı `VULU_ALLOW_PUBLISH=1` olmadan reddedilir. Derleme `VULU_VERSION=<sürüm>` ile yapılır
(çalışan sürümün tek kaynağı `vulu-core::VERSION`). Uçtan uca yerel deneme sonuçları: `docs/measurements/f4.md`.
