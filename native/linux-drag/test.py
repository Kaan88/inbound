"""Isolated X11 smoke test: real GTK URI drop, dismissal and cancellation."""
import base64
import os
from pathlib import Path
import select
import subprocess
import sys
import tempfile
import time

import gi

gi.require_version("Gdk", "3.0")
gi.require_version("Gtk", "3.0")
from gi.repository import Gdk, Gtk


def xdotool(*args):
    return subprocess.check_output(("xdotool", *map(str, args)), text=True, timeout=5).strip()


def window_center(window):
    geometry = dict(line.split("=", 1) for line in
                    xdotool("getwindowgeometry", "--shell", window).splitlines())
    return (int(geometry["X"]) + int(geometry["WIDTH"]) // 2,
            int(geometry["Y"]) + int(geometry["HEIGHT"]) // 2)


def wait_for(condition, message, timeout=8):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        while Gtk.events_pending():
            Gtk.main_iteration_do(False)
        if condition():
            return
        time.sleep(0.01)
    raise AssertionError(message)


def request(path):
    return base64.b64encode(os.fsencode(path)) + b"\n"


def reject(helper, payload):
    result = subprocess.run([helper], input=payload, capture_output=True, timeout=5)
    assert result.returncode != 0 and result.stdout == b"", result


def start(proc, file):
    proc.stdin.write(request(file))
    proc.stdin.close()
    assert select.select([proc.stdout], [], [], 8)[0], "No reply from tile"
    assert proc.stdout.readline() == b"READY\n"
    return xdotool("search", "--onlyvisible", "--name", "^Inbound Download Manager - drag file$")


def main(helper):
    subprocess.run([helper, "--probe"], stdin=subprocess.DEVNULL, check=True, timeout=5)
    probe_env = dict(os.environ, DISPLAY="invalid")
    assert subprocess.run([helper, "--probe"], stdin=subprocess.DEVNULL, env=probe_env,
                          timeout=5).returncode != 0

    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp).resolve()
        file = folder / "ş ü # %.txt"
        file.write_text("drag fixture", encoding="utf-8")
        hardlink = folder / "hardlink"
        hardlink.hardlink_to(file)
        reject(helper, request(hardlink))
        hardlink.unlink()
        symlink = folder / "file-link"
        symlink.symlink_to(file)
        dirlink = folder / "folder-link"
        dirlink.symlink_to(folder, target_is_directory=True)
        fifo = folder / "fifo"
        os.mkfifo(fifo)
        for invalid in (
            b"bad base64!\n", b"AAAA\n", b"", b"A" * 6000 + b"\n",
            request(b"/non-utf8-\xff"), request(str(file) + "\0suffix"),
            request("relative.txt"), request("file://server/path"),
            request(folder), request(symlink), request(dirlink / file.name),
            request(fifo), request(folder / "absent"), request(file).rstrip(b"\n"),
            request(file) + request(file),
        ):
            reject(helper, invalid)

        dest = Gtk.Window(title="Inbound native drag test receiver")
        dest.move(620, 200)
        dest.set_default_size(240, 160)
        targets = [Gtk.TargetEntry.new("text/uri-list", 0, 0)]
        dest.drag_dest_set(Gtk.DestDefaults.ALL, targets, Gdk.DragAction.COPY)
        received = []
        entered = []
        mapped = []
        dest.connect("map-event", lambda *_: mapped.append(True) or False)
        dest.connect("drag-motion", lambda *_: entered.append(True) or False)
        dest.connect("drag-data-received", lambda *args: received.append(args[4].get_uris()))
        dest.show_all()
        wait_for(lambda: mapped, "GTK drop receiver did not map")
        destination = xdotool("search", "--onlyvisible", "--name", f"^{dest.get_title()}$")
        target_x, target_y = window_center(destination)

        for action in ("drop", "dismiss", "cancel", "move-only", "focus", "idle"):
            xdotool("mousemove", 220, 250)
            with subprocess.Popen([helper], stdin=subprocess.PIPE, stdout=subprocess.PIPE) as proc:
                try:
                    window = start(proc, file)
                    xdotool("windowfocus", window)
                    if action == "focus":
                        # Match the Windows grace period for browsers reclaiming focus at startup.
                        time.sleep(1.6)
                        xdotool("windowfocus", destination)
                    elif action == "dismiss":
                        xdotool("key", "Escape")
                    elif action in ("drop", "cancel", "move-only"):
                        if action == "move-only":
                            dest.drag_dest_set(Gtk.DestDefaults.ALL, targets, Gdk.DragAction.MOVE)
                        entered.clear()
                        source_x, source_y = window_center(window)
                        xdotool("mousemove", source_x - 20, source_y, "sleep", 0.1,
                                "mousedown", 1, "sleep", 0.1,
                                "mousemove", source_x + 20, source_y, "sleep", 0.15,
                                "mousemove", target_x, target_y, "sleep", 0.1,
                                "mousemove", target_x + 10, target_y)
                        if action == "move-only":
                            xdotool("mouseup", 1)
                        else:
                            wait_for(lambda: entered, "No GTK drag reached the receiver")
                        if action == "drop":
                            xdotool("mouseup", 1)
                            wait_for(lambda: received, "No file URI received")
                        elif action == "cancel":
                            xdotool("key", "Escape", "mouseup", 1)
                    started = time.monotonic()
                    wait_for(lambda: proc.poll() is not None, f"Tile stayed open after {action}",
                             timeout=35 if action == "idle" else 8)
                    if action == "idle":
                        assert time.monotonic() - started >= 28, "Tile timed out too early"
                    assert proc.returncode == 0 and proc.stdout.read() == b"", action
                finally:
                    if proc.poll() is None:
                        proc.kill()
        assert received == [[file.as_uri()]], received
        assert file.read_text(encoding="utf-8") == "drag fixture"
        print("Native GTK drag: display probe, request validation, copy-only drop and dismissal passed")


if __name__ == "__main__":
    main(sys.argv[1])
