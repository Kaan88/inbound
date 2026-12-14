# Inbound WinUI 3 → `markdown-shared-rs` Port Assessment (Alternative B)

Independent source-code assessment and implementation plan for porting Inbound Download Manager's WinUI 3 desktop frontend (`src/DownloadManager.Desktop.WinUI`, 193 files) to [`Kaan88/markdown-shared-rs`](https://github.com/Kaan88/markdown-shared-rs) audited at commit **`0588e518`** (`0588e518e1c9ab3d36a581d27468c0db0ad6fce1`), using the QOL-redesigned **Alternative B** architecture (Plan A and classic Plan B were scrapped).

---

## Deliverables

| Document | Contents |
|---|---|
| **[inventory.md](inventory.md)** | All **48** WinUI views, panels, dialogs, menus, toolbars, context menus, controls, shortcuts, and interactions with exact source files. |
| **[plan-alt-b.md](plan-alt-b.md)** | Alternative B implementation plan: intentional QOL redesigns (TorBox Drawer dropped → Full View only, Unified Command Bar + `Ctrl+K` `palette::Palette`, full WinUI sidebar restored, Differentiated HTTP / 6-tab Torrent / Package Live Inspector, Unified Smart Add, Remote Files Diff Sync), **7 required toolkit additions (`C1`–`C7`)** + optional `C9` multi-window + deferred `C8` (accessibility hardening), the owner decisions, complete 48/48 coverage table and the mockup scene map. |
| **[shared-implementation.md](shared-implementation.md)** | Rust client architecture: Windows named-pipe IPC (`PipeOwner`, framing, dual connections, reconnect, server WebSocket + DPAPI), tray, notifications, OLE drag-out, shell open/reveal, single instance, themes/Mica, UIA accessibility, high DPI, IME, packaging/installer, and test strategy. *(UIA hardening sections there are now the deferred Phase 6; not yet updated.)* |
| **[mockup-alt-b.html](mockup-alt-b.html)** | Self-contained interactive HTML mockup of Alternative B (**52 scenes** in 10 groups: main window + inspector, Smart Add and import, download dialogs, states, My TorBox, Remote files, Options with all 13 local pages + managed server, Scheduler, Servers, Update & Help; verified in headless Chrome with 0 console errors, both themes; Dark/Light toggle + QOL highlight toggle; sample data uses only open-source / public-domain material). |

---

## Owner Decisions (recorded 2026-12-14)

| Decision | Effect |
|---|---|
| **TorBox Drawer dropped (Full View only)** — the owner's own idea. | `My TorBox` is a full view only; no `frost::panel` drawer, no pin/resize state, no `Open My TorBox as` option. |
| **Accessibility work deferred.** | `C8` (UIA/Narrator hardening, 1.5–2.5 pw) removed from the v1 toolkit additions and from every v1 effort total; listed as a **later phase (Phase 6)**. Basic accessibility stays in the design (AccessKit roles/names, keyboard operation, focus order, `Cancel`-focused confirmations, live region, high-contrast tokens). Phase 0 gate F0.3 becomes an informational smoke check. |
| **Options search dropped (owner, 2026-12-14).** | No search box in Options, as with the Android settings search (`F06`) that was scrapped. The 13-page Options navigation is unchanged. |

Also corrected in this revision: the redesign had dropped the WinUI sidebar views (`MW-04`) and list columns (`MW-05`) without approval; both are restored (full rail; column chooser with all 17 columns).

---

## Executive Summary

`markdown-shared-rs@0588e518` is a bespoke, **CPU software-rendered** Rust UI toolkit (`winit 0.30.13` + `softbuffer 0.4.8` + `parley 0.12.0` + DirectWrite on Windows + `accesskit 0.25.2` Windows UIA) with 88 UI modules — including `palette::Palette` (`Ctrl+K`), cascading submenus, virtualized `Table`/`Rows`/`Sections`/`Outline`, `InfoBar`, `DatePicker`, `PropGrid`, `TextArea`, `TextField` (with IME and secret wiping), Windows 11 Mica/Acrylic `Frost`, and high-contrast `GetSysColor` tokens.

