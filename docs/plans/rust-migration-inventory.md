# C# retirement inventory

Companion to the [migration plan](rust-migration.md) and [acceptance protocol](rust-host-acceptance.md). Source baseline: `8d10ba99180abed31807df7f9039b0532ee7e45a`, 17 December 2026. This is a scope inventory. **Zero rows have been accepted as ported by this inventory.** Keep new C# behavior in sync with the comparison baseline until cutover.

`git ls-files '*.cs' '*.csproj'` gives 1,148 C# files and 48 projects. Counts below attribute each file to its directory once. Linked files still require checks for every consuming target. Example: Android links Host/RemoteProviderSetup.cs. Count shared folders separately. Refresh on the actual baseline and fail coverage checks on additions without an owner, test and disposition.

## src — 20 projects, 657 C# files

| Project | Files | Required replacement or retirement evidence |
|---|---:|---|
| [Android](../../src/DownloadManager.Android/DownloadManager.Android.csproj) | 81 | Rust app logic and embedded runtime; replace .NET Android shell. Verify signed in-place upgrade, foreground service, share intents, notifications, storage grants, paired control and recovery on device. |
| [Archives](../../src/DownloadManager.Archives/DownloadManager.Archives.csproj) | 13 | 7-Zip supervision, inspection, staging, password handling, multipart extraction, conflict and rollback safety. |
| [Cli](../../src/DownloadManager.Cli/DownloadManager.Cli.csproj) | 9 | Match command aliases, exit codes, JSON and plain output, automation, no-start and installer calls. |
| [Containers](../../src/DownloadManager.Containers/DownloadManager.Containers.csproj) | 10 | Parse supported link containers and retain limits, preview, per-entry failures, consent and JDownloader handoff. |
| [Contracts](../../src/DownloadManager.Contracts/DownloadManager.Contracts.csproj) | 41 | Versioned IPC, browser and remote contracts, rights, shared helper policies, changelog assets and update verification. |
| [Core](../../src/DownloadManager.Core/DownloadManager.Core.csproj) | 30 | Policy and state types, paths, rate and admission decisions, queue rules, provider interfaces and invariants. |
| [Desktop.Uno](../../src/DownloadManager.Desktop.Uno/DownloadManager.Desktop.Uno.csproj) | 8 | Retired. Inventory any shared assets, retain references in history, remove project and build references. |
| [Desktop.WinUI](../../src/DownloadManager.Desktop.WinUI/DownloadManager.Desktop.WinUI.csproj) | 180 | Retired. Preserve reference evidence; replace any remaining shared code, comparison scripts, resources and packaging dependencies before removal. |
| [Engine](../../src/DownloadManager.Engine/DownloadManager.Engine.csproj) | 8 | HTTP transport and metadata, segmentation, budgets, resume, file finalization and retries. Require full Host download comparisons. |
| [Host.Linux](../../src/DownloadManager.Host.Linux/DownloadManager.Host.Linux.csproj) | 19 | Linux and macOS bootstrap, sockets, singleton, launch and sleep integration, trust storage, browser, tray/menu and updater. |
| [Host](../../src/DownloadManager.Host/DownloadManager.Host.csproj) | 25 | Windows lifecycle, pipes, installation and system actions. Check linked consumers including Android and Unix before deletion. |
| [Mobile](../../src/DownloadManager.Mobile/DownloadManager.Mobile.csproj) | 53 | Port presentation rules and orchestration, pairing and settings; test local, paired and offline transitions. |
| [NativeHost](../../src/DownloadManager.NativeHost/DownloadManager.NativeHost.csproj) | 2 | Browser framing and trust, durable acceptance, cancellation, failure retention and actual browser tests. |
| [Persistence](../../src/DownloadManager.Persistence/DownloadManager.Persistence.csproj) | 11 | Versioned stores, crash ordering, migrations, secrets, quarantine, import and downgrade. |
| [Providers.TorBox](../../src/DownloadManager.Providers.TorBox/DownloadManager.Providers.TorBox.csproj) | 4 | API and error mapping, pacing, link refresh, account-scoped reconciliation with Runtime. |
| [Runtime](../../src/DownloadManager.Runtime/DownloadManager.Runtime.csproj) | 108 | Single-writer orchestration, IPC, scheduling, retries, settings, remote jobs, Sites, archives, torrents and bridge rights. |
| [Server](../../src/DownloadManager.Server/DownloadManager.Server.csproj) | 20 | Headless and bridge operation, HTTP/WebSocket, pairing, streaming, filesystem confinement, Docker and updates. |
| [Sites](../../src/DownloadManager.Sites/DownloadManager.Sites.csproj) | 23 | rclone supervision, trust, OAuth, file operations and batch recovery alongside Runtime. |
| [Torrents](../../src/DownloadManager.Torrents/DownloadManager.Torrents.csproj) | 10 | Worker protocol and lifecycle, priorities, recheck, seed and repair, controlled real swarm and resume tests. |
| [Tray](../../src/DownloadManager.Tray/DownloadManager.Tray.csproj) | 2 | Native Windows tray lifetime, status, commands and notifications; UI crash and restart checks. |


