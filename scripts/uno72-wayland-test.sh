#!/usr/bin/env bash
# UNO 7.2 WAYLAND TEST ONLY (branch claude/uno72-wayland-test, not for main or a release): builds a window-only AppImage
# of the Linux window on Uno's published master build (Uno.Sdk.Private 7.2.0-dev.33, global.json), which has the
# native Wayland host (Uno PR 25503, merged 2026-12-04). Unlike the 2026-11-15 D7.W trial, no private Uno build and no
# patch: these are Uno's own packages from nuget.org.
#
#   scripts/uno72-wayland-test.sh      -> artifacts/linux/Inbound-<version>-uno72-wayland-test-x86_64.AppImage
#
# The AppImage holds only the window: no Host, so it never registers a menu entry, sign-in start or link handler and
# owns no state. It connects to the Host of the normal Inbound, which must be running.
#   default                       Uno picks: the Wayland host when WAYLAND_DISPLAY is set, GPU drawing (Vulkan/GL ES)
#   DOWNLOADMANAGER_UNO_SOFTWARE=1  software drawing (either host)
#   WAYLAND_DISPLAY=              the X11 fallback through XWayland
# The window prints "Inbound window host: <type>" on stderr, so a run from a terminal shows which host it took.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
export PATH="$HOME/.dotnet:$PATH" DOTNET_ROOT="${DOTNET_ROOT:-$HOME/.dotnet}" DOTNET_CLI_TELEMETRY_OPTOUT=1
version="$(grep -oPm1 '(?<=<Version>)[^<]+' "$root/Directory.Build.props")-uno72-wayland-test"
out="$root/artifacts/linux"
appdir="$out/AppDir-uno72-wayland-test"
lib="$appdir/usr/lib/inbound"

rm -rf "$appdir"
mkdir -p "$lib/desktop"
dotnet publish "$root/src/DownloadManager.Desktop.Uno" -c Release -r linux-x64 --self-contained true \
  -p:PublishSingleFile=false -p:DebugType=none -o "$lib/desktop" -nologo -v q
for f in Uno.UI.dll Uno.UI.Runtime.Wayland.dll Uno.UI.Runtime.X11.dll; do
  [ -f "$lib/desktop/$f" ] || { echo "$f missing from the window" >&2; exit 1; }
done
install -m 644 "$root/THIRD-PARTY-NOTICES.md" "$lib/desktop/THIRD-PARTY-NOTICES.md"

cat > "$appdir/AppRun" <<'X'
#!/bin/sh
# Inbound Uno 7.2 Wayland TEST: only the window, on Uno 7.2.0-dev.33. It connects to the Host of your normal Inbound,
# which must be running. DOWNLOADMANAGER_UNO_SOFTWARE=1: software drawing. WAYLAND_DISPLAY=: the X11 fallback.
here="$(dirname "$(readlink -f "$0")")"
exec "$here/usr/lib/inbound/desktop/DownloadManager.Desktop.Uno" "$@"
X
chmod 755 "$appdir/AppRun"
cp "$root/assets/inbound-icon.png" "$appdir/inbound.png"
cat > "$appdir/inbound.desktop" <<X
[Desktop Entry]
Type=Application
Name=Inbound (Uno 7.2 Wayland test)
Comment=Download manager
Exec=inbound-uno72-wayland-test %U
Icon=inbound
Categories=Network;FileTransfer;
StartupWMClass=DownloadManager.Desktop.Uno
X
chmod -R a+rX "$appdir"
tool="${APPIMAGETOOL:-$(command -v appimagetool)}"
ARCH=x86_64 "$tool" --no-appstream "$appdir" "$out/Inbound-$version-x86_64.AppImage"
echo "Built $out/Inbound-$version-x86_64.AppImage"
