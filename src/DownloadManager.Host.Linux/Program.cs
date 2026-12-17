using System.Runtime.InteropServices;
using DownloadManager.Contracts;
using DownloadManager.Core;
using DownloadManager.Persistence;
using DownloadManager.Runtime;
using DownloadManager.Runtime.Archives;
using DownloadManager.Runtime.Ipc;
using DownloadManager.Runtime.Remote;
using DownloadManager.Runtime.WebUi;

namespace DownloadManager.Host;

/// <summary>
/// The Linux desktop Host: one per user, the single writer of the data folder, serving the window, the CLI and the
/// browser bridge over Unix sockets. Composed as the Windows Host is (<c>DownloadManager.Host/Program.cs</c>), in the
/// same start and stop order, without what has no Linux part yet.
/// <list type="bullet">
/// <item><c>--open</c>: open the window once ready (or, when a Host is already running, ask it to).</item>
/// <item><c>--background</c>: start without opening anything (sign-in start).</item>
/// </list>
/// Exit codes: 0 stopped normally, 1 failed, 3 another Host has the data folder and couldn't be reached, 5 no data folder.
/// </summary>
internal static class Program
{
    private static async Task<int> Main(string[] args)
    {
        if (!OperatingSystem.IsLinux() && !OperatingSystem.IsMacOS())
        {
            Console.Error.WriteLine("This is the Linux and macOS Host; on Windows, run DownloadManager.Host.");
            return 1;
        }

        // Private desktop helpers run even when another process holds the Host lock.
        // Keep stdout exclusively for the socket path or the framed bridge protocol.
        if (args is ["--desktop-socket"])
        {
            Console.WriteLine(UnixSockets.PathFor(PipeNames.HostPipe()));
            return 0;
        }
        if (args is ["--desktop-server-bridge"])
            return await DesktopServerBridge.RunAsync(Console.OpenStandardInput(), Console.OpenStandardOutput());

        // macOS has no setsid(1): DetachedProcess starts the Host in the background, and the Host leaves its starter's
        // session here, so a browser that ends the native host's process group doesn't end the Host.
        // Only a Host meant for the background: one run by hand from a terminal keeps it, so Ctrl-C still ends it.
        if (OperatingSystem.IsMacOS() && args.Contains("--background")) DetachedProcess.LeaveSession();

        // What the Host opens inherits this; the program's own folder (an AppImage mount) isn't one to hold.
        Environment.CurrentDirectory = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
        var open = args.Contains("--open", StringComparer.Ordinal);

        StoragePaths paths;
        try
        {
            paths = StoragePaths.CreateDefault();
            paths.EnsureCreated();
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or ArgumentException)
        {
            Console.Error.WriteLine($"The Host could not use a data folder: {ex.GetType().Name}");
            return 5;
        }

        // One Host per data folder, as the Windows Host's mutex gives it. .NET takes an exclusive flock() here.
        using var instanceLock = InstanceLock.TryAcquire(paths.Root);
        // The Mac launcher must distinguish a free profile from a Host
        // that is still shutting down or cannot be reached by its socket.
        if (OperatingSystem.IsMacOS() && args is ["--desktop-lock-available"])
            return instanceLock is null ? 3 : 0;
        if (instanceLock is null)
        {
            return await AskRunningHostAsync(open).ConfigureAwait(false) ? 0 : 3;
        }

        var log = new FileLogger(paths.LogsDirectory);
        log.Info($"{(OperatingSystem.IsMacOS() ? "macOS" : "Linux")} Host starting; version {Protocol.HostVersion}, state '{paths.Root}'.");
        AppDomain.CurrentDomain.UnhandledException += (_, e) => log.Error($"Unhandled exception: {e.ExceptionObject}");

        try
        {
            return await RunAsync(paths, log, open).ConfigureAwait(false);
        }
        catch (Exception ex)
        {
            log.Error($"Host failed to start: {ex}");
            Console.Error.WriteLine($"Inbound's Host failed to start: {ex.Message}");
            return 1;
        }
    }

