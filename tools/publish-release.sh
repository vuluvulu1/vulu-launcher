#!/usr/bin/env bash
# vulu Rust launcher'ın yeni sürümünü derler, imzalı beslemeleri yazar ve (izin verilirse) yayınlar.
#
#   tools/publish-release.sh --version 0.40.0 --notes-file notlar.md --local
#   tools/publish-release.sh --version 0.40.2-beta.1 --notes-file notlar.md --beta --local --linux-only
#   VULU_ALLOW_PUBLISH=1 tools/publish-release.sh --version 0.41.0 --notes-file notlar.md --publish
#
# Çıktı: artifacts/release/<sürüm>/ (varlıklar + beslemeler + .sig) ve artifacts/release/latest/ (yayındaki klasör;
# sabit bağlantılarla). Kararlı sürüm hem kararlı hem beta beslemelerini yazar, --beta yalnız `-beta` beslemelerini.
# Varlıklar: vulu-<sürüm>-x86_64 (Linux) ve vulu-<sürüm>.exe (Windows).
#
# --linux-only: Windows derlemesini ve .exe/besleme çıktısını atlar (yalnız yerel deneme; --publish ile kullanılamaz).
# --windows-exe <dosya>: Windows derlemesi yerine GitHub Actions'ta derlenip SignPath ile imzalanmış exe kullanılır
#            (docs/code-signing.md). Dosya adı vulu-<sürüm>.exe olmalı ve Authenticode imzası taşımalı. Besleme özeti
#            imzalı dosyadan hesaplanır; imza sonradan eklenirse güncelleme özeti tutmaz.
# --unsigned-exe: --windows-exe imzasız olabilir (SignPath kabul edilene kadar; besleme imzası yine zorunlu).
# --linux-bin <dosya>: Linux derlemesi yerine GitHub Actions'ta derlenen ikili (vulu-<sürüm>-x86_64). Yayın Windows'tan
#            (Git Bash) yapılırken gerekir; ikilinin --self-test'i Actions'ta yapılır.
# VULU_SIGN_KEY: imza anahtarının yolu (yoksa ~/.config/vulu-release/release-signing-key.pem).
# --skip-tests: `cargo test --workspace` atlanır (yalnız --local).
# --publish: VDS `releases/rs/` (scp; hedef klasör VULU_RS_DIR, sunucu VULU_RELEASE_HOST) + GitHub release.
#            Yanlışlıkla çalıştırmaya karşı VULU_ALLOW_PUBLISH=1 olmadan reddedilir.
#
# Derleme VULU_VERSION=<sürüm> ile yapılır (çalışan sürümün tek kaynağı: vulu-core::VERSION).
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
SERVER="${VULU_RELEASE_HOST:-root@185.157.46.169}"
REPO="vuluvulu1/vulu-launcher"

WINDOWS_EXE="" LINUX_BIN="" UNSIGNED_EXE=0
VERSION="" NOTES_FILE="" BETA=0 LOCAL=0 PUBLISH=0 LINUX_ONLY=0 SKIP_TESTS=0
while [ $# -gt 0 ]; do
    case "$1" in
        --version) VERSION="${2:-}"; shift ;;
        --notes-file) NOTES_FILE="${2:-}"; shift ;;
        --beta) BETA=1 ;;
        --local) LOCAL=1 ;;
        --publish) PUBLISH=1 ;;
        --linux-only) LINUX_ONLY=1 ;;
        --windows-exe) WINDOWS_EXE="${2:-}"; [ -n "$WINDOWS_EXE" ] || { echo "--windows-exe dosya ister" >&2; exit 2; }; shift ;;
        --unsigned-exe) UNSIGNED_EXE=1 ;;
        --linux-bin) LINUX_BIN="${2:-}"; [ -n "$LINUX_BIN" ] || { echo "--linux-bin dosya ister" >&2; exit 2; }; shift ;;
        --skip-tests) SKIP_TESTS=1 ;;
        *) echo "bilinmeyen seçenek: $1" >&2; exit 2 ;;
    esac
    shift
done

