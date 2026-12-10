#!/usr/bin/env bash
# Canlıya hiçbir şey yüklemeden kurulumu ve güncellemeyi bu bilgisayarda dener: artifacts/release klasörünü
# http://127.0.0.1:5319 üzerinden sunar. Launcher VULU_UPDATE_FEED ile bu adresi kullanır:
#
#   tools/publish-release.sh --version 0.40.0 --notes-file notlar.md --local
#   tools/local-test.sh                     # bu pencere açık kalsın
#   VULU_UPDATE_FEED=http://127.0.0.1:5319/latest/vulu-linux.json sh tools/install.sh
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
PORT="${1:-5319}"
echo "Yayında: http://127.0.0.1:$PORT/latest/vulu-linux.json (Ctrl+C ile kapanır)"
exec python3 -I -m http.server "$PORT" --bind 127.0.0.1 --directory "$ROOT/artifacts/release"