## tests — 13 projects, 439 C# files

| Project | Files | Required replacement or retirement evidence |
|---|---:|---|
| [Archives.Tests](../../tests/DownloadManager.Archives.Tests/DownloadManager.Archives.Tests.csproj) | 13 | Archive behavior, recovery, safety fixtures and native extraction. |
| [Containers.Tests](../../tests/DownloadManager.Containers.Tests/DownloadManager.Containers.Tests.csproj) | 6 | Parser corpus, preview, rejection and resource limits. |
| [Core.Tests](../../tests/DownloadManager.Core.Tests/DownloadManager.Core.Tests.csproj) | 96 | Domain invariants, source-generated DTO assumptions translated into wire tests, policy and platform guards. |
| [Engine.Tests](../../tests/DownloadManager.Engine.Tests/DownloadManager.Engine.Tests.csproj) | 15 | Transport, persistence, connection fairness, telemetry, recovery and rate limits. |
| [Integration.Tests](../../tests/DownloadManager.Integration.Tests/DownloadManager.Integration.Tests.csproj) | 182 | Port subprocess scenarios and source audits; replace implementation-specific assertions with enforceable successor invariants. |
| [Mobile.Tests](../../tests/DownloadManager.Mobile.Tests/DownloadManager.Mobile.Tests.csproj) | 45 | Rust mobile logic and device-level equivalents. |
| [Server.Tests](../../tests/DownloadManager.Server.Tests/DownloadManager.Server.Tests.csproj) | 30 | HTTP, WebSocket, bridge scopes, revocation and volume tests. |
| [Sites.Tests](../../tests/DownloadManager.Sites.Tests/DownloadManager.Sites.Tests.csproj) | 20 | rclone integration, local and remote safety, trust and sync cases. |
| [TestSupport](../../tests/DownloadManager.TestSupport/DownloadManager.TestSupport.csproj) | 1 | Replace shared builders and isolation utilities for every caller. |
| [TorBox.LiveTests](../../tests/DownloadManager.TorBox.LiveTests/DownloadManager.TorBox.LiveTests.csproj) | 5 | Retain separate read-only and explicit opt-in actions, skip reasons and redaction. |
| [TorBox.Tests](../../tests/DownloadManager.TorBox.Tests/DownloadManager.TorBox.Tests.csproj) | 5 | Deterministic service, policy and reconciliation fixtures. |
| [Torrents.Tests](../../tests/DownloadManager.Torrents.Tests/DownloadManager.Torrents.Tests.csproj) | 17 | Real worker, IPC, piece accounting, repair and seeding regressions. |
| [Tray.Tests](../../tests/DownloadManager.Tray.Tests/DownloadManager.Tray.Tests.csproj) | 1 | Command routing and native lifecycle acceptance. |

Also replace the three helpers in [tests/Shared](../../tests/Shared): JSON samples, PPK fixtures and test paths.

## tools — 15 projects, 52 C# files

| Project | Files | Required replacement or retirement evidence |
|---|---:|---|
| [AvaloniaTk](../../tools/AndroidToolkits/Avalonia/AvaloniaTk.csproj) | 3 | Retired Android toolkit experiment. Preserve decisions and retire sources. |
| [Maui](../../tools/AndroidToolkits/Maui/Maui.csproj) | 4 | Retired Android toolkit experiment. Preserve decisions and retire sources. |
| [Native](../../tools/AndroidToolkits/Native/Native.csproj) | 3 | Retired Android toolkit experiment. Preserve decisions and retire sources. |
| [UnoTk](../../tools/AndroidToolkits/Uno/UnoTk.csproj) | 3 | Retired Android toolkit experiment. Preserve decisions and retire sources. |
| [AndroidTrial](../../tools/AndroidTrial/AndroidTrial.csproj) | 11 | Retire experiment after extracting relevant acceptance fixtures. |
| [AndroidTrialServer](../../tools/AndroidTrialServer/AndroidTrialServer.csproj) | 1 | Replace any remaining fixture dependencies before retiring. |
| [AndroidUpdateSigner](../../tools/AndroidUpdateSigner/AndroidUpdateSigner.csproj) | 1 | Rust signing tool; disposable-key vectors, old/new verifier interoperability, offline production signing boundary. |
| [Bench](../../tools/Bench/Bench.csproj) | 7 | Replace benchmark producers and retain comparable raw outputs, server ceilings and measurement units. |
| [HostFixture](../../tools/DesktopParity/HostFixture/HostFixture.csproj) | 2 | Port isolated desktop Host fixture; support selecting either binary. |
| [PairFixture](../../tools/DesktopParity/PairFixture/PairFixture.csproj) | 1 | Port pairing fixture with scoped temporary state and revocation. |
| [WinUiBenchmark](../../tools/DesktopParity/WinUiBenchmark/WinUiBenchmark.csproj) | 3 | Freeze reference outputs and replace active comparison dependencies, then retire. |
| [RcloneProbe](../../tools/RcloneProbe/RcloneProbe.csproj) | 1 | Preserve separately identified Android probe and device safety guards in replacement tests. |
| [TestServer](../../tools/TestServer/TestServer.csproj) | 6 | Replace fixture server, proxy servers and TorBox stubs; cross-check old/new fixtures before switching. |
| [TorrentWorkerProbe](../../tools/TorrentWorkerProbe/TorrentWorkerProbe.csproj) | 2 | Port worker tests with real child processes, failure and shutdown checks. |
| [UpdateSigner](../../tools/UpdateSigner/UpdateSigner.csproj) | 1 | Rust signing CLI with compatibility vectors and independently verified package and manifest signatures. |

