#!/usr/bin/env bash
# vulu Launcher'ın yeni sürümünü Linux'tan derler, paketler ve (istenirse) yayınlar. publish-release.ps1'in Linux
# karşılığı; tek seferde iki platformun paketlerini üretir:
#
#   Windows: vulu-launcher-<sürüm>.zip + release.json(.sig) + vulu-launcher-setup.exe
#   Linux:   vulu-launcher-linux-<sürüm>.zip + release-linux.json(.sig) + vulu-launcher-setup-x86_64.AppImage
#
# İki release dosyası da aynı anahtarla (~/.config/vulu-release) imzalanır. Kurulum programları paketi içermez;
# çalışınca en son sürümü sunucudan indirir. Updater her açılışta kendi platformunun release dosyasına bakar ve
# yalnızca değişen dosyaları indirir.
#
# Kullanım:
#   tools/publish-release.sh --version 0.30.0 --notes-file notlar.md            # yalnızca derle (artifacts/release/<sürüm>)
#   tools/publish-release.sh --version 0.30.0 --notes "Deneme" --local          # artifacts/release/latest; tools/local-test.sh yayınlar
#   tools/publish-release.sh --version 0.30.0 --notes-file notlar.md --publish --github --yes
#
# Seçenekler: --publish (VDS'e yükler), --github (GitHub Releases'a da yükler; --publish ile), --yes (onay sormaz),
#             --local, --skip-tests, --only linux|windows (yalnızca yerel denemede: tek platform)
set -euo pipefail

SERVER="root@185.157.46.169"
REPO="vuluvulu1/vulu-launcher"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"

VERSION="" NOTES="" NOTES_FILE="" PUBLISH=0 GITHUB=0 YES=0 LOCAL=0 SKIP_TESTS=0 ONLY=""
while [ $# -gt 0 ]; do
    case "$1" in
        --version) VERSION="$2"; shift ;;
        --notes) NOTES="$2"; shift ;;
        --notes-file) NOTES_FILE="$2"; shift ;;
        --publish) PUBLISH=1 ;;
        --github) GITHUB=1 ;;
        --yes) YES=1 ;;
        --local) LOCAL=1 ;;
        --skip-tests) SKIP_TESTS=1 ;;
        --only) ONLY="$2"; shift ;;
        *) echo "bilinmeyen seçenek: $1" >&2; exit 2 ;;
    esac
    shift
done
[[ "$VERSION" =~ ^[0-9]+\.[0-9]+(\.[0-9]+)?$ ]] || { echo "--version X.Y.Z gerekli" >&2; exit 2; }
[ $PUBLISH -eq 1 ] && [ $LOCAL -eq 1 ] && { echo "--publish ve --local birlikte kullanılamaz" >&2; exit 2; }
[ $GITHUB -eq 1 ] && [ $PUBLISH -eq 0 ] && { echo "--github yalnızca --publish ile kullanılır" >&2; exit 2; }
[ -n "$ONLY" ] && [ $PUBLISH -eq 1 ] && { echo "--only yalnızca yerel denemede: yayında iki platform birlikte çıkar" >&2; exit 2; }
[ -n "$NOTES_FILE" ] && NOTES="$(cat "$NOTES_FILE")"

OUT="$ROOT/artifacts/release/$VERSION"
SIGNER_DIR="$ROOT/tools/ReleaseSigner"
rm -rf "$OUT"; mkdir -p "$OUT"
PUBLISHED_AT="$(date -u +%Y-%m-%dT%H:%M:%SZ)"

platforms=(windows linux)
[ -n "$ONLY" ] && platforms=("$ONLY")

if [ $SKIP_TESTS -eq 0 ]; then
    echo "==> Testler"
    dotnet test "$ROOT/Tests/Vulu.Tests.csproj" -c Release --nologo -v q
fi

echo "==> İmzalayıcı derleniyor"
dotnet build "$SIGNER_DIR" -c Release --nologo -v q >/dev/null
SIGNER="$SIGNER_DIR/bin/Release/net10.0/ReleaseSigner"

