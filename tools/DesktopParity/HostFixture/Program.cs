using DownloadManager.Contracts;
using DownloadManager.Core;
using DownloadManager.Core.Providers;
using DownloadManager.Host;
using DownloadManager.Persistence;
using DownloadManager.Providers.TorBox;
using DownloadManager.Runtime;
using DownloadManager.Runtime.Ipc;
using DownloadManager.Runtime.Remote;
using DownloadManager.Runtime.Sites;
using DownloadManager.Sites;
using DownloadManager.TestSupport;
using DownloadManager.Torrents;
using TestServer;
using System.Diagnostics;
using System.Security.Cryptography;

// Only the pipe transport and Runtime run here. No Host entry point or desktop startup.
var root = Directory.CreateTempSubdirectory("inbound-contract-");
try
{
    var state = Path.Combine(root.FullName, "state");
    Environment.SetEnvironmentVariable("DOWNLOADMANAGER_INSTANCE", Guid.NewGuid().ToString("N"));
    Environment.SetEnvironmentVariable("DOWNLOADMANAGER_DATA", state);
    var paths = new StoragePaths(state);
    paths.EnsureCreated();
    var downloads = root.CreateSubdirectory("downloads");
    var settings = new JsonSettingsStore(paths);
    var uploadCheck = args is ["--upload-check"];
    var installed = uploadCheck || args is ["--installed-qa", ..];
    await settings.SaveAsync(new AppSettings { DefaultDownloadDirectory = downloads.FullName, TorrentsEnabled = installed });
    FakeTorrentEngine? worker = null;
    FakeTorrentEngine CreateWorker()
    {
        // Installed Files-tab QA needs both matching and nonmatching rows.
        var next = new FakeTorrentEngine { FilesPerTorrent = installed ? 4 : 1 };
        Volatile.Write(ref worker, next);
        return next;
    }
    await using var supervisor = installed ? new TorrentWorkerSupervisor(CreateWorker,
        new TorrentSupervisorOptions()) : null;
    await using var http = await TestServerHost.StartAsync();
    var mock = http.TorBox;
    mock.Reset();
    // Installed Smart Add QA: a mixed pair of all-1 and all-2 info hashes.
    if (installed) mock.AddCached(new string('1', 40), "CachedFilm.mkv");
    var selected = MockTorBoxFile.Of(73, "Contract/second.bin", 2048, 2);
    var item = mock.AddItem(RemoteItemKind.Torrent, "Contract", [
        MockTorBoxFile.Of(41, "Contract/first.bin", 1024, 1),
        selected,
    ]);
    using var api = new HttpClient(new MockApiOnly(mock.ApiBase));
    var account = await RemoteAccountStore.OpenAsync(paths, TorBoxClient.ProviderId, _ => { });
    await account.SetKeyAsync(MockTorBox.DefaultApiKey);
    var providers = new RemoteProviderRegistry();
    providers.Add(new TorBoxClient(api, account.KeySource, mock.ApiBase), account);
    var checkpoints = new JsonCheckpointStore(paths);
    using var handler = new LoopbackOnly(new Uri(http.BaseAddress), mock, selected);
    using var engine = new HttpDownloadEngine(new EngineOptions { AllowLocalNetwork = true },
        handler: handler, checkpoints: checkpoints);
    var service = new DownloadManagerService(paths, new JsonJobStore(paths), checkpoints,
        settings, engine, enableSchedulerTimer: false, linkBroker: new RemoteLinkBroker(providers),
        linkSecrets: providers, torrentEngine: supervisor is null ? null : new TorrentDownloadEngine(supervisor, new TorrentStore(paths)));
    // Hold accepted selections at Waiting until the client explicitly advances the coordinator.
    var remote = new RemoteJobCoordinator(providers, new JsonRemoteJobStore(paths), service,
        new RemoteCoordinatorOptions { RunLoops = false });
    service.DirectAddresses = remote;
    await service.InitializeAsync();
    await remote.StartAsync();
    using var commands = new RemoteCommands(providers, remote);
    var log = new FileLogger(root.CreateSubdirectory("logs").FullName);
    if (installed)
    {
        // Restore a failed batch before connecting. No transfer push or remote endpoint.
        var batch = new SiteTransferRecord
        {
            Id = SiteTransferStore.NewId(), SiteId = SiteTransferStore.NewId(), SiteName = "QA",
            LocalFolder = downloads.FullName, State = SiteTransferStates.Failed,
            CreatedAt = DateTimeOffset.UtcNow, FinishedAt = DateTimeOffset.UtcNow,
            Items = [new SiteTransferItem { Path = "offline.bin", State = SiteTransferItemStates.Failed }],
        };
        var store = new SiteTransferStore(state);
        await store.WriteAsync(batch.Id, SiteTransferStore.Serialize(batch));
        if (store.LoadAll() is not [{ State: SiteTransferStates.Failed }])
            throw new InvalidOperationException("Could not restore the QA transfer.");
    }
    await using var sites = installed
        ? new SitesCommands(state, _ => { }, findRclone: _ => null, transferExecutionAllowed: false)
        : null;
    var dispatcher = new HostCommandDispatcher(service, new TestPlatform(), log, commands) { Sites = sites };
    dispatcher.Start();
    try
    {
        // Cycle the transport under the connected client. EOF (including parent exit) ends the fixture.
        while (true)
        {
            var server = new HostPipeServer(dispatcher, log);
            server.Start();
            try
            {
                if (installed)
                {
                    using var upload = new UploadFixture(dispatcher, () => Volatile.Read(ref worker), downloads.FullName);
                    try
                    {
                        if (uploadCheck) await upload.StartAsync();
                        else await InstalledQaAsync(args, downloads, service, remote, mock, item, selected, account, upload);
                    }
                    catch (Exception e)
                    {
                        Console.Error.WriteLine($"FAIL: {e.Message}");
                        Environment.ExitCode = 1;
                    }
                    return;
                }
                var hash = Convert.ToHexString(SHA256.HashData(TestContent.Generate(12, 262144)));
                var selectedHash = Convert.ToHexString(SHA256.HashData(selected.Content));
                Console.WriteLine($"{PipeNames.HostPipe()} {http.BaseAddress} {hash} {selectedHash}");
                var command = await Console.In.ReadLineAsync();
                while (command == "tick")
                {
                    await remote.RunDueAsync();
                    command = await Console.In.ReadLineAsync();
                }
                if (command != "restart") break;
            }
            finally
            {
                await server.StopAsync();
            }
        }
    }
    finally
    {
        dispatcher.Stop();
        await remote.StopAsync();
        await service.ShutdownAsync();
    }
    if (!handler.Attempted || downloads.EnumerateFiles("*", SearchOption.AllDirectories).Any())
        throw new InvalidOperationException("Expected completed and removed loopback transfers.");
    if (mock.IssuedLinks.Count == 0 || mock.IssuedLinks.Any(link => link.File != selected)
        || mock.CdnRequestsWithCredentials != 0 || mock.Deleted.Count != 1 || mock.Deleted[0].Id != item.Id)
        throw new InvalidOperationException("Expected only the selected file and one reviewed mock deletion.");
}
finally
{
    root.Delete(recursive: true);
}

