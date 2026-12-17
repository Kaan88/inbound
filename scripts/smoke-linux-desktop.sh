#!/usr/bin/env bash
# Launch the packaged entry point on a private X server and session bus.
set -euo pipefail
launcher=$(realpath "${1:?usage: smoke-linux-desktop.sh PATH-TO-LAUNCHER}")
if [[ ${2:-} != --inside-xvfb ]]; then
  unset WAYLAND_DISPLAY WAYLAND_SOCKET
  exec timeout 120s dbus-run-session -- xvfb-run -a -s "-screen 0 1600x1000x24" \
    bash "$0" "$launcher" --inside-xvfb "${2:-}"
fi
tmp=$(mktemp -d /tmp/inbound.XXXXXXXX)
export HOME="$tmp" XDG_RUNTIME_DIR="$tmp" XDG_CONFIG_HOME="$tmp/config" XDG_DATA_HOME="$tmp/data"
export XDG_CACHE_HOME="$tmp/cache" DOWNLOADMANAGER_INSTANCE="smoke-$$" DOWNLOADMANAGER_DATA="$tmp/state"
cli() { timeout 10s "$launcher" --cli "$@" --no-start; }
cleanup() {
  set +e
  kill "$ui" 2>/dev/null
  wait "$ui" 2>/dev/null || : # GIO launches are not shell children.
  cli host shutdown >/dev/null
  rm -rf "$tmp"
}
# Registration is deliberately disabled with a data override. Use a fresh
# XDG profile and private bus for this Host, then restart in smoke mode.
trap 'rm -rf "$tmp"' EXIT
if [[ ${3:-} == --torrent-dispatch ]]; then
  export INBOUND_TORRENT_LOOPBACK_ONLY=1 INBOUND_TORRENT_REVIEW_SMOKE=1
  export XDG_CURRENT_DESKTOP=generic LC_ALL=C
  unset APPIMAGE APPDIR INBOUND_TORRENT_WORKER
  profile="$XDG_DATA_HOME/Inbound Download Manager"
  mkdir -m 700 -p "$profile" "$XDG_CONFIG_HOME"
  mkdir -p "$XDG_CONFIG_HOME/google-chrome" "$XDG_CONFIG_HOME/microsoft-edge" "$HOME/.mozilla"
  printf '%s\n' '{"torrentsEnabled":true,"torrentHandler":true}' > "$profile/settings.json"
  entry="$XDG_DATA_HOME/applications/inbound-torrent.desktop"
  (
    unset DOWNLOADMANAGER_DATA DOWNLOADMANAGER_INSTANCE
    "$launcher" --host --background >"$tmp/register.log" 2>&1 &
    registration=$!
    trap 'kill "$registration" 2>/dev/null || :; wait "$registration" || :' EXIT
    for _ in {1..100}; do
      kill -0 "$registration"
      if [[ -s $entry ]] && ! grep -q '^X-Inbound-Defaults-Pending=' "$entry"; then break; fi
      sleep 0.2
    done
    grep -F -- ' --open-torrent %u' "$entry"
    if grep -q '^X-Inbound-Defaults-Pending=' "$entry"; then
      echo 'xdg-mime registration still pending' >&2
      exit 1
    fi
    for type in x-scheme-handler/magnet application/x-bittorrent; do
      # Check the resolver that will actually launch the desktop entry.
      gio mime "$type" | sed -n '1p' | grep -F 'inbound-torrent.desktop'
    done
    cli host status --json > "$tmp/status.json"
    python3 - "$profile" "$tmp/status.json" <<'PY'
import json, os, pathlib, sys
status = json.loads(pathlib.Path(sys.argv[2]).read_text())
assert status["nativeHostRegistered"] is True and status["browserIntegration"] == "on"
launcher = pathlib.Path(sys.argv[1]) / "bin/inbound-native-host"
assert os.access(launcher, os.X_OK)
config = pathlib.Path(os.environ["XDG_CONFIG_HOME"])
for folder, key in [(config / b / "NativeMessagingHosts", "allowed_origins")
                    for b in ("google-chrome", "microsoft-edge")] + [
                    (pathlib.Path.home() / ".mozilla/native-messaging-hosts", "allowed_extensions")]:
    path, = folder.glob("*.json")
    data = json.loads(path.read_text())
    assert data["path"] == str(launcher) and data["type"] == "stdio" and data[key]
    expected = ({"inbound-bridge@kaan88"} if key == "allowed_extensions" else {
        "chrome-extension://olhbcdbjdnfoiinllnlpandggadfabfm/",
        "chrome-extension://ifoagddcenmjpbklkhghbdmgplldcdci/"})
    assert expected <= set(data[key])
print("Verified Chrome, Edge and Firefox manifests and executable launcher.")
PY
    cli host shutdown
    wait "$registration"
    trap - EXIT
  )