# Derleme: launcher ve Updater aynı klasöre (ortak .NET), kurulum programı tek dosya
build_platform() {
    local plat="$1" rid flags=()
    if [ "$plat" = windows ]; then rid=win-x64; flags=(-p:VuluLinux=false -p:EnableWindowsTargeting=true)
    else rid=linux-x64; flags=(-p:VuluLinux=true); fi
    local app="$OUT/$plat/app"
    local common=(-c Release -r "$rid" --self-contained true "-p:Version=$VERSION" -p:DebugType=none -o "$app" --nologo -v q "${flags[@]}")
    echo "==> [$plat] launcher"
    dotnet publish "$ROOT/Launcher/vuluLauncher.csproj" "${common[@]}"
    echo "==> [$plat] Updater"
    dotnet publish "$ROOT/Updater/Updater.csproj" "${common[@]}"
    echo "==> [$plat] kurulum programı"
    dotnet publish "$ROOT/Installer/Installer.csproj" -c Release -r "$rid" --self-contained true "-p:Version=$VERSION" \
        -p:DebugType=none -o "$OUT/$plat/setup" --nologo -v q "${flags[@]}"
    # Oyun ve kullanıcı dosyaları pakete girmez (derleme klasöründen kopyalanmış olabilirler)
    rm -rf "$app/instances" "$app/java" "$app/minecraft_core" "$app/.update"
    find "$app" -name '*.pdb' -delete
}

# Dosya listesi, install.json, zip ve imzalı release dosyası
package_platform() {
    local plat="$1" feed asset
    if [ "$plat" = windows ]; then feed=release.json; asset="vulu-launcher-$VERSION.zip"
    else feed=release-linux.json; asset="vulu-launcher-linux-$VERSION.zip"; fi
    echo "==> [$plat] paket: $asset"
    VERSION="$VERSION" NOTES="$NOTES" PUBLISHED_AT="$PUBLISHED_AT" python3 -I - "$OUT/$plat/app" "$OUT/$asset" "$OUT/$feed" <<'PY'
import hashlib, json, os, stat, sys, zipfile
app, zip_path, feed_path = sys.argv[1:4]
def sha(path):
    h = hashlib.sha256()
    with open(path, 'rb') as f:
        for chunk in iter(lambda: f.read(1 << 20), b''): h.update(chunk)
    return h.hexdigest()
files = []
for dirpath, _, names in os.walk(app):
    for n in names:
        full = os.path.join(dirpath, n)
        rel = os.path.relpath(full, app).replace(os.sep, '/')
        if rel == 'install.json': continue
        files.append({'path': rel, 'sha256': sha(full), 'size': os.path.getsize(full)})
files.sort(key=lambda f: f['path'].lower())
meta = {'version': os.environ['VERSION'], 'notes': os.environ['NOTES'], 'publishedAt': os.environ['PUBLISHED_AT']}
# Zip'in içine de konur: elle kurulan bir kopya da hangi dosyaların kendisine ait olduğunu bilir
with open(os.path.join(app, 'install.json'), 'w', encoding='utf-8') as f:
    json.dump({**meta, 'files': files}, f, ensure_ascii=False, indent=4)
with zipfile.ZipFile(zip_path, 'w', zipfile.ZIP_DEFLATED, compresslevel=9) as z:
    for dirpath, _, names in os.walk(app):
        for n in sorted(names):
            full = os.path.join(dirpath, n)
            info = zipfile.ZipInfo.from_file(full, os.path.relpath(full, app).replace(os.sep, '/'))
            info.compress_type = zipfile.ZIP_DEFLATED
            with open(full, 'rb') as src: z.writestr(info, src.read(), compresslevel=9)
release = {**meta, 'asset': os.path.basename(zip_path), 'sha256': sha(zip_path), 'size': os.path.getsize(zip_path), 'files': files}
with open(feed_path, 'w', encoding='utf-8') as f:
    json.dump(release, f, ensure_ascii=False, indent=4)
print(f"    {len(files)} dosya, zip {os.path.getsize(zip_path) / 1048576:.1f} MB")
PY
    "$SIGNER" sign "$OUT/$feed" >/dev/null
    echo "    imzalandı: $feed.sig"
}

