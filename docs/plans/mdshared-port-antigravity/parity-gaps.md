# Alternative B — Rust desktop acceptance gaps

2026-12-15 · Static source comparison, Windows v1. **36 flow checks + 9 mandatory audit checks**, all open. These are acceptance groups, not counts of missing screens or claims about a running build. [Inventory](inventory.md) actually has **61** base IDs (11 MW + 5 ADD + 11 DLG + 15 OPT + 7 SITES + 5 FEAT + 7 INT), plus PR-01–09. The “48/48” summary in the plan is not a coverage test. [HTML](mockup-alt-b.html) registers **52** scenes; tabs, menus and conditional renderers count as evidence too.

Use the named scene as the visual baseline. **Missing** means no corresponding workflow/state shown, even if a button or plan mentions it. **Partial** identifies what the example leaves out. **Contract** needs behavioral evidence beyond screenshots. **Guide** flags a requirement beyond the pictured WinUI controls. Paths below are relative to [WinUI](../../../src/DownloadManager.Desktop.WinUI/) unless prefixed `src/`; `Main` = `MainWindow.xaml.cs`. See [frontend guide](../../new-frontend-guide.md) §§1–5 and [IPC](../../ipc-protocol.md).

## Native verification checkpoint, 2026-12-15

G06/G17 partial, 2026-12-16: trial 97 compared the installed HTTP Inspector, speed history and free space against the approved redesign and Windows. See PROGRESS and artifacts/compare97.png for the different viewport sizes and long-path scrolling.

G19 partial, 2026-12-16: the Windows QA Host reported High and Normal after priority picker edits on a local test torrent. No live swarm was exercised. Trials 89–92 also checked the grouped menu, removal countdown, live HTTP speed tooltip and keyboard shortcuts; see PROGRESS for comparison limits.

G27 partial, 2026-12-16: both same-version Setup replacement and ZIP helper swap from WinUI 0.9.3 to Rust passed in the QA VM; a forced post-swap failure restored the old executable and metadata. See PROGRESS for hashes. Trials 85–88 subsequently exercised a signed local update, restart and rollback with a disposable trust key. Production signing and release approval remain separate.

2026-12-16: G14/G20 installed evidence in PROGRESS (limit80, mixed79). G19/G27 use synthetic Host responses in swarm_acceptance and update_workflow; those tests do not run a live torrent worker or sign an update. See PROGRESS for the physical idle scheduling measurements and the paired changing-rate replay.

2026-12-16: G05/G07 `tests/layout_acceptance.rs` and `desktop::search` cover wide Description, saved visibility, F3 wrap and no matches. G34/G35 `tests/navigation_acceptance.rs` covers error escape, overflow, two-pane comparison and hidden rows. WebDAV download, PC comparison refresh and hash evidence in PROGRESS. These groups remain partial.

2026-12-16 follow-up: G15 `tests/catalog_acceptance.rs` checks paging,
On list badge identity, package targets, nested selection and Added/Back.
G20 `tests/archive_acceptance.rs` and `src/archive.rs` cover standalone
retry, password correction, cancellation, completion and stale record
confirmations. Rendered synthetic fixtures only; neither group closed.

The tables below describe the original acceptance exercises. The source
audit now spans G01–36 and PR-01–09. Evidence is partial; these are not
blanket passes. See [progress](../../../PROGRESS.md) for the Windows VM runs.

G04/G17/G18: `tests/{rail,connections,package}_acceptance.rs` cover
rendered filter/navigation, exact byte changes and Back after completion.
The group DTO carries membership; `src/list/group.rs` and Contracts
`DownloadGroupSummary.Create` both run the same seven examples. Windows
VM checks cover two simultaneous four-connection files and child/Back.
Still partial: live torrent and password flows, permissions, cancellation,
completion shell actions, notification and sound checks.

