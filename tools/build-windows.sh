#!/usr/bin/env bash
# Fedora'dan Windows (x86_64-pc-windows-msvc) derlemesi, cargo-xwin ile.
# Gerekenler: clang lld llvm (dnf), cargo install cargo-xwin. İlk çalıştırmada MSVC CRT + Windows SDK
# başlıkları ~/.cache/cargo-xwin altına indirilir (Microsoft lisansını kabul etmiş sayılırsınız).
set -euo pipefail
cd "$(dirname "$0")/.."
PROFILE="${PROFILE:-release}"
cargo xwin build --profile "$PROFILE" --target x86_64-pc-windows-msvc -p vulu -p vulu-cli -p vulu-admin "$@"
OUT="target/x86_64-pc-windows-msvc/$PROFILE"
file "$OUT/vulu.exe" "$OUT/vulu-cli.exe" "$OUT/vulu-admin.exe"
ls -l "$OUT/vulu.exe" "$OUT/vulu-cli.exe" "$OUT/vulu-admin.exe"
