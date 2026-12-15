# Alternative B verification

From the worktree root, capture the approved HTML with Playwright, render
the Rust client area, then compare the two implemented test scenes:

```powershell
node tools/DesktopParity/capture-reference.mjs
cargo test --locked --manifest-path src/DownloadManager.Desktop.Rust/Cargo.toml
python tools/DesktopParity/compare.py main-http main-torrent
```

`artifacts/desktop-parity/diff` contains heatmaps, pairs and metrics. MAE
is mean absolute channel error; the thresholds count pixels by maximum
channel error. The Rust render fixtures are synthetic. The C# contract
test runs `HostPipeServer` and Runtime with private temporary state, no
transfers, and a transport restart. It does not run the installed Host.

From `src/DownloadManager.Desktop.Rust`, use the release tests for Phase 0:

```powershell
cargo test --locked --release --test render offscreen_redraw_500 -- --ignored --nocapture
cargo test --locked --release --test window -- --ignored --foreground --frost
cargo test --locked --release --test interactive -- --manual
```

1. **Window:** use a 150% display. Keep the synthetic benchmark focused for
   32 seconds. Record scale, frosted draws, idle wakes, active presents,
   median/worst cycles and any tearing. A flat run does not verify Mica.
   `Event::Wake` is an application callback, not an OS wake counter.
2. **Input:** the manual test skips desktop startup and IPC. Ctrl+N opens
   Smart Add. In the links box and a single-line field, compose CJK text
   and a dead-key accent at 100% and 150%. Verify candidate placement at
   the caret, commit once, cancel, and check repaint across monitors.
3. **Drag:** dismiss Add. Drag `Inbound-drag-test.txt` to an empty
   Explorer folder. The copy should contain `Inbound Explorer drag test`.
   Start another drag and cancel with Esc. Verify hover, click, scrolling
   and Ctrl+K still respond. Closing the window checks that the test
   source survived, then removes that source; the Explorer copy is yours.
