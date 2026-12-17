#!/usr/bin/env bash
# The window runs beside the existing per-user .NET Host.
set -euo pipefail
case "${1-}" in
  linux-x64) target=x86_64-unknown-linux-gnu ;;
  osx-x64) target=x86_64-apple-darwin ;;
  osx-arm64) target=aarch64-apple-darwin ;;
  *) echo "Expected linux-x64, osx-x64 or osx-arm64" >&2; exit 2 ;;
esac
mkdir -p "${2:?missing window directory}"
out=$(cd "$2" && pwd)
cd "$(dirname "$0")/.."
manifest=src/DownloadManager.Desktop.Rust/Cargo.toml
cargo fetch --locked --manifest-path "$manifest" --target "$target"
binary=$(cargo build --manifest-path "$manifest" --bin inbound-desktop --release --locked --target "$target" --message-format=json-render-diagnostics |
  python3 -c 'import json,sys
rows = map(json.loads, sys.stdin)
files = [r["executable"] for r in rows if r["reason"] == "compiler-artifact" and r["target"]["name"] == "inbound-desktop" and r.get("executable")]
if len(files) != 1: sys.exit("Expected one Rust desktop executable")
print(files[0])')
install -m 755 "$binary" "$out/inbound-desktop"
cmp "$binary" "$out/inbound-desktop"
python3 scripts/rust-unix-notices.py "$target" "$out"
install -m 644 THIRD-PARTY-NOTICES.md "$out/THIRD-PARTY-NOTICES.md"
printf '\n' >> "$out/THIRD-PARTY-NOTICES.md"
cat "$out/RUST-DESKTOP-NOTICES.md" >> "$out/THIRD-PARTY-NOTICES.md"
