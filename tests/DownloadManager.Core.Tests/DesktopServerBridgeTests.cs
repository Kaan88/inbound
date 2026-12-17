using System.Text.Json;
using DownloadManager.Contracts;
using DownloadManager.Desktop.WinUI;
using DownloadManager.Host;
using DownloadManager.Persistence;

namespace DownloadManager.Core.Tests;

public sealed class DesktopServerBridgeTests : IDisposable
{
    private const string Token = "dmrc_fixture_secret";
    private const string TokenId = "fixture-token-id";
    private const string OtherAddress = "http://127.0.0.1:8081/";
    // Keep the Unix socket name short and avoid macOS's /var and /tmp aliases.
    private readonly DirectoryInfo _directory = OperatingSystem.IsMacOS()
        ? Directory.CreateDirectory("/private/tmp/desktop-bridge-" + Guid.NewGuid().ToString("N"), UnixFileMode.UserRead | UnixFileMode.UserWrite | UnixFileMode.UserExecute)
        : Directory.CreateTempSubdirectory("desktop-bridge-");
    private readonly ServerStore _store;

    public DesktopServerBridgeTests() =>
        _store = new ServerStore(Path.Combine(_directory.FullName, ServerStore.FileName), new FakeProtector());

    public void Dispose() => _directory.Delete(recursive: true);

    [Theory]
    [InlineData(@"\\host\share\item.torrent")]
    [InlineData(@"\\?\C:\item.torrent")]
    [InlineData(@"C:\item.txt:hidden.torrent")]
    [InlineData(@"C:\..\item.torrent")]
    [InlineData(@"C:\private.txt")]
    [InlineData(@"C:\NUL.torrent")]
    [InlineData("//host/share/item.torrent")]
    [InlineData("/tmp/../item.torrent")]
    [InlineData("/tmp//item.torrent")]
    [InlineData("/tmp/./item.torrent")]
    [InlineData("/tmp/a\\b.torrent")]
    [InlineData("/tmp/a\u202eb.torrent")]
    [InlineData("/dev/zero.torrent")]
    [InlineData("/proc/self/fd/1.torrent")]
    [InlineData("/sys/test.torrent")]
    public void ManagedFileInputRefusesNonlocalOrAmbiguousPaths(string path) =>
        Assert.False(DesktopServerBridge.LocalInput(path, false));

    [Fact]
    public async Task UnixInspectionRejectsLinksDirectoriesAndSocketsBeforeUpload()
    {
        if (!OperatingSystem.IsLinux() && !OperatingSystem.IsMacOS()) return;
        var root = _directory.FullName;
        var file = Path.Combine(root, "sample.torrent");
        await File.WriteAllTextAsync(file, "fixture", CancellationToken.None);
        var link = File.CreateSymbolicLink(Path.Combine(root, "link.torrent"), file);
        var alias = Directory.CreateSymbolicLink(Path.Combine(root, "alias"), root);
        var folder = Directory.CreateDirectory(Path.Combine(root, "directory.torrent"));
        var socket = Path.Combine(root, "socket.torrent");
        using var listener = new System.Net.Sockets.Socket(System.Net.Sockets.AddressFamily.Unix,
            System.Net.Sockets.SocketType.Stream, System.Net.Sockets.ProtocolType.Unspecified);
        listener.Bind(new System.Net.Sockets.UnixDomainSocketEndPoint(socket));
        var target = ServerTarget.Remote("test", "Fixture", new Uri(OtherAddress), Token, false);
        foreach (var path in new[] { link.FullName, Path.Combine(alias.FullName, "sample.torrent"), folder.FullName, socket })
        {
            Assert.True(DesktopServerBridge.LocalInput(path, false));
            var frame = IpcMessage.Create("desktop.file", new
            {
                command = "torrent.inspect", session = "one", body = new { input = path }
            });
            var uploads = new Dictionary<string, string> { ["one\n" + path] = "upload:0123456789abcdef0123456789abcdef" };
            Assert.Null(await DesktopServerBridge.PrepareFileAsync(frame, target, uploads, CancellationToken.None));
            Assert.Empty(uploads);
        }
    }

