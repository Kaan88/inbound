using DownloadManager.Contracts;
using DownloadManager.Core;
using DownloadManager.Core.Providers;
using DownloadManager.Host;
using DownloadManager.Persistence;
using DownloadManager.Providers.TorBox;
using DownloadManager.Runtime;
using DownloadManager.Runtime.Ipc;
using DownloadManager.Runtime.Remote;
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
    var mock = http.TorBox;
    mock.Reset();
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
        linkSecrets: providers);
    // Hold accepted selections at Waiting until the client explicitly advances the coordinator.
    var remote = new RemoteJobCoordinator(providers, new JsonRemoteJobStore(paths), service,
        new RemoteCoordinatorOptions { RunLoops = false });
    service.DirectAddresses = remote;
    await service.InitializeAsync();
    await remote.StartAsync();
    using var commands = new RemoteCommands(providers, remote);
    var log = new FileLogger(root.CreateSubdirectory("logs").FullName);
    var dispatcher = new HostCommandDispatcher(service, new TestPlatform(), log, commands);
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
