using System.Diagnostics;
using System.Drawing;
using System.Windows.Forms;
using DownloadManager.Contracts;
using DownloadManager.Core;
using DownloadManager.Core.Providers;
using DownloadManager.Persistence;
using DownloadManager.Runtime;
using DownloadManager.Runtime.Archives;
using DownloadManager.Runtime.Ipc;
using DownloadManager.Runtime.Remote;
using DownloadManager.Runtime.WebUi;
using DownloadManager.Tray;

namespace DownloadManager.Host;

internal static class Program
{
    /// <summary>
    /// Every program the Host opens (a downloaded file, a completion program) inherits its current
    /// directory, and Windows will not rename or remove a folder that a running program has as
    /// its current directory. Starting from app\ therefore blocked updates and uninstall for as
    /// long as anything opened from here stayed open. Work from a folder the app does not own.
    /// </summary>
    private static void LeaveProgramFolder()
    {
        try
        {
            var profile = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
            if (Directory.Exists(profile)) Environment.CurrentDirectory = profile;
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or System.Security.SecurityException) { }
    }

    [STAThread]
    private static int Main(string[] args)
    {
        LeaveProgramFolder();
        if (args is ["--desktop-server-bridge"])
            return DesktopServerBridge.RunAsync(Console.OpenStandardInput(), Console.OpenStandardOutput()).GetAwaiter().GetResult();
        var configureStartup = args.FirstOrDefault(arg =>
            arg.StartsWith("--configure-sign-in-launch=", StringComparison.OrdinalIgnoreCase));
        // Setup's "Open magnet links and .torrent files with Inbound" task (owner, 2026-11-12): turns torrents and the
        // handler on. Only "enabled": an unticked task leaves the user's choice as it is.
        var configureTorrentHandler = args.FirstOrDefault(arg =>
            arg.StartsWith("--configure-torrent-handler=", StringComparison.OrdinalIgnoreCase));
        var configuring = configureStartup is not null || configureTorrentHandler is not null;
        using var mutex = new Mutex(initiallyOwned: true, PipeNames.MutexName(), out var createdNew);
        string? takeOverNote = null;
        if (!createdNew)
        {
            // Never rewrite settings behind a running service's single-writer authority.
            if (configuring) return 1;
            switch (WaitForExistingInstance(mutex, TimeSpan.FromSeconds(5), out var sawExiting))
            {
                case ExistingInstance.Answered:
                    TryLogBeforeStart("Another Host is running for this profile; asked it to open its window and exiting.");
                    return 0;
                case ExistingInstance.Busy:
                    TryLogBeforeStart(sawExiting
                        ? $"Another Host is exiting but still held this profile after {ExitingWait.TotalSeconds:0} seconds; exiting."
                        : "Another Host holds this profile but did not answer within 5 seconds; exiting.");
                    return 0;
                case ExistingInstance.Abandoned:
                    takeOverNote = "The previous Host ended without releasing this profile (killed or crashed); taking over.";
                    break;
                default:
                    takeOverNote = sawExiting
                        ? "The previous Host finished exiting while this one was starting; taking over."
                        : "The previous Host released this profile while this one was starting; taking over.";
                    break;
            }
        }

        Application.SetHighDpiMode(HighDpiMode.PerMonitorV2);
        Application.EnableVisualStyles();
        Application.SetCompatibleTextRenderingDefault(false);

        StoragePaths paths;
        try
        {
            paths = StoragePaths.CreateDefault();
            paths.EnsureCreated();
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or ArgumentException)
        {
            // There is nowhere to log this: a sandbox profile whose folder can't be used, or no folder at all.
            Console.Error.WriteLine($"Host could not use a data folder: {ex.GetType().Name}");
            return 5;
        }

        var log = new FileLogger(paths.LogsDirectory);
        log.Info($"Host starting; version {Protocol.HostVersion}, state '{paths.Root}'.");
        if (takeOverNote is not null) log.Info(takeOverNote);

        AppDomain.CurrentDomain.UnhandledException += (_, e) =>
            log.Error($"Unhandled exception: {e.ExceptionObject}");
        Application.ThreadException += (_, e) => log.Error($"UI thread exception: {e.Exception}");

        try
        {
            // Setup must apply this even when the optional postinstall launch is skipped.
            // Do not initialize the runtime: configuration must not start queued downloads.
            if (configuring)
            {
                // A fallback data folder (roaming or next to the exe) would configure the wrong settings.
                var overridden = Environment.GetEnvironmentVariable("DOWNLOADMANAGER_DATA");
                var expectedRoot = Path.GetFullPath(string.IsNullOrWhiteSpace(overridden) ? AppFolders.DataRoot() : overridden)
                    .TrimEnd(Path.DirectorySeparatorChar);
                if (!string.Equals(Path.GetFullPath(paths.Root).TrimEnd(Path.DirectorySeparatorChar), expectedRoot, StringComparison.OrdinalIgnoreCase))
                    throw new InvalidOperationException($"Setup could not use the data folder {expectedRoot}; the host resolved {paths.Root}.");
                var value = configureStartup?.Split('=', 2)[1];
                if (value is not (null or "enabled" or "disabled")) return 2;
                var handler = configureTorrentHandler?.Split('=', 2)[1];
                if (handler is not (null or "enabled")) return 2;
                var store = new JsonSettingsStore(paths);
                var settings = store.LoadAsync().GetAwaiter().GetResult();
                if (value is not null) settings.LaunchAtStartup = value == "enabled";
                if (handler is not null)
                {
                    settings.TorrentsEnabled = true;
                    settings.TorrentHandler = true;
                }

                store.SaveAsync(settings).GetAwaiter().GetResult();
                // Like TryApplyStartup: isolated test state must not replace or delete the installed user's Run entry
                // (2026-11-12: a test run with DOWNLOADMANAGER_DATA removed the installed app's entry).
                if (value is not null && string.IsNullOrWhiteSpace(overridden))
                    StartupRegistration.Apply(settings.LaunchAtStartup, StartupRegistration.HostExecutablePath());
                // Registered now, so links open with Inbound even before the app is started; the Host keeps it in step
                // with Options from then on (it removes it again when torrents are turned off).
                if (handler is not null) new TorrentHandlerSync(log).Apply(true);
                return 0;
            }

            // Measurement aid for soak runs; does nothing unless DOWNLOADMANAGER_GC_LOG is set.
            using var gcLog = GcMemoryLog.StartFromEnvironment(log.Info);
            var jobStore = new JsonJobStore(paths, log.Info);
            var checkpoints = new JsonCheckpointStore(paths);
            var settingsStore = new JsonSettingsStore(paths);
            var engine = new HttpDownloadEngine(
                new EngineOptions
                {
                    MaxAttempts = 5,
                    InitialRetryDelay = TimeSpan.FromSeconds(2),
                    MaxRetryDelay = TimeSpan.FromSeconds(60),
                    ConnectTimeout = TimeSpan.FromSeconds(20),
                    ReadTimeout = TimeSpan.FromSeconds(90),
                    AllowLocalNetwork = true,
                },
                checkpoints: checkpoints);
            var completionExecutor = new HostCompletionActionExecutor(log.Info);
            // One power request for downloads and site transfers (SITES.4): held while either is running.
            var sharedSleep = new SharedSleepPrevention(new WindowsSleepPrevention(log.Info));
            var sleepPrevention = sharedSleep.Share();
            var postDownloadHook = new HostPostDownloadHook(log.Info);
            var remote = RemoteProviderSetup.Create(paths, engine, log.Info);
            log.Secrets = remote.Registry;
            var service = new DownloadManagerService(
                paths, jobStore, checkpoints, settingsStore, engine, log.Info,
                completionActions: completionExecutor,
                sleepPrevention: sleepPrevention,
                postDownloadHook: postDownloadHook,
                linkBroker: remote.Broker,
                linkSecrets: remote.Registry,
                torrentEngine: DownloadManager.Torrents.TorrentSetup.Create(paths.Root, new TorrentStore(paths), log.Info));
            foreach (var provider in remote.Registry.All)
            {
                // Addresses saved earlier may turn out to hold a key that was only just entered.
                if (provider.Account is { } account)
                {
                    account.Changed += (_, _) => FireAndForget(service.ProtectStoredSecretsAsync(), log);
                }
            }

            // Attaches to the service, so it must exist before anything can finish.
            var archives = new ArchiveCoordinator(service, new JsonArchiveStore(paths, log.Warn), log.Info);
            var remoteJobs = remote.CreateCoordinator(paths, service, archives, log.Info);
            var remoteCommands = new RemoteCommands(remote.Registry, remoteJobs, log: log.Info);
            // D8: a .torrent or container file a browser (or another PC's window) uploaded through the web bridge, by its
            // reference. The bridge keeps them in <data>\uploads; without the bridge program nothing can upload, so the
            // hello then has no "uploads" and the web UI and the window keep their upload items hidden.
            var bridgeLauncher = new WebBridgeLauncher(log.Warn);
            if (File.Exists(bridgeLauncher.BridgePath))
                remoteJobs.ResolveReference = new UploadFolder(Path.Combine(paths.Root, UploadFolder.FolderName)).Resolve;
            service.ResolveTorrentUpload = remoteJobs.ResolveReference is null ? null : remoteJobs.ResolveUpload;
            service.DirectAddresses = remoteJobs;
            service.InitializeAsync().GetAwaiter().GetResult();

            // Ordinary downloads don't depend on this. Clients just don't get the archive commands this time.
            var archivesStarted = false;
            try
            {
                archives.InitializeAsync().GetAwaiter().GetResult();
                archivesStarted = true;
            }
            catch (Exception ex)
            {
                log.Error($"Archive extraction could not start: {ex.GetType().Name}");
                archives.ShutdownAsync().GetAwaiter().GetResult();
            }

            // After the service, because reconciling can create local jobs straight away. A job left
            // Submitting by a crash becomes SubmissionUnknown here, and the provider's list decides.
            var remoteStarted = false;
            try
            {
                remoteJobs.StartAsync().GetAwaiter().GetResult();
                remoteStarted = true;
            }
            catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
            {
                // Ordinary downloads don't depend on this. Clients just don't get the remote commands.
                log.Warn($"Remote jobs could not start: {ex.GetType().Name}");
            }

            service.NativeHostState = NativeHostRegistration.Read;
            // UI.R41: the native host tells which browser's extension came; the window says so.
            service.ExtensionSightings = new ExtensionSightings(paths.Root, log.Warn, nativeHostLogs: paths.LogsDirectory);
            // UI.B31: read now, off the start path, so the first window doesn't wait on the one-time look at the native host's logs.
            var sightings = service.ExtensionSightings;
            _ = Task.Run(() => sightings.Snapshot());
            service.TrayAvailable = true;

            var controller = new HostController(service, log);
            // Update restarts keep frontends alive (they show restart progress); a user exit closes them too.
            service.UpdateShutdownRequested += (_, _) => controller.RequestShutdown();
            // D8: a browser on another device, through the web bridge, asks for the web role and gets these rights.
            var webSessions = new WebSessionProfile(service, controller.Capabilities, archivesStarted ? archives : null,
                remoteStarted ? remote.Registry : null, remoteStarted ? remoteJobs : null, log.Info);
            // D8: the web UI. With its box cleared this starts nothing: no process, no timer, nothing listening.
            var webUi = new WebUiSupervisor(new WebUiConfigStore(paths.Root),
                new WebUiPlatform(bridgeLauncher, new WindowsFirewallRules(log.Warn), new TcpListenerOwner(),
                    new WebUiPasswordFile(paths.Root, log.Warn), new LocalNetworkAddresses()),
                paths.Root, PipeNames.HostHelloPipe(), log);
            // SITES.2: Sites. Off until turned on in Options; with it off no rclone runs and nothing is checked for updates.
            var sites = new DownloadManager.Runtime.Sites.SitesCommands(paths.Root, log.Info,
                updater: DownloadManager.Runtime.Sites.SitesCommands.CreateUpdater(paths.Root, new ProxiedClientHandler(engine), log.Info),
                sleepPrevention: sharedSleep.Share(), preventSleep: () => service.GetSettings().PreventSleepWhileDownloading);
            sites.Transfers.DownloadFolder = service.SiteDownloadFolder; // SITES.11: a download with no folder named
            var dispatcher = new HostCommandDispatcher(service, controller, log, remoteStarted ? remoteCommands : null)
            {
                Archives = archivesStarted ? new ArchiveIpcDispatcher(archives) : null,
                WebSessions = webSessions.Rights,
                WebUi = webUi,
                Sites = sites,
            };
            webUi.Changed += (_, status) => dispatcher.BroadcastWebUiChanged(status);
            sites.Changed += (_, change) => dispatcher.BroadcastSitesChanged(change);
            sites.TransfersChanged += (_, change) => dispatcher.BroadcastSiteTransfersChanged(change);
            // Site transfers take a share of the overall speed limit, as torrents do (SITES.4).
            sites.Transfers.ActivityChanged += service.OnSiteTransfersActivityChanged;
            sites.Transfers.Measured += service.OnSiteTransfersMeasured;
            service.AttachSiteTransfers(sites.Transfers.Demand, sites.Transfers.SetSpeedLimit);
            service.AttachSiteSchedule(sites.ScheduleAsync);
            webUi.CloseWebSessions = () => dispatcher.CloseSessions(ClientRoles.Web);
            var pipe = new HostPipeServer(dispatcher, log);
            archives.Changed += (_, change) => dispatcher.BroadcastArchiveChanged(change);
            void ExitApplication() => _ = Task.Run(async () =>
            {
                try { await dispatcher.NotifyExitingAsync(TimeSpan.FromSeconds(1)).ConfigureAwait(false); }
                finally { controller.RequestShutdown(); }
            });
            completionExecutor.ExitHost = ExitApplication;
            dispatcher.Start();
            pipe.Start();

            var currentSettings = service.GetSettings();
            using var updateMonitor = new HostUpdateMonitor(service, log.Info);
            TryApplyStartup(currentSettings.LaunchAtStartup, log);
            TryRepairNativeHostKeys(log);
            var torrentHandler = new TorrentHandlerSync(log);
            torrentHandler.Apply(service.TorrentsAvailable && currentSettings.TorrentsEnabled && currentSettings.TorrentHandler);
            service.SettingsChanged += (_, next) =>
            {
                currentSettings = service.GetSettings();
                updateMonitor.ApplySettings(currentSettings);
                TryApplyStartup(next.LaunchAtStartup, log);
                torrentHandler.Apply(service.TorrentsAvailable && currentSettings.TorrentsEnabled && currentSettings.TorrentHandler);
                log.Info("Settings updated.");
            };

            var trayActions = new TrayActions(
                Open: () => controller.OpenUi(),
                OpenSettings: () => controller.OpenUi("settings"),
                PauseAll: () => FireAndForget(service.PauseAllAsync(), log),
                ResumeAll: () => FireAndForget(service.ResumeAllAsync(), log),
                Exit: ExitApplication,
                IntegrationStatus: () => BrowserIntegrationText(service),
                ActiveCount: () => service.ActiveDownloadCount(),
                UpdateText: () => updateMonitor.UpdateText,
                // UI.R40: both update entries open the window's one Check for Updates dialog, which checks, shows what's
                // new, downloads and installs; the automatic check and install stay the monitor's.
                InstallUpdate: () => controller.OpenUi(UiPages.Updates),
                CheckForUpdates: () => controller.OpenUi(UiPages.Updates),
                SiteTransferCount: () => sites.Transfers.RunningCount(),
                Comparison: new TrayComparison(AppContext.BaseDirectory, controller.OpenComparisonWinUi));

            var icon = LoadIcon();
            var tray = new TrayApplicationContext(trayActions, icon);
            updateMonitor.Attach(tray.Notify);
            updateMonitor.Start();
            controller.UiContext = SynchronizationContext.Current;
            if (controller.UiContext is null)
            {
                var context = new WindowsFormsSynchronizationContext();
                SynchronizationContext.SetSynchronizationContext(context);
                controller.UiContext = context;
            }

            webUi.Notice = (title, message) => tray.Notify(title, message);
            // Off the start path: the bridge takes a moment, and the pipe it talks to is open already.
            _ = Task.Run(async () =>
            {
                try { await webUi.StartAsync().ConfigureAwait(false); }
                catch (Exception ex) { log.Error($"The web UI could not start: {ex.GetType().Name}"); }
            });

            var copiedLinks = new CopiedLinks(service, remoteJobs);
            using var clipboardMonitor = new HostClipboardMonitor(
                () => currentSettings.ClipboardMonitoring,
                url => _ = AddClipboardDownloadAsync(copiedLinks, tray, url, log),
                copiedLinks.DescribeForLog,
                log.Info);
            clipboardMonitor.Start();
            // Settings change on the pipe's threads; the clipboard listener window belongs to this one.
            service.SettingsChanged += (_, _) => controller.UiContext?.Post(_ => clipboardMonitor.Apply(), null);
            // The tray refreshes on changes instead of every second.
            service.JobChanged += (_, _) => tray.RequestRefresh();
            service.SettingsChanged += (_, _) => tray.RequestRefresh();
            // SITES.4: a site transfer starting or ending shows in the tooltip too.
            sites.Transfers.ActivityChanged += () => tray.RequestRefresh();

            var finishedQueueSounds = new System.Collections.Concurrent.ConcurrentDictionary<int, byte>();
            using var eventSounds = new CompletionSoundPlayer(log.Warn);
            void PlayEventSound(string key, SettingsDto settings)
            {
                _ = Task.Run(async () =>
                {
                    try { await eventSounds.PlayAsync(key, settings.EventSoundFiles).ConfigureAwait(false); }
                    catch (Exception ex) { log.Warn($"Event sound failed: {ex.GetType().Name}"); }
                });
            }
            using var downloadNotices = new DownloadNotices(service, archivesStarted ? archives : null, notice =>
            {
                var current = currentSettings;

                // The kind only: a notice's title and message carry file names.
                log.Info($"Download notice: {notice.Kind}");
                switch (notice.Kind)
                {
                    case DownloadNoticeKind.Completed:
                        if (current.NotifyOnCompletion) tray.Notify(notice.Title, notice.Message);
                        if (current.PlayCompletionSound) PlayEventSound("completed", current);
                        break;
                    case DownloadNoticeKind.Failed:
                        tray.Notify(notice.Title, notice.Message);
                        if (current.EventSoundFiles.ContainsKey("failed")) PlayEventSound("failed", current);
                        break;
                    case DownloadNoticeKind.Extraction:
                        tray.Notify(notice.Title, notice.Message);
                        break;
                    case DownloadNoticeKind.PackageExtractionCompleted:
                        if (current.NotifyOnCompletion) tray.Notify(notice.Title, notice.Message);
                        break;
                }
            }, log.Warn);

            // Remote items that come to need the user, by count. Ready to choose follows the completion setting, as
            // finished downloads do; a failure always shows, as a failed download's does.
            using var remoteNotices = remoteStarted
                ? RemoteNotices.Listen(remoteJobs, TimeProvider.System, () => currentSettings.NotifyOnCompletion, AppWindowInFront.Now, notice =>
                {
                    // Counts and the provider's name only, so it can be logged as it is.
                    log.Info($"Remote notice: {notice.Title}: {notice.Message}");
                    tray.Notify(notice.Title, notice.Message);
                }, log.Warn)
                : null;
            // Magnets whose file list came in and wait for a choice: as a provider's "ready to choose".
            using var torrentNotices = TorrentNotices.Listen(service, TimeProvider.System, () => currentSettings.NotifyOnCompletion, AppWindowInFront.Now, notice =>
            {
                log.Info("Torrent notice: ready to choose files");
                tray.Notify(notice.Title, notice.Message);
            }, log.Warn);
            // T10: a finished .torrent download goes to the torrent dialog where torrents can go somewhere.
            Func<bool> torrentFilesOffered = () => TorrentFileOffers.TorrentsCanGo(service, remoteStarted ? remote.Registry : null);
            using var downloadWindows = new DownloadWindows(service, () => currentSettings.ShowCompletionDialog, window =>
            {
                // Process launch has no WinForms affinity. Keep it off the engine's event path
                // and independent of the tray synchronization context.
                _ = Task.Run(() =>
                {
                    if (window.IsPackage) controller.OpenPackage(window.Id);
                    else controller.OpenDownload(window.Id);
                });
            }, log.Warn) { TorrentFilesOffered = torrentFilesOffered };
            using var torrentFileOffers = new TorrentFileOffers(service, torrentFilesOffered,
                paths => _ = Task.Run(() => controller.OpenTorrentFiles(paths)), log: log.Warn);
            service.JobChanged += (_, e) =>
            {
                var current = currentSettings;
                var starting = (e.ChangeType == "added" && e.Job.StartMode == "startNow") ||
                    (e.ChangeType == "progress" && e.Job.State is "connecting" or "downloading");
                if (e.ChangeType is "added" or "queued" || starting) finishedQueueSounds.TryRemove(e.Job.QueueId, out var previousQueueSound);
                if (e.ChangeType is "completed" or "failed" && e.Job.IsQueued && current.EventSoundFiles.ContainsKey("queueFinished") &&
                    service.GetSnapshot().Jobs.Where(job => job.IsQueued && job.QueueId == e.Job.QueueId)
                        .All(job => job.QueueRetryAt is null && job.State is ("completed" or "failed" or "cancelled")) &&
                    finishedQueueSounds.TryAdd(e.Job.QueueId, 0))
                    PlayEventSound("queueFinished", current);
            };

            // Audit 2 M18: timers count only time awake, so a resume from sleep or a clock or time-zone change wakes the
            // scheduler at once. Raised on this thread's message loop (Application.Run below).
            Microsoft.Win32.PowerModeChangedEventHandler onPowerMode = (_, e) =>
            {
                if (e.Mode == Microsoft.Win32.PowerModes.Resume) service.NotifyClockChanged();
            };
            EventHandler onTimeChanged = (_, _) =>
            {
                TimeZoneInfo.ClearCachedData();
                service.NotifyClockChanged();
            };
            Microsoft.Win32.SystemEvents.PowerModeChanged += onPowerMode;
            Microsoft.Win32.SystemEvents.TimeChanged += onTimeChanged;

            log.Info("Host ready.");
            // Start Menu / desktop shortcuts pass --open so a fresh start shows the window;
            // a second launch already opens it through ProbeExistingInstance.
            if (args.Contains("--open", StringComparer.OrdinalIgnoreCase))
            {
                controller.OpenUi();
            }

            // A client can ask for an exit as soon as the pipe is open, before there is a loop to end.
            if (!controller.ExitWasRequested) Application.Run(tray);

            log.Info("UI loop exited; shutting down.");
            Microsoft.Win32.SystemEvents.PowerModeChanged -= onPowerMode;
            Microsoft.Win32.SystemEvents.TimeChanged -= onTimeChanged;

            // Shutting down stops what is running, which isn't news about any package.
            downloadNotices.Dispose();
            remoteNotices?.Dispose();
            torrentNotices.Dispose();
            downloadWindows.Dispose();
            try
            {
                // First, so no browser starts anything while the rest stops.
                webUi.StopAsync().GetAwaiter().GetResult();
            }
            catch (Exception ex)
            {
                log.Warn($"Web UI shutdown: {ex.GetType().Name}");
            }

            try
            {
                // rclone quits (core/quit, then a kill); the job object would end it anyway when this process goes.
                sites.DisposeAsync().AsTask().GetAwaiter().GetResult();
            }
            catch (Exception ex)
            {
                log.Warn($"Sites shutdown: {ex.GetType().Name}");
            }

            try
            {
                // Broadcasts end before the sessions close, as they did when both lived in the pipe server.
                dispatcher.Stop();
                pipe.StopAsync().GetAwaiter().GetResult();
            }
            catch (Exception ex)
            {
                log.Warn($"Pipe shutdown: {ex.Message}");
            }

            try
            {
                archives.ShutdownAsync().GetAwaiter().GetResult();
            }
            catch (Exception ex)
            {
                log.Error($"Archive shutdown: {ex.GetType().Name}");
            }

            try
            {
                remoteJobs.StopAsync().GetAwaiter().GetResult();
            }
            catch (Exception ex)
            {
                log.Warn($"Remote jobs shutdown: {ex.GetType().Name}");
            }

            try
            {
                service.ShutdownAsync().GetAwaiter().GetResult();
            }
            catch (Exception ex)
            {
                log.Error($"Service shutdown: {ex.Message}");
            }

            webSessions.Dispose();
            remoteCommands.Dispose();
            sharedSleep.Dispose();
            remote.Dispose();
            engine.Dispose();
            tray.ExitNow();
            log.Info("Host stopped.");
            return 0;
        }
        catch (Exception ex)
        {
            log.Error($"Host failed to start: {ex}");
            if (!args.Contains("--background", StringComparer.OrdinalIgnoreCase))
            {
                MessageBox.Show($"Inbound Download Manager host failed to start:\r\n{ex.Message}",
                    "Inbound Download Manager", MessageBoxButtons.OK, MessageBoxIcon.Error);
            }

            return 1;
        }
        finally
        {
            try
            {
                mutex.ReleaseMutex();
            }
            catch (ApplicationException)
            {
                // not the owner
            }
        }
    }

