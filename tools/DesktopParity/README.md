# Alternative B verification

From the worktree root, capture the approved HTML with Playwright, render
the Rust client area, then compare each state in the reference manifest:

```powershell
node tools/DesktopParity/capture-reference.mjs
cargo test --locked --manifest-path src/DownloadManager.Desktop.Rust/Cargo.toml
python tools/DesktopParity/compare.py --all
```

For a second set of captures at 150%, use these commands in PowerShell:

```powershell
$env:INBOUND_PARITY_150='1'
node tools/DesktopParity/capture-reference.mjs
cargo test --locked --manifest-path src/DownloadManager.Desktop.Rust/Cargo.toml --test render
python tools/DesktopParity/compare.py --root artifacts/desktop-parity-150 --all
Remove-Item Env:INBOUND_PARITY_150
```

These rasterize at 2400×1500 on both sides. They do not change Windows
display settings. The separate foreground probe accepts `--require-150`
alongside `--foreground --frost` to require 144 DPI and toolkit scale 1.5.
It waits up to 20 seconds for focus and rejects focus loss during sampling.

`artifacts/desktop-parity/diff` contains heatmaps, pairs and metrics. MAE
is mean absolute channel error; the thresholds count pixels by maximum
channel error. The Rust render fixtures are synthetic. The five server
captures exercise the native component over the shell without a paired
transport. Comparing all frames measures visual differences only. The C# contract
test runs `HostPipeServer`, Runtime and the HTTP engine with private
temporary state. After a transport restart it downloads a fixed 256 KiB
payload from the loopback test server, checks SHA-256, verifies a stale
removal is refused and removes the reviewed file. It does not run the
installed Host. The same fixture runs the TorBox adapter against a mock
API and CDN on loopback. It checks the Rust catalog selection, completed
file hash, absence of the other file and both stale and current removal.

On Windows, `cargo test --locked --test paired_contract -- --exact paired_contract`
from the Rust crate runs a private test copy beside the project-built Host.
`PairFixture` starts the authenticated Server and an HTTP source on loopback.
The test uses the Rust Servers, Smart Add and Queues actions, selects a server
folder, reconnects after a restart and starts the recovered queue. The fixture
checks the 256 KiB file hash before revoking the pairing. Both fixtures use
temporary state. These tests exercise component actions and transport, not
pointer input, a physical network or an external provider account.

For a framework-dependent parity build, run
`./scripts/publish.ps1 -RustDesktop -TorrentWorker <path-to-inbound-torrent.exe>`.
It stages `artifacts/rust-preview/app` separately from release packaging.
`DownloadManager.Desktop.WinUI.exe` in **that folder** is the hash-checked
Cargo binary under the existing Host/shortcut/association filename; this
mode skips XAML and `.pri` generation. Staging does not isolate user state
when launching the app. Use the test harnesses below for verification.

For isolated self-contained staging, supply the same worker to
`scripts/build-installer.ps1 -RustDesktop -NoFirefoxXpi` or
`scripts/package.ps1 -RustDesktop`. Run them sequentially (shared build
outputs). They emit local artifacts in `artifacts/rust-preview/installer`
and `artifacts/rust-preview/package` and refuse an existing preview.
The Rust publish also generates `RUST-DESKTOP-NOTICES.md` from the locked
Windows dependency tree. Setup and the zip use the normal installation
identity and paths: test installation only in a disposable VM.

From `src/DownloadManager.Desktop.Rust`, use the release tests for Phase 0:

```powershell
cargo test --locked --release --test render offscreen_redraw_500 -- --ignored --nocapture
cargo test --locked --release --test window -- --ignored --foreground --frost
cargo test --locked --test interactive -- --native-input
cargo test --locked --lib shell_folder_copy_and_cancel -- --ignored
cargo test --locked --release --test interactive -- --manual
```

1. **Window:** use a 150% display. Keep the synthetic benchmark focused for
   32 seconds. Record scale, frosted draws, idle wakes, active presents,
   median/worst cycles and any tearing. A flat run does not verify Mica.
   `Event::Wake` is an application callback, not an OS wake counter.
2. **Input:** `--native-input` posts key and character messages to the isolated
   fixture HWND and checks the editor after ABC and Backspace. This does not
   verify physical key translation or IME. The manual test skips desktop startup and IPC. Ctrl+N opens
   Smart Add. In the links box and a single-line field, compose CJK text
   and a dead-key accent at 100% and 150%. Verify candidate placement at
   the caret, commit once, cancel, and check repaint across monitors.
3. **Drag:** the Shell test exercises the production file data object against a
   disposable Windows folder drop target (cancel, copy and byte checks).
   For the full mouse interaction, dismiss Add. Drag `Inbound-drag-test.txt` to an empty
   Explorer folder. The copy should contain `Inbound Explorer drag test`.
   Start another drag and cancel with Esc. Verify hover, click, scrolling
   and Ctrl+K still respond. Closing the window checks that the test
   source survived, then removes that source; the Explorer copy is yours.

### Installed provider check (disposable offline Windows VM)

Publish `dotnet publish tools/DesktopParity/HostFixture -r win-x64 --self-contained true -p:UseAppHost=true -c Release -o artifacts/provider-qa`.
Copy that directory into the guest. After preview Setup, run `HostFixture.exe
--installed-qa <SHA256>` with the hash of the **staged** `installer-app/DownloadManager.Desktop.WinUI.exe`.
It checks the installed image and starts it against an isolated Runtime and
loopback TorBox mock. In My TorBox select Contract, Select none, check only
second.bin, Download selected. Enter `tick` in the fixture console, then
`verify` after completion. Delete Contract on the mock using the app, confirm,
then enter `finish`. Expect exit 0, one remote deletion and unchanged local
bytes. `quit` aborts. This check uses no external account.

For the account-change check, use a fresh installed-QA session. Review two
ordinary example.org file links and explicitly choose TorBox for one. Enter
`rotate` in the console before submitting. The provider selection must clear
and require a new route decision. Repeat with a synthetic magnet and a URL,
choosing This PC for the magnet and deselecting the URL. Rotate again, then
start just the magnet. Expect one local torrent and zero provider intents.
`rotate` again checks for no provider jobs or submissions. This fixture uses
an in-memory torrent worker, so it verifies routing, not peer transfers.

For keyboard QA start a separate `--installed-qa` session. Check the footer
before opening Remote files: the fixture restores one failed transfer with
execution disabled. Use Ctrl+K to stop Main and reopen the palette to start
it. Enter `waiting` in the console. Expect `PASS Waiting=3` and `running=True`.
Click Alpha, Shift+Down, Ctrl+A, Shift+F10: expect three selected items.
Escape, Ctrl+Space on Bravo, Shift+F10: expect two. Direct Delete with
Bravo deselected must not open a confirmation. Ctrl+T, Refresh, visit
Web Downloads and Usenet and return to Torrents: expect counts 4/0/0
and My TorBox 4. End this synthetic session with `quit` (abort exit code).