static async Task InstalledQaAsync(string[] args, DirectoryInfo downloads, DownloadManagerService service, RemoteJobCoordinator remote,
    MockTorBox mock, MockTorBoxItem item, MockTorBoxFile selected, RemoteAccountStore account, UploadFixture upload)
{
    if (args is not ["--installed-qa", { Length: 64 } expected])
        throw new ArgumentException("--installed-qa <expected Rust SHA256>");
    var app = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
        "Programs", "Inbound Download Manager", "app");
    var exe = Path.Combine(app, "DownloadManager.Desktop.WinUI.exe");
    using var image = File.OpenRead(exe);
    var sha = Convert.ToHexString(SHA256.HashData(image));
    if (!sha.Equals(expected, StringComparison.OrdinalIgnoreCase) ||
        !File.Exists(Path.Combine(app, "RUST-DESKTOP-NOTICES.md")))
        throw new InvalidOperationException($"Unexpected installed Rust preview: {exe} SHA256={sha}");

    // Rust ensure_host checks OpenMutex, not ownership. Keep the handle alive until UI exit.
    using var guard = new Mutex(false, PipeNames.MutexName(), out var created);
    if (!created) throw new InvalidOperationException("Fixture mutex already exists.");
    var start = new ProcessStartInfo(exe) { UseShellExecute = false, WorkingDirectory = app };
    // Rust hashes these environment values; PipeNames uses the Windows identity.
    start.Environment["USERDOMAIN"] = Environment.UserDomainName;
    start.Environment["USERNAME"] = Environment.UserName;
    start.Environment["DOWNLOADMANAGER_INSTANCE"] = Environment.GetEnvironmentVariable("DOWNLOADMANAGER_INSTANCE");
    start.Environment["DOWNLOADMANAGER_DATA"] = Environment.GetEnvironmentVariable("DOWNLOADMANAGER_DATA");
    using var ui = Process.Start(start) ?? throw new InvalidOperationException("UI did not start.");
    try
    {
        // Even if the console is killed, Rust must not start a Host on reconnect.
        // Windows closes this second handle automatically when the UI exits.
        if (!QaNative.DuplicateHandle(-1, guard.SafeWaitHandle, ui.SafeHandle, out _, 0x00100000, false, 0))
            throw new System.ComponentModel.Win32Exception();
        var actual = ui.MainModule?.FileName;
        if (!exe.Equals(actual, StringComparison.OrdinalIgnoreCase))
            throw new InvalidOperationException($"Unexpected UI path: {actual}");
        Console.WriteLine($"PID={ui.Id} EXE={actual} SHA256={sha}");
        Console.WriteLine($"PIPE={PipeNames.HostPipe()} DOWNLOADS={downloads.FullName}");
        Console.WriteLine("For upload QA: type upload on an empty fixture, inspect the graph, then quit.");
        Console.WriteLine("Select only Contract/second.bin in TorBox. Commands: rotate (before any job), tick, verify, finish (after remote deletion), quit. For selection QA instead: waiting (empty list).");
        var path = Path.Combine(downloads.FullName, "Contract", "second.bin");
        Guid? accepted = null;
        var verified = false;
        while (await Console.In.ReadLineAsync() is { } command && command != "quit")
        {
            if (ui.HasExited) throw new InvalidOperationException("Installed UI exited.");
            var jobs = remote.List();
            if (command is "waiting" or "upload")
            {
                var snapshot = service.GetSnapshot();
                if (jobs.Count != 0 || snapshot.Jobs.Count != 0 || accepted is not null)
                {
                    Console.WriteLine("NOT READY: expected an empty fixture.");
                    continue;
                }
                if (command == "upload")
                {
                    await upload.StartAsync();
                    continue;
                }
                var queue = snapshot.Settings.Queues.Single(q => q.Id == snapshot.Settings.DefaultQueueId);
                string[] labels = ["QA Alpha.bin", "QA Bravo.bin", "QA Charlie.bin"];
                foreach (var label in labels)
                {
                    var row = mock.AddItem(RemoteItemKind.Torrent, label, [MockTorBoxFile.Of(1, label, 1024, 1)]);
                    var result = await remote.AddAsync(new RemoteAddRequest
                    {
                        ExistingItem = new RemoteItemRef(TorBoxClient.ProviderId, RemoteItemKind.Torrent, row.Id.ToString()),
                        NameHint = label,
                        QueueId = queue.Id,
                    });
                    if (result.Existing || result.Job is not { State: RemoteJobState.Waiting })
                        throw new InvalidOperationException("Expected a new mock Waiting job.");
                }
                var rows = remote.List();
                if (rows.Count != labels.Length || !labels.All(label =>
                    rows.Any(row => row.Name == label && row.State == RemoteJobState.Waiting)))
                    throw new InvalidOperationException("Expected three distinct mock Waiting rows.");
                Console.WriteLine($"PASS Waiting={rows.Count} labels={string.Join(", ", labels)} default queue id={queue.Id} name={queue.Name} running={queue.IsRunning}");
                continue;
            }
            if (command == "rotate" && jobs.Count == 0 && accepted is null)
            {
                var previous = account.Revision;
                mock.ApiKey = Guid.NewGuid().ToString();
                await account.SetKeyAsync(mock.ApiKey);
                if (account.Revision == previous || mock.Submissions.Count != 0)
                    throw new InvalidOperationException("Expected a replacement account and no prior submissions.");
                Console.WriteLine("Rotated mock account; submissions=0.");
                continue;
            }
            if (command == "tick")
            {
                if (jobs is not [{ State: RemoteJobState.Waiting, SelectionMode: RemoteSelectionMode.Chosen,
                    SelectedFileIds: ["73"] } job] || job.ItemId != item.Id.ToString() ||
                    (!string.IsNullOrEmpty(job.Destination) &&
                     !Path.TrimEndingDirectorySeparator(job.Destination).Equals(downloads.FullName, StringComparison.OrdinalIgnoreCase)))
                {
                    Console.WriteLine("NOT READY: expected one Waiting selection (73), default destination.");
                    continue;
                }
                accepted = job.Id;
                await remote.RunDueAsync();
                Console.WriteLine($"TICK job={accepted} Waiting selected=73");
                continue;
            }
            if (command is not ("verify" or "finish"))
            {
                Console.WriteLine("Expected upload, waiting, rotate, tick, verify, finish or quit.");
                continue;
            }
            if (!File.Exists(path))
            {
                Console.WriteLine("NOT READY: missing Contract/second.bin");
                continue;
            }
            var bytes = await File.ReadAllBytesAsync(path);
            if (accepted is null || downloads.GetFiles("*", SearchOption.AllDirectories).Length != 1 ||
                !bytes.AsSpan().SequenceEqual(selected.Content) || mock.IssuedLinks.Count == 0 ||
                mock.IssuedLinks.Any(link => link.File != selected) || mock.CdnRequestsWithCredentials != 0)
                throw new InvalidOperationException("Unexpected payload, link or CDN credentials.");
            if (command == "verify")
            {
                if (jobs is not [{ State: RemoteJobState.LocalStarted } started] || started.Id != accepted ||
                    mock.Deleted.Count != 0)
                    throw new InvalidOperationException("Expected the accepted job at LocalStarted.");
                verified = true;
                Console.WriteLine($"PASS LocalStarted {path} bytes={bytes.Length} SHA256={Convert.ToHexString(SHA256.HashData(bytes))} CDN credentials=0");
                continue;
            }
            if (!verified || jobs.Count != 0 || mock.Deleted.Count != 1 || mock.Deleted[0].Id != item.Id)
                throw new InvalidOperationException("Expected verify then one confirmed mock deletion.");
            Console.WriteLine("PASS mock deleted once; local payload retained and rechecked.");
            return;
        }
        if (!upload.Verified) Environment.ExitCode = 1;
    }
    finally
    {
        if (!ui.HasExited)
        {
            ui.CloseMainWindow();
            if (!ui.WaitForExit(3000)) ui.Kill();
        }
        await ui.WaitForExitAsync();
    }
}