[ -n "$VERSION" ] || { echo "--version gerekli" >&2; exit 2; }
[ -n "$NOTES_FILE" ] && [ -f "$NOTES_FILE" ] || { echo "--notes-file gerekli ve dosya olmalı" >&2; exit 2; }
[ $((LOCAL + PUBLISH)) -eq 1 ] || { echo "--local ya da --publish (yalnız biri) gerekli" >&2; exit 2; }
echo "$VERSION" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+(-beta\.[0-9]+)?$' || { echo "sürüm biçimi 0.x.y ya da 0.x.y-beta.N olmalı: $VERSION" >&2; exit 2; }
case "$VERSION" in
    *-beta.*) [ $BETA -eq 1 ] || { echo "beta sürümü için --beta gerekli" >&2; exit 2; } ;;
    *) [ $BETA -eq 0 ] || { echo "--beta ile sürüm adı -beta.N içermeli" >&2; exit 2; } ;;
esac
# PE başlığındaki sertifika tablosu dolu mu? Yalnız imzanın varlığına bakar; geçerliliğini imzalama iş akışı
# Windows'ta Get-AuthenticodeSignature ile denetler.
imzali_mi() {
    pe=$(od -An -tu4 -j60 -N4 "$1" | tr -d ' ')
    [ -n "$pe" ] || return 1
    boyut=$(od -An -tu4 -j$((pe + 24 + 148)) -N4 "$1" | tr -d ' ')
    [ "${boyut:-0}" -gt 0 ]
}
if [ -n "$WINDOWS_EXE" ]; then
    [ $LINUX_ONLY -eq 0 ] || { echo "--windows-exe ile --linux-only olmaz" >&2; exit 2; }
    [ -f "$WINDOWS_EXE" ] || { echo "dosya yok: $WINDOWS_EXE" >&2; exit 2; }
    [ "$(basename "$WINDOWS_EXE")" = "vulu-$VERSION.exe" ] || { echo "dosya adı vulu-$VERSION.exe olmalı: $WINDOWS_EXE" >&2; exit 2; }
    [ $UNSIGNED_EXE -eq 1 ] || imzali_mi "$WINDOWS_EXE" || { echo "exe'de Authenticode imzası yok: $WINDOWS_EXE" >&2; exit 2; }
    WINDOWS_EXE="$(cd "$(dirname "$WINDOWS_EXE")" && pwd)/$(basename "$WINDOWS_EXE")"
fi
if [ -n "$LINUX_BIN" ]; then
    [ -f "$LINUX_BIN" ] || { echo "dosya yok: $LINUX_BIN" >&2; exit 2; }
    [ "$(basename "$LINUX_BIN")" = "vulu-$VERSION-x86_64" ] || { echo "dosya adı vulu-$VERSION-x86_64 olmalı: $LINUX_BIN" >&2; exit 2; }
    LINUX_BIN="$(cd "$(dirname "$LINUX_BIN")" && pwd)/$(basename "$LINUX_BIN")"
fi
if [ $PUBLISH -eq 1 ]; then
    # Yanlışlıkla çalıştırmaya karşı en başta, hiçbir iş yapılmadan reddedilir.
    if [ "${VULU_ALLOW_PUBLISH:-}" != "1" ]; then
        echo "--publish reddedildi: canlı yayın için VULU_ALLOW_PUBLISH=1 gerekir." >&2
        exit 3
    fi
    [ $LINUX_ONLY -eq 0 ] || { echo "--linux-only ile --publish olmaz" >&2; exit 2; }
    [ $SKIP_TESTS -eq 0 ] || { echo "--skip-tests ile --publish olmaz" >&2; exit 2; }
    [ -n "${VULU_RS_DIR:-}" ] || { echo "VULU_RS_DIR (sunucudaki releases/rs klasörü) gerekli" >&2; exit 2; }
fi

