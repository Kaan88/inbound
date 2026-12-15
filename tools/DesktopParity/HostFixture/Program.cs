using DownloadManager.Contracts;
using DownloadManager.Core;
using DownloadManager.Host;
using DownloadManager.Persistence;
using DownloadManager.Runtime;
using DownloadManager.Runtime.Ipc;
using TestServer;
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
    await settings.SaveAsync(new AppSettings { DefaultDownloadDirectory = downloads.FullName });
    await using var http = await TestServerHost.StartAsync();
    var checkpoints = new JsonCheckpointStore(paths);
    using var handler = new LoopbackOnly(new Uri(http.BaseAddress));
    using var engine = new HttpDownloadEngine(new EngineOptions { AllowLocalNetwork = true },
        handler: handler, checkpoints: checkpoints);
    var service = new DownloadManagerService(paths, new JsonJobStore(paths), checkpoints,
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
                var hash = Convert.ToHexString(SHA256.HashData(TestContent.Generate(12, 262144)));
                Console.WriteLine($"{PipeNames.HostPipe()} {http.BaseAddress} {hash}");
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
    if (!handler.Attempted || downloads.EnumerateFiles("*", SearchOption.AllDirectories).Any())
        throw new InvalidOperationException("Expected one completed and removed loopback transfer.");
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

sealed class LoopbackOnly(Uri origin) : DelegatingHandler(new SocketsHttpHandler { UseProxy = false, AllowAutoRedirect = false })
{
    public volatile bool Attempted;
    protected override Task<HttpResponseMessage> SendAsync(HttpRequestMessage request, CancellationToken cancellationToken)
    {
        if (request.RequestUri != new Uri(origin, "/file/verified.bin?size=262144&seed=12"))
            throw new InvalidOperationException("Only the fixture's exact loopback payload is allowed.");
        Attempted = true;
        return base.SendAsync(request, cancellationToken);
    }
}