    [Theory]
    [InlineData("torrent.inspect", "torrent.add", "input", "sample.torrent")]
    [InlineData("remote.container.preview", "remote.container.sendToJd", "path", "sample.dlc")]
    public async Task OnlyReviewedReferenceCrossesTheWireOnSubmission(string inspect, string submit, string field, string name)
    {
        if (!OperatingSystem.IsWindows() && !OperatingSystem.IsLinux() && !OperatingSystem.IsMacOS()) return;
        using var deadline = new CancellationTokenSource(TimeSpan.FromSeconds(10));
        var ct = deadline.Token;
        var path = Path.Combine(_directory.FullName, name);
        await File.WriteAllTextAsync(path, "fixture", ct);
        using var listener = new System.Net.Sockets.TcpListener(System.Net.IPAddress.Loopback, 0);
        listener.Start();
        var target = ServerTarget.Remote("test", "Fixture", new Uri($"http://{listener.LocalEndpoint}/"), Token, false);
        var uploads = new Dictionary<string, string>();
        IpcMessage Wrap(string command, string session = "one") =>
            IpcMessage.Create("desktop.file", new { command, session, body = new Dictionary<string, string> { [field] = path } });
        Assert.Null(await DesktopServerBridge.PrepareFileAsync(Wrap(submit), target, uploads, ct));
        var pending = DesktopServerBridge.PrepareFileAsync(Wrap(inspect), target, uploads, ct);
        using (var peer = await listener.AcceptTcpClientAsync(ct))
        {
            var stream = peer.GetStream();
            using var input = new StreamReader(stream, System.Text.Encoding.ASCII, leaveOpen: true);
            Assert.StartsWith("POST /api/upload/", await input.ReadLineAsync(ct));
            while (await input.ReadLineAsync(ct) is { Length: > 0 } line)
                Assert.DoesNotContain(_directory.FullName, line);
            var bytes = new char[7];
            Assert.Equal(bytes.Length, await input.ReadBlockAsync(bytes, ct));
            Assert.Equal("fixture", new string(bytes));
            const string json = """{"upload":"upload:0123456789abcdef0123456789abcdef"}""";
            await stream.WriteAsync(System.Text.Encoding.ASCII.GetBytes(
                $"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {json.Length}\r\nConnection: close\r\n\r\n{json}"), ct);
        }
        var reviewed = Assert.IsType<IpcMessage>(await pending);
        Assert.Equal("upload:0123456789abcdef0123456789abcdef", reviewed.Payload!.Value.GetProperty(field).GetString());
        Assert.DoesNotContain(_directory.Name, reviewed.Payload.Value.GetRawText());
        File.Delete(path);
        var add = Wrap(submit);
        var write = Assert.IsType<IpcMessage>(await DesktopServerBridge.PrepareFileAsync(add, target, uploads, ct));
        Assert.Equal(add.Id, write.Id);
        Assert.Equal(submit, write.Type);
        Assert.Equal("upload:0123456789abcdef0123456789abcdef", write.Payload!.Value.GetProperty(field).GetString());
        Assert.Null(await DesktopServerBridge.PrepareFileAsync(Wrap(submit, "two"), target, uploads, ct));
    }

    private SavedServer Seed(string address = "http://127.0.0.1:8080/") =>
        _store.Add("Original", new Uri(address), Token, TokenId, false, HostKinds.Server);

    private async Task<JsonElement> Manage(string kind, object body)
    {
        var result = await DesktopServerBridge.ManageAsync(_store, kind, JsonSerializer.SerializeToElement(body));
        return JsonSerializer.SerializeToElement(result, IpcJson.Options);
    }