    private static async Task<int> RunAsync(StoragePaths paths, FileLogger log, bool open)
    {
        SecretProtector.Use(OpenSecretKey(paths, log));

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
        var remote = RemoteProviderSetup.Create(paths, engine, log.Info);
        log.Secrets = remote.Registry;
        using var notifications = new DesktopNotifications(log.Warn);
        var completionExecutor = new LinuxCompletionActionExecutor(log.Info) { Notice = notifications.Notify };
        // One power request for downloads and site transfers (SITES.4): held while either is running.
        using var sharedSleep = new SharedSleepPrevention(OperatingSystem.IsMacOS() ? new MacSleepPrevention(log.Info) : new LogindSleepPrevention(log.Info));
        var sleepPrevention = sharedSleep.Share();
        var service = new DownloadManagerService(
            paths, jobStore, checkpoints, settingsStore, engine, log.Info,
            completionActions: completionExecutor,
            sleepPrevention: sleepPrevention,
            postDownloadHook: new HostPostDownloadHook(log.Info),
            linkBroker: remote.Broker,
            linkSecrets: remote.Registry,
            torrentEngine: DownloadManager.Torrents.TorrentSetup.Create(paths.Root, new TorrentStore(paths), log.Info));
        foreach (var provider in remote.Registry.All)
        {
            // Addresses saved earlier may turn out to hold a key that was only just entered.
            if (provider.Account is { } account)
                account.Changed += (_, _) => Observe(service.ProtectStoredSecretsAsync(), log, "Protecting saved addresses");
        }

        // Attaches to the service, so it must exist before anything can finish.
        var archives = new ArchiveCoordinator(service, new JsonArchiveStore(paths, log.Warn), log.Info);
        var remoteJobs = remote.CreateCoordinator(paths, service, archives, log.Info);
        var remoteCommands = new RemoteCommands(remote.Registry, remoteJobs, log: log.Info);
        service.DirectAddresses = remoteJobs;
        await service.InitializeAsync().ConfigureAwait(false);

        // Ordinary downloads don't depend on this. Clients just don't get the archive commands this time.
        var archivesStarted = false;
        try
        {
            await archives.InitializeAsync().ConfigureAwait(false);
            archivesStarted = true;
        }
        catch (Exception ex)
        {
            log.Error($"Archive extraction could not start: {ex.GetType().Name}");
            await archives.ShutdownAsync().ConfigureAwait(false);
        }

        // After the service, because reconciling can create local jobs straight away.
        var remoteStarted = false;
        try
        {
            await remoteJobs.StartAsync().ConfigureAwait(false);
            remoteStarted = true;
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            log.Warn($"Remote jobs could not start: {ex.GetType().Name}");
        }

        service.TrayAvailable = false;
        // UI.R41: the native host tells which browser's extension came; the window says so.
        service.ExtensionSightings = new ExtensionSightings(paths.Root, log.Warn, nativeHostLogs: paths.LogsDirectory);
        // UI.B31: read now, off the start path, so the first window doesn't wait on the one-time look at the native host's logs.
        var sightings = service.ExtensionSightings;
        _ = Task.Run(() => sightings.Snapshot());
        var platform = new LinuxHostPlatform(service, log);
        // D8: a .torrent or container file a browser uploaded through the web bridge, by its reference.
        var bridgeLauncher = new WebBridgeLauncher(log.Warn);
        if (File.Exists(bridgeLauncher.BridgePath))
            remoteJobs.ResolveReference = new UploadFolder(Path.Combine(paths.Root, UploadFolder.FolderName)).Resolve;
        service.ResolveTorrentUpload = remoteJobs.ResolveReference is null ? null : remoteJobs.ResolveUpload;
        // D8: a browser on another device, through the web bridge, asks for the web role and gets these rights.
        using var webSessions = new WebSessionProfile(service, platform.Capabilities, archivesStarted ? archives : null,
            remoteStarted ? remote.Registry : null, remoteStarted ? remoteJobs : null, log.Info);
        // D8: the web UI. With its box cleared this starts nothing: no process, no timer, nothing listening.
        var webUi = new WebUiSupervisor(new WebUiConfigStore(paths.Root),
            new WebUiPlatform(bridgeLauncher, new LinuxFirewall(), new ProcListenerCheck(),
                new WebUiPasswordFile(paths.Root, log.Warn), new LocalNetworkAddresses()),
            paths.Root, PipeNames.HostHelloPipe(), log);
        // SITES.2: Sites. Off until turned on in Options; with it off no rclone runs and nothing is checked for updates.
        var sites = new DownloadManager.Runtime.Sites.SitesCommands(paths.Root, log.Info,
            updater: DownloadManager.Runtime.Sites.SitesCommands.CreateUpdater(paths.Root, new ProxiedClientHandler(engine), log.Info),
            sleepPrevention: sharedSleep.Share(), preventSleep: () => service.GetSettings().PreventSleepWhileDownloading);
        sites.Transfers.DownloadFolder = service.SiteDownloadFolder; // SITES.11: a download with no folder named
        var dispatcher = new HostCommandDispatcher(service, platform, log, remoteStarted ? remoteCommands : null)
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
        archives.Changed += (_, change) => dispatcher.BroadcastArchiveChanged(change);
        completionExecutor.ExitHost = () => _ = Task.Run(async () =>
        {
            try { await dispatcher.NotifyExitingAsync(TimeSpan.FromSeconds(1)).ConfigureAwait(false); }
            finally { platform.RequestShutdown(); }
        });
        service.SettingsChanged += (_, next) =>
        {
            TryApplyStartup(next.LaunchAtStartup, log);
            log.Info("Settings updated.");
        };
        await using var sockets = new UnixSocketIpcServer(dispatcher, log);
        dispatcher.Start();
        sockets.Start();

        var currentSettings = service.GetSettings();
        // An AppImage updates itself (it replaces its own file and a restarter starts the new one); otherwise the monitor
        // finds no installed build and stays idle.
        using var updateMonitor = new HostUpdateMonitor(service, log.Info);
        service.UpdateShutdownRequested += (_, _) => platform.RequestShutdown();
        InstallMenuEntry(log);
        var torrentHandler = new TorrentHandlerSync(log, paths.Root);
        torrentHandler.Apply(service.TorrentsAvailable && currentSettings.TorrentsEnabled && currentSettings.TorrentHandler);
        service.SettingsChanged += (_, _) =>
        {
            currentSettings = service.GetSettings();
            updateMonitor.ApplySettings(currentSettings);
            torrentHandler.Apply(service.TorrentsAvailable && currentSettings.TorrentsEnabled && currentSettings.TorrentHandler);
        };
        TryApplyStartup(currentSettings.LaunchAtStartup, log);
        var browserHome = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
        var isolatedData = Environment.GetEnvironmentVariable("DOWNLOADMANAGER_DATA");
        if (string.IsNullOrWhiteSpace(isolatedData))
            service.NativeHostState = () => LinuxNativeMessaging.Read(paths.Root, browserHome,
                Environment.GetEnvironmentVariable("XDG_CONFIG_HOME"), OperatingSystem.IsMacOS());
        try
        {
            log.Info(LinuxNativeMessaging.Apply(paths.Root, browserHome, isolatedData));
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            log.Warn($"Browser registration failed: {ex.GetType().Name}");
        }

        using var sounds = OperatingSystem.IsMacOS() ? new MacSounds(log.Warn) : null;
        // MAC.6: set once the menu-bar helper runs; its notifications are Inbound's own, with Open, Show in Finder and Retry.
        MacMenuBar? macMenu = null;
        // As the Windows Host's tray balloons: the same notices on the same settings.
        using var downloadNotices = new DownloadNotices(service, archivesStarted ? archives : null, notice =>
        {
            var current = currentSettings;
            // The kind only: a notice's title and message carry file names.
            log.Info($"Download notice: {notice.Kind}");
            var show = notice.Kind switch
            {
                DownloadNoticeKind.Completed or DownloadNoticeKind.PackageExtractionCompleted => current.NotifyOnCompletion,
                DownloadNoticeKind.Failed or DownloadNoticeKind.Extraction => true,
                _ => false,
            };
            if (show && macMenu is { Notifications: "on" } helper)
            {
                var kind = notice.Kind switch
                {
                    DownloadNoticeKind.Completed => "completed",
                    DownloadNoticeKind.Failed => "failed",
                    _ => null,
                };
                helper.Notify(notice.Title, notice.Message, kind is null ? null : notice.JobId, kind);
            }
            else if (show)
            {
                notifications.Notify(notice.Title, notice.Message);
            }
            // MAC.5: the event sounds, as the Windows Host plays them.
            if (sounds is null) return;
            if (notice.Kind == DownloadNoticeKind.Completed && current.PlayCompletionSound) sounds.Play("completed", current.EventSoundFiles);
            if (notice.Kind == DownloadNoticeKind.Failed && current.EventSoundFiles.ContainsKey("failed")) sounds.Play("failed", current.EventSoundFiles);
        }, log.Warn);
        if (sounds is not null)
        {
            // A queue's last download ended: once per run of the queue, as on Windows.
            var finishedQueueSounds = new System.Collections.Concurrent.ConcurrentDictionary<int, byte>();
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
                    sounds.Play("queueFinished", current.EventSoundFiles);
            };
        }
        // [TODO D7] Whether the window is in front, so a notice it already shows isn't repeated.
        using var remoteNotices = remoteStarted
            ? RemoteNotices.Listen(remoteJobs, TimeProvider.System, () => currentSettings.NotifyOnCompletion, () => false, notice =>
            {
                log.Info($"Remote notice: {notice.Title}: {notice.Message}");
                notifications.Notify(notice.Title, notice.Message);
            }, log.Warn)
            : null;
        using var torrentNotices = TorrentNotices.Listen(service, TimeProvider.System, () => currentSettings.NotifyOnCompletion, () => false, notice =>
        {
            log.Info("Torrent notice: ready to choose files");
            notifications.Notify(notice.Title, notice.Message);
        }, log.Warn);
        // T10: a finished .torrent download goes to the torrent dialog where torrents can go somewhere.
        Func<bool> torrentFilesOffered = () => TorrentFileOffers.TorrentsCanGo(service, remoteStarted ? remote.Registry : null);
        using var downloadWindows = new DownloadWindows(service, () => currentSettings.ShowCompletionDialog, window =>
        {
            _ = Task.Run(() =>
            {
                if (window.IsPackage) platform.OpenPackage(window.Id);
                else platform.OpenDownload(window.Id);
            });
        }, log.Warn) { TorrentFilesOffered = torrentFilesOffered };
        using var torrentFileOffers = new TorrentFileOffers(service, torrentFilesOffered,
            paths => _ = Task.Run(() => platform.OpenTorrentFiles(paths)), log: log.Warn);