static class QaNative
{
    [System.Runtime.InteropServices.DllImport("kernel32.dll", SetLastError = true)]
    internal static extern bool DuplicateHandle(nint source, Microsoft.Win32.SafeHandles.SafeWaitHandle mutex,
        Microsoft.Win32.SafeHandles.SafeProcessHandle target, out nint copy, uint access, bool inherit, uint options);
}

sealed class MockApiOnly(Uri api) : DelegatingHandler(new SocketsHttpHandler { UseProxy = false, AllowAutoRedirect = false })
{
    protected override Task<HttpResponseMessage> SendAsync(HttpRequestMessage request, CancellationToken cancellationToken)
    {
        if (!api.IsLoopback || request.RequestUri is not { } uri || !api.IsBaseOf(uri))
            throw new InvalidOperationException("Only the fixture's loopback provider API is allowed.");
        return base.SendAsync(request, cancellationToken);
    }
}

sealed class TestPlatform : IHostPlatform
{
    public PlatformCapabilities Capabilities => PlatformCapabilities.Desktop;
    public void OpenUi(string? page = null) => throw new NotSupportedException();
    public void RequestShutdown() => throw new NotSupportedException();
    public Task<FolderPickResult> PickFolderAsync(string? initialPath, CancellationToken cancellationToken)
        => throw new NotSupportedException();
}

sealed class LoopbackOnly(Uri origin, MockTorBox mock, MockTorBoxFile selected)
    : DelegatingHandler(new SocketsHttpHandler { UseProxy = false, AllowAutoRedirect = false })
{
    public volatile bool Attempted;
    protected override Task<HttpResponseMessage> SendAsync(HttpRequestMessage request, CancellationToken cancellationToken)
    {
        if (request.RequestUri == new Uri(origin, "/file/verified.bin?size=262144&seed=12"))
            Attempted = true;
        else if (!mock.IssuedLinks.Any(link => link.File == selected &&
            request.RequestUri == new Uri(origin, $"/torbox-cdn/{link.Uuid}?token={Uri.EscapeDataString(link.Token)}")))
            throw new InvalidOperationException("Only the fixture's exact loopback payloads are allowed.");
        return base.SendAsync(request, cancellationToken);
    }
}
