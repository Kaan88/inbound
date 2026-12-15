using DownloadManager.Contracts;
using DownloadManager.Core;
using DownloadManager.Host;
using DownloadManager.Persistence;
using DownloadManager.Runtime;
using DownloadManager.Runtime.Ipc;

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
    await settings.SaveAsync(new AppSettings { DefaultDownloadDirectory = downloads.FullName });
    var engine = new NoTransfers();
    var service = new DownloadManagerService(paths, new JsonJobStore(paths), new JsonCheckpointStore(paths),
        settings, engine, enableSchedulerTimer: false);
    await service.InitializeAsync();
    var log = new FileLogger(root.CreateSubdirectory("logs").FullName);
    var dispatcher = new HostCommandDispatcher(service, new TestPlatform(), log);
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
                Console.WriteLine(PipeNames.HostPipe());
                if (await Console.In.ReadLineAsync() != "restart") break;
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
        await service.ShutdownAsync();
    }
    if (engine.Attempted || downloads.EnumerateFileSystemInfos().Any())
        throw new InvalidOperationException("A deferred job tried to transfer data.");
}
finally
{
    root.Delete(recursive: true);
}

sealed class TestPlatform : IHostPlatform
{
    public PlatformCapabilities Capabilities => PlatformCapabilities.Desktop;
    public void OpenUi(string? page = null) => throw new NotSupportedException();
    public void RequestShutdown() => throw new NotSupportedException();
    public Task<FolderPickResult> PickFolderAsync(string? initialPath, CancellationToken cancellationToken)
        => throw new NotSupportedException();
}

sealed class NoTransfers : IDownloadEngine
{
    public volatile bool Attempted;
    public void UpdateProxy(ProxySettings settings) { }
    public void UpdateSiteLogins(IReadOnlyList<SiteLoginCredential> logins) { }
    public Task<DownloadResult> ExecuteAsync(DownloadJob job, DownloadCheckpoint? checkpoint,
        IProgress<TransferProgress>? progress, CancellationToken cancellationToken)
    {
        Attempted = true;
        throw new InvalidOperationException("Transfers disabled in the pipe fixture.");
    }
}