Redesign follow-up: G03/G09/G24 include installed Download next, Ctrl+Z
and deferred list-only cleanup. G08/G17 include an installed HTTP 404
recovered to completion with a refreshed loopback URL and identical bytes.
G11/G12 compact routing and expanded controls have additional render cases
`redesign-cached` and `redesign-expanded`; G20 has unit coverage for
advance passwords and standalone record keys. The 92 original scene
comparisons do not certify the new design.

G08 follow-up: Rust `job_tools`, `desktop/screens.rs` and `add/review/tests.rs`
cover file-specific category errors, move refusal recovery, multiple-row
grouping and the Smart Add route choice alongside direct redownload.
`desktop/focus/tests.rs` checks a surviving package with detached members.
Installed Properties first-drag replacement and loopback WebDAV clipboard
checks are in PROGRESS. Multi-file failures and managed moves still need
installed acceptance.

G03/G06 follow-up: `desktop/limit.rs` and `overlay.rs` cover palette
access without a toolbar anchor, conditional writes and binding server
caps. `desktop/graph.rs` and `desktop/polling.rs` cover upload eligibility,
history gaps, local timestamps, active sampling, suspension and Statistics
refresh. The desktop draw test checks expanded, summary-only and hidden
graph hit targets separately. These extend the original mockup exercises.

G06: installed graph and tooltip showed simultaneous 512/192 KB/s with
the test worker; no live peers. G24: tests cover preserving drafts across
outages, merging unrelated settings, refusing conflicting edits, reconciling
changed membership and continuing independent moves after a refusal. The
finish-file checkbox opens the completing download, as in WinUI. G09:
pointer clicks suppress keyboard rings; Tab restores them. Track clicks and
dragging verified in the installed multi-release What's New dialog. The
pinned toolkit's overflow menu is now exercised by a constrained Cascade
test (paging, off-track drag and release over a command). Installed tests
covered the desktop's own main menu and palette, not every editor menu.
G09 installed removal evidence: see PROGRESS, “Selection commands and
removal checks”. G09 fault injection verifies active and second-of-three
marker failures and retained payloads; desktop tests cover the stopping
point and refused, unconfirmed and unsent actions across disconnect.
Installed list-only partial failure verified with locked second job and
all three file hashes unchanged (PROGRESS: installed guarded failure).
G05: tests/layout_acceptance.rs exercises JSON reopen, three rendered
column layouts, provider settings and selection across live reordering.
Installed restart verified compact rail, expanded graph, selection reset.
Installed 0C93C38A: compact rows restored after upgrade, drag from Size
across nine completed rows and footer count verified (PROGRESS: Installed
drag selection and local theme). Bottom edge auto-scroll verified, 28→31.
G13: tests/torrent_intake_acceptance.rs checks stale inspection via API,
duplicate navigation, retry eligibility and mixed selection. These tests
do not cover process restart or OS-level intake.
G03: `desktop/queue_menu.rs` checks named toolbar commands against changed
queue identity and eligibility. G15: `TorBoxLive` provider reads 45/45
(PROGRESS, “Live TorBox provider reads”); desktop real-account workflows
are separate. G20: `archive/selection.rs`, `archive/notice_tests.rs`
and `desktop/focus/tests.rs` cover mixed extraction review, locked-package
membership and keyboard notice activation. Installed multi-archive
confirmation, password and standalone bulk actions remain open.