**Alternative B** plays to `markdown-shared-rs`'s strengths instead of fighting them:
- **Scraps low-ROI chrome & widgets:** Drops the TorBox Acrylic Drawer (keeping Full View only, the owner's own idea), drops the 58px vertical toolbar (`B7`), drops the 6-item `MenuStrip` (using `☰` + `Cascade` + built-in `Ctrl+K` `palette::Palette`), and unifies 4 separate Add dialogs into one **Smart Add** dialog. The WinUI sidebar and list columns are kept (full rail, column chooser).
- **Makes single-window v1 genuinely ergonomic:** A **Docked Live Inspector** (automatically adapting between a 3-tab HTTP/TorBox view, a full 6-tab Torrent view with Files/Priorities, Peers, Trackers, Pieces & Force Recheck, and Options, and a Package view) eliminates blocking modal sheets for daily work, letting `host::multi` (`C9`) be deferred to Phase 5 instead of blocking v1.
- **Shrinks required toolkit work** to **6.3–8.3 pw** (`C1`–`C7`: `LineChart`, `ProgressRing` + `SegmentMapBar`/`TorrentPiecesBar`, `breadcrumb::PathBar`, Windows `shell_icon`, OLE `drag_out`, `StatusColors`, table/marquee/days polish). UIA/Narrator hardening (`C8`) is deferred to a later phase.

---

## Effort Estimate (Person-Weeks, by Phase)

### Phase 0: Feasibility Spike — **2.0–2.5 pw**
Gates F0.1, F0.2, F0.4 and F0.5 must pass before committing to the full port; F0.3 is informational since accessibility hardening is deferred:

| Gate | Pass / Fail Criterion |
|---|---|
| **F0.1 — Named-pipe IPC & `PipeOwner`** | Rust client connects to `\\.\pipe\DownloadManager-<hash>` and `-hello`, verifies owner SID (`TokenUser`/`TokenOwner`), decodes `server.hello` + `jobs.snapshot`, coalesces 100 events/sec, and survives Host restart without clearing the list. |
| **F0.2 — Redraw & Idle Cost** | 500-row list + 5 active downloads + Docked Inspector updating at 2 Hz in `softbuffer` + `Frost` (Mica) at 150% DPI uses <= WinUI 3 CPU and near-0% idle CPU/wake-ups; no visible tearing. |
| **F0.3 — Basic accessibility smoke check** *(informational, not a go/no-go gate)* | AccessKit exposes names, roles and keyboard focus for the list, `Ctrl+K` palette, Smart Add sheet, Docked Inspector tabs, and the `Delete` confirmation (`Cancel` focused). Full Narrator/UIA verification (the old F0.3 criterion) moves to the deferred accessibility phase. |
| **F0.4 — IME & HiDPI Text** | CJK IME composition + candidate window placement at 100% and 150% DPI works in `FramedField` and `TextArea`; per-monitor DPI move repaints cleanly with DirectWrite. |
| **F0.5 — OLE Drag-Out PoC** | `DoDragDrop` (`CF_HDROP`) drags a completed file out to Windows Explorer with zero stuck-presses or message-loop glitches. |

### Alternative B Total Effort — **20.5–28.5 pw** *(Single-Window v1)* / **23.5–33.0 pw** *(with Optional `C9` Pop-Out Windows)*

| Phase | Scope | Effort (pw) |
|---|---|---|
| **Phase 0** | Feasibility spike (F0.1–F0.5) | 2.0–2.5 |
| **Phase 1** | Required `markdown-shared-rs` additions (`C1`–`C7`) | 6.3–8.3 |
| **Phase 2** | Rust IPC client (`inbound-ipc`), WebSocket server switching + DPAPI secrets, port ~26 UI-free `*Rules` modules + unit tests | 4.0–5.5 |
| **Phase 3** | Alternative B UI: Top Command Bar, `Ctrl+K` Palette, full WinUI rail + Filter Chips, Download List with column chooser, Differentiated HTTP/6-Tab Torrent/Package Inspector, Unified Smart Add + container import, Options (13 local pages + managed server), Scheduler, Queues, Statistics, Update/What's New/About, Servers, My TorBox Full View + Hosters, Remote Files Two Panes + Diff Sync + Trust/OAuth/Transfers/Conflicts, Archives inline password | 6.0–9.0 |
| **Phase 4** | Packaging, Inno Setup installer, `THIRD-PARTY-NOTICES`, IME/HiDPI & isolated Host E2E QA (Narrator/UIA verification no longer in v1) | 2.2–3.2 |
| | **Alternative B v1 Total (Single-Window `host::run`)** | **20.5–28.5 pw** |
| **Phase 5** *(opt.)* | `C9` Multi-window host (`W1b`) for pop-out Inspector / Completion / Options OS windows | +3.0–4.5 |
| | **Alternative B Total with Pop-Out Windows** | **23.5–33.0 pw** |
| **Phase 6** *(later, deferred by the owner)* | Accessibility hardening: `C8` UIA/Narrator work (1.5–2.5 pw) + Narrator/Accessibility Insights verification. **Not included in any total above.** | 1.5–2.5 |

*Previous totals (with `C8` in Phase 1): 22.0–31.0 pw and 25.0–35.5 pw. The reduction is exactly `C8` (1.5–2.5 pw). Phase 3 keeps its range although the mockup now covers more screens (restored rail and columns, 52 scenes); Phase 4 keeps its range although Narrator/UIA verification left it, so the saving there is treated as contingency, not as a cut.*

*(Extending to also replace `DownloadManager.Desktop.Uno` on Linux and macOS — AT-SPI, NSAccessibility, macOS notifications, Linux/macOS shell icons, XDND/NSDraggingSource — adds ~10–16 pw.)*

---

## Risk Assessment

| Risk Area | Severity | Evidence from `markdown-shared-rs@0588e518` |
|---|---|---|
| **Toolkit maturity** | **High** | `version = "0.1.0"`, `publish = false`, Rust edition 2024 / CI pinned to `1.99.1`, fast-moving (389 PRs); several modules in `docs/ROADMAP.md` are tagged *"not seen by a person"*. |
| **Windows accessibility** | **High** *(deferred, owner decision 2026-12-14)* | `accesskit_winit` is Windows-only and `a11y.rs` has **never been tested with Narrator** (`docs/CATALOGUE.md:449`). AccessKit 0.25.2 lacks UIA `AddToSelection`, `TextPattern`, `IsOffscreen`, and `AcceleratorKey`. Hardening (`C8`, Phase 6) is out of v1; v1 ships with basic accessibility only, so this risk stays open until Phase 6. |
| **Text input & IME** | **Medium** | Custom `TextField`/`TextArea` over `parley` + DirectWrite (`TS6`) has solid IME plumbing, but carries long-tail edge-case risk vs. native WinUI `TextBox`. |
| **Large lists** | **Medium** | Drawing is `O(visible)` (`Rows`/`Sections`), but `a11y::list` (`a11y.rs:24-30`) materializes all rows into AccessKit — the windowing fix is part of deferred `C8`, so 5,000-link containers are not screen-reader-friendly in v1. |
| **Redraw cost (CPU software rendering)** | **Medium–High** | Pure CPU `softbuffer` blitting; 1–2 Hz coalescing + 16-rect partial damage keeps normal list cost low, but 60 fps `LineChart` + Mica `frost::key_out` at 4K/200% DPI must be benchmarked in Gate F0.2. |
| **OLE drag-out (`C5`)** | **High** | Re-entrant Win32 modal `DoDragDrop` inside `winit`'s loop requires careful STA init and `press::let_go_all` cleanup. |
| **Toolkit maintenance** | **Medium–High** | Single owner (`Kaan88`), heavy AI-agent workflow, pinned by Git SHA; bus factor is 1, and Inbound would maintain `C1`–`C7` alongside sibling apps. |

---

## Impact on Uno (Linux) and macOS Windows

`src/DownloadManager.Desktop.Uno/DownloadManager.Desktop.Uno.csproj:41-44` compiles **every `.cs` and `.xaml` of `src/DownloadManager.Desktop.WinUI` directly (linked, not copied)** for both Linux and macOS. Replacing `DownloadManager.Desktop.WinUI` with Rust means either:
1. **Freezing/dropping Uno** (Linux and macOS lose their shared desktop window),
2. **Maintaining both C#/WinUI and Rust** (doubles UI work), or
3. **Porting Linux and macOS to `markdown-shared-rs` too** (+10–16 pw to add AT-SPI, NSAccessibility, macOS notifications, and Unix shell icons/drag-out).

---

## Recommendation

**Keep WinUI 3 on Windows until Stage 0 (`PublishAot` + trimming, ~1 pw) is measured.**
If WinUI AOT does not deliver acceptable size/memory/startup — or if you specifically want to move Inbound onto your own Rust toolkit and adopt the **Alternative B** QOL redesign — **run Phase 0 (2.0–2.5 pw)** first. If Gates F0.1, F0.2, F0.4 and F0.5 pass (especially 4K/150% DPI redraw cost), **Alternative B v1 (20.5–28.5 pw)** is the cleanest, lowest-risk Rust path because it drops the TorBox drawer, eliminates the vertical toolbar and `MenuStrip` gaps, keeps the full WinUI sidebar and list, and makes multi-window (`C9`) optional via the differentiated HTTP/Torrent/Package Docked Live Inspector. Plan the deferred accessibility phase (Phase 6, 1.5–2.5 pw) before any release that must be usable with a screen reader.

---

## Unverified Items

- `markdown-shared-rs@0588e518` was audited from source code only; `cargo test`, `examples/purge_shape`, and `tests/uia/*.ps1` were not compiled/executed locally.
- Windows Narrator behavior against `mdshared-ui`'s AccessKit tree (also unverified upstream) — now explicitly deferred.
- Measured 4K / 200% DPI CPU redraw cost of `softbuffer` + `Frost` + `LineChart`.
- Measured WinUI 3 `PublishAot` binary size and memory baseline.
- Full `git log` history of `markdown-shared-rs` beyond the latest 10 commits (`0588e518`..`306db941`).
- The mockup's scene contents were taken from the WinUI source (labels, buttons, hints), but the WinUI app itself was not run for comparison.
