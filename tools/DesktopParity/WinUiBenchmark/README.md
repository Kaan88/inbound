# WinUI comparison for F0.2

Use the same switches on both clients. `--full-history` supplies 3,600
one-second samples per history reply (synthetic sawtooth before launch,
last tick rate per second thereafter; 32 MiB/s when frozen without a tick).
`--vary-rate` cycles each active job from 24 to 40 MiB/s in 2 MiB/s steps.
With neither flag the fixture serves a single sample and a steady rate.

Publish from the worktree root. Copy the whole `bench` directory and a separate
genuine unpackaged WinUI publish (`.exe`, `.dll`, `.pri` and dependencies)
to the test guest. The Rust preview uses the same executable name.

```powershell
dotnet publish tools/DesktopParity/WinUiBenchmark/WinUiBenchmark.csproj -c Release -r win-x64 --self-contained true -o artifacts/recycle-qa-1215/bench
```

In the guest's interactive desktop, for example:

```powershell
Q:\bench\WinUiBenchmark.exe Q:\winui\DownloadManager.Desktop.WinUI.exe --at 40 10
Q:\bench\WinUiBenchmark.exe Q:\rust\DownloadManager.Desktop.WinUI.exe --rust-sha256 <expected-exe-hash> --at 40 10
```

`--at X Y` sets the outer top-left in physical virtual-desktop pixels (default
`0 0`). For a secondary monitor beginning at x=1920, try `--at 1960 10`.
Negative coordinates work. Use 150% scaling and enough room for a 2400×1500
client plus borders. Keep the window focused and unobscured. The standard run
includes the expanded graph; `--graph-off` is a separate sensitivity check.

The fixture creates a private instance and temporary state, holds the Host
mutex and serves both client connections. WinUI uses two event pipes;
Rust uses one event pipe and one command-only hello pipe. Use separate
folders and the known SHA-256 of the Rust executable, not the installer.
Use the same graph setting on both runs. The fixture selects the first active
job via `--show-job`, checks the WinUI trace for the first 500-row frame
or waits for Rust to request that job's speed history, and warms up for four
seconds. Three rounds each freeze all 500 rows for five seconds, then advance
five downloads together by 16 MiB every 500 ms for five seconds. No payloads
are transferred. The fixture closes only its child and removes temporary state.

Exit 0 reports median/worst process and HWND-thread CPU milliseconds and
millions of cycles. Idle is per five seconds; active is per five-job update
(each interval divided by ten). Capture each window to verify the displayed
count, selection and progress separately. Compare like counters in the same
guest. Frozen active jobs still trigger inspector reads. The six global
history counts alternate frozen/active. Rust displays a sparkline even
with the drawer closed, so a five-second interval with no global history
reply invalidates its run. Zero CPU time can
reflect clock resolution. Event counts describe IPC writes, not observed
presentations. The clients differ in layout, theme and IPC processing;
this does not measure tearing or OS wakes. The separate Rust `window`
test measures synthetic in-process updates without the IPC client.
Discard nonzero exits, including lost foreground, invalid size/DPI, IPC failure
or deadlines missed by more than 100 ms.
