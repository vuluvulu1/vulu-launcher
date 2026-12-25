#!/bin/sh
# vulu tek satır kurulum (Linux):  curl -fsSL https://vuluvulu.com.tr/releases/rs/install.sh | sh
# Beslemeyi okur, dosyayı indirir, SHA-256'yı beslemedekiyle karşılaştırır ve `vulu --install --quiet` ile kurar.
# İmza doğrulaması burada yapılmaz (sh'de ECDSA yok): HTTPS + özet; sonraki her güncelleme imzalıdır.
# Deneme: VULU_UPDATE_FEED=http://127.0.0.1:5319/latest/vulu-linux.json sh tools/install.sh
set -eu

SITE_FEED="https://vuluvulu.com.tr/releases/rs/vulu-linux.json"
GITHUB_FEED="https://github.com/vuluvulu1/vulu-launcher/releases/latest/download/vulu-linux.json"

hata() { echo "vulu kurulumu: $*" >&2; exit 1; }

[ "$(uname -s)" = "Linux" ] || hata "bu betik yalnız Linux içindir"
[ "$(uname -m)" = "x86_64" ] || hata "yalnız x86_64 desteklenir ($(uname -m) bulundu)"
[ "$(id -u)" != "0" ] || hata "root olarak çalıştırma: vulu kullanıcı klasörüne kurulur; sıradan kullanıcıyla yeniden dene (sudo kullanma)"
command -v curl >/dev/null 2>&1 || hata "curl gerekli"
command -v sha256sum >/dev/null 2>&1 || hata "sha256sum gerekli"

tmpdir=$(mktemp -d) || hata "geçici klasör açılamadı"
# Çıkışta temizle; INT/TERM/HUP'ta da gerçekten dur (dash'te yalnız EXIT tuzağı sinyalde çıkışı sağlamaz)
trap 'rm -rf "$tmpdir"' EXIT
trap 'exit 130' INT TERM HUP

# curl: https adresleri yalnız https (yönlendirme dahil); düz http yalnız VULU_UPDATE_FEED açıkça verilmişse ve
# adres yerelse (127.0.0.1 / localhost) kabul edilir. Kullanım: getir <adres> <curl seçenekleri…>
getir() {
    adres=$1; shift
    case "$adres" in
        https://*) curl --proto '=https' --proto-redir '=https' "$@" "$adres" ;;
        http://127.0.0.1[:/]*|http://localhost[:/]*)
            [ -n "${VULU_UPDATE_FEED:-}" ] || hata "düz http yalnız VULU_UPDATE_FEED ile yerel denemede kabul edilir: $adres"
            curl "$@" "$adres" ;;
        *) hata "yalnız https adresleri kabul edilir: $adres" ;;
    esac
}

# Beslemeyi getirir: VULU_UPDATE_FEED verilmişse yalnız o, yoksa site, olmazsa GitHub.
feed=""
if [ -n "${VULU_UPDATE_FEED:-}" ]; then
    feed="$VULU_UPDATE_FEED"
    getir "$feed" -fsSL -o "$tmpdir/feed.json" || hata "besleme indirilemedi: $feed"
else
    for f in "$SITE_FEED" "$GITHUB_FEED"; do
        if getir "$f" -fsSL -o "$tmpdir/feed.json"; then feed="$f"; break; fi
    done
    [ -n "$feed" ] || hata "besleme indirilemedi (site ve GitHub yedeği)"
fi

# JSON'dan alan okur (python3 yok): ilk eşleşen satırdaki değer.
alan() {
    sed -n "s/.*\"$1\"[[:space:]]*:[[:space:]]*\"\\([^\"]*\\)\".*/\\1/p" "$tmpdir/feed.json" | head -n 1
}
asset=$(alan asset)
sha=$(alan sha256)
version=$(alan version)
[ -n "$asset" ] && [ -n "$sha" ] || hata "besleme eksik bilgi içeriyor"

# Paket adresi: mutlak ise olduğu gibi, değilse beslemenin klasörüne göre.
case "$asset" in
    http://*|https://*) url="$asset" ;;
    /*) url="$(printf '%s' "$feed" | sed 's|^\([a-z]*://[^/]*\).*|\1|')$asset" ;;
    *) url="$(printf '%s' "${feed%%[?#]*}" | sed 's|[^/]*$||')$asset" ;;
esac

echo "Gizlilik politikası: https://github.com/vuluvulu1/vulu-launcher/blob/main/PRIVACY.md"
echo "vulu ${version:-?} indiriliyor: $url"
tmp="$tmpdir/vulu"
getir "$url" -fL --progress-bar -o "$tmp" || hata "indirilemedi: $url"
echo "$sha  $tmp" | sha256sum -c - >/dev/null 2>&1 || hata "SHA-256 tutmadı; dosya bozuk ya da değiştirilmiş, kurulmadı"
chmod +x "$tmp"
"$tmp" --install --quiet
