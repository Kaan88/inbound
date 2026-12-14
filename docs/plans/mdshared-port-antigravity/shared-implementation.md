# Shared Implementation Architecture (Alternative B)

Non-widget engineering work required to replace `src/DownloadManager.Desktop.WinUI` with the Alternative B Rust frontend built on `markdown-shared-rs` (`0588e518`).

---

## 1. Rust IPC Client & Server Switching

The Rust frontend is strictly a client of `DownloadManager.Host` (and optionally a remote `DownloadManager.Server`), following `docs/new-frontend-guide.md` and `docs/ipc-protocol.md`.

### 1.1 Pipe Naming & Security (`PipeNames`, `PipeOwner`)
- **Pipe name (`src/DownloadManager.Contracts/Protocol.cs:324-345`):**
  - Identity string: `"{UserDomainName}\\{UserName}"` (from `GetUserNameExW` / `LookupAccountSidW`), plus `"\nInstance:{trimmed}"` when both `DOWNLOADMANAGER_INSTANCE` and `DOWNLOADMANAGER_DATA` are non-empty.
  - Pipe name: `\\.\pipe\DownloadManager-<first 8 bytes of SHA-256(identity) as lowercase hex>`.
  - Hello pipe: `\\.\pipe\DownloadManager-<hash>-hello` (used for secondary connections that ask for `snapshot: false, events: false`).
- **Owner SID verification (`Protocol.cs:357-393`):**
  - Immediately after `CreateFileW` opens the pipe handle, call `GetSecurityInfo(handle, SE_KERNEL_OBJECT, OWNER_SECURITY_INFORMATION, ...)` and compare the pipe's owner SID against both `TokenUser` and `TokenOwner` of the current process token (`GetTokenInformation`). Reject and close if neither matches (prevents another Windows user from squatting the pipe name while still allowing an elevated client to reach a non-elevated Host).

### 1.2 Wire Framing & Protocol Mirroring
- **Framing (`Protocol.cs:256-322`):** 4-byte little-endian `u32` byte length (`1..=8_388_608`), followed by UTF-8 JSON (`serde` / `serde_json`).
- **Envelope:** `{ "v": 1, "type": "...", "id": "<uuid-n>", "replyTo"?: "...", "payload"?: { ... } }`, camelCase keys, skip `None` on serialize, ignore unknown fields and unknown message `type`s on deserialize.
- **DTOs & Rules Port:** Outside .NET, the ~26 UI-free C# rule files (~6.7k LOC: `SelectionCommands`, `ListColumns`, `FileMenuRules`, `Torrent*Rules`, `Sites*Rules`, `RemoteRules`, `UpdateDialogFlow`, `WhatsNewRules`, etc.) and `DownloadManager.Contracts` DTOs (`Dtos.cs`, `RemoteDtos.cs`, `SiteDtos.cs`, `SiteTransferDtos.cs`) must be mirrored in a UI-free Rust crate (`inbound-core-ui` / `inbound-ipc`) so they stay unit-testable headless.

### 1.3 Connection Topology, Reconnect & Coalescing
- **Async runtime:** Run a small background `tokio` (multi-threaded or current-thread) or `std::thread` overlapped-I/O worker communicating with the `winit` UI thread via `mdshared_ui::host::Proxy::send` (wakes the `ControlFlow::Wait` loop only when state actually changes). Never block the UI thread on I/O.
- **Dual connections (`docs/new-frontend-guide.md:31-33`):**
  - **Main pipe** (`DownloadManager-<hash>`): receives `server.hello` (protocol version, `capabilities` set, `hostKind`), `jobs.snapshot`, then live `job.event`, `groups.changed`, `settings.changed`, `remote.changed`, `sites.changed`, `webui.changed`, `update.*`, `extensions.seen`, `host.exiting`.
  - **Secondary hello-pipe connections** (`DownloadManager-<hash>-hello` with `client.hello { snapshot: false, events: false, role: "desktop" }`): used for network-bound commands (`remote.*`, `sites.browse`, `sites.test`, `sites.probe`, `job.refreshUrl`, `file.metadata`, `torrent.inspect`). Closing the handle cancels an in-flight `sites.browse` or `sites.rclone.install`.
- **Event coalescing:** Mirror `EventCoalescer.cs` on the IPC worker — coalesce rapid progress events per job and flush UI updates at **1–2 Hz** (plus immediate flush on state transitions), minimizing `softbuffer` repaints.
- **Reconnect:** On EOF or pipe error, transition connection state to `Not connected: <err>`, keep the last known list visible (dimmed if remote; never show an empty-list state for a lost pipe), and retry with bounded backoff (`500 ms` -> `5 s`). On `host.exiting`, exit cleanly.

