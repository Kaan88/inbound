#!/usr/bin/env bash
# Disposable GitHub runners only. Open With targets the nested helper explicitly;
# never invoke --handler on/off, change a preference or submit the review.
set -euo pipefail
[[ ${GITHUB_ACTIONS:-} == true && ${INBOUND_RUNNER_ENVIRONMENT:-} == github-hosted && $(uname) == Darwin ]]
exec python3 - "${1:?expected packaged Inbound.app}" <<'PY'
from contextlib import closing, contextmanager
import fcntl, hashlib, json, os, pathlib, select, signal, subprocess, sys, tempfile, time

Path = pathlib.Path
contents = Path(sys.argv[1]).resolve(strict=True) / "Contents"
menu = contents / "Helpers/Inbound Menu.app"
launcher = contents / "MacOS/InboundLauncher"
visible = Path(os.environ["RUNNER_TEMP"]) / "visible"
window = contents / "Resources/window/inbound-desktop"
helper = menu / "Contents/MacOS/inbound-menu"
host = contents / "Resources/host/inbound-host"
magnet = "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567&dn=InboundSmoke"

def pids(binary):
    lines = subprocess.check_output(["ps", "-axww", "-o", "pid=,command="], text=True)
    result = []
    for line in lines.splitlines():
        parts = line.split(None, 1)
        if len(parts) == 2 and (parts[1] == str(binary) or parts[1].startswith(str(binary) + " ")):
            result.append(int(parts[0]))
    return result

def processes():
    return pids(window) + pids(helper) + pids(host)

def wait_for(check, description, timeout=40):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        result = check()
        if result:
            return result
        time.sleep(.2)
    raise RuntimeError(f"Timed out waiting for {description}; package PIDs: {processes()}")

def visible_pid():
    ids = pids(window)
    if len(ids) == 1 and subprocess.run([visible, str(ids[0])]).returncode == 0:
        return ids[0]

