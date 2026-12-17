#!/usr/bin/env bash
# D7: builds the Linux AppImage (x86_64). The AppDir is always built; it is packed only when appimagetool is on PATH
# (or APPIMAGETOOL names it). Output: artifacts/linux/Inbound-<version>-x86_64.AppImage
#
# Layout inside the AppImage:
#   usr/lib/inbound/          inbound-host, DownloadManager.Cli, DownloadManager.NativeHost, DownloadManager.Server,
#                             inbound-torrent (the torrent worker)
#   usr/lib/inbound/desktop/  the Rust window (the Host looks for the window here)
#   AppRun                    --native-host | --cli | --host | --background (Host only) | (nothing: Host, then the window)
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
out="$root/artifacts/linux"
appdir="$out/AppDir"
lib="$appdir/usr/lib/inbound"
config="${CONFIGURATION:-Release}"
version="$(grep -oPm1 '(?<=<Version>)[^<]+' "$root/Directory.Build.props" 2>/dev/null || echo 0.0.0)"

# T1: the native torrent worker (native/torrent-worker/Dockerfile.build), next to inbound-host, which looks for it there.
worker="${TORRENT_WORKER:-$root/artifacts/torrent-worker/linux-x64/inbound-torrent}"
if [ ! -f "$worker" ]; then
  echo "The torrent worker $worker is missing. Build it with native/torrent-worker/Dockerfile.build, or set TORRENT_WORKER." >&2
  exit 1
fi

rm -rf "$appdir"
mkdir -p "$lib/desktop"
publish() {
  dotnet publish "$root/$1" -c "$config" -r linux-x64 --self-contained true -p:PublishSingleFile=false \
    -p:DebugType=none -o "$2" -nologo -v q
}
publish src/DownloadManager.Host.Linux "$lib"
publish src/DownloadManager.Cli "$lib"
publish src/DownloadManager.NativeHost "$lib"
publish src/DownloadManager.Server "$lib"
(cd "$root" && bash scripts/build-unix-desktop.sh linux-x64 "$lib/desktop")
test -x "$lib/desktop/inbound-desktop"
install -m 755 "$worker" "$lib/inbound-torrent"
bash "$root/native/linux-drag/build.sh" "$lib/inbound-drag"
# SITES.9: what others made that ships here; the window's About opens the copy next to it.
install -m 644 "$root/THIRD-PARTY-NOTICES.md" "$lib/THIRD-PARTY-NOTICES.md"

install -m 755 "$root/scripts/linux/AppRun.sh" "$appdir/AppRun"

cp "$root/assets/inbound-icon.png" "$appdir/inbound.png"
cat > "$appdir/inbound.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Inbound Download Manager
Comment=Download manager
Exec=inbound %U
Icon=inbound
Categories=Network;FileTransfer;
StartupWMClass=inbound-desktop
EOF

tool="${APPIMAGETOOL:-$(command -v appimagetool || true)}"
if [ -z "$tool" ]; then
  echo "AppDir built at $appdir; appimagetool not found, so no AppImage was packed."
  exit 0
fi
ARCH=x86_64 "$tool" --no-appstream "$appdir" "$out/Inbound-$version-x86_64.AppImage"
echo "Built $out/Inbound-$version-x86_64.AppImage"
