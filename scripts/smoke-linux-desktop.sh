#!/usr/bin/env bash
# Launch the packaged entry point on a private X server and session bus.
set -euo pipefail
launcher=$(realpath "${1:?usage: smoke-linux-desktop.sh PATH-TO-LAUNCHER}")
if [[ ${2:-} != --inside-xvfb ]]; then
  unset WAYLAND_DISPLAY WAYLAND_SOCKET
  exec timeout 90s dbus-run-session -- xvfb-run -a -s "-screen 0 1600x1000x24" \
    bash "$0" "$launcher" --inside-xvfb
fi
tmp=$(mktemp -d /tmp/inbound.XXXXXXXX)
export HOME="$tmp" XDG_RUNTIME_DIR="$tmp" XDG_CONFIG_HOME="$tmp/config" XDG_DATA_HOME="$tmp/data"
export XDG_CACHE_HOME="$tmp/cache" DOWNLOADMANAGER_INSTANCE="smoke-$$" DOWNLOADMANAGER_DATA="$tmp/state"
cli() { timeout 10s "$launcher" --cli "$@" --no-start; }
cleanup() {
  set +e
  kill "$ui" 2>/dev/null
  wait "$ui" 2>/dev/null
  cli host shutdown >/dev/null
  rm -rf "$tmp"
}
# A group-writable umask must not prevent the window opening on first launch.
umask 0002
"$launcher" --host --background >"$tmp/host.log" 2>&1 &
host_pid=$!
trap 'kill "$host_pid" 2>/dev/null || :; rm -rf "$tmp"' EXIT
for _ in {1..60}; do
  cli host status >/dev/null 2>&1 && break
  sleep 0.25
done
cli host status
[[ $(stat -c %a "$DOWNLOADMANAGER_DATA") == 700 ]]
"$launcher" &
ui=$!
trap cleanup EXIT

# A window can open while the UI is offline. Match its connected peer inode
# to the Host's accepted socket, excluding unrelated X11 and D-Bus traffic.
connected() {
  ss -Hxnp state established | awk -v pid="pid=$ui," -v dir="$tmp/inbound/DownloadManager-" '
    NF >= 5 && index($(NF-4), dir) == 1 { host[$(NF-3)] = 1 }
    index($0, pid) { peer[$(NF-1)] = 1 }
    END { for (inode in peer) if (inode in host) exit 0; exit 1 }'
}
for _ in {1..120}; do
  kill -0 "$ui" || { echo 'Rust window exited early' >&2; exit 1; }
  if xwininfo -name 'Inbound Download Manager' 2>/dev/null | grep 'Map State: IsViewable' >/dev/null && connected; then
    [[ $(readlink "/proc/$ui/exe") == */desktop/inbound-desktop ]]
    cli host status
    timeout 15s "$launcher" --page settings
    cli list
    connected
    echo "Rust window mapped and connected to the Linux Host."
    exit 0
  fi
  sleep 0.25
done
echo "No mapped Rust window with a live Host connection." >&2
xwininfo -root -tree >&2
cli host status >&2
exit 1
