"""Exercise the packaged Rust window against a real GTK URI receiver on Xvfb."""
from http.server import BaseHTTPRequestHandler, HTTPServer
import os
from pathlib import Path
import subprocess
import sys
from threading import Thread
import time

from test import Gtk, Gdk, xdotool, wait_for

data = b"Inbound row drag test\n"


class Fixture(BaseHTTPRequestHandler):
    def do_GET(self):
        self.send_response(200)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


def main(launcher):
    folder = Path(os.environ["HOME"])
    file = folder / "Row drag.txt"
    with HTTPServer(("127.0.0.1", 0), Fixture) as server:
        Thread(target=server.serve_forever, daemon=True).start()
        subprocess.run([launcher, "--cli", "add", f"http://127.0.0.1:{server.server_port}/row.txt",
                        "--name", file.name, "--dest", str(folder), "--wait", "--no-start"],
                       check=True, timeout=25)
        server.shutdown()
    assert file.read_bytes() == data
    window = xdotool("search", "--onlyvisible", "--name", "^Inbound Download Manager$")
    xdotool("windowmove", window, 0, 0, "windowfocus", window)
    time.sleep(0.8)
    xdotool("key", "Escape")
    time.sleep(0.3)
    dest = Gtk.Window(title="Inbound drop receiver")
    dest.set_default_size(240, 220)
    dest.move(1300, 400)
    dest.drag_dest_set(Gtk.DestDefaults.ALL, [Gtk.TargetEntry.new("text/uri-list", 0, 0)],
                       Gdk.DragAction.COPY)
    received, entered = [], []
    dest.connect("drag-motion", lambda *_: entered.append(True) or False)
    dest.connect("drag-data-received", lambda *args: received.append(args[4].get_uris()))
    dest.show_all()
    wait_for(dest.get_mapped, "Receiver not mapped")
    # Title, toolbar, filter bar, header, then the middle of the filename cell.
    xdotool("mousemove", 300, 172, "mousedown", 1)
    try:
        for x, y in [(318, 172), (500, 180), (1350, 500), (1400, 510)]:
            xdotool("mousemove", x, y)
            wait_for(lambda start=time.monotonic(): time.monotonic() - start > 0.12, "motion")
        wait_for(lambda: entered, "No XDND motion from completed row")
    finally:
        xdotool("mouseup", 1)
    wait_for(lambda: received, "No URI delivered")
    assert received == [[file.as_uri()]], received
    assert file.read_bytes() == data
    print("Packaged Rust row delivered the exact file URI to GTK and preserved the original.")


if __name__ == "__main__":
    main(sys.argv[1])
