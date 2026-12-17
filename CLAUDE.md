# CLAUDE.md — agent onboarding

Read this first, then `GOAL.md`, `ROADMAP.md`, and `PROGRESS.md`, the
authoritative tracking. Update them after every meaningful increment.

## Rust migration (owner, 2026-12-17)

The target is complete C# removal. Follow the [migration plan](docs/plans/rust-migration.md). Every replacement must match or improve the corresponding C# behavior. Compare real packaged Hosts under identical isolated workloads, including actual downloads, file hashes, interruption, restart, performance and rollback. Keep the C# reference available through acceptance. Planning does not authorize cutover or publication.

## Product boundaries

Support the desktop, browser extensions, CLI, standalone server and web UI. Keep retired clients and their release tooling out of the active tree. WinUI and Uno are reference-only: preserve linked dependencies and use their behavior as evidence, not as a target for fixes. The public desktop window is Rust on all three platforms.

Read the [documentation index](docs/README.md) and [frontend contract](docs/new-frontend-guide.md) before changing a frontend. Follow the approved redesign, compare actual workflows and screenshots with reference data, and obtain independent review before closing a UI milestone. Coordinate shared toolkit work with `mdfile`; inspect existing toolkit code before adding controls.

One Host owns engine, persistence, scheduler and IPC. Desktop clients reconnect by named pipe on Windows or Unix socket on Linux and macOS. Keep orchestration testable in Runtime. Native Messaging stdout is protocol-only. Browser downloads are cancelled only after durable Host acceptance. Never commit credentials, browser profiles, cookies or captures containing secrets. Use disposable profiles for checks. If user action is required, ask for steps and outcome, never passwords, codes or private links.

## Commands

```powershell
dotnet build DownloadManager.slnx -c Release
dotnet test tests\DownloadManager.Engine.Tests\DownloadManager.Engine.Tests.csproj -c Release
dotnet test tests\DownloadManager.Integration.Tests\DownloadManager.Integration.Tests.csproj -c Release
powershell -ExecutionPolicy Bypass -File scripts\build.ps1
powershell -ExecutionPolicy Bypass -File scripts\test.ps1
powershell -ExecutionPolicy Bypass -File scripts\publish.ps1
powershell -ExecutionPolicy Bypass -File scripts\install.ps1
powershell -ExecutionPolicy Bypass -File scripts\package.ps1
```

Extension:

```powershell
cd extensions\chrome
npm ci
npx tsc --noEmit
npm run build
# chrome://extensions -> Developer mode -> Load unpacked -> dist
```

The rclone end-to-end tests (remote transfers, copies between remotes) skip without
`INBOUND_RCLONE` and say so only as "skipped"; set it for the shell before a Sites change is
called tested. A Windows rclone 1.76.0 is kept outside the repository:

```powershell
$env:INBOUND_RCLONE = "$env:USERPROFILE\tools\rclone\rclone.exe"
```

TorBox live tests call the real API, so they are opt-in. The project builds with the solution, but
`dotnet test` finds nothing in it without `-p:RunLiveTests=true`, `scripts\test.ps1` doesn't list it,
and without the key each test skips and says why. Set the key for this one shell, and never echo it.
Output carries no key, link or name.

```powershell
# Reads only.
dotnet test tests\DownloadManager.TorBox.LiveTests\DownloadManager.TorBox.LiveTests.csproj -c Release -p:RunLiveTests=true --filter Category=TorBoxLive --logger "console;verbosity=detailed"
# Sends only-if-cached requests for invented content, which create nothing. Also needs TORBOX_LIVE_SUBMIT=1.
dotnet test tests\DownloadManager.TorBox.LiveTests\DownloadManager.TorBox.LiveTests.csproj -c Release -p:RunLiveTests=true --filter Category=TorBoxLiveSubmit --logger "console;verbosity=detailed"
```

## Conventions

- Nullable enabled, implicit usings, file-scoped namespaces, async APIs with
  `CancellationToken`, no `.Result`/`.Wait()` on I/O. A few synchronous bridge
  entry points use `GetAwaiter().GetResult()` intentionally.
- Engine must remain UI-agnostic and testable against the local HTTP server.
- All durable writes: temp file in same directory + atomic replace + fsync where
  practical. Checkpoints must be recoverable after a kill at any point.