    [Fact]
    public async Task ListAndRenameReturnPublicMetadataWithoutCredentials()
    {
        var saved = Seed();
        var list = await Manage("server.list", new { });
        var row = Assert.Single(list.GetProperty("servers").EnumerateArray());
        Assert.Equal(saved.Id, row.GetProperty("id").GetString());
        Assert.Equal(saved.Address, row.GetProperty("address").GetString());
        Assert.Equal(saved.PairedAt.ToString("O"), row.GetProperty("pairing").GetString());

        var edit = await Manage("server.save", new
        {
            id = saved.Id, expectedAddress = saved.Address, expectedPairing = saved.PairedAt.ToString("O"),
            address = saved.Address, name = "Renamed"
        });
        foreach (var reply in new[] { list, edit })
        {
            Assert.True(reply.GetProperty("ok").GetBoolean());
            Assert.DoesNotContain(Token, reply.GetRawText());
            Assert.DoesNotContain(TokenId, reply.GetRawText());
            Assert.DoesNotContain(saved.SealedToken!, reply.GetRawText());
            var server = Assert.Single(reply.GetProperty("servers").EnumerateArray());
            Assert.All(server.EnumerateObject(), p => Assert.Contains(p.Name,
                new[] { "id", "name", "address", "plainHttpConfirmed", "lastVersion", "pairing" }));
        }
        Assert.Equal("Renamed", edit.GetProperty("servers")[0].GetProperty("name").GetString());
        Assert.Equal("Renamed", _store.Find(saved.Id)!.Name);
        Assert.Equal(Token, _store.Target(saved.Id)!.Token);
    }

    [Theory]
    [InlineData("server.save", true)]
    [InlineData("server.save", false)]
    [InlineData("server.remove", true)]
    [InlineData("server.remove", false)]
    public async Task StaleAddressOrPairingCannotChangeSavedServer(string kind, bool staleAddress)
    {
        var saved = Seed();
        await Assert.ThrowsAsync<IOException>(() => Manage(kind, new
        {
            id = saved.Id, address = saved.Address, name = "Stale edit",
            expectedAddress = staleAddress ? OtherAddress : saved.Address,
            expectedPairing = (staleAddress ? saved.PairedAt : saved.PairedAt.AddSeconds(-1)).ToString("O")
        }));
        Assert.Equal(saved.Name, Assert.Single(_store.Load()).Name);
        Assert.Equal(Token, _store.Target(saved.Id)!.Token);
    }

    [Fact]
    public async Task PlainHttpRequiresExplicitConsentForHostOutsideLiteralLoopbackAllowlist()
    {
        // Reserved loopback name, but unlike bare localhost it exercises the consent gate.
        // Passwordless metadata edits never resolve the name or open a connection.
        var saved = Seed("http://fixture.localhost:8080/");
        Task<JsonElement> Edit(bool confirmed) => Manage("server.save", new
        {
            id = saved.Id, expectedAddress = saved.Address, expectedPairing = saved.PairedAt.ToString("O"),
            address = saved.Address, name = "Edited", plainHttpConfirmed = confirmed
        });

        Assert.False((await Edit(false)).GetProperty("ok").GetBoolean());
        Assert.Equal(saved.Name, _store.Find(saved.Id)!.Name);
        Assert.True((await Edit(true)).GetProperty("ok").GetBoolean());
        Assert.True(_store.Find(saved.Id)!.PlainHttpConfirmed);
    }

    [Fact]
    public async Task OriginChangeWithoutPasswordCannotReusePairingEvenWithConsent()
    {
        var saved = Seed();
        var reply = await Manage("server.save", new
        {
            id = saved.Id, expectedAddress = saved.Address, expectedPairing = saved.PairedAt.ToString("O"),
            address = OtherAddress, name = "Moved", password = "", plainHttpConfirmed = true
        });

        Assert.False(reply.GetProperty("ok").GetBoolean());
        var current = Assert.Single(_store.Load());
        Assert.Equal(saved.Address, current.Address);
        Assert.Equal(saved.PairedAt, current.PairedAt);
        Assert.Equal(saved.Name, current.Name);
        Assert.Equal(Token, _store.Target(saved.Id)!.Token);
    }

    private sealed class FakeProtector : ISecretProtector
    {
        public string Prefix => "fixture:";
        public string Protect(string plaintext, ReadOnlySpan<byte> purpose) =>
            Prefix + Convert.ToHexString(System.Text.Encoding.UTF8.GetBytes(plaintext));
        public string? Unprotect(string protectedValue, ReadOnlySpan<byte> purpose) =>
            protectedValue.StartsWith(Prefix, StringComparison.Ordinal)
                ? System.Text.Encoding.UTF8.GetString(Convert.FromHexString(protectedValue[Prefix.Length..]))
                : null;
    }
}