| Area | Evidence in the Rust project or Host integration suite | Still to exercise |
|---|---|---|
| G01–10 | `tests/host_contract.rs`: reconnect, loopback HTTP, byte hash, stale and valid guarded removal. `tests/pipe.rs`: coalescing and disconnects. | Full installed keyboard, grouping, layout and restart matrix |
| G11-16 | `add/review/tests.rs`, `intake.rs`, `RuntimeRemoteContainerTests.cs`: individual routes, reviewed files, package placement and password isolation. `tests/host_contract.rs`: selected provider file through mock CDN and guarded deletion. `tests/paired_contract.rs`: Smart Add to a chosen server folder. | External JDownloader, real-account and installed multi-host workflows |
| G17–23 | `desktop/completion.rs`, `desktop/telemetry.rs`, `options.rs`: managed completion, visible torrent leases, staged writes | Multi-host live permissions, telemetry and failure recovery |
| G24-29 | `queues.rs`, `desktop/lifecycle.rs`, `updates.rs`, `info/news.rs`: membership drift, close guards, passive progress and release state. `tests/paired_contract.rs`: authenticated loopback Server restart, queue start, completion hash and revoked pairing. | Installed Scheduler edits, re-pairing through the window, updater and browser repair |
| G30–36 | `sites/` tests and `SiteChangesEndToEndTests.cs`: endpoint binding, reviewed deletion, gestures, transfer conflicts and device stream retirement | Full paired-host and provider flow comparison on real data |
| PR-01–09 | `desktop/options_guard.rs`, `options.rs`, `servers/`, `updates.rs` and the web audit checks | End-to-end fault and input exercises in each row below |

## Scope decisions

