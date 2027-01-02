# Development

vulu Launcher is written in Rust with a [Slint](https://slint.dev) interface. The other files in this folder are in Turkish:
release notes are in `surumler/`, measurements in `olcumler/`. Code signing notes are in [kod-imzalama.md](kod-imzalama.md);
the SignPath application was rejected, so `vulu.exe` is released without an Authenticode signature.

## Layout

| Path | Purpose |
|---|---|
| `crates/vulu-net` | HTTP client, fallback routes to the vulu server (DoH, fixed IP, relay), download queue |
| `crates/vulu-launch` | Minecraft versions, rules, libraries, assets, natives, arguments, mod loaders, Java |
| `crates/vulu-auth` | vulu account session, system credential store, authlib-injector |
| `crates/vulu-core` | Settings, paths, instances, vulu Packs, pack publishing |
| `crates/vulu-play` | Starting an instance: checks, preparation, command line, game process |
| `crates/vulu-radio` | Radio stations and playback |
| `crates/vulu-update` | Signed update feeds, download and file replacement |
| `apps/vulu` | The launcher |
| `apps/vulu-cli` | Command line tool for development |
| `apps/vulu-admin` | vulu Admin: pack publishing, for admins only |
| `tools/vulu-sign` | Signs releases with the existing key; it never creates a new one |

## Build

```bash
cargo test --workspace
cargo run -p vulu
cargo run -p vulu-admin
tools/build-windows.sh      # Windows build from Linux, needs cargo-xwin
```

Packages needed on Fedora:

```bash
sudo dnf install clang lld llvm alsa-lib-devel fontconfig-devel freetype-devel libxkbcommon-devel wayland-devel \
  libX11-devel libxcb-devel mesa-libGL-devel mesa-libEGL-devel
cargo install cargo-xwin    # only for the Windows build
```

## Release

1. Write the release notes in `docs/surumler/X.md` and push `main`.
2. Run the "Windows release build" workflow in GitHub Actions with the version. It tests and builds the Windows and Linux
   files but does not publish them.
3. Download both files and publish them to the vulu server and GitHub:

```bash
VULU_ALLOW_PUBLISH=1 VULU_RS_DIR=/srv/vulu-releases/rs \
  tools/publish-release.sh --version X --notes-file docs/surumler/X.md \
  --windows-exe vulu-X.exe --unsigned-exe --linux-bin vulu-X-x86_64 --publish
```

`--publish` is refused without `VULU_ALLOW_PUBLISH=1`. The signing key is read from `VULU_SIGN_KEY`.

To try a release locally (Linux):

```bash
tools/publish-release.sh --version X --notes-file notes.md --local --linux-only
tools/local-test.sh         # serves it on http://127.0.0.1:5319
VULU_UPDATE_FEED=http://127.0.0.1:5319/latest/vulu-linux.json sh tools/install.sh
```

## Türkçe özet

- **Klasörler:** `crates/` altında launcher'ın parçaları (ağ, oyun açma, hesap, paketler, radyo, güncelleme), `apps/`
  altında launcher, komut satırı aracı ve vulu Admin var.
- **Derleme:** `cargo run -p vulu` launcher'ı açar, `cargo test --workspace` testleri çalıştırır. Fedora'da gereken paketler
  yukarıda.
- **Yayın:** Sürüm notu yazılır, dosyalar GitHub Actions'ta derlenir, `tools/publish-release.sh --publish` ile yayınlanır.
  `VULU_ALLOW_PUBLISH=1` verilmeden yayın yapılmaz.