### 1.4 Switching to Another Inbound Server
- **Transport:** Saved servers (`servers.json` / `ServerStore.cs`) talk over HTTP(S) WebSocket (`/api/ipc`) using `tokio-tungstenite` (or `mdshared-fetch` + WebSocket). Enforce HTTPS unless `allowHttp` is explicitly opted in for that server.
- **Secret storage:** Seal paired server bearer tokens with Windows DPAPI (`CryptProtectData` / `CryptUnprotectData` with `CRYPTPROTECT_UI_FORBIDDEN`, matching `DpapiSecretProtector.cs` so existing saved servers remain readable!).
- **Dual active connections:** While viewing a managed server, keep the local Host connection alive in the background so `Web UI on this PC`, `Remote files on this PC`, `This PC` Options pages, and `Ctrl+0` instant switch-back work even if the remote server is unreachable.

---

## 2. System Tray & Notifications

- **Tray stays in `DownloadManager.Host`:** Per `CLAUDE.md:126` and `docs/new-frontend-guide.md:3,18`, the background Host owns the tray icon (`DownloadManager.Tray`). Closing the Rust window exits the UI process completely (zero idle CPU/RAM while downloads continue in the Host). `mdshared-ui::tray` (`crates/mdshared-ui/src/tray/win.rs`) is therefore **not needed** for the Windows UI port.
- **Notifications:** The Host already emits Windows completion and update notifications. If the Rust window ever needs to emit a direct toast (e.g., for local UI diagnostics), `mdshared-ui::notify` (feature `notify`, WinRT `ToastNotificationManager` under an HKCU AppUserModelID) is ready on Windows and Linux (and `Unsupported` on macOS, `crates/mdshared-ui/Cargo.toml:168-172`).

---

## 3. Dragging a File Out to Explorer & Shell Open / Reveal

- **Dragging a file out to Explorer:**
  - `winit 0.30.13` and `markdown-shared-rs` (`0588e518`) do **not** support outbound OS file drag (`docs/CATALOGUE.md:137`, `ROADMAP.md` L8 open).
  - **Alternative B route (`C5`):** Implement `mdshared_ui::platform::drag_out::start_file_drag` using Win32 OLE (`OleInitialize`, custom COM `IDataObject` serving `CF_HDROP` via `DROPFILES` + `IDropSource`, calling `DoDragDrop`). Because `DoDragDrop` pumps a nested Win32 modal loop, call `mdshared_ui::press::let_go_all` immediately on return so no widget stays stuck in a pressed state.
  - **Host fallback:** For a single completed download on the local Host, `job.drag` (`Protocol.cs:58-65`) remains available as a fallback if needed.