Also retire the three shared C# sources in [AndroidToolkits/Shared](../../tools/AndroidToolkits/Shared) with the experiments.

## Wire coverage seed

237 distinct string constants across five message families at this revision. This includes events, replies and errors. It is **not** a count of commands or a claim of complete behavior coverage. Expand each entry into role × capability × success/error/state rows per the acceptance protocol. Match against dispatcher branches, actual client sends and received messages. Reconcile dynamic strings, legacy aliases, HTTP routes, browser messages, worker stdio, private bridge commands, CLI switches and OS launch intents separately. Require an explanation for every unmatched entry.

### [MessageTypes](../../src/DownloadManager.Contracts/Protocol.cs) (113)

`server.hello`, `server.incompatible`, `client.hello`, `jobs.snapshot`, `job.event`, `job.add`,
`job.addResult`, `file.metadata`, `file.metadataResult`, `job.pause`, `job.resume`, `job.cancel`,
`job.retry`, `job.remove`, `job.moveToQueue`, `job.refreshUrl`, `job.update`, `job.reveal`,
`job.open`, `job.drag`, `job.redownload`, `job.connections`, `job.connectionsResult`, `job.actionResult`,
`host.statusResult`, `jobs.pauseAll`, `jobs.resumeAll`, `settings.get`, `settings.update`, `settings.result`,
`settings.downloadFolders`, `settings.downloadFoldersResult`, `folders.space`, `folders.spaceResult`, `folders.browse`, `folders.browseResult`,
`folders.create`, `queue.action`, `group.action`, `group.actionResult`, `groups.changed`, `settings.changed`,
`host.status`, `host.shutdown`, `host.exiting`, `host.ping`, `host.openUi`, `host.pickFolder`,
`host.folderPicked`, `update.progress`, `update.latest`, `network.wait`, `extensions.seen`, `host.cleanOrphans`,
`host.cleanOrphansResult`, `host.actionResult`, `handoff.request`, `handoff.ack`, `handoff.error`, `statistics.get`,
`statistics.result`, `speed.history`, `speed.historyResult`, `speed.meeting`, `speed.meetingState`, `jobs.query`,
`job.segments`, `job.segmentsResult`, `update.check`, `update.checkResult`, `update.download`, `update.downloadResult`,
`update.install`, `update.installResult`, `update.defer`, `update.notice`, `update.dismiss`, `update.notes`,
`update.dockerLatest`, `changelog.get`, `changelog.result`, `remote.account.get`, `remote.account.setKey`, `remote.account.clearKey`,
`remote.account.validate`, `remote.account.result`, `remote.classify`, `remote.classifyResult`, `remote.add`, `remote.addResult`,
`remote.list`, `remote.listResult`, `remote.item.get`, `remote.item.result`, `remote.files`, `remote.filesResult`,
`remote.select`, `remote.retry`, `remote.checkNow`, `remote.remove`, `remote.deleteRemote`, `remote.startQueued`,
`remote.actionResult`, `remote.archivePassword`, `remote.container.preview`, `remote.container.previewResult`, `remote.container.add`, `remote.container.addResult`,
`remote.container.sendToJd`, `remote.container.sendResult`, `remote.changed`, `remote.hosters`, `remote.hostersResult`

### [ArchiveMessageTypes](../../src/DownloadManager.Contracts/ArchiveDtos.cs) (18)

`archive.`, `archive.settings.get`, `archive.settings.set`, `archive.settings.result`, `archive.list`, `archive.listResult`,
`archive.extract`, `archive.extractResult`, `archive.setPassword`, `archive.retry`, `archive.cancel`, `archive.remove`,
`archive.actionResult`, `archive.passwords.list`, `archive.passwords.add`, `archive.passwords.remove`, `archive.passwords.result`, `archive.changed`

