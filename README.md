<div align="center">

<img src="crates/vulu-update/assets/vulu.png" width="88" height="88" alt="vulu logo" />

# vulu Launcher

Private community Minecraft launcher.

[![Version](https://img.shields.io/github/v/release/vuluvulu1/vulu-launcher?label=version&color=e89a3c&labelColor=17140f)](https://github.com/vuluvulu1/vulu-launcher/releases/latest)
[![License: AGPL-3.0](https://img.shields.io/badge/license-AGPL--3.0-8a5a2b?labelColor=17140f)](LICENSE)
![Platforms: Windows and Linux, x86_64](https://img.shields.io/badge/Windows%20%C2%B7%20Linux-x86__64-5f4326?labelColor=17140f)

</div>

vulu Launcher is the Minecraft: Java Edition launcher of the vulu community. It installs and runs the community's modpacks
and connects to its servers. Playing requires a vulu account, and all accounts need admin approval.

## Download

Members can sign in and download it for Windows and Linux (x86_64) at
[vuluvulu.com.tr/launcher](https://vuluvulu.com.tr/launcher). To join, [send a request](https://vuluvulu.com.tr/kayit).

## Signing

`vulu.exe` is not Authenticode-signed, so Windows SmartScreen may show a warning. Launcher updates are signed separately;
an update whose signature or SHA-256 hash does not match is not installed.

## Development

```bash
cargo run -p vulu
cargo test --workspace
```

Setup, project layout and release steps: [docs/gelistirme.md](docs/gelistirme.md). The older C# version is in
[vulu-launcher-legacy](https://github.com/vuluvulu1/vulu-launcher-legacy).

## Credits

- [Slint](https://slint.dev): UI toolkit, used under its GPL-3.0 option.
- [authlib-injector](https://github.com/yushijinhun/authlib-injector) (AGPL-3.0): makes vulu accounts and skins work in
  the game. It is not bundled; the launcher downloads it from its official source when needed.
- [CurseForge](https://www.curseforge.com/minecraft): source of mods and modpacks, which belong to their authors.

## License

[AGPL-3.0](LICENSE). If you distribute a modified version, you must publish its source code under the same license. The
"vulu" name and the VL logo are not covered by the license. See also the [privacy policy](PRIVACY.md).

Minecraft is a trademark of Mojang Studios. vulu Launcher is not an official Minecraft product and is not affiliated with
Mojang or Microsoft.

## Türkçe özet

vulu Launcher, vulu topluluğunun Minecraft: Java Edition launcher'ıdır. Windows ve Linux'ta çalışır. Oynamak için vulu hesabı
gerekir ve her hesabı bir adminin onaylaması gerekir. Üyeler [vuluvulu.com.tr/launcher](https://vuluvulu.com.tr/launcher)
sayfasından giriş yapıp indirebilir; katılmak için [istek gönder](https://vuluvulu.com.tr/kayit).
`vulu.exe` imzalı olmadığı için SmartScreen uyarabilir: *Ek bilgi → Yine de çalıştır*.
Kaynak kodu AGPL-3.0 lisanslıdır; "vulu" adı ve VL logosu lisansa dahil değildir. Resmî bir Minecraft ürünü değildir.