def run_case(root, mode, kind, source):
    print(f"Testing {mode} {kind}", flush=True)
    data = root / f"{mode}-{kind}"
    queue = data / "open-requests"
    data.mkdir(mode=0o700)
    queue.mkdir(mode=0o700)
    receipt = data / "torrent-review-smoke"
    overrides = {"DOWNLOADMANAGER_DATA": str(data),
                 "DOWNLOADMANAGER_INSTANCE": f"mac-{os.getpid()}-{data.name}",
                 "INBOUND_TORRENT_REVIEW_SMOKE": "1"}
    env = {**os.environ, **overrides}
    def cli(*args, stderr=None):
        return subprocess.check_output([launcher, "--cli", *args, "--no-start"], env=env, timeout=15, stderr=stderr)
    if mode == "running":
        # Mimic the interval after the Host has closed IPC but still owns state.
        def probe():
            return subprocess.run([host, "--desktop-lock-available"], env=env, timeout=15).returncode
        with (data / "host.lock").open("xb") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            if probe() != 3:
                raise RuntimeError("An unreachable but locked profile must stay blocked")
        if probe() != 0:
            raise RuntimeError("Profile did not become available after shutdown")
    if processes():
        raise RuntimeError("Expected a clean packaged application before launch")
    try:
        owner = None
        if mode == "running":
            subprocess.Popen([launcher], env=env)
            owner = wait_for(visible_pid, "original window")
            wait_for(lambda: len(pids(helper)) == 1, "Host's menu helper")
            # Seeing the window and helper does not prove the CLI can connect.
            # Retry only HostUnavailable, before dispatching the input once.
            original_helper, = pids(helper)
            # inbound-host also runs short-lived --desktop-socket queries
            # and competing startup attempts. The menu's parent owns state.
            original_host = int(subprocess.check_output(
                ["ps", "-p", str(original_helper), "-o", "ppid="], text=True))
            if original_host <= 1 or original_host not in pids(host):
                raise RuntimeError("Menu helper has no live packaged Host parent")
            def ready():
                if (pids(window) != [owner] or original_host not in pids(host)
                        or pids(helper) != [original_helper]):
                    raise RuntimeError("Original package processes changed before delivery")
                if pids(host) != [original_host]:
                    return False
                try:
                    cli("host", "status", stderr=subprocess.PIPE)
                    return True
                except subprocess.CalledProcessError as error:
                    if error.returncode != 3 or error.stderr.strip() != b"Inbound's background program is not running.":
                        print(error.stderr.decode(errors="replace"), file=sys.stderr)
                        raise
                    print("Original Host not yet reachable", flush=True)
                    return False
            wait_for(ready, "original Host accepting local CLI requests", 20)
            # The CLI alone only exercises one socket. Require Rust's Ready
            # notification after the snapshot and the second lane's hello.
            connected = data / "local-ready-smoke"
            def connected_window():
                pid = visible_pid()
                return pid if pid and connected.exists() and connected.read_text() == str(pid) else None
            if wait_for(connected_window, "initial Rust handshake") != owner:
                raise RuntimeError("Initial UI changed")
            key = f"mac-uid:{os.geteuid()}\nInstance:{overrides['DOWNLOADMANAGER_INSTANCE']}"
            expected_name = "DownloadManager-" + hashlib.sha256(key.encode()).hexdigest()[:16]
            path = Path(subprocess.check_output([host, "--desktop-socket"], env=env, text=True).strip())
            if path.stem != expected_name or not path.is_socket() or not path.with_name(expected_name + "-hello.sock").is_socket():
                raise RuntimeError("Host sockets do not match the stable account and instance identity")
            # Terminate only this fixture's UI, leaving its background processes alone.
            os.kill(owner, signal.SIGTERM)
            wait_for(lambda: not pids(window), "window exit")
            connected.unlink()
            if kind == "magnet":
                cli("host", "open")
            else:
                subprocess.Popen([launcher], env=env)
            previous = owner
            owner = wait_for(connected_window, "reopened Rust window connected to both sockets")
            if owner == previous or not wait_for(ready, "original Host alone after reopen", 20):
                raise RuntimeError("Reopening changed the Host or helper")
            print(f"Reopened UI {previous} -> {owner} with original Host {original_host} and menu {original_helper}", flush=True)
        if receipt.exists() or any(queue.iterdir()):
            raise RuntimeError("Unexpected existing review or request")

        # A second process can publish and drain a request between polls. Subscribe
        # before opening, then require a directory write AND the original UI's receipt.
        with closing(select.kqueue()) as events, queue_fd(queue) as fd:
            events.control([select.kevent(fd, filter=select.KQ_FILTER_VNODE,
                            flags=select.KQ_EV_ADD | select.KQ_EV_CLEAR,
                            fflags=select.KQ_NOTE_WRITE)], 0)
            delivered = int(subprocess.check_output([visible, "--open", menu, source], env=env, timeout=20))
            # Either the Host's helper or a new Services copy can receive the event.
            print(f"Launch Services selected helper PID {delivered}", flush=True)
            wait_for(lambda: receipt.exists() and receipt.stat().st_size, "drawn torrent review")
            pid = wait_for(visible_pid, "single visible review window")
            expected = f"{pid} {hashlib.sha256(source.encode()).hexdigest()}"
            if receipt.read_text().strip() != expected:
                raise RuntimeError("Review PID or input digest mismatch")
            if owner is not None and (pid != owner or not events.control([], 1, 2)):
                raise RuntimeError("The original running window did not receive a queued request")
        if any(queue.iterdir()) or (data / "mac-torrent-handler.json").exists():
            raise RuntimeError("Unconsumed request or unexpected handler registration")
        if json.loads(cli("list", "--json"))["jobs"] != []:
            raise RuntimeError("Review created a download")
        print(f"Verified {mode} {kind} review in PID {pid}", flush=True)
    finally:
        for pid in pids(window):
            try:
                os.kill(pid, signal.SIGTERM)
            except ProcessLookupError:
                pass
        if pids(host):
            cli("host", "shutdown")
        wait_for(lambda: not processes(), "package shutdown", 20)
        receipt.unlink(missing_ok=True)

@contextmanager
def queue_fd(queue):
    fd = os.open(queue, os.O_RDONLY)
    try:
        yield fd
    finally:
        os.close(fd)

with tempfile.TemporaryDirectory(dir=visible.parent) as tmp:
    root = Path(tmp).resolve()
    torrent = root / "Inbound smoke #1.torrent"
    torrent.write_bytes(b"d4:infod6:lengthi1e4:name5:x.bin12:piece lengthi16384e6:pieces20:"
                        + hashlib.sha1(b"x").digest() + b"ee")
    subprocess.run([visible, "--register", menu, magnet, torrent], check=True)
    for mode in ("cold", "running"):
        run_case(root, mode, "magnet", magnet)
        run_case(root, mode, "file", str(torrent))
PY