    private static async Task AddClipboardDownloadAsync(
        CopiedLinks copiedLinks,
        TrayApplicationContext tray,
        string url,
        FileLogger log)
    {
        try
        {
            var outcome = await copiedLinks.AddAsync(url).ConfigureAwait(false);
            if (outcome.Title is { } title)
            {
                tray.Notify(title, outcome.Words ?? string.Empty);
            }

            if (outcome.Problem is { } problem)
            {
                log.Warn(problem);
            }
        }
        catch (Exception ex)
        {
            log.Error($"Clipboard download failed ({copiedLinks.DescribeForLog(url)}): {UrlRedactor.RedactText(ex.ToString())}");
        }
    }

    private enum ExistingInstance
    {
        Answered,
        Busy,
        Released,
        Abandoned,
    }

    private enum Probe
    {
        NoAnswer,
        Answered,
        Exiting,
    }

    /// <summary>
    /// UI.B12: the mutex outlives a Host killed with taskkill /F until Windows has closed its handles, so a start
    /// in that moment used to find it, take the dying process for a running copy and exit with 0. A live copy
    /// answers on its pipe; a dying one doesn't, and its mutex is soon released or abandoned. Whichever comes
    /// first within the wait decides. A copy that holds the mutex and never answers (still starting, or hung)
    /// keeps it: two Hosts on one profile would break the single writer. A copy that says it is exiting (the user
    /// asked it to) gets up to <see cref="ExitingWait"/> more to finish its shutdown and let go.
    /// </summary>
    private static ExistingInstance WaitForExistingInstance(Mutex mutex, TimeSpan wait, out bool sawExiting)
    {
        var deadline = DateTimeOffset.UtcNow + wait;
        sawExiting = false;
        while (true)
        {
            try
            {
                if (mutex.WaitOne(TimeSpan.FromMilliseconds(200))) return ExistingInstance.Released;
            }
            catch (AbandonedMutexException)
            {
                // The wait still acquired it.
                return ExistingInstance.Abandoned;
            }

            switch (ProbeExistingInstance(TimeSpan.FromMilliseconds(300)))
            {
                case Probe.Answered:
                    return ExistingInstance.Answered;
                case Probe.Exiting when !sawExiting:
                    sawExiting = true;
                    var exitingDeadline = DateTimeOffset.UtcNow + ExitingWait;
                    if (exitingDeadline > deadline) deadline = exitingDeadline;
                    break;
            }

            if (DateTimeOffset.UtcNow >= deadline) return ExistingInstance.Busy;
        }
    }