        // Ctrl+C in a terminal, SIGTERM from the session ending or systemd: stop as an exit from the window would.
        using var sigterm = PosixSignalRegistration.Create(PosixSignal.SIGTERM, Stop);
        using var sigint = PosixSignalRegistration.Create(PosixSignal.SIGINT, Stop);
        void Stop(PosixSignalContext context)
        {
            context.Cancel = true;
            platform.RequestShutdown();
        }

        // Optional: without a tray the Host runs as before, and the window and the CLI reach it as always.
        var trayActions = new LinuxTrayActions(
            Open: () => platform.OpenUi(),
            OpenSettings: () => platform.OpenUi("settings"),
            PauseAll: () => Observe(service.PauseAllAsync(), log, "Pause all"),
            ResumeAll: () => Observe(service.ResumeAllAsync(), log, "Resume all"),
            Exit: () => completionExecutor.ExitHost?.Invoke(),
            ActiveCount: () => service.ActiveDownloadCount());
        // macOS: the menu-bar icon (inbound-menu) in place of the StatusNotifierItem, which needs a D-Bus session.
        await using var tray = OperatingSystem.IsMacOS() ? null : await StatusNotifierTray.TryStartAsync(trayActions, log.Info).ConfigureAwait(false);
        await using var menuBar = OperatingSystem.IsMacOS() ? MacMenuBar.TryStart(trayActions, log.Info) : null;
        service.TrayAvailable = platform.TrayAvailable = tray is not null || menuBar is not null;
        if (tray is not null) service.JobChanged += (_, _) => tray.RequestRefresh();
        if (menuBar is not null) service.JobChanged += (_, _) => menuBar.RequestRefresh();
        if (menuBar is not null)
        {
            // MAC.5: "Add links I copy": the helper reads the clipboard, by the Windows Host's rules from there on.
            var copiedLinks = new CopiedLinks(service, remoteJobs);
            var copiedFilter = new CopiedUrlFilter();
            var copiedGate = new Lock();
            menuBar.Requests.Copied = text =>
            {
                string? url;
                lock (copiedGate) url = copiedFilter.Accept(text, DateTimeOffset.UtcNow);
                if (url is null) return;
                log.Info($"Clipboard URL detected: {copiedLinks.DescribeForLog(url)}");
                _ = Task.Run(async () =>
                {
                    try
                    {
                        var outcome = await copiedLinks.AddAsync(url).ConfigureAwait(false);
                        if (outcome.Title is { } title) notifications.Notify(title, outcome.Words ?? string.Empty);
                        if (outcome.Problem is { } problem) log.Warn(problem);
                    }
                    catch (Exception ex)
                    {
                        log.Error($"Clipboard download failed ({copiedLinks.DescribeForLog(url)}): {DownloadManager.Core.Providers.UrlRedactor.RedactText(ex.ToString())}");
                    }
                });
            };
            menuBar.WatchClipboard(currentSettings.ClipboardMonitoring);
            service.SettingsChanged += (_, _) => menuBar.WatchClipboard(service.GetSettings().ClipboardMonitoring);
            WireMacMenu(menuBar, service, platform, copiedLinks, notifications, log);
            macMenu = menuBar;
        }