- **Shell Open / Reveal / Open With / Recycle Bin:**
  - For downloads, send `job.open` and `job.reveal` to the Host (`Protocol.cs:50-56`) when `server.hello` advertises the capability, keeping `IHostPlatform` as the authority.
  - For `Open With…` on Windows, call Win32 `SHOpenWithDialog` (`OPENASINFO`) on a worker thread (matching WinUI's local behavior).
  - For Remote Files' `LocalPane` ("This PC"), use `mdshared_ui::platform::{open_file, reveal_in_file_manager}` and `mdshared_ui::platform::recycle` (feature `recycle`, backed by `trash = "=5.4.0"` with `coinit_apartmentthreaded`).

---

## 4. Single Instance & Window Activation

- **Compatibility with existing Host (`ActivationSignal.cs`):** Today, `DownloadManager.Host` signals a second launch or tray click via a per-user named Win32 event (`ActivationSignal.cs`). The Rust UI **must** listen on the exact same named event on a waiter thread (using `windows-sys` `CreateEventW` / `WaitForSingleObject`) and wake the `winit` loop via `Proxy::send` to restore and foreground the window (`SetForegroundWindow` / `Cx::show_window`).
- **Passing launch arguments (`.torrent` files, `magnet:` URIs, `--page update-progress`):** Use `mdshared_app::single_mutex` + `mdshared_ui::handover` (`Local\` mutex + file mapping + `WM_COPYDATA`) so a second `Inbound.UI.exe <path.torrent>` forwards its arguments to the running window and exits immediately.

---

## 5. Dark & Light Themes, Mica Backdrop & High Contrast

- **Zero light-flash startup (`docs/new-frontend-guide.md:92`):** Read `theme` (`System` / `Light` / `Dark`) from `ui-state.json` before creating the window. Resolve `System` via `mdshared_ui::platform::system_is_dark()`, pass `Config::dark(Some(is_dark))` to `host`, and draw the first frame before showing the window (`host` already hides the window until the first frame is presented, `docs/PORTING.md:79`).
- **Theme tokens & palette mapping:**
  - Use `mdshared_ui::tokens::Tokens::from_system(false)` (Inbound overrides the Windows accent with Inbound Blue `#4AA3F0` / `#1F6FC5` via `Tokens::with_accent`, `docs/design-guidelines.md:30-32`).
  - Listen for `Event::ThemeChanged` and `settings.changed`, updating `Tokens` and calling `Cx::set_dark` (which persists across `WM_SETTINGCHANGE` via `platform/title_theme.rs`).
- **Windows 11 Mica & Windows 10 fallback:** Enable `Backdrop::Mica` via `frost::Frost` (`crates/mdshared-ui/src/frost.rs`), filtered through `tokens::allowed_backdrop(Backdrop::Mica, high_contrast)`. On Windows 10 or under High Contrast, `frost` automatically falls back to solid `pal.page` (`#202020` / `#fbfbfb`) or Windows `GetSysColor` (`Tokens::from_system_colors`).

---

## 6. Accessibility (UIA, Screen Readers, Keyboard & Focus)

> **Scope (owner, 2026-12-14):** accessibility hardening is deferred to a later phase (Phase 6 in `plan-alt-b.md`, `C8`, 1.5–2.5 pw) and is outside the first version and its effort totals. The first version keeps the basics below (AccessKit names, roles, keyboard focus, F6 pane cycling, modal scopes) and does not regress them; the gaps listed are accepted for v1 and addressed in Phase 6.

- **Architecture:** Enable `mdshared-ui/a11y` (`accesskit = "=0.25.2"`, `accesskit_winit = "=0.34.2"`). Implement `App::accessibility` (or `MultiApp::accessibility` if optional `C9` is added) returning stable FNV-1a `NodeId`s (`a11y::id`, `a11y::item_id`) mapped to UIA `AutomationId`.
- **Keyboard & Focus:** Use `mdshared_ui::focus::Focus::new_indexed()` (`ROADMAP.md` W2-index) for `O(1)` lookup across large lists, keyboard-only focus rings (`ring_visible`), F6 pane cycling (Menu -> Toolbar -> Sidebar -> List -> Details/Graph -> Status), and `push_scope`/`pop_scope` for modal dialogs and popups.
- **Known Windows UIA gaps to address or accept (`crates/mdshared-ui/src/a11y.rs:24-57, 146-155`):**
  1. **Narrator unverified:** `mdshared-ui` has 50 automated UIA PowerShell checks (`tests/uia/purge_shape.ps1`), but has **never been tested with Windows Narrator**. A Narrator check of a real list + menu + dialog belongs to deferred Phase 6; Phase 0 only runs the informational F0.3 smoke check (`index.md`).
  2. **No UIA `AddToSelection`:** AccessKit 0.25.2 maps Select/AddToSelection/RemoveFromSelection to a single click; keyboard (`Shift+Up/Down`, `Ctrl+Space`) works, programmatic UIA multi-select does not.
  3. **No UIA Text pattern:** Text fields expose `Value` only, not character ranges/caret selection to screen readers.
  4. **Unvirtualized `a11y::list`:** All rows are materialized in the AccessKit tree (tested at 2,000 rows; 5,000+ container rows need `C8` windowing/chunking).
  5. **No Linux AT-SPI / macOS NSAccessibility:** `accesskit_winit` is compiled only under `cfg(windows)` (`crates/mdshared-ui/Cargo.toml:53-56`).

---

## 7. High DPI & Text Sharpness

- **Per-Monitor V2 DPI:** Embed an `app.manifest` declaring `<dpiAwareness>PerMonitorV2</dpiAwareness>` (matching WinUI's `app.manifest`).
- **Logical coordinates & snapping:** All layout runs in logical `f32` px; `mdshared_ui::gfx::Painter` scales and snaps edges/hairlines to physical pixels. `Event::Scale` triggers a full repaint and updates the `a11y` root transform.
- **DirectWrite glyph rasterization:** Enabled by default on Windows (`TS6`, `docs/CATALOGUE.md:50`), matching native ClearType subpixel rendering at 100%, 125%, 150%, and 200% scaling without needing custom font tuning.

---

## 8. Text Input & IME

- Call `cx.set_ime_focus(Some(caret_rect))` whenever a `FramedField`, `TextField`, `TextArea`, `ComboBox`, `Rename`, or editable `PathBar` holds keyboard focus, and `cx.set_ime_focus(None)` when focus leaves text inputs (`crates/mdshared-ui/src/host.rs:328-340`).
- Forward `Event::Preedit` and `Event::Text` into the active field (`FieldInput::on_event` / `TextArea::on_event` handle this automatically).
- Verify CJK (Japanese/Chinese/Korean) composition, candidate window placement at 150% DPI, and dead-key accents (e.g., Turkish/European layouts) during Feasibility Phase 0.

---

## 9. Packaging, Binary Size & Installer

- **Binary footprint:** Replacing `DownloadManager.Desktop.WinUI` eliminates the ~200 MB self-contained Windows App SDK deployment (`Microsoft.WindowsAppSDK.*`, `*.xbf`, `DownloadManager.Desktop.WinUI.pri` trap). Based on `markdown-shared-rs`'s release profile (`opt-level = 3`, `lto = "fat"`, `codegen-units = 1`, `strip = "symbols"`) and `tests/uia/purge_shape.ps1`'s `< 10 MB` gate, the Rust UI executable is expected to be **~6–12 MB** (single `.exe`, zero runtime dependencies beyond system Windows DLLs).
- **Build & CI:** Adds **Rust 1.99.1+ (edition 2024)** + Cargo (`--locked`, pinned `rev` of `markdown-shared-rs`) alongside .NET 10 in `scripts/build.ps1` and `scripts/publish.ps1`.
- **Installer (`scripts/build-installer.ps1`, Inno Setup):**
  - Swap the WinUI publish folder for `DownloadManager.Desktop.Rust.exe` (keeping the executable name or updating `DownloadManager.Host`'s UI launch path).
  - Keep Windows Restart Manager integration and `icacls` Medium-integrity relabelling (`CLAUDE.md:286-290`).
  - Regenerate `THIRD-PARTY-NOTICES.md` (`cargo-about` or scripted license harvest) to include all Rust crate licenses (MIT/Apache-2.0/BSD/Unicode-3.0).

---

## 10. Test Strategy

| Layer | Approach | Tools / Harness |
|---|---|---|
| **1. Pure Rust unit tests** | Port all `*Rules` test suites (selection, column layout, sorting, torrent/site/archive/server rules, IPC framing & DTO golden JSON round-trips against `DownloadManager.Contracts`). | `cargo test --release` |
| **2. Headless pixel tests** | Render key views/widgets into `mdshared_text::Bitmap` at 100% and 150% DPI in Dark, Light, and High-Contrast themes; assert contrast ratios (`>= 4.5:1`) and golden PNG diffs. | `mdshared-ui` painter tests |
| **3. Windows UIA automation** | PowerShell `UIAutomationClient` script modeled on `markdown-shared-rs/tests/uia/purge_shape.ps1` verifying `AutomationId`s, Invoke, Toggle, SelectionItem, ScrollItem, ExpandCollapse, and modal occlusion. | PowerShell 5.1 + `UIAutomationClient` |
| **4. Isolated Host E2E QA** | Run against real `DownloadManager.Host` with `DOWNLOADMANAGER_INSTANCE=uiqa`, `DOWNLOADMANAGER_DATA=artifacts\uiqa\data`, and `tools/TestServer` (`/slow/...`, failing URL, completed file), plus `INBOUND_RCLONE` for Sites. | `tools/TestServer` + isolated Host |
| **5. Performance & Idle Benchmarks** | Measure idle CPU / context switches (visible & closed), private working set, cold/warm launch to first paint, and 500-row + 5-active-download redraw CPU via ETW/WPA (`docs/plans/gui-toolkits.md` Stage 3) vs WinUI 3 + Native AOT. | ETW / WPA / `typeperf` |
| **6. Manual IME Walk (v1) / Accessibility Walk (Phase 6)** | v1: CJK IME composition at 100%/150% DPI plus a keyboard-only pass (focus order, F6, modal scopes). Deferred to Phase 6: Narrator + Accessibility Insights walkthrough of main list, menus, Add URL, Options, and Confirmations. | Narrator, Accessibility Insights |
