# Linux sürümü: derleme ve yayın

Linux'ta launcher, Windows'takiyle aynı koddan `net10.0` hedefiyle derlenir (`VuluLinux` MSBuild özelliği,
`VULU_LINUX` tanımı). Kullanıcıya giden dosya tek bir **kurulum AppImage'ı**dır; çalıştırınca launcher'ı
kullanıcının kendi klasörüne kurar, yönetici izni istemez.

## Kullanıcı ne görür

1. Siteden `vulu-launcher-setup-x86_64.AppImage` iner (`/api/download/linux` sayaçtan geçip `/releases/`'e yönlendirir).
2. Dosyayı çalıştırır (tarayıcı çalıştırma iznini düşürürse: `chmod +x vulu-launcher-setup-x86_64.AppImage`).
3. Kurulum programı launcher'ı `~/.local/share/vuluLauncher/launcher` klasörüne kurar, uygulama menüsüne
   (`~/.local/share/applications/vulu-launcher.desktop`) ve istenirse masaüstüne kısayol koyar.
4. Kaldırmak için menüdeki kaydın sağ tık → "Kaldır" seçeneği ya da `Updater --uninstall`.

Güncellemeler Windows'taki gibi Updater ile gelir, ama ayrı bir akıştan: `release-linux.json`. Eski Windows
istemcileri `release.json`'a bakmaya devam eder, Linux dosyalarını görmez.

## Gerekenler (bir kez)

```bash
sudo dnf install squashfs-tools      # mksquashfs
```

AppImage çalışma zamanı (type2 runtime, statik; kullanıcıda libfuse2 gerekmez):

```bash
mkdir -p ~/.cache/vulu-appimage
curl -L -o ~/.cache/vulu-appimage/runtime-x86_64 \
  https://github.com/AppImage/type2-runtime/releases/download/continuous/runtime-x86_64
```

Ayrıca imza anahtarı: `~/.config/vulu-release/release-signing-key.pem` (yeniden üretme; istemciler bu anahtarı tanır).

## Yayın

```bash
tools/publish-release.sh --version 0.30.0 --notes "..." --local            # yalnızca derle, artifacts/release/latest'e koy
tools/local-test.sh                                                         # yereli 127.0.0.1:5318'de sun
VULU_UPDATE_FEED=http://localhost:5318/latest/release-linux.json ./Updater  # güncellemeyi dene
tools/publish-release.sh --version 0.30.0 --notes "..." --publish --github # sunucuya ve GitHub'a
```

`--only linux` / `--only windows` tek platformu derler. Sunucudaki `vulu-release-publish` her yayında Windows
dosyalarını şart koşar; yalnızca Linux yüklenirse yayını reddeder. Linux dosyaları gelmezse önceki yayınınkileri
yeni klasöre taşır, böylece Linux indirme bağlantısı kırılmaz.

Yayın dosyaları (Linux): `vulu-launcher-linux-<sürüm>.zip`, `release-linux.json`, `release-linux.json.sig`,
`vulu-launcher-setup-x86_64.AppImage`.