    /// <summary>A clean exit stops downloads and saves their state before it lets go of the profile.</summary>
    private static readonly TimeSpan ExitingWait = TimeSpan.FromSeconds(30);

    /// <summary>For the exits before the Host's own log exists. A second copy appends to the running one's file.</summary>
    private static void TryLogBeforeStart(string message)
    {
        try
        {
            var paths = StoragePaths.CreateDefault();
            new FileLogger(paths.LogsDirectory).Info(message);
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or ArgumentException)
        {
            // There is nowhere to log this.
        }
    }

    /// <summary>
    /// Asks a running copy to open its window. The request is written only after the copy's hello, so it goes once,
    /// and only to a copy that is serving: a pipe end that a dying process still holds can accept a connection but
    /// never sends a frame, and a copy that is exiting sends host.exiting instead of the hello.
    /// </summary>
    private static Probe ProbeExistingInstance(TimeSpan connectTimeout)
    {
        IpcClient? client = null;
        try
        {
            // PERF.7: no snapshot. Events stay on so a host.exiting broadcast reaches the probe (UI.B12); an older Host sends
            // the snapshot anyway, and the reply loop below reads past it.
            client = IpcClient.ConnectAsync(new ClientHelloDto { Snapshot = false, Events = true }, connectTimeout)
                .GetAwaiter().GetResult();
            using (var hello = new CancellationTokenSource(TimeSpan.FromSeconds(2)))
            {
                var first = client.ReadAsync(hello.Token).GetAwaiter().GetResult();
                if (first is null) return Probe.NoAnswer;
                if (first.Type == MessageTypes.HostExiting) return Probe.Exiting;
                if (first.Type != MessageTypes.ServerHello) return Probe.NoAnswer;
            }

            // The copy said hello, so it is serving; the reply only tells whether an exit began in between. A slow
            // reply still counts as answered: asking again would open a second window.
            var request = IpcMessage.Create(MessageTypes.HostOpenUi, new HostActionRequest { Action = string.Empty });
            using var reply = new CancellationTokenSource(TimeSpan.FromSeconds(2));
            try
            {
                client.SendAsync(request, reply.Token).GetAwaiter().GetResult();
                while (client.ReadAsync(reply.Token).GetAwaiter().GetResult() is { } frame)
                {
                    if (frame.Type == MessageTypes.HostExiting) return Probe.Exiting;
                    if (frame.ReplyTo == request.Id) return Probe.Answered;
                }

                // It closed the pipe after the request: an exit began in between.
                return Probe.Exiting;
            }
            catch (OperationCanceledException)
            {
                return Probe.Answered;
            }
            catch (IOException)
            {
                return Probe.Exiting;
            }
        }
        catch (Exception)
        {
            // No pipe, no frame, or it closed under us: the copy is still starting or already going.
            return Probe.NoAnswer;
        }
        finally
        {
            if (client is not null)
            {
                client.DisposeAsync().AsTask().GetAwaiter().GetResult();
            }
        }
    }