        webUi.Notice = notifications.Notify;
        updateMonitor.Attach(notifications.Notify);
        updateMonitor.Start();
        // Off the start path: the bridge takes a moment, and the socket it talks to is open already.
        _ = Task.Run(async () =>
        {
            try { await webUi.StartAsync().ConfigureAwait(false); }
            catch (Exception ex) { log.Error($"The web UI could not start: {ex.GetType().Name}"); }
        });

        log.Info("Host ready.");
        if (open) platform.OpenUi();

        try
        {
            await Task.Delay(Timeout.Infinite, platform.ExitRequested).ConfigureAwait(false);
        }
        catch (OperationCanceledException)
        {
            // asked to exit
        }

        log.Info("Shutting down.");
        try
        {
            await dispatcher.NotifyExitingAsync(TimeSpan.FromSeconds(1)).ConfigureAwait(false);
        }
        catch (Exception ex)
        {
            log.Warn($"Exit notice: {ex.GetType().Name}");
        }

        // First, so no browser starts anything while the rest stops.
        await Step(() => webUi.StopAsync(), "Web UI shutdown", log).ConfigureAwait(false);
        await Step(() => sites.DisposeAsync().AsTask(), "Sites shutdown", log).ConfigureAwait(false);
        // Shutting down stops what is running, which isn't news about any package.
        downloadNotices.Dispose();
        remoteNotices?.Dispose();
        torrentNotices.Dispose();
        downloadWindows.Dispose();
        await Step(async () =>
        {
            // Broadcasts end before the sessions close, as on Windows.
            dispatcher.Stop();
            await sockets.StopAsync().ConfigureAwait(false);
        }, "Socket shutdown", log).ConfigureAwait(false);
        await Step(() => archives.ShutdownAsync(), "Archive shutdown", log).ConfigureAwait(false);
        await Step(() => remoteJobs.StopAsync(), "Remote jobs shutdown", log).ConfigureAwait(false);
        await Step(() => service.ShutdownAsync(), "Service shutdown", log).ConfigureAwait(false);
        remoteCommands.Dispose();
        remote.Dispose();
        engine.Dispose();
        log.Info("Host stopped.");
        return 0;
    }

    /// <summary>
    /// Another Host has the data folder: a second start asks it to open the window, as on Windows. False when it
    /// doesn't answer (it may be starting or stopping).
    /// </summary>
    private static async Task<bool> AskRunningHostAsync(bool open)
    {
        try
        {
            await using var client = await IpcClient.ConnectAsync(new ClientHelloDto { Snapshot = false, Events = false },
                TimeSpan.FromSeconds(3)).ConfigureAwait(false);
            using var deadline = new CancellationTokenSource(TimeSpan.FromSeconds(3));
            var hello = await client.ReadAsync(deadline.Token).ConfigureAwait(false);
            if (hello?.Type != MessageTypes.ServerHello) return false;
            if (open)
            {
                await client.SendAsync(IpcMessage.Create(MessageTypes.HostOpenUi, new HostActionRequest { Action = string.Empty }),
                    deadline.Token).ConfigureAwait(false);
                await client.ReadAsync(deadline.Token).ConfigureAwait(false);
            }

            Console.Error.WriteLine("Inbound's Host is already running.");
            return true;
        }
        catch (Exception ex) when (ex is IOException or TimeoutException or OperationCanceledException or UnauthorizedAccessException
                                       or System.Net.Sockets.SocketException)
        {
            Console.Error.WriteLine($"Another Inbound Host has the data folder but doesn't answer: {ex.Message}");
            return false;
        }
    }

    /// <summary>
    /// There is no DPAPI here. The secret key that seals saved passwords and keys is kept in the desktop keyring when the
    /// session has one, so a copy of the data folder alone opens nothing. A data folder that already has a key file (made
    /// before the keyring was used, or on a desktop without one) keeps it, as the server does.
    /// </summary>
    private static AesGcmSecretProtector OpenSecretKey(StoragePaths paths, FileLogger log)
    {
        var keyFile = Path.Combine(paths.Root, AesGcmSecretProtector.DefaultFileName);
        if (!File.Exists(keyFile))
        {
            if (OperatingSystem.IsMacOS() && MacKeychainKeyStore.TryOpen(paths.Root, log.Info) is { } keychain)
            {
                var protector = AesGcmSecretProtector.OpenForDataFolder(keychain, paths.Root,
                    keyFile + AesGcmSecretProtector.DiscardedFileSuffix, discardUnreadable: false, log.Warn);
                log.Info("The secret key is kept in the login Keychain.");
                return protector;
            }

            using var keyring = OperatingSystem.IsMacOS() ? null : SecretServiceKeyStore.TryOpen(paths.Root, log.Info);
            if (keyring is not null)
            {
                var protector = AesGcmSecretProtector.OpenForDataFolder(keyring, paths.Root,
                    keyFile + AesGcmSecretProtector.DiscardedFileSuffix, discardUnreadable: false, log.Warn);
                log.Info("The secret key is kept in the desktop keyring.");
                return protector;
            }
        }

        log.Info("The secret key is kept in the data folder's key file.");
        return AesGcmSecretProtector.OpenForDataFolder(keyFile, paths.Root, discardUnreadable: false, log.Warn);
    }

    /// <summary>
    /// X.7: from an AppImage, puts Inbound in the application menu. Off the start path; a sandbox data folder (tests, a
    /// second profile) must not change the real menu.
    /// </summary>
    private static void InstallMenuEntry(FileLogger log)
    {
        if (!string.IsNullOrWhiteSpace(Environment.GetEnvironmentVariable("DOWNLOADMANAGER_DATA"))) return;
        var appImage = Environment.GetEnvironmentVariable("APPIMAGE");
        if (string.IsNullOrWhiteSpace(appImage) || !File.Exists(appImage)) return;
        _ = Task.Run(() =>
        {
            try
            {
                var home = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
                var dataHome = Environment.GetEnvironmentVariable("XDG_DATA_HOME");
                var appDir = Environment.GetEnvironmentVariable("APPDIR");
                var icon = string.IsNullOrWhiteSpace(appDir) ? null : Path.Combine(appDir, LinuxMenuEntry.IconFileName);
                var entry = new LinuxMenuEntry(LinuxTorrentHandler.ApplicationsDirectory(home, dataHome),
                    LinuxMenuEntry.IconDirectory(home, dataHome), appImage, icon, RunUpdateDesktopDatabase, log.Info);
                if (entry.Install()) log.Info("Put Inbound in the application menu.");
            }
            catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
            {
                log.Warn($"Could not add Inbound to the application menu: {ex.GetType().Name}");
            }
        });
    }

    private static bool RunUpdateDesktopDatabase(IReadOnlyList<string> arguments)
    {
        try
        {
            var start = new System.Diagnostics.ProcessStartInfo("update-desktop-database") { UseShellExecute = false };
            foreach (var argument in arguments) start.ArgumentList.Add(argument);
            using var process = System.Diagnostics.Process.Start(start);
            if (process is null) return false;
            if (process.WaitForExit(TimeSpan.FromSeconds(10))) return process.ExitCode == 0;
            try { process.Kill(entireProcessTree: true); }
            catch (Exception ex) when (ex is InvalidOperationException or System.ComponentModel.Win32Exception) { }
            return false;
        }
        catch (Exception ex) when (ex is System.ComponentModel.Win32Exception or InvalidOperationException)
        {
            return false; // No desktop-file-utils: the desktop finds the file on its own, a little later.
        }
    }

    /// <summary>A sandbox data folder (tests, a second profile) must not change the real sign-in start.</summary>
    private static void TryApplyStartup(bool enabled, FileLogger log)
    {
        if (!string.IsNullOrWhiteSpace(Environment.GetEnvironmentVariable("DOWNLOADMANAGER_DATA"))) return;
        try
        {
            AutostartEntry.Apply(enabled);
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            log.Warn($"Could not update sign-in startup: {ex.Message}");
        }
    }

    /// <summary>
    /// T4: the magnet and .torrent handler follows Options › Torrents, as on Windows. Applied once at start and when the
    /// wanted state changes; a failed write is tried again on the next settings change.
    /// </summary>
    private sealed class TorrentHandlerSync(FileLogger log, string dataRoot)
    {
        private readonly Lock _sync = new();
        private bool? _applied;

        public void Apply(bool wanted)
        {
            // A sandbox data folder (tests, a second profile) must not change the real handler.
            if (!string.IsNullOrWhiteSpace(Environment.GetEnvironmentVariable("DOWNLOADMANAGER_DATA"))) return;
            if (OperatingSystem.IsMacOS())
            {
                ApplyMac(wanted);
                return;
            }

            lock (_sync)
            {
                if (_applied == wanted) return;
                // Inside an AppImage its own file, whose AppRun hands the arguments to the window; else the window program.
                var appImage = Environment.GetEnvironmentVariable("APPIMAGE");
                var command = !string.IsNullOrWhiteSpace(appImage) && File.Exists(appImage) ? appImage : LinuxHostPlatform.FindUiExecutable();
                if (command is null)
                {
                    if (wanted) log.Warn("The magnet and .torrent handler wasn't set up: the window program wasn't found.");
                    return;
                }

                var home = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
                var applications = LinuxTorrentHandler.ApplicationsDirectory(home, Environment.GetEnvironmentVariable("XDG_DATA_HOME"));
                var handler = new LinuxTorrentHandler(applications,
                    LinuxTorrentHandler.MimeAppsLists(home, Environment.GetEnvironmentVariable("XDG_CONFIG_HOME"), applications),
                    command, RunXdgMime, LinuxApp.IconName);
                try
                {
                    var changed = wanted ? handler.Register() : handler.Remove();
                    _applied = wanted;
                    if (changed) log.Info(wanted ? "Set up the magnet and .torrent handler." : "Removed the magnet and .torrent handler.");
                }
                catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
                {
                    log.Warn($"Could not update the magnet and .torrent handler: {ex.GetType().Name}");
                }
            }
        }

        private Task _macQueue = Task.CompletedTask;

        /// <summary>
        /// MAC.5: through the menu-bar helper (<see cref="MacTorrentHandler"/>). macOS asks the user to confirm each
        /// default, which can take minutes, so it runs off the settings event, one change at a time, in order.
        /// </summary>
        private void ApplyMac(bool wanted)
        {
            lock (_sync)
            {
                _macQueue = _macQueue.ContinueWith(_ => ApplyMacNow(wanted), CancellationToken.None,
                    TaskContinuationOptions.None, TaskScheduler.Default);
            }
        }

        private void ApplyMacNow(bool wanted)
        {
            if (_applied == wanted) return;
            if (MacMenuBar.FindHelper(AppContext.BaseDirectory) is not { } helper)
            {
                if (wanted) log.Warn("The magnet and .torrent handler wasn't set up: the menu-bar helper isn't in the bundle.");
                return;
            }

            var handler = new MacTorrentHandler(Path.Combine(dataRoot, MacTorrentHandler.StateFileName), arguments => RunHelper(helper, arguments));
            try
            {
                string? failure;
                var changed = wanted ? handler.Register(out failure) : handler.Remove(out failure);
                _applied = wanted;
                if (failure is not null) log.Warn($"The magnet and .torrent handler was {(wanted ? "set up" : "given back")} in part: {failure}");
                else if (changed) log.Info(wanted ? "Set up the magnet and .torrent handler." : "Gave magnet links and .torrent files back.");
            }
            catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
            {
                log.Warn($"Could not update the magnet and .torrent handler: {ex.Message}");
            }
        }

        private MacTorrentHandler.HelperRun? RunHelper(string helper, IReadOnlyList<string> arguments)
        {
            try
            {
                var start = new System.Diagnostics.ProcessStartInfo(helper) { UseShellExecute = false, RedirectStandardOutput = true };
                start.ArgumentList.Add("--handler");
                foreach (var argument in arguments) start.ArgumentList.Add(argument);
                using var process = System.Diagnostics.Process.Start(start);
                if (process is null) return null;
                var output = process.StandardOutput.ReadToEndAsync();
                // The helper waits up to two minutes for each of the user's two answers.
                if (!process.WaitForExit(TimeSpan.FromMinutes(5)))
                {
                    try { process.Kill(); }
                    catch (Exception ex) when (ex is InvalidOperationException or System.ComponentModel.Win32Exception) { }
                    return null;
                }

                var lines = output.GetAwaiter().GetResult().Split('\n', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries);
                return new MacTorrentHandler.HelperRun(process.ExitCode, lines);
            }
            catch (Exception ex) when (ex is System.ComponentModel.Win32Exception or InvalidOperationException or IOException)
            {
                log.Warn($"The menu-bar helper could not be run: {ex.GetType().Name}");
                return null;
            }
        }

        private bool RunXdgMime(IReadOnlyList<string> arguments)
        {
            try
            {
                var start = new System.Diagnostics.ProcessStartInfo("xdg-mime") { UseShellExecute = false };
                foreach (var argument in arguments) start.ArgumentList.Add(argument);
                using var process = System.Diagnostics.Process.Start(start);
                if (process is null) return false;
                if (!process.WaitForExit(TimeSpan.FromSeconds(10)))
                {
                    log.Warn("xdg-mime didn't finish within 10 seconds.");
                    try { process.Kill(entireProcessTree: true); }
                    catch (Exception ex) when (ex is InvalidOperationException or System.ComponentModel.Win32Exception) { }
                    return false;
                }

                if (process.ExitCode != 0) log.Warn($"xdg-mime exited with {process.ExitCode}.");
                return process.ExitCode == 0;
            }
            catch (Exception ex) when (ex is System.ComponentModel.Win32Exception or InvalidOperationException)
            {
                // No xdg-utils: the entry is there, so the desktop's own settings can still choose Inbound; the entry keeps its
                // pending mark, so the next settings change or start tries again.
                log.Warn($"xdg-mime could not run: {ex.GetType().Name}");
                return false;
            }
        }
    }

    private static async Task Step(Func<Task> step, string name, FileLogger log)
    {
        try
        {
            await step().ConfigureAwait(false);
        }
        catch (Exception ex)
        {
            log.Error($"{name}: {ex.GetType().Name}");
        }
    }

    /// <summary>
    /// MAC.6: what the menu-bar helper asks besides the tray's actions: a download's own menu and notification buttons,
    /// links and files dropped on the icon or sent by Services, the downloads folder, the Mac waking or its clock
    /// changing, and the network and power state for "Pause downloads on a phone hotspot…".
    /// </summary>
    private static void WireMacMenu(MacMenuBar menuBar, DownloadManagerService service, LinuxHostPlatform platform,
        CopiedLinks copiedLinks, DesktopNotifications notifications, FileLogger log)
    {
        var requests = menuBar.Requests;
        requests.Job = (action, id) =>
        {
            switch (action)
            {
                case "pause": Observe(service.PauseAsync(id), log, "Pause"); break;
                case "resume" or "retry": Observe(service.ResumeAsync(id), log, "Resume"); break;
                case "show": platform.ShowJob(id); break;
                case "open" or "reveal":
                    // A notification can outlive its download, or the file can have been moved.
                    if (service.GetJob(id) is not { } job || string.IsNullOrEmpty(job.FinalFilePath)) break;
                    if (action == "open" && File.Exists(job.FinalFilePath)) platform.OpenFile(job.FinalFilePath);
                    else if (File.Exists(job.FinalFilePath) || Directory.Exists(Path.GetDirectoryName(job.FinalFilePath))) platform.RevealFile(job.FinalFilePath);
                    break;
            }
        };
        requests.AddText = text =>
        {
            // A drop, Services or Add from Clipboard: asked for, so not the copied-link filter; the same routing after it.
            foreach (var url in MacMenuBar.WebLinks(text))
            {
                _ = Task.Run(async () =>
                {
                    try
                    {
                        var outcome = await copiedLinks.AddAsync(url).ConfigureAwait(false);
                        if (outcome.Title is { } title) notifications.Notify(MacMenuBar.AddedTitle(title), outcome.Words ?? string.Empty);
                        if (outcome.Problem is { } problem) log.Warn(problem);
                    }
                    catch (Exception ex)
                    {
                        log.Error($"Menu-bar add failed ({copiedLinks.DescribeForLog(url)}): {ex.GetType().Name}");
                    }
                });
            }
        };
        requests.AddFile = path =>
        {
            if (path.EndsWith(".torrent", StringComparison.OrdinalIgnoreCase) && File.Exists(path)) platform.OpenTorrentFiles([path]);
            else log.Info("A file dropped on the menu-bar icon was not a .torrent file; nothing was added.");
        };
        requests.OpenFolder = () =>
        {
            var folder = service.GetSettings().DefaultDownloadDirectory;
            if (Directory.Exists(folder)) platform.OpenFile(folder);
        };
        // As the Windows Host's resume and time-change events (audit 2 M18): timers count only time awake.
        requests.Wake = () =>
        {
            TimeZoneInfo.ClearCachedData();
            service.NotifyClockChanged();
        };
        var saving = new SavingPauses(hold => service.SetSavingHoldAsync(hold));
        requests.Network = kind => Observe(saving.NetworkAsync(kind), log, "Network change");
        requests.Power = state => Observe(saving.PowerAsync(state), log, "Power change");
        requests.Ended = () => Observe(saving.HelperEndedAsync(), log, "Menu-bar helper ended");
        Observe(saving.EnabledAsync(service.GetSettings().PauseOnCostlyNetworkOrLowPower), log, "Saving setting");
        service.SettingsChanged += (_, next) => Observe(saving.EnabledAsync(next.PauseOnCostlyNetworkOrLowPower), log, "Saving setting");
        menuBar.Status = () => MacMenuBar.StatusJson(service.GetSnapshot().Jobs, saving.Reason);
        // The helper's first network and power lines may have come before these handlers: it says them again.
        menuBar.AskForState();
        menuBar.RequestRefresh();
        // Every other notice (updates, copied links, the web UI) as Inbound's too; none once the user turned them off.
        notifications.MacRoute = (title, message) => menuBar.Notifications switch
        {
            "on" => menuBar.Notify(title, message, null, null),
            "off" => true,
            _ => false,
        };
    }

    private static void Observe(Task task, FileLogger log, string what) => _ = task.ContinueWith(
        t => log.Error($"{what} failed: {t.Exception?.GetBaseException().GetType().Name}"),
        CancellationToken.None, TaskContinuationOptions.OnlyOnFaulted, TaskScheduler.Default);
}

/// <summary>The data folder's single-instance lock: an exclusive open of <c>host.lock</c>, which .NET makes a flock().</summary>
internal sealed class InstanceLock : IDisposable
{
    public const string FileName = "host.lock";

    private readonly FileStream _stream;

    private InstanceLock(FileStream stream) => _stream = stream;

    /// <summary>Null when another process holds it.</summary>
    public static InstanceLock? TryAcquire(string dataFolder)
    {
        try
        {
            var stream = new FileStream(Path.Combine(dataFolder, FileName), new FileStreamOptions
            {
                Mode = FileMode.OpenOrCreate,
                Access = FileAccess.ReadWrite,
                Share = FileShare.None,
                UnixCreateMode = UnixFileMode.UserRead | UnixFileMode.UserWrite,
            });
            return new InstanceLock(stream);
        }
        catch (IOException ex) when (ex is not FileNotFoundException and not DirectoryNotFoundException and not PathTooLongException)
        {
            return null;
        }
    }

    public void Dispose() => _stream.Dispose();
}
