# Alternative B Implementation Plan (`markdown-shared-rs`)

**Toolkit baseline audited:** `0588e518` (`https://github.com/Kaan88/markdown-shared-rs`).
**Mockup reference:** [mockup-alt-b.html](mockup-alt-b.html) (52 scenes, dark and light).

Alternative B replaces Inbound's WinUI 3 desktop window with a QOL-modernized Rust frontend on `markdown-shared-rs` (`0588e518`) plus a focused set of **7 required toolkit additions (`C1`–`C7`)**, **1 optional Phase 5 addition (`C9`: multi-window pop-outs)** and **1 deferred addition (`C8`: UIA/Narrator hardening, a later accessibility phase that is in no v1 total)**.

---

## 1. Intentional Design Changes vs. Classic WinUI

These decisions reduce UI clutter, improve daily QOL, and eliminate several high-risk/low-value toolkit additions:

1. **TorBox Drawer dropped (Full View only) — the owner's own idea (2026-12-14):** `My TorBox` opens exclusively as a full workspace view (`Ctrl+T` or top-bar `☁ My TorBox` or sidebar `My TorBox`), with all 3 tabs (`Torrents`, `Web Downloads`, `Usenet`), live search, status filter chips (`All`, `Cached`, `On list`), 7-column catalog, right-hand file tree + destination panel, and `Hosters` modal. **Eliminates** in-app Acrylic drawer frost (`frost::panel`), drawer pin/resize state, and the `Open My TorBox as` Options dropdown.
2. **Unified Top Command Bar + `Ctrl+K` Command Palette:** Replaces the 6-item horizontal `MenuStrip` + 58px vertical toolbar with a single 46px command bar (`☰` menu button, `+ Add ▾`, live search/paste pill with `Ctrl+K` built-in `palette::Palette`, one-click Global Speed Limit dropdown, `My TorBox`, Inspector toggle, Options, Server Switcher). **Eliminates** custom 58px vertical toolbar (`B7`) and `MenuStrip` title a11y gaps.
3. **Differentiated Docked Live Inspector (HTTP vs. 6-Tab Torrent vs. Package):** Clicking any row shows live details right beside the list:
   - **HTTP / TorBox downloads:** `Overview` (ring, 2×2 tiles, 60s `LineChart`, byte-offset `SegmentMapBar`, Save to/Resume, quick actions), `Connections (8)`, `Limits & Done`.
   - **Torrents:** Full 6-tab inspector — `Overview` (ring, Down/Up, Peers/seeds, Ratio, ETA, dual-line 60s swarm chart, copyable Info hash, pieces count, `Force recheck`, `Copy magnet`, `Start/Stop seeding`), `Files` (filterable checklist + per-file Priority dropdowns), `Peers`, `Trackers` (`Announce now`), `Pieces` (`TorrentPiecesBar` + live `Force recheck & repair`), `Options` (down/up limits, seeding goal radios, sequential order).
   - **Packages:** the WinUI `PackageWindow` as an inspector mode — ring, `Downloaded` / `Speed` / `Time left` / `Files` tiles, speed card, `Files` and `Extraction` tabs, selected-file details, archive password, `Delete` / `Open folder` / `Stop all` / `Resume all` / `Cancel package`.
   - **Result:** Single-window v1 (`host::run`) is completely ergonomic without blocking modal sheets; multi-window pop-outs (`C9` / `host::multi`) become an optional Phase 5 enhancement rather than a v1 blocker.