    /// <summary>
    /// T1 step 6b: the magnet and .torrent handler follows Options › Torrents. Written only when the wanted state
    /// changes (and once at start, which also points it at this install's exe after an update).
    /// </summary>
    private sealed class TorrentHandlerSync(FileLogger log)
    {
        private readonly Lock _sync = new();
        private bool? _applied;

        public void Apply(bool wanted)
        {
            // Isolated test/portable state must not replace or delete the installed user's handler.
            if (!string.IsNullOrWhiteSpace(Environment.GetEnvironmentVariable("DOWNLOADMANAGER_DATA"))) return;
            lock (_sync)
            {
                // Counted as applied only once the registry write succeeded, so a failed one is tried again on the next
                // settings change instead of being skipped until the Host restarts.
                if (_applied == wanted) return;
                var executable = HostController.FindUiExecutable();
                if (executable is null)
                {
                    if (wanted) log.Warn("The magnet and .torrent handler wasn't registered: the window exe wasn't found.");
                    return;
                }

                try
                {
                    using var machineClasses = Microsoft.Win32.Registry.LocalMachine.OpenSubKey(@"Software\Classes");
                    var registration = new TorrentHandlerRegistration(Microsoft.Win32.Registry.CurrentUser, executable, machineClasses);
                    var changed = wanted ? registration.Register() : registration.Remove();
                    _applied = wanted;
                    if (!changed) return;
                    TorrentHandlerRegistration.NotifyShell();
                    log.Info(wanted ? "Registered the magnet and .torrent handler." : "Removed the magnet and .torrent handler.");
                }
                catch (Exception ex) when (ex is UnauthorizedAccessException or IOException or System.Security.SecurityException)
                {
                    log.Warn($"Could not update the magnet and .torrent handler: {ex.GetType().Name}");
                }
            }
        }
    }