### [SitesMessageTypes](../../src/DownloadManager.Contracts/SiteDtos.cs) (69)

`sites.get`, `sites.setEnabled`, `sites.list`, `sites.save`, `sites.remove`, `sites.kinds`,
`sites.probe`, `sites.trust`, `sites.trustSftpEndpoint`, `sites.test`, `sites.certificate`, `sites.certificateResult`,
`sites.signIn`, `sites.signInCancel`, `sites.signInResult`, `sites.device.readOpen`, `sites.device.writeOpen`, `sites.device.createOpen`,
`sites.device.read`, `sites.device.write`, `sites.device.close`, `sites.device.stream`, `sites.device.chunk`, `sites.rclone.install`,
`sites.rclone.check`, `sites.browse`, `sites.star`, `sites.transfer.start`, `sites.transfer.safeDownload`, `sites.transfer.pause`,
`sites.transfer.resume`, `sites.transfer.cancel`, `sites.transfer.retry`, `sites.transfer.stopFile`, `sites.transfer.startFile`, `sites.openOnce`,
`sites.close`, `sites.testDraft`, `sites.keep`, `sites.here`, `sites.hereResult`, `sites.remember`,
`sites.preview`, `sites.previewResult`, `sites.sync.plan`, `sites.sync.planResult`, `sites.sync.run`, `sites.sync.schedule`,
`sites.transfer.schedule`, `sites.transfer.clear`, `sites.transfer.list`, `sites.transfer.get`, `sites.status`, `sites.listResult`,
`sites.result`, `sites.kindsResult`, `sites.probeResult`, `sites.browseResult`, `sites.transfer.result`, `sites.transfer.listResult`,
`sites.transfer.changed`, `sites.changed`, `sites.mkdir`, `sites.rename`, `sites.count`, `sites.delete`,
`sites.deleteFiles`, `sites.countResult`, `sites.changeResult`

### [TorrentMessageTypes](../../src/DownloadManager.Contracts/TorrentDtos.cs) (29)

`torrent.inspect`, `torrent.inspectResult`, `torrent.add`, `torrent.addResult`, `torrent.setFiles`, `torrent.files`,
`torrent.filesResult`, `torrent.actionResult`, `torrent.peers`, `torrent.peersResult`, `torrent.trackers`, `torrent.trackersResult`,
`torrent.pieces`, `torrent.piecesResult`, `torrent.seed`, `torrent.options`, `torrent.optionsResult`, `torrent.setOptions`,
`torrent.recheck`, `torrent.announce`, `torrent.details`, `torrent.detailsResult`, `torrent.watch`, `torrent.network`,
`torrent.networkResult`, `torrent.listEntries`, `torrent.listEntriesResult`, `torrent.import`, `torrent.importResult`

### [WebUiMessageTypes](../../src/DownloadManager.Contracts/WebUiDtos.cs) (8)

`webui.get`, `webui.set`, `webui.setPassword`, `webui.recheck`, `webui.openTicket`, `webui.status`,
`webui.ticket`, `webui.changed`

## Outside the project files

- Nine inline C# candidates from `git grep -in 'Add-Type' -- '*.ps1'`: scripts/{prepare-inbound-icon, run-on-hidden-desktop, soak-hide-window, ui-accessibility-check, ui-capture, ui-drive, ui-inventory, ui-keyboard-check}.ps1 and tools/DesktopParity/Measure-IdleThreads.ps1. Replace compiled snippets with Rust tooling. Check assembly-only loads separately; remove any dependency on app or SDK assemblies. Check generated code and other scripts as well.
- Rust already has two tests that launch .NET: [host_contract.rs](../../src/DownloadManager.Desktop.Rust/tests/host_contract.rs) runs HostFixture and [paired_contract.rs](../../src/DownloadManager.Desktop.Rust/tests/paired_contract.rs) runs PairFixture. Replace both launch paths. Replace the [Dockerfile](../../Dockerfile) SDK builder, ASP.NET runtime base and `dotnet` entry point together. Test the web assets and persistent volume with the Rust image.
- Trace Directory.Build.props/targets, global.json, DownloadManager.slnx, Toolkit.props, all seven workflow files, setup, bootstrappers, Docker layers, signing, benchmark and release scripts. Preserve versions, icons, translations, store identities, update feeds, notices and user data outside retired directories.
- Final proof: clean checkout and release builds with no .NET SDK, workloads or C# compiler; run installed artifacts without an application .NET runtime, including bundled or AOT C#; inspect packages, dependencies, helpers, CI and generated sources. Require zero active C# sources/projects and zero legacy fixtures needed for routine development. Preserve immutable comparison evidence outside the release. A compatibility filename alone does not establish which implementation shipped.
