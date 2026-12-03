#!/usr/bin/env bash
# Sunucuya sürüm yüklemeden kurulumu ve güncellemeyi bu bilgisayarda dener (local-test.ps1'in Linux karşılığı).
# artifacts/release'i http://localhost:5318 üzerinden yayınlar. Kurulum programı, Updater ve launcher
# VULU_UPDATE_FEED ortam değişkeniyle açılırsa vulu sunucusu yerine buradaki sürümü kullanır:
#
#   tools/publish-release.sh --version 0.30.0 --notes "Deneme" --local --only linux
#   tools/local-test.sh                     # bu pencere açık kalsın
#   VULU_UPDATE_FEED=http://localhost:5318/latest/release-linux.json artifacts/release/latest/vulu-launcher-setup-x86_64.AppImage
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
PORT="${1:-5318}"
echo "Yayında: http://localhost:$PORT/latest/release-linux.json (Ctrl+C ile kapanır)"
exec python3 -I -m http.server "$PORT" --bind 127.0.0.1 --directory "$ROOT/artifacts/release"
