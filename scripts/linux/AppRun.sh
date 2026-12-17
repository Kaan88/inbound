#!/bin/sh
here="$(dirname "$(readlink -f "$0")")"
lib="$here/usr/lib/inbound"
export DOWNLOADMANAGER_UI="$lib/desktop/inbound-desktop"
case "$1" in
  --native-host) shift; exec "$lib/DownloadManager.NativeHost" "$@" ;;
  --cli) shift; exec "$lib/DownloadManager.Cli" "$@" ;;
  --host) shift; exec "$lib/inbound-host" "$@" ;;
  # The sign-in start (the autostart entry's "<AppImage> --background"): only the Host, no window. exec keeps this the
  # started process and keeps the AppImage mount alive for as long as the Host runs.
  --background) exec "$lib/inbound-host" "$@" ;;
esac
# A second Host asks the running one and exits, so this is safe when it already runs.
setsid -f "$lib/inbound-host" >/dev/null 2>&1 </dev/null
exec "$DOWNLOADMANAGER_UI" "$@"