# Linux kurulum programı → AppImage (tek dosya; çift tıklayınca kurulum ekranı açılır)
build_appimage() {
    local tools="$HOME/.cache/vulu-appimage" runtime appdir="$OUT/linux/AppDir" target="$OUT/vulu-launcher-setup-x86_64.AppImage"
    runtime="$tools/runtime-x86_64"
    command -v mksquashfs >/dev/null || { echo "mksquashfs yok: sudo dnf install squashfs-tools" >&2; exit 1; }
    [ -s "$runtime" ] || { echo "AppImage çalışma zamanı yok: $runtime (tools/README-linux.md)" >&2; exit 1; }
    echo "==> [linux] AppImage"
    rm -rf "$appdir"; mkdir -p "$appdir/usr/bin"
    cp "$OUT/linux/setup/vulu-launcher-setup" "$appdir/usr/bin/"
    chmod 755 "$appdir/usr/bin/vulu-launcher-setup"
    cp "$ROOT/Shared/Assets/assets/logo.png" "$appdir/vulu-launcher.png"
    ln -s vulu-launcher.png "$appdir/.DirIcon"
    cat > "$appdir/vulu-launcher-setup.desktop" <<'DESKTOP'
[Desktop Entry]
Type=Application
Name=vulu Launcher Kurulumu
Comment=vulu Launcher'ı bilgisayara kurar
Exec=vulu-launcher-setup
Icon=vulu-launcher
Categories=Game;
Terminal=false
DESKTOP
    cat > "$appdir/AppRun" <<'APPRUN'
#!/bin/sh
here="$(dirname "$(readlink -f "$0")")"
exec "$here/usr/bin/vulu-launcher-setup" "$@"
APPRUN
    chmod 755 "$appdir/AppRun"
    mksquashfs "$appdir" "$OUT/linux/setup.squashfs" -root-owned -noappend -comp zstd -quiet >/dev/null
    cat "$runtime" "$OUT/linux/setup.squashfs" > "$target"
    chmod 755 "$target"
    rm -f "$OUT/linux/setup.squashfs"
    echo "    $(du -h "$target" | cut -f1)  $(basename "$target")"
}

for plat in "${platforms[@]}"; do
    build_platform "$plat"
    package_platform "$plat"
done
uploads=()
if [[ " ${platforms[*]} " == *" windows "* ]]; then
    mv "$OUT/windows/setup/vulu-launcher-setup.exe" "$OUT/vulu-launcher-setup.exe"
    uploads+=("vulu-launcher-$VERSION.zip" release.json release.json.sig vulu-launcher-setup.exe)
fi
if [[ " ${platforms[*]} " == *" linux "* ]]; then
    build_appimage
    uploads+=("vulu-launcher-linux-$VERSION.zip" release-linux.json release-linux.json.sig vulu-launcher-setup-x86_64.AppImage)
fi
printf '%s\n' "${NOTES:-vulu Launcher v$VERSION}" > "$OUT/notes.md"

echo ""
echo "Hazır: $OUT"
for f in "${uploads[@]}"; do printf '  %-45s %s\n' "$f" "$(du -h "$OUT/$f" | cut -f1)"; done

if [ $LOCAL -eq 1 ]; then
    latest="$ROOT/artifacts/release/latest"
    rm -rf "$latest"; mkdir -p "$latest"
    for f in "${uploads[@]}"; do cp "$OUT/$f" "$latest/"; done
    echo ""
    echo "Yerel en son sürüm: v$VERSION (artifacts/release/latest). Yayınlamak için: tools/local-test.sh"
    exit 0
fi
[ $PUBLISH -eq 1 ] || { echo ""; echo "Yayınlamak için --publish ile tekrar çalıştır."; exit 0; }

if [ $YES -eq 0 ]; then
    read -r -p "v$VERSION yayınlansın mı? Windows ve Linux'taki herkes bir sonraki açılışta güncellenir. (e/h) " answer
    [[ "$answer" =~ ^(e|E|evet)$ ]] || { echo "İptal edildi."; exit 1; }
fi

# Bütün dosyalar tek tar'la gider; sunucudaki vulu-release-publish onları yeni klasöre açar, eksik dosya olmadığını
# denetler ve "current" bağlantısını tek hamlede çevirir. Böylece kimse yarım yüklenmiş bir sürüm görmez.
echo "==> Sunucuya yükleniyor ($SERVER)"
tar -czf - -C "$OUT" "${uploads[@]}" | ssh "$SERVER" /usr/local/bin/vulu-release-publish "$VERSION"
echo "Yayında: https://vuluvulu.com.tr/releases/release.json ve release-linux.json"

[ $GITHUB -eq 1 ] || exit 0
gh release create "v$VERSION" "${uploads[@]/#/$OUT/}" --repo "$REPO" --title "vulu Launcher v$VERSION" --notes-file "$OUT/notes.md"
echo "GitHub'a da yüklendi: https://github.com/$REPO/releases/tag/v$VERSION"
