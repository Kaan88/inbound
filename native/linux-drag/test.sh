#!/usr/bin/env bash
# No real desktop or downloads are touched. Run with GTK 3, PyGObject, Xvfb and xdotool installed.
set -euo pipefail
src="$(cd "$(dirname "$0")" && pwd)"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
bash "$src/build.sh" "$tmp/inbound-drag"
NO_AT_BRIDGE=1 GDK_BACKEND=x11 xvfb-run -a -s '-screen 0 1024x768x24' \
  /usr/bin/python3 "$src/test.py" "$tmp/inbound-drag"