# VULU_DEV_* değişkenleri derlemeye `option_env!` ile girer (otomatik güncelleme/kaldırma, çökme kancaları): ortamda
# unutulmuş biri yayın yapısına sızmasın. Yayında reddedilir (hiçbir iş yapılmadan), yerel denemede yüksek sesle uyarılır.
dev_vars="$(env | sed -n 's/^\(VULU_DEV_[^=]*\)=.*/\1/p' | tr '\n' ' ')"
if [ -n "$dev_vars" ]; then
    if [ $PUBLISH -eq 1 ]; then
        echo "--publish reddedildi: ortamda deneme kancaları var: $dev_vars" >&2
        echo "Bunlar yayın yapısına girerdi; değişkenleri kaldırıp (unset) yeniden dene." >&2
        exit 4
    fi
    echo "!!! UYARI: ortamda deneme kancaları var: $dev_vars" >&2
    echo "!!! Bu yapı otomatik güncelleme/kaldırma/çökme gibi deneme davranışları içerebilir; YAYINLANMAMALI." >&2
fi

cd "$ROOT"
export PATH="$HOME/.cargo/bin:$PATH"
# Bilgisayar donmasın: ağır işler en düşük disk/işlemci önceliğinde (.cargo/config.toml da aynısını yapar)
LOW="nice -n 19"; ! command -v ionice >/dev/null || LOW="ionice -c3 $LOW"
OUT="$ROOT/artifacts/release/$VERSION"
LATEST="$ROOT/artifacts/release/latest"
LOGS="$ROOT/artifacts/logs"
mkdir -p "$LOGS"
rm -rf "$OUT"; mkdir -p "$OUT"

if [ $SKIP_TESTS -eq 0 ]; then
    echo "==> cargo test --workspace"
    $LOW cargo test --workspace > "$LOGS/test-$VERSION.log" 2>&1 || { tail -30 "$LOGS/test-$VERSION.log"; echo "testler kırmızı" >&2; exit 1; }
    grep -E '^test result' "$LOGS/test-$VERSION.log" | awk '{p+=$4; f+=$6} END {print "testler: geçen=" p " kalan=" f}'
fi

export VULU_VERSION="$VERSION"
if [ -n "$LINUX_BIN" ]; then
    echo "==> Linux: hazır ikili ($LINUX_BIN)"
    $LOW cargo build --release -p vulu-sign
    cp "$LINUX_BIN" "$OUT/vulu-$VERSION-x86_64"
else
    echo "==> Linux derlemesi (VULU_VERSION=$VERSION)"
    $LOW cargo build --release -p vulu -p vulu-sign
    cp target/release/vulu "$OUT/vulu-$VERSION-x86_64"
fi
chmod 755 "$OUT/vulu-$VERSION-x86_64"
# Kendini sına: taze derlenen ikili çalışmalı ve doğru sürümü yazmalı (güncelleme uygulayıcısı aynı sınamayı yapar).
# Windows'ta (Git Bash) Linux ikilisi çalışmaz: orada hazır exe sınanır, Linux ikilisi Actions'ta sınanmıştır.
SINA="$OUT/vulu-$VERSION-x86_64"
case "$(uname -s)" in MINGW*|MSYS*)
    [ -n "$LINUX_BIN" ] && [ -n "$WINDOWS_EXE" ] || { echo "Windows'ta --linux-bin ve --windows-exe gerekli" >&2; exit 2; }
    SINA="$WINDOWS_EXE" ;;
esac
GOT_VER="$(timeout 10 "$SINA" --self-test 2>/dev/null | tr -d '[:space:]')" || GOT_VER=""
[ "$GOT_VER" = "$VERSION" ] || { echo "kendini sınama başarısız: beklenen $VERSION, gelen '$GOT_VER'" >&2; exit 1; }
echo "==> --self-test tamam ($GOT_VER)"
if [ -n "$WINDOWS_EXE" ]; then
    echo "==> Windows: hazır exe ($WINDOWS_EXE)"
    cp "$WINDOWS_EXE" "$OUT/vulu-$VERSION.exe"
elif [ $LINUX_ONLY -eq 0 ]; then
    echo "==> Windows derlemesi"
    $LOW tools/build-windows.sh
    cp target/x86_64-pc-windows-msvc/release/vulu.exe "$OUT/vulu-$VERSION.exe"
fi