    private static void TryApplyStartup(bool enabled, FileLogger log)
    {
        // Isolated test/portable state must not replace or delete the installed user's Run entry.
        if (!string.IsNullOrWhiteSpace(Environment.GetEnvironmentVariable("DOWNLOADMANAGER_DATA")))
        {
            return;
        }

        try
        {
            StartupRegistration.Apply(enabled, StartupRegistration.HostExecutablePath());
        }
        catch (Exception ex)
        {
            log.Warn($"Could not update sign-in startup: {ex.Message}");
        }
    }

    private static void TryRepairNativeHostKeys(FileLogger log)
    {
        var failure = NativeHostRegistration.TryRepair();
        if (failure is not null)
        {
            log.Warn($"Could not repair the browser bridge registration: {failure}");
        }
    }

    private static string BrowserIntegrationText(DownloadManagerService service)
    {
        return NativeHostRegistration.Read().IntegrationText(service.GetSettings().BrowserIntegrationEnabled);
    }

    private static void FireAndForget(Task task, FileLogger log)
    {
        _ = task.ContinueWith(t =>
        {
            if (t.Exception is not null)
            {
                log.Error($"Tray action failed: {t.Exception.GetBaseException().Message}");
            }
        }, TaskScheduler.Default);
    }

    private static Icon? LoadIcon()
    {
        var candidate = Path.Combine(AppContext.BaseDirectory, "app.ico");
        if (File.Exists(candidate))
        {
            return new Icon(candidate);
        }

        return Environment.ProcessPath is { } process
            ? Icon.ExtractAssociatedIcon(process)
            : SystemIcons.Application;
    }
}