4. **Unified Smart Add Dialog:** Consolidates `Add URL`, `Add Links` (including numbered URLs), `Add Magnet`, `Import Torrent File`, and `Import Link Container` into one adaptive dialog that auto-classifies pasted/dropped items with inline `This PC` vs `TorBox` route pickers and `Cached on TorBox` badges. The torrent lines expand into the WinUI file tree with priorities; container files keep their own `Import Link Container` sheet.
5. **Workspace Rail — the WinUI sidebar, restored in full:** Only `Scheduler` is moved out of the rail (to `☰` and `Ctrl+K`). The rail keeps every WinUI row, with live counts and collapsible groups (`All Downloads`, `Unfinished` and `Torrents` fold): `All Downloads` + the six categories (`Compressed`, `Documents`, `Music`, `Programs`, `Video`, `Other`) + custom categories (mockup: `Datasets`); `Unfinished` (`Active`, `Queued`, `Failed`); `Completed`; `Torrents` with `Downloading`, `Seeding`, `Stopped`, and `Stalled` / `Checking` only while a torrent is in that state; `Extractions`; `Queues` (opens the Queues dialog); `Waiting for TorBox (N)`; `My TorBox`; `Remote files` (`All remotes` + saved remotes with status dot, kind chip, live `↓`/`↑` counts and a 2px progress line). An earlier draft of this plan and mockup dropped these views without approval; the filter chips below are a shortcut on top of the rail, not a replacement for it.
6. **Filter Chips, Inline Row Actions & Mini Sparkline:** Filter pills (`All`, `Active`, `Torrents`, `Failed`, `Needs Password`, shortcuts to the matching rail views) + context-aware selection actions above the list; inline `Refresh URL` / `Enter password` (expands an inline password bar without a modal; the `Archive password` sheet is still there for `More…`) / `Extract` buttons on rows; compact live speed sparkline in the status bar that expands the full dual-line plot on click.
7. **Remote Files Diff Sync & Disk Meter:** Adds `All` / `Diff only` / `Newer on server` filter chips, `This PC` free-space bar, and one-click `←N` pull-newer gutter action alongside Two-Pane browsing and `Breadcrumb` `PathBar`.
8. **Download list columns:** the compact default set (`File Name`, `Size`, `Status`, `Time left`, `Transfer rate`, `Description`) is kept. The WinUI column chooser (right-click a header, `Shift+F10`, or the `▥` button) lists all 17 WinUI columns — the file icon and `File Name` are locked on; `Q`, `Extraction` (auto-shown in the `Extractions` view), `Seeds`, `Peers`, `Up`, `Ratio`, `Uploaded`, `Seeding time`, `Seeding goal`, `Last Try Date` and the rest can be switched on — plus `Reset columns`. Torrent views keep their own saved column set, as in WinUI.

### Owner decisions (recorded 2026-12-14)

- **TorBox Drawer dropped (Full View only)** was the owner's own idea, not a toolkit-driven cut.
- **Accessibility work is deferred.** `C8` (UIA/Narrator hardening) is out of the v1 toolkit additions and out of every v1 effort total; it is listed as a later phase (Phase 6, §2). The design keeps the basic accessibility already in it: AccessKit roles and names, full keyboard operation, focus order, `Cancel`-focused confirmations, the polite status live region, and high-contrast status tokens (`C6`).
- **Options search dropped (owner, 2026-12-14).** No search box in the Options sheet, matching the scrapped Android settings search (`F06`).

---

## 2. Toolkit Additions Required in `markdown-shared-rs`

All additions follow `markdown-shared-rs/AGENTS.md` (pure model + `draw_*`, logical px, no callbacks, strict `unsafe` allowlist, pixel + unit tests).