fi
if [[ ${3:-} == --row-drag ]]; then
  # Keep the first row at a predictable position and the delayed CLI
  # completion dialog out of the pointer gesture.
  mkdir -m 700 "$DOWNLOADMANAGER_DATA"
  printf '%s\n' '{"browserIntegrationEnabled":false,"showCompletionDialog":false}' > "$DOWNLOADMANAGER_DATA/settings.json"
fi
# A group-writable umask must not prevent the window opening on first launch.
umask 0002
if [[ ${3:-} != --torrent-dispatch ]]; then
  "$launcher" --host --background >"$tmp/host.log" 2>&1 &
  host_pid=$!
  trap 'kill "$host_pid" 2>/dev/null || :; rm -rf "$tmp"' EXIT
  for _ in {1..60}; do
    cli host status >/dev/null 2>&1 && break
    sleep 0.25
  done
  cli host status
  [[ $(stat -c %a "$DOWNLOADMANAGER_DATA") == 700 ]]
fi
if [[ ${3:-} == --torrent-dispatch ]]; then
  receipt="$DOWNLOADMANAGER_DATA/torrent-review-smoke"
  review() {
    local digest
    digest=$(printf %s "$1" | sha256sum)
    for _ in {1..100}; do
      if [[ -s $receipt && $(cat "$receipt") == "$ui ${digest%% *}" ]]; then
        return
      fi
      sleep 0.1
    done
    echo "Missing torrent review in the original window (PID $ui)" >&2
    return 1
  }
  magnet='magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567'
  torrent="$tmp/Inbound fixture.torrent"
  printf '%s' 'd4:infod6:lengthi1e4:name1:x12:piece lengthi16384e6:pieces20:01234567890123456789ee' > "$torrent"
  first=$magnet
  second=$torrent
  if [[ $launcher == *.AppImage ]]; then
    grep -F -- "$launcher" "$entry"
    first=$torrent
    second=$magnet
  fi
  # No Host or window running. The registered handler must start both.
  trap 'cli host shutdown >/dev/null 2>&1 || :; rm -rf "$tmp"' EXIT
  gio open "$first"
  window=$(timeout 15s xdotool search --sync --onlyvisible --name '^Inbound Download Manager$')
  ui=$(xdotool getwindowpid "$window")
  [[ $ui =~ ^[1-9][0-9]*$ && $(readlink "/proc/$ui/exe") == */desktop/inbound-desktop ]]
  grep -zFxq "DOWNLOADMANAGER_DATA=$DOWNLOADMANAGER_DATA" "/proc/$ui/environ"
  trap cleanup EXIT
  review "$first"
  [[ $(stat -c %a "$DOWNLOADMANAGER_DATA") == 700 ]]
  echo "Cold handler review confirmed on PID $ui."
  xdotool windowfocus --sync "$window" key Escape
  rm "$receipt"
  gio open "$second"
  review "$second"
  [[ $(xdotool getwindowpid "$window") == "$ui" ]]
  xdotool windowfocus --sync "$window" key Escape
  cli list --json | python3 -c 'import json,sys; assert json.load(sys.stdin)["jobs"] == []'
  [[ $(xdotool search --onlyvisible --name '^Inbound Download Manager$') == "$window" ]]
  echo 'XDG opened a magnet and a local torrent for review in the same Rust window.'
else
  "$launcher" &
  ui=$!
  trap cleanup EXIT
fi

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
    if [[ ${3:-} == --row-drag ]]; then
      /usr/bin/python3 "$(dirname "$0")/../native/linux-drag/row.py" "$launcher"
    fi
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