- Payload placement: never put download bytes in the state directory. The job's
  single random-access part file must live in `DestinationDirectory`
  (`<final>.<jobId>.part`), with ranges written at final offsets, so completion
  is a same-volume rename. Do not reintroduce a fixed temp directory or an
  assembly copy. Only metadata/checkpoints stay in app data.
- Never mark a feature `implemented` without linked acceptance evidence.
  Use `partial`, `blocked`, or `unverified` otherwise.
- Do not add unlabelled stubs or settings that do nothing.
- Own branding/assets only.
- Keep `PROGRESS.md` current at each checkpoint; commit coherent increments.

## Delegation and review

Delegate work to subagents, parallelizing independent tasks. Keep the main
chat light with brief updates, blockers and consolidated results.
Before merging any implementation, the coordinating agent must review the
combined diff and verification evidence and resolve blocking findings.

For the Rust migration, Astra coordinates and owns architecture, acceptance criteria, concurrency, durability, security, IPC and integration. Use Sol for bounded implementation and Neon for independent reference analysis and test design. Assign each worker specific files and focused checks. Do not route work to GLM. Review the combined diff and reproduce the results before acceptance.

Fable reviews milestones and releases externally. Prepare the base and candidate hashes, diff, evidence and open questions for the owner. Record the returned findings and verify fixes. Keep sign-off pending until the external review arrives. A reviewer's verdict does not replace execution evidence.

## Known traps

- Project tracking lives in `GOAL.md`, `ROADMAP.md` and `PROGRESS.md`, not in session task tools.
- **Chrome stable 156 removed `--load-extension`**. Manual “Load unpacked” works;
  for automation use Chrome for Testing 156+ (verified path:
  `%LOCALAPPDATA%\Temp\opencode\cft2\chrome-win64\chrome.exe`; the older
  `...\opencode\cft\chrome-win64` copy lost its version manifest and fails to start with a side-by-side error).
  Chrome for Testing loads the extension with `--load-extension` and a fresh
  profile. Do not waste time automating Chrome stable's folder picker.
  CfT reads `HKCU\Software\Chromium\NativeMessagingHosts` before Chrome's key, so register a test
  build with `scripts\register-test-native-host.ps1 -NativeExe <test NativeHost.exe>` and run it with
  `-Remove` afterwards. It refuses when the key is taken (another track's test) and never touches the
  Chrome, Edge or Firefox keys (TEST.3).
- Firefox without writing any key (it uses the installed app's Firefox key): start `firefox.exe --headless --no-remote --remote-debugging-port <p>
  --profile <fresh dir>` with `DOWNLOADMANAGER_INSTANCE`/`DOWNLOADMANAGER_DATA` set, and load
  `extensions\chrome\dist-firefox` with WebDriver BiDi `webExtension.install`. The installed native host
  then connects to the test instance's Host (EXT.B3 check, 2026-11-08).
- Mandatory enterprise policy is not a reliable path here; use CfT/manual.
- An agent shell can read a stale native-host registry value while a normal terminal reads the real one,
  and Chrome launched from the agent shell then reports "Specified native messaging host not found".
  Run browser tests from a normal terminal. The reason the views differ is not established; to read the
  real value from an agent shell use WMI `StdRegProv` `GetStringValue` under `HKEY_USERS\<SID>`.
- The harness denies child-process writes to user `Downloads` and default
  LocalAppData, so Host state falls back to `artifacts\app\data` during tests.
  Use `test-downloads` for browser-test destinations.
- Native-host registration is per user and must point at an absolute
  `DownloadManager.NativeHost.exe`; `scripts\register-native-host.ps1` does this.
- A store zip or CRX unpacked by hand has no `key`, so its ID comes from its folder and the native
  host is `forbidden`. That is not a release fault. Use `scripts\make-store-id-test.ps1`.
- Never dump registry values containing cookies into committed files; redact.
- The repo root has an explicit **Low mandatory integrity label** (agent sandbox setup); everything
  built here inherits it, and Windows runs Low-labelled exes at Low integrity. That is the real cause
  of "harness can't write LocalAppData/Downloads" and of the local installer failing with
  "unable to create the directory %TEMP%\is-*.tmp, Error 5" unless run as admin.
  `scripts\build-installer.ps1` now relabels the setup Medium; check with `icacls <file>`.
- TestServer and UI executables lock their output during builds; stop them or use
  `scripts\publish.ps1`, which handles this.