| ID | Component | Toolkit Path | API Sketch | Effort (pw) | Risk |
|---|---|---|---|---|---|
| **C1** | **Time-series line chart** | `crates/mdshared-ui/src/chart.rs` | `LineChart::{update_scale, pointer_move, draw}` with `Series<'a>` (down + up), hysteresis auto-scale, dashed grid, hover crosshair | 1.0–1.5 | Low |
| **C2** | **Progress ring & segment/piece bitmaps** | `crates/mdshared-ui/src/{progress_ring,bitmap_bar}.rs` | `draw_ring(p, pal, rect, frac, &RingLook)`, `draw_segment_map(total, &[SegmentRange])`, `draw_pieces_bar(pieces, total, cell_px)` | 0.5–1.0 | Low |
| **C3** | **Breadcrumb `PathBar` (`L6`)** | `crates/mdshared-ui/src/breadcrumb.rs` | `PathBar::{set_path, begin_edit, on_event, draw}` with Up button, clickable segments, middle elision, star toggle + flyout, `Ctrl+L` inline edit | 1.0–1.5 | Low–Med |
| **C4** | **Windows shell file icons (`F5`)** | `crates/mdshared-ui/src/platform/shell_icon.rs` | `ShellIconCache::icon_for_extension(ext, scale, pool) -> Option<&Image>` via `SHGetFileInfoW` off UI thread (generic `glyph` fallback off Windows) | 1.0 | Medium |
| **C5** | **Outbound OS file drag (`L8`)** | `crates/mdshared-ui/src/platform/drag_out.rs` | `start_file_drag(paths: &[PathBuf], allowed) -> Result<DragEffect>` via Windows OLE `IDataObject` (`CF_HDROP`) + `IDropSource` + `DoDragDrop` | 1.5–2.0 | High |
| **C6** | **Semantic status tokens** | `crates/mdshared-ui/src/tokens.rs` | `StatusColors::for_tokens(&Tokens)` (`active`, `done`, `failed`, `waiting`, `neutral`, `upload`, `torrent`) verified `>= 4.5:1` on normal & selected rows | 0.3 | Low |
| **C7** | **Table polish, `Marquee` & `DaysField`** | `crates/mdshared-ui/src/{table,select,controls/days}.rs` | Double-click column edge reset, `Shift+Left/Right` column resize, first-resize flex switch, `select::Marquee` rubber-band over `Rows`/`Outline`, 7-day `DaysField` strip | 1.0 | Low |
| | **Required Toolkit Subtotal (v1, `C1`–`C7`)** | | | **6.3–8.3 pw** | |
| **C8** *(deferred)* | **Windows UIA & Narrator hardening** | `crates/mdshared-ui/src/a11y.rs` | Virtualized/windowed `a11y::list` for 5,000+ rows, status live-region announcements, Narrator + Accessibility Insights verification pass | 1.5–2.5 *(later phase, not in v1 totals)* | Med–High |
| **C9** *(opt.)* | **Multi-window host (`W1b`)** | `crates/mdshared-ui/src/host/multi.rs` | `MultiApp` / `MultiCx::{open_window, close_window, window}` for optional pop-out OS windows (Inspector pop-out, standalone Completion/Options) | +3.0–4.5 | High |

*Subtotal before the owner's decision (with `C8`): 7.8–10.8 pw. Removing `C8` (1.5–2.5 pw) gives 6.3–8.3 pw.*

**Later phase — Phase 6, Accessibility hardening (deferred by the owner, 2026-12-14):** `C8` (1.5–2.5 pw) plus a full Narrator / UIA / Accessibility Insights verification pass. It follows v1 and is not part of the v1 total or of the v1 + `C9` total in [index.md](index.md). Until then v1 ships with the basic accessibility listed in §1; the risk row "Windows accessibility" in index.md stays open.

---

## 3. Complete Coverage Table (All 48 Inventory Items)

Every item from [inventory.md](inventory.md) is accounted for — **0 missing** (with intentional Alt B redesigns clearly noted). The *Scenes* named in the right-hand column are scene ids in the mockup's scene picker.