SIGN="$ROOT/target/release/vulu-sign"
platforms="linux"; [ $LINUX_ONLY -eq 1 ] || platforms="linux windows"
feeds=""
for p in $platforms; do
    asset="$OUT/vulu-$VERSION-x86_64"; [ "$p" = linux ] || asset="$OUT/vulu-$VERSION.exe"
    names="vulu-$p-beta.json"; [ $BETA -eq 1 ] || names="vulu-$p.json vulu-$p-beta.json"
    for f in $names; do
        "$SIGN" feed --version "$VERSION" --notes-file "$NOTES_FILE" --asset "$asset" --out "$OUT/$f"
        "$SIGN" sign "$OUT/$f" ${VULU_SIGN_KEY:+--key "$VULU_SIGN_KEY"}
        feeds="$feeds $f $f.sig"
    done
done
assets="vulu-$VERSION-x86_64"; [ $LINUX_ONLY -eq 1 ] || assets="$assets vulu-$VERSION.exe"
cp "$NOTES_FILE" "$OUT/notes.md"

echo ""
echo "Hazır: $OUT"
for f in $assets $feeds; do printf '  %-40s %s\n' "$f" "$(du -h "$OUT/$f" | cut -f1)"; done

if [ $LOCAL -eq 1 ]; then
    # latest/ = yayındaki klasör: yeni dosyalar sabit bağlantıyla (kopya yok) konur, hiçbir besleme göstermediği eski
    # varlıklar silinir. Beta yayını kararlı beslemelere dokunmaz.
    mkdir -p "$LATEST"
    for f in $assets $feeds; do ln -f "$OUT/$f" "$LATEST/$f"; done
    for a in "$LATEST"/vulu-*-x86_64 "$LATEST"/vulu-*.exe; do
        [ -e "$a" ] || continue
        grep -qF "\"$(basename "$a")\"" "$LATEST"/*.json || rm -f "$a"
    done
    echo ""
    echo "Yerel en son: artifacts/release/latest. Yayınlamak için: tools/local-test.sh"
    exit 0
fi

echo "==> VDS'e yükleniyor ($SERVER:$VULU_RS_DIR)"
# Her dosya geçici adla yüklenir, sonra tek hamlede yerine adlandırılır (yarım dosya hiç görünmez). Önce varlıklar,
# besleme en son; beslemeden önce .sig.
up() { scp -q "$1" "$SERVER:$VULU_RS_DIR/.$2.part" && ssh "$SERVER" "chmod 644 '$VULU_RS_DIR/.$2.part' && mv -f '$VULU_RS_DIR/.$2.part' '$VULU_RS_DIR/$2'"; }
for f in $assets; do up "$OUT/$f" "$f"; done
[ $BETA -eq 1 ] || up "$ROOT/tools/install.sh" install.sh
for f in $feeds; do
    case "$f" in *.sig) up "$OUT/$f" "$f" ;; esac
done
for f in $feeds; do
    case "$f" in *.sig) ;; *) up "$OUT/$f" "$f" ;; esac
done
# Kararlı sürüm: sitedeki indirme düğmelerinin (vulu-api /download/*) sabit adları yeni sürüme bağlanır
if [ $BETA -eq 0 ]; then
    ssh "$SERVER" "cd '$VULU_RS_DIR' && ln -sfn 'vulu-$VERSION.exe' vulu.exe && ln -sfn 'vulu-$VERSION-x86_64' vulu-x86_64"
fi
pre=""; [ $BETA -eq 0 ] || pre="--prerelease"
# SignPath Foundation şartı: indirme sayfasında kod imzalama politikası anılır (yalnız imzalı exe yayınlanırken)
if [ -n "$WINDOWS_EXE" ] && [ $UNSIGNED_EXE -eq 0 ]; then
    printf '\n## Code signing policy\n\nFree code signing provided by [SignPath.io](https://about.signpath.io), certificate by [SignPath Foundation](https://signpath.org). [Details](https://github.com/%s#code-signing-policy)\n' "$REPO" \
        | cat "$NOTES_FILE" - > "$OUT/github-notes.md"
    NOTES_FILE="$OUT/github-notes.md"
fi
# shellcheck disable=SC2086
gh release create "v$VERSION" $(for f in $assets $feeds; do printf '%s ' "$OUT/$f"; done) \
    --repo "$REPO" --title "vulu v$VERSION" --notes-file "$NOTES_FILE" $pre
echo "Yayında: v$VERSION"