- [Owner decisions](index.md#owner-decisions-recorded-2026-12-14) and [Alternative B §1](plan-alt-b.md): **full My TorBox only** (no drawer, pin, mode setting or separate provider workspace); **no Options search**. Command bar, ☰ and Ctrl+K replace the menu strip and large/small toolbar. Smart Add replaces separate add forms; container import keeps a sheet. Inspector replaces progress/package windows and Torrent Info; sparkline opens the graph. Keep the actions, facts and entry points in these new hosts. No legacy chrome requirement.
- Keep the **full** rail and all 17 chooser columns, compact defaults and distinct torrent layout. Chips supplement the rail. Diff filters, disk meter, pull-newer and Explorer drag-out are additions; they do not replace sync, conflict review or drag-in.
- Single-window v1: OS pop-outs/cascade optional C9 Phase 5; advanced UIA/Narrator hardening deferred C8 Phase 6. Keyboard, focus, roles/names, polite announcements, high contrast and reduced motion stay in v1. Windows scope excludes Mac-specific menus and power controls. Direct FTP/stream downloads remain cut; FTP **remotes** remain supported. Browser page harvesting stays in the extension.
- [Current direction](../../../ROADMAP.md) supersedes the older AOT/Uno recommendation. Preserve approved scenes down to visual detail; extend missing states using their patterns. Neither an absent illustration nor a toolkit mapping authorizes a feature cut.

## Mandatory audit overrides

WinUI is evidence of the problem in these rows. Use [inventory §8](inventory.md) and [December audit decisions](../../../ROADMAP.md) for expected behavior.

| ID / finding | Source → scene evidence | Acceptance exercise |
|---|---|---|
| PR-01 / A1 | Main:4434–35; `MainWindow.Servers.cs` `ShowServerOptionsAsync` → `options-local`, `options-server` (no save race) | Stall refresh on A, start Apply, switch to B, release A. Pin each write to its original connection or abort; **zero A writes to B**. Ignore stale replies in B. |
| PR-02 / A2 | `MainWindow.Servers.cs:497–505,940–942` → `servers-switch`, `options-server` (no guard) | Dirty multiple pages; try switcher, hotkey, palette and “All of This PC’s options”. Ask “Discard your changes?” before teardown. Keep retains edits and target; discard switches once. |
| PR-03 / A35 | `MainWindow.TorrentAdd.cs` `TorrentsOffText`; `MainWindow.Servers.cs` `OpenOptionsAsync` → `torrent-add` (off state absent) | With torrents disabled, Open Options lands on Torrents locally. On managed Host explain where to enable it; never promise a missing server page. |
| PR-04 / A28 | Main `FadeIn` (1074–76,1197); `DownloadSpeedGraph.xaml.cs` → `main-package`, `main-http` | Disable Windows animations; expand children, graph and sheets. No fade/slide, including on preference change; final content immediately visible. |
| PR-05 / A16 | `DownloadWindow.xaml.cs`, `SchedulerWindow.cs`, `Servers/ServerFolderWindow.cs`, `UpdateWindow.xaml.cs` → HTML:1480 generic Escape | Esc dismisses topmost secondary surface, restores invoking focus, respects dirty guard; cover Inspector details, Scheduler, folder picker and Update. Dismissal must not abort a committed install. Repeat for pop-outs if added. |
| PR-06 / R3 | Main:4461–62; `MainWindow.Servers.cs:1286–87` → both Options scenes (no partial result) | Fail extraction, Web UI, then both after base save. Name failures and explicitly say what succeeded; retain failed edits for retry. |
| PR-07 / A21 | `MainWindow.Servers.cs:1148–49` → `options-server` HTML:1348,1362 **already illustrated** | Verify Extraction navigation and page identify the actual selected server after switching, not a sample name or This PC. |
| PR-08 / A4 | `MainWindow.AddFlows.cs` `ShowProviderAddAsync`, `MainWindow.AddUrl.cs`, `TorrentAddDialog.cs` → `smart-add`, `torrent-add` local titles only | On managed target name it in the title for URL, links, magnet and route transitions, including paste/drop. |
| PR-09 / A15 | `MainWindow.xaml` File menu; Main `MenuDelete_Click` → `palette`, `main-http` (no File menu) | Advertise keys only in working scope. Delete/Shift+Delete act on jobs only with list focus. Test text editing, remote pane and closed menu; no global Delete binding. |

## Shell, client and download list

| ID · inventory · evidence | Source → HTML | Acceptance beyond the example |
|---|---|---|
| G01 · MW-01, INT-07 · Contract | `App.xaml.cs:83–105,175–211,238–314`, `ActivationSignal.cs`, `MainWindow.ShowJob.cs` → `main-http`, `completion`, `update-downloading` | Cold and second launch: settings, updates/update-progress, job, package, extension Show in app and shell torrent requests reach the correct target once. Restore minimized window. Close/hide follows preference and keeps Host running; explicit Exit is distinct. |
| G02 · MW-10, INT-07 · Contract | `HostConnection.cs`, `Remote/RemoteClient.cs`, `MainWindow.Events.cs`, `EventCoalescer.cs` → `main-loading`, `main-disconnected`, `main-error`, `main-empty` | Verify pipe owner, hello/capabilities by name, snapshot, correlated replies and unknown events. Slow network work uses another connection. Restart under event load: retain stale rows, suppress stale rates/actions, resync without duplicates. No engine/state-file writes by UI. |
| G03 · MW-02/03/06, DLG-06 · Missing | Main `BuildJobsContextMenu`, `SyncFileMenu`, `RefreshQueueMenus`; `MainWindow.Limits.cs` → `renderTopBar`:662–699, `palette`:968–988 | Supply contextual commands and disabled reasons for mixed selections. Include Stop All, queue start/stop by name, assign/detach, priority, simultaneous/per-download/per-server presets and custom values, custom MB/s and unlimited. Check capability and unit conversions. |
| G04 · MW-04/05/10/11 · Partial | `MainWindow.Torrents.cs:144–153`, `MainWindow.TorrentInfo.cs`, `VisibleRows.cs`, `SelectionCommands.cs` → `jobMatch`, `renderRail`:470–526 | Add conditional torrent **Active, Waiting for files, Completed, Failed** beyond five sample filters. Exercise queued, connecting, downloading, retryWaiting, verifying, paused, completed, failed, cancelled and terminal flags; counts, available actions, inline torrent children and empty views must follow rules. Preserve Added, trackers, folder and hash access in Inspector. |
| G05 · MW-05, INT-02/03/04/06 · Partial | `ListColumns.cs`, `ColumnHeaderRow.cs`, `RegionDrag.cs`, `UiStateStore.cs`, `ListLayoutStore.cs` → `main-columns`, `main-package`, `torbox-full` | Natural sorting, blanks last, pinned side rows; resize by grip/keys, double-click reset, chooser/reset per view. Ctrl/Shift, marquee with edge scroll, Ctrl+A, expand/collapse and selection survive live updates. Reopen to verify atomic layout, placement, rail, graph, expansion and separate provider/torrent settings. |
| G06 · MW-07/08, DLG-07 · Partial | `MainWindow.SpeedHistory.cs`, `SpeedGraphModel.cs`, `DownloadSpeedGraph.xaml.cs`, `StatisticsWindow.cs` → `renderStatusBar`:535–552, `statistics` | Open late with backfilled history, change 1/5/30 min/1 h, test current/average/peak, upload, timestamp hover and idle behavior. Refresh statistics every 2 s only while visible; selected count follows selection independently of Inspector. |
| G07 · MW-09, DLG-06, INT-01 · Missing | Main `MenuFind_Click`, `MenuFindNext_Click`, `MenuExport_Click`, `MenuImport_Click`, `MenuCleanOrphans_Click` → `main-http`, `palette` | Provide Ctrl+F, active filter/change/clear and F3 independently of command search. Exercise download-list export/import, error summary, orphan scan with Quarantine/Delete/Cancel and empty result. |
| G08 · MW-06, DLG-04/06 · Missing | Main `MenuMoveRename_Click`, `MenuRefreshUrl_Click`, `MenuRedownload_Click`, `MenuGroupSelected_Click` through `MenuProperties_Click`; `JobAddress.cs` → `properties`, HTTP Refresh URL button | Complete stem-selected rename/move with server roots, expired-address replacement, redownload, group/ungroup/rename and bulk category change. Include source/package facts where applicable. Respect `addressHidden` and site-only page URLs in display, copy and errors. |
| G09 · DLG-10, MW-06 · Partial | Main `ConfirmDeleteAsync`, `MenuDeleteCompleted_Click`, `RunBulkActionAsync`; `DialogArrowKeys.cs` → `confirmations`, `confirm-package`, `confirm-queue` | Verify disk checkbox off on Delete, on for Shift+Delete; Delete Completed **never deletes files**. Distinguish cancel, package deletion and list removal. Show partial failures. Destructive first, Cancel/Keep last and actually focused; arrows/Enter/Esc safe. |
| G10 · INT-01/05/06 · Contract | `CommandKey.cs`, `LiveRegion.cs`, `AppTheme.cs`, `MainWindow.Drag.cs`, `PaneDrag.cs`; [shared implementation](shared-implementation.md) §§3,5–8 → all scenes | Verify inventory shortcut scopes, focus return/pane cycling, announcements, system theme before first frame, high contrast, IME and DPI changes. Exercise inbound drops, pane navigation during drag and completed local file drag-out to Explorer including cancel/no stuck press. |

## Add, provider, inspectors and extraction

| ID · inventory · evidence | Source → HTML | Acceptance beyond the example |
|---|---|---|
| G11 · ADD-01 · Missing | `MainWindow.AddUrl.cs`, `Remote/AddUrlRules.cs`, `FolderChooser.cs` → mixed `smart-add`:991–1005 | Single URL mode: clipboard and recent history, cancellable metadata/check again, filename, category/create, description, favorites/free space, remember folder, direct bypass, Basic credentials cleared on host change. Duplicate: download again/select existing/cancel. |
| G12 · ADD-02 · Partial | Main `ShowAddLinksAsync`, `AddLinksDialog.cs`, `MainWindow.AddFlows.cs` `RunAddChoiceAsync`, `ReportAddAsync` → `smart-add` | Expand padded ranges into reviewable picks, flag malformed/no-path/duplicate rows and allow deselection. Exercise classification retry, direct override, folder/hoster, site vs archive vs package passwords, choose files later, partial acceptance and no-provider path. |
| G13 · ADD-03, FEAT-02 · Partial | `TorrentAddDialog.cs`, `MainWindow.TorrentAdd.cs`, `Remote/TorrentAddLines.cs` → `torrent-add` | Test shell, picker, Ctrl+V, drop and Open as Torrent. Inspect asynchronously with stale-result cancellation; pending/error/cache unknown, duplicate Show in list, insufficient space, route changes and local-only priorities. |
| G14 · ADD-04/05 · Partial | `ContainerImportDialog.cs`, `ContainerRowList.xaml.cs`, `Remote/ContainerImport.cs`, `MainWindow.ShowJob.cs` → `container-import` | Test 5,000+ links, tri-state groups, unreadable/expired/re-read, missing account, JDownloader unavailable/timeout/stop. Extension batch arrives as package; Show in app selects requested job, not container import. |
| G15 · FEAT-01/02, MW-09 · Partial | `ProviderPanel.cs`, `MainWindow.ProviderViews.cs`, `RemoteFileTreeView.xaml.cs`, `Remote/HosterWindow.cs` → `torbox-full`, `torbox-hosters` | Check capability-driven tabs, paging, empty/error/reload, On list navigation both ways and Added/Show/Back notice. Hierarchical selection, infected notes, tri-state parents, marquee and selected totals work across catalog, add and selection sheet. |
| G16 · FEAT-03, ADD-05, MW-06 · Missing | `MainWindow.Remote.cs:506–747`, `RemoteFileSelectionDialog.cs` → `main-waiting`, `renderSideInspector`:918–923 | Walk uncached approval, link password, retry, sequential selection and Download All Files. Distinguish remove local side row, remove provider queue entry and delete provider data with separate confirmations. |
| G17 · DLG-01/04 · Partial | `JobDetailsPanel.xaml`, `DownloadWindow.xaml.cs`, `JobCompletionEditor.cs` → `main-http`:807–850, `properties` | Restore Downloaded and State per connection beyond four sample fields; poll visible selection, byte-accurate segments, stop stale updates on switch. Distinguish cancel download from stop/hide/delete. Validate limit, completion overrides and permitted program/computer actions. |
| G18 · DLG-02/03 · Partial | `PackageWindow.cs`, `PackageArchiveSection.cs`, Main:744–746, `MainWindow.ProgressWindows.cs` → `main-package`, `completion` | Use Host `DownloadGroupSummary` and `group.action`; open selected child details and return. Test finish while inspecting, quiet jobs, reconnect without duplicate prompts, suppression preference, Enter/Open, Open With, reveal and local vs managed notifications/sound. |
| G19 · FEAT-04 · Partial | `DownloadWindow.xaml:563–579`, `DownloadWindow.TorrentControls.cs`, `DownloadWindow.TorrentTabs.cs`, `DetailsSort.cs` → `main-torrent`:718–790 | Include **Time** goal alongside global/ratio/never, preserve separate order controls, awaiting-file Start and start seeding. Verify live peer/tracker refresh with sort held under pointer, piece bitmap, announce/recheck and unavailable-control reasons. |
| G20 · FEAT-05, MW-09 · Partial | `MainWindow.Archives.cs:114–126,435–629` → `main-extractions`, `extract-pwd-bar`, `extract-pwd-sheet` | Cover standalone archive rows, extract selected or from disk/server path, password save/forget/wrong, multipart wait, retry/extract again, cancel, open output/archive folders, ready notice and delete record only. Handle source removed after extraction. |

## Options, queues, servers and maintenance

| ID · inventory · evidence | Source → HTML | Acceptance beyond the example |
|---|---|---|
| G21 · OPT-01–05/08/09/15 · Contract | `SettingsWindow.cs`, `OptionsSettingsRebase.cs`, Main `ShowSettingsDialogAsync`, `MainWindow.Servers.cs:1186–1287`, `SoundOptionsEditor.cs` → `options-local`, `options-server` | Preserve drafts between pages, focus first invalid page, merge concurrent Host changes, Apply vs Cancel, server first and abort local save on server failure. Test offline local-only pages, category add/remove/undo, favorite reorder, site limits, interval bounds, WAV validation and startup/clipboard settings. |
| G22 · OPT-06/07/10 · Partial | Main:3983–89,4324–41,4371–72; `ProviderAccountPage.cs` → `options-local`:1305–14 | Add Forget saved proxy password. Test blank keeps vs changed identity requires re-entry, write-only fields and no secret logs. Validate/clear key with confirmation, block unsaved key text, distinguish immediate effects from cancellable edits. |
| G23 · OPT-11–14 · Partial | `TorrentOptionsPage.cs`, `ExtractionOptionsPage.cs`, `WebUiOptionsPage.cs`, `SitesOptionsPage.cs` → `options-local`:1315–35 | Test missing/older capabilities, handler and firewall grant/refusal, proxy/privacy constraints, missing extractor, custom folder, password-first Web UI, ticket open and bind failure. Show missing rclone download prompt, failure/retry, update and custom path; immediate effects survive Cancel. |
| G24 · DLG-05/06 · Partial | `SchedulerWindow.cs:1113–1274`, `SchedulerRunOptionsEditor.cs`, `SchedulerFileRules.cs`, Main `ShowQueueFilesAsync` → `scheduler`, `queues`, `queue-editor`, `queue-files`, `confirm-queue` | `tests/scheduler_acceptance.rs` and queue unit tests cover dirty close, one-time/recurring conversion, opening the finishing download, action permission, quotas, retry settings, membership/order review, concurrent settings and partial move failures. Verify installed edits, remote pause/resume, stale reorder refusal and visual matching. |
| G25 · DLG-05, OPT · Guide | Guide §3; `src/DownloadManager.Contracts/Dtos.cs:295`, Main:4701, `src/DownloadManager.Host/Program.cs:237` → neither Scheduler nor Options shows sleep control | Round-trip `PreventSleepWhileDownloading` without defaulting it. Verify Host sleep prevention for jobs and remote transfers. Resolve placement of capability-gated control with owner; WinUI clone alone is not an editor. |
| G26 · DLG-11, MW-09/10 · Partial | `MainWindow.Servers.cs` `PairServerAsync`, `SaveServerAsync`, `RemoveServerAsync`; `Servers/ServerSecrets.cs`, `Servers/ServerFolderWindow.cs` → `server-add`, `servers-list`, `confirm-server`, `server-folder`, `main-error` | Test edit/re-pair/revoked token, explicit HTTP consent, sealed token only, failed removal, retry/back local and target-specific roots/new folder/permission errors. Never send local paths or stale selections to another Host. |
| G27 · DLG-08 · Partial | `MainWindow.Updates.cs`, `UpdateDialogFlow.cs`, `UpdateWindow.xaml.cs` → `update-checking`, `update`, `update-downloading`, `update-ready` | Add up-to-date, not installed, check/download failure, locked install, restarting and install failure. Test background continuation/re-entry from tray without duplicate progress, active-job warning and Later default. |
| G28 · MW-09, DLG-08/09 · Missing | `MainWindow.ServerUpdateNotice.cs` `ShowServerUpdateDialogAsync`, `DismissServerNoticeAsync`; `MainWindow.WhatsNew.cs`, `WhatsNewRules.cs` → `servers-switch` version label, `whats-new` | Show managed Docker update banner, compose/run copy instructions, notes, Not now vs Skip version. Separate local once-per-version notes, filtered Elsewhere, full notes and old Host fallback. |
| G29 · MW-08/09, DLG-06/09 · Missing | `MainWindow.ExtensionPromo.cs`, `ExtensionPromoRules.cs`, `MainWindow.BrowserRepair.cs`, Main:934–35, `MenuDiagnostics_Click` → `browser-ext`, `about`, General | Exercise one-time Get it/Not now hint, live `extensions.seen` dismissal, store links/status when unavailable, local native-host repair confirm/success/failure and diagnostics folder. Verify notices link opens shipped file. |

## Remote files

| ID · inventory · evidence | Source → HTML | Acceptance beyond the example |
|---|---|---|
| G30 · SITES-01/04 · Partial | `MainWindow.SitesHome.cs`, `SitesHomeRules.cs`, `SiteDialog.cs`, `Remote/SitesRules.cs` → `sites-home`, `sites-add`, `sites-add-form` | Open once with password, ephemeral limit, Remember, edit/test/remove. Generate fields from `sites.kinds`; beyond SFTP success test FTP TLS/port/plain warning, WebDAV vendor, S3/B2, OAuth fields, saved secrets, failed draft test and Save anyway. |
| G31 · SITES-05 · Missing | `SiteFlows.cs` `ReplaceKeyAsync`, `TrustCertificateAsync`; `SiteFlows.SignIn.cs` `PasteTokenAsync`, `CancelOnHostAsync` → `sites-ssh-key`, `sites-tls`, `sites-oauth` | Changed SSH key requires old/new comparison, second confirmation and re-probe. Test untrustable/forget certificate, browser launch failure, actual token-paste sheet, cancel polling on Host, expiry and retry. |
| G32 · SITES-02 · Missing | `SitesPanel.xaml.cs`, `PathBar.cs`, `MainWindow.SitesExtras.cs` `PreviewSelectedAsync`, `SyncLinkedFolderAsync` → `sites-twopane` buttons only | Provide remote-only layout, pagination, modified sort/filter, stars, remembered path, loading/backoff/Fix. Space opens image/text preview. Linked-folder sync reviews directional diff, now/next/every schedule; pull-newer is not a substitute. |
| G33 · SITES-03 · Partial | `MainWindow.TwoPanes.cs`, `LocalPane.xaml.cs`, `LocalRecycle.cs`, `MainWindow.SitesExtras.cs` `CopyBetweenCoreAsync` → `sites-twopane` | Test local editable path/environment expansion, local stars, Recycle vs permanent delete, linked navigation, both copy directions with second remote and read-only source restrictions. Retain pane choice and handle navigation while listing. |
| G34 · SITES-07 · Partial | `MainWindow.SiteChanges.cs` `AskNameAsync`, `MainWindow.SiteConflicts.cs` `AskConflictAsync`, `ConfirmDeleteAsync` → `sites-conflict`, `confirm-remote-delete` | Validate new folder/rename. Test upload and download, incomplete-list batch fallback, apply-to-rest, skip/replace/keep both and cancellation. Count files/bytes asynchronously before destructive confirmation; verify folder opt-in and count errors. |
| G35 · SITES-06 · Partial | `SiteTransfersBar.xaml.cs`, `MainWindow.SiteTransfers.cs`, `Remote/SiteTransferRules.cs` → `sites-transfers`:1148–1170 | Exercise per-row pause/resume/cancel/retry/clear, expanded file paging, open/reveal/show remote, auth/key Fix and return, Retry all/Clear done. Resize and persist bar; activity remains discoverable away from remote. |
| G36 · SITES-03/06 · Guide | Guide §3; `docs/ipc-protocol.md:201–217`, `MainWindow.Drag.cs`, `HostConnection.Sites.cs` → `sites-twopane` local example only | Distinguish UI device, managed Host filesystem and remote. Verify capability/transport support before offering device transfers; where supported exercise `sites.device.*` or HTTP equivalent both ways, cancellation and cleanup. Do not reinterpret a local Explorer path as a server path. Record unsupported topology explicitly. |

## Evidence to close a row

Record ID, build/Host capabilities, input state, observed result and redacted evidence. For visuals compare the named scene side by side in both themes, narrow/wide and scaled DPI; capture added states separately. For contracts use isolated Hosts (`DOWNLOADMANAGER_INSTANCE`, `DOWNLOADMANAGER_DATA`), `tools/TestServer`, live transitions and failure injection; for target isolation record which Host received each operation. A matching happy-path screenshot cannot close a failure, persistence or routing check.