| ID | WinUI Inventory Item | Alt B Status | Implementation in Alternative B |
|---|---|---|---|
| **MW-01** | Main window shell & chrome | **covered** | `host::run` (v1) / `host::multi` (`C9` opt.), `frost` Mica, `platform/title_theme`, `corners`, `window_state::Saver` |
| **MW-02** | Menu bar (`MainMenuBar`) | **redesigned** | Unified `☰` `MenuButton` + `submenu::Cascade` in Top Command Bar + `Ctrl+K` `palette::Palette` (preserves all commands & Alt access) |
| **MW-03** | Toolbar (`ToolbarPanel`) | **redesigned** | Unified 46px Top Command Bar (`+ Add ▾`, search/paste pill, speed limit, `My TorBox`, Inspector, Options, Server Switcher) + context-aware selection action strip |
| **MW-04** | Category sidebar (`CategoryList`) | **restored** (re-covered after an unapproved cut) | Collapsible `rail` with every WinUI row: `All Downloads` + 6 categories + custom categories; `Unfinished` (`Active`, `Queued`, `Failed`); `Completed`; `Torrents` (`Downloading`, `Seeding`, `Stopped`, `Stalled`/`Checking` when present); `Extractions`; `Queues` (opens the Queues dialog); `Waiting for TorBox (N)`; `My TorBox`; `Remote files` (`All remotes` + saved remotes with status dot, kind chip, `↓`/`↑` counts, progress line). Collapsible groups and live counts; filter chips are shortcuts on top. Only `Scheduler` moved to `☰` / `Ctrl+K`. Scenes: `main-http`, `main-torrent`, `main-waiting`, `main-extractions`, `queues` |
| **MW-05** | Download list (`JobsList` & `JobsHeader`) | **covered** (compact defaults + all 17 columns in the chooser) | `table::Table` + `chooser` + `C7`, `rows::Rows`, `C4` shell icons, `C6` status tokens, inline progress bars, expandable packages & torrents, inline quick-fix buttons, pinned remote-provider side rows. Compact default columns; the column chooser lists all 17 WinUI columns (including `Q`, `Extraction`, `Seeds`…`Seeding goal`, `Last Try Date`), with a separate torrent-view set and `Reset columns`. Scene: `main-columns` |
| **MW-06** | Download list context menu | **covered** | `submenu::Cascade`, `menu::Menu`, `menu::Item` |
| **MW-07** | Bottom speed graph | **redesigned** | Live mini-sparkline in status bar; clicking expands full 85px dual-line `chart::LineChart` (`C1`) with axes & hover crosshair. Replaced by the `Transfers` bar in Remote files views |
| **MW-08** | Status bar | **covered** | `layout::Flex`, mini-sparkline button, counts (`N downloads · A active · Q queued · S selected`), torrent/remote activity chips, connection status, update link, basic `a11y` live region (hardening deferred with `C8`) |
| **MW-09** | Notice bars & InfoBars | **covered** | `infobar::InfoBar` + archive notice bar + inline archive password bar |
| **MW-10** | Main window states (empty/loading/error/disconnected) | **covered** | Dropzone empty card, `Connecting…` spinner, error/disconnected `InfoBar` + dimmed list. Scenes: `main-empty`, `main-loading`, `main-error`, `main-disconnected` |
| **MW-11** | Torrent Info right pane | **upgraded** | Superseded by full 6-tab **Torrent Live Inspector** (`Overview`, `Files`, `Peers`, `Trackers`, `Pieces`, `Options`) |
| **ADD-01** | Add URL dialog | **redesigned** | Handled by **Unified Smart Add** modal (`overlay::Sheet`) with live metadata check, category/folder, auth/queue expanders. Scene: `smart-add` |
| **ADD-02** | Add Links (Batch & Numbered URLs) | **redesigned** | Handled by **Unified Smart Add** (multi-line paste, numbered range `[01-24]` expansion, TorBox classification, per-line passwords) |
| **ADD-03** | Add Magnet / Import Torrent File | **redesigned** | Handled by **Unified Smart Add** (concurrent `torrent.inspect`, `This PC` vs `TorBox` + `Cached` badge, inline file tree with priorities, `Save to`, `Start`/`Queue`). Scene: `torrent-add` |
| **ADD-04** | Import Link Container | **covered** | `Import Link Container` sheet: virtualized `Rows`, tri-state package/link checkboxes, kind chips, destination, optional JDownloader handoff (windowed UIA for 5,000+ links deferred with `C8`). Scene: `container-import` |
| **ADD-05** | Download All (Provider & Extension) | **covered** | Context menu + `My TorBox` `Download all` button + container import sheet |
| **DLG-01** | Progress Details (`DownloadWindow`) | **upgraded** | **Docked Live Inspector** (3-tab HTTP/TorBox: `C1` `LineChart`, `C2` `ProgressRing` + `SegmentMapBar`, `Connections`, `Limits & Done`); optional OS pop-out via `C9` |
| **DLG-02** | Completion dialog / layout | **covered** | `overlay::Sheet` (v1) / standalone OS window (`C9`) with `C2` green checkmark `ProgressRing`, tiles (`Size`, `Took`, `Average speed`, `Connections`), `Open` (focused), `Open Folder`, `Open With…`, `Don't show this window again`. Scene: `completion` |
| **DLG-03** | Package Details (`PackageWindow`) | **covered** | Docked Inspector package mode (overall `ProgressRing`, 4 tiles, speed card, `Files` / `Extraction` tabs, selected-file details, archive password, `Stop all` / `Resume all` / `Cancel package`); optional pop-out via `C9`. Scenes: `main-package`, `confirm-package` |
| **DLG-04** | Properties / Edit Download | **covered** | `overlay::Sheet` with `propgrid::PropGrid`, `textarea::TextArea`, `JobCompletionEditor` controls (program, open file, computer action + force). Scene: `properties` |
| **DLG-05** | Scheduler (`SchedulerWindow`) | **covered** | Full WinUI window as an `overlay::Sheet` (v1) / OS window (`C9`): queue list (`New…`, `Rename…`, `Delete`, `Start now`, `Stop`), `Schedule` (times, `C7` `DaysField`, one-time date, completion actions, run options) / `Files` / `Limits` (quota) tabs, plus the 24h timeline strip as a visual aid. Scene: `scheduler` |
| **DLG-06** | List utility dialogs | **covered** | `overlay::Sheet` + `FramedField`, `NumberField`, `Dropdown`, `Rows`, `InfoBar`; Queues dialog (list, editor, files, delete). Scenes: `queues`, `queue-editor`, `queue-files`, `confirm-queue` |
| **DLG-07** | Statistics (`StatisticsWindow`) | **covered** | `overlay::Sheet` (v1) / OS window (`C9`) via `☰` / `Ctrl+K` with `draw_card` tiles + `PropGrid`. Scene: `statistics` |
| **DLG-08** | Update dialog & progress | **covered** | `overlay::Sheet` step-through (`Checking` → `Available` with notes → `Downloading` → `Ready` with active-download warning). Scenes: `update-checking`, `update`, `update-downloading`, `update-ready` |
| **DLG-09** | What's New, About & Get Extension | **covered** | `overlay::Sheet` + `ScrollArea`, `Expander`, `Link`, `StatusBadge`, `Picture`. Scenes: `whats-new`, `about`, `browser-ext` |
| **DLG-10** | Confirmations (Destructive first, Cancel focused) | **covered** | `overlay::Sheet` + `Button(Destructive)` first, `Button(Secondary)` Cancel last with initial `Focus`. Scenes: `confirmations`, `confirm-package`, `confirm-queue`, `confirm-server`, `confirm-remote-delete` |
| **DLG-11** | Switching Host / Server & Server Folder Window | **covered** | Top-bar Server Switcher + `Ctrl+K` + `Servers` list / `Add a server` / `Choose a folder on <server>` sheets. Scenes: `servers-switch`, `servers-list`, `server-add`, `server-folder` |
| **OPT-01**–**OPT-15** | Options (all 13 local pages + Managed Server Options) | **upgraded** | `Options` sheet (v1) / OS window (`C9`) with the WinUI left page list (`General`, `Save to`, `Downloads`, `Connection`, `Proxy`, `Site logins`, `Updates`, `Sounds`, `TorBox account`, `Torrents`, `Extraction`, `Web UI`, `Remote files`), the real settings of each page, `OK` / `Cancel` / `Apply`, and the managed-server layout (`This PC`, `Sounds on this PC`, the server's page, its account and extraction pages, `Web UI on this PC`, `Remote files on this PC`). No cross-page search (dropped by the owner, 2026-12-14). `Open My TorBox as` removed (Full View only). Scenes: `options-local` (13 pages), `options-server` (7 pages) |
| **SITES-01** | All Remotes Home | **covered** | Open-an-address-once bar + framed list (`Remote`, `Kind`, `Folder on this PC`, `Last used`, `Activity`) + `Add a remote`. Scene: `sites-home` |
| **SITES-02** | Single Remote Browse Pane | **covered** | `C3` `breadcrumb::PathBar`, `C4` shell icons, `Table`, `Rows`, `Picture` + `LongText` Preview, Sync dialog |
| **SITES-03** | Two-Pane View & `LocalPane` | **upgraded** | Adds `All` / `Diff only` / `Newer on server` filter chips, `This PC` disk-space bar, `←N` pull-newer gutter button, `C3` `PathBar`, `dnd::Drag`, `C5` drag-out, `dirlist`, `recycle`. Scene: `sites-twopane` |
| **SITES-04** | Add / Edit Remote Dialog | **covered** | 4-col kind tile grid + dynamic form (SFTP shown filled: server, user, key file, passphrase, advanced) + live `Test` + inline trust panel. Scenes: `sites-add`, `sites-add-form` |
| **SITES-05** | SSH Host Key, TLS Cert & OAuth Sign-In | **covered** | `overlay::Sheet` + `PropGrid`, `SelectableText`, `TextArea`, `InfoBar`, `platform::open_url`. Scenes: `sites-ssh-key`, `sites-tls`, `sites-oauth` |
| **SITES-06** | Remote Transfers Bar | **covered** | Resizable bottom `Transfers` bar (`Splitter`, `segments`, `Table`, `Rows`, progress bars, inline `Fix`; tabs `Running and waiting` / `Failed` / `Done`). Scenes: `sites-twopane` (slim), `sites-transfers` (expanded) |
| **SITES-07** | Site Conflict, Delete & Name Dialogs | **covered** | Per-file conflict comparison (`Skip` / `Replace` / `Keep both`, recommended marker, do-for-others), async-counted delete, validated rename/mkdir. Scenes: `sites-conflict`, `confirm-remote-delete` |
| **FEAT-01** | My `<Provider>` (`ProviderPanel`) | **simplified** | **Full View only** (Drawer dropped — the owner's own idea, 2026-12-14): 3 tabs, search + status filter chips, 7-col catalog, right file tree + destination + `Download selected`/`Download all`/`Delete from TorBox…`. Scenes: `torbox-full`, `torbox-hosters` |
| **FEAT-02** | File Tree & Selection Dialog | **covered** | `outline::Outline`, `Rows`, 3-state `CheckBox`, `C7` `Marquee`, priority menu |
| **FEAT-03** | TorBox Uncached Approval, Link Password & Hosters | **covered** | `Cascade`, `StatusBadge`, secret `TextField`, `TorBox Hosters` modal, `Waiting for TorBox` view (`main-waiting`) |
| **FEAT-04** | Torrent Progress Details & Controls | **upgraded** | Full 6-tab **Docked Torrent Inspector** (`Overview`, `Files`, `Peers`, `Trackers`, `Pieces` with `C2` `TorrentPiecesBar` + `Force recheck`, `Options`) |
| **FEAT-05** | Archives / Extraction UI | **upgraded** | `Extractions` rail view with the auto-shown `Extraction` column, `Needs Password` filter chip, archive notice bar, inline archive password bar (no modal round-trip) and the `Archive password` sheet, 8 archive commands. Scenes: `main-extractions`, `extract-pwd-bar`, `extract-pwd-sheet` |
| **INT-01**–**INT-07** | Shortcuts, Multiselect, Expand, Sort/Resize, DnD, Persisted State, Lifecycle | **covered** | `keys`, `commands`, `palette::Palette` (`Ctrl+K`), `C7` `Marquee` + table resize/reset, `C5` OLE drag-out, `window_state::Saver`, `ActivationSignal` + `single_mutex`, dual-pipe IPC |

---

## 4. Mockup Scene Map

52 scenes in the picker, grouped as follows (each renders in dark and light):

| Group | Scenes |
|---|---|
| **Main window + Live Inspector** (6) | `main-http`, `main-torrent`, `main-package`, `main-columns`, `main-waiting`, `main-extractions` |
| **Command bar, Smart Add & import** (4) | `palette`, `smart-add`, `torrent-add`, `container-import` |
| **Download dialogs** (11) | `properties`, `completion`, `confirmations`, `confirm-package`, `statistics`, `queues`, `queue-editor`, `queue-files`, `confirm-queue`, `extract-pwd-bar`, `extract-pwd-sheet` |
| **States** (4) | `main-empty`, `main-loading`, `main-error`, `main-disconnected` |
| **My TorBox** (2) | `torbox-full`, `torbox-hosters` |
| **Remote files** (10) | `sites-home`, `sites-twopane`, `sites-transfers`, `sites-add`, `sites-add-form`, `sites-ssh-key`, `sites-tls`, `sites-oauth`, `sites-conflict`, `confirm-remote-delete` |
| **Options** (2, with 13 + 7 navigable pages) | `options-local`, `options-server` |
| **Scheduler** (1, three tabs) | `scheduler` |
| **Servers** (5) | `servers-switch`, `servers-list`, `confirm-server`, `server-add`, `server-folder` |
| **Update & Help** (7) | `update-checking`, `update`, `update-downloading`, `update-ready`, `whats-new`, `about`, `browser-ext` |
