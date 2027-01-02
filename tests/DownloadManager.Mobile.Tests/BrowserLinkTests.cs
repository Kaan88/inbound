using System.Net;
using System.Net.Sockets;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using DownloadManager.Contracts;
using DownloadManager.Mobile.BrowserLink;
using DownloadManager.Mobile.Remote;

namespace DownloadManager.Mobile.Tests;

/// <summary>The phone app's loopback listener for its paired browser extension, over real sockets.</summary>
public sealed class BrowserLinkTests
{
    private const string Extension = "chrome-extension://abcdefghijklmnopabcdefghijklmnop";
    private const string OtherExtension = "chrome-extension://ponmlkjihgfedcbaponmlkjihgfedcba";

    private sealed class Secrets : ISecretStore
    {
        public readonly Dictionary<string, string> Values = new();
        public bool Broken;
        public bool Unreadable;
        public string? Read(string name) => Unreadable ? null : Values.GetValueOrDefault(name);
        public void Write(string name, string secret) { if (Broken) throw new IOException("no"); Values[name] = secret; }
        public void Delete(string name) => Values.Remove(name);
    }

    private sealed class Clock : TimeProvider
    {
        public DateTimeOffset Now = new(2027, 1, 2, 12, 0, 0, TimeSpan.Zero);
        public override DateTimeOffset GetUtcNow() => Now;
    }

    private sealed class Phone : IAsyncDisposable
    {
        public readonly Secrets Secrets = new();
        public readonly BrowserPairing Pairing;
        public readonly BrowserLinkServer Server;
        public readonly List<AddJobRequest> Added = new();
        public readonly List<string> Log = new();
        public Func<AddJobRequest, AddJobResponse> Host = _ => new AddJobResponse { Accepted = true, Job = new JobDto { Id = Guid.NewGuid() } };

        public Phone()
        {
            Pairing = new BrowserPairing(Secrets);
            Server = new BrowserLinkServer(Pairing, (add, _) => { lock (Added) Added.Add(add); return Task.FromResult(Host(add)); }, line => { lock (Log) Log.Add(line); }, 0);
            Server.Start();
        }

        public ValueTask DisposeAsync() => Server.DisposeAsync();

        public async Task<(int Status, string Head, string Body)> RawAsync(string request)
        {
            using var client = new TcpClient();
            await client.ConnectAsync(IPAddress.Loopback, Server.Port);
            var stream = client.GetStream();
            await stream.WriteAsync(Encoding.Latin1.GetBytes(request));
            using var all = new MemoryStream();
            try { await stream.CopyToAsync(all); } catch (IOException) { /* closed with unread input */ }
            var text = Encoding.UTF8.GetString(all.ToArray());
            var split = text.IndexOf("\r\n\r\n", StringComparison.Ordinal);
            return (int.Parse(text.Split(' ')[1]), text[..split], text[(split + 4)..]);
        }

        public Task<(int Status, string Head, string Body)> SendAsync(string method, string path, string body = "", string? origin = Extension, string? token = null, string? host = null)
            => RawAsync($"{method} {path} HTTP/1.1\r\nHost: {host ?? $"127.0.0.1:{Server.Port}"}\r\n" + (origin is null ? "" : $"Origin: {origin}\r\n") +
                (token is null ? "" : $"Authorization: Bearer {token}\r\n") + $"Content-Type: application/json\r\nContent-Length: {Encoding.UTF8.GetByteCount(body)}\r\n\r\n{body}");

        public async Task<string> PairAsync(string origin = Extension)
        {
            var (status, _, body) = await SendAsync("POST", "/api/pair", $$"""{"code":"{{Pairing.NewCode()}}","name":"Edge on Android"}""", origin);
            Assert.Equal(200, status);
            return JsonDocument.Parse(body).RootElement.GetProperty("token").GetString()!;
        }

        public async Task<(int Status, HandoffAck? Ack)> HandoffAsync(string? token, HandoffRequest handoff, string? origin = Extension)
        {
            var message = JsonSerializer.Serialize(IpcMessage.Create(MessageTypes.HandoffRequest, handoff), IpcJson.Options);
            var (status, _, body) = await SendAsync("POST", "/api/ipc", message, origin, token);
            return (status, status == 200 ? JsonSerializer.Deserialize<IpcMessage>(body, IpcJson.Options)!.GetPayload<HandoffAck>() : null);
        }
    }

    private static HandoffRequest File(string url = "https://files.example/big.zip?key=1") => new()
    {
        RequestId = "r1", Url = url, SuggestedFileName = "../big.zip", MimeType = "application/zip", UserAgent = "Edge", Referrer = "https://files.example/page#x",
        DestinationDirectory = "/data/evil", PackageKey = "p", StartMode = "later",
        Headers = new() { ["cookie"] = "session=secret", ["X-Other"] = "1" },
    };

    [Fact] public async Task APairedExtensionAddsADownloadWithItsCookieAndNothingElseOfItsOwnChoosing()
    {
        await using var phone = new Phone();
        var token = await phone.PairAsync();
        var (status, ack) = await phone.HandoffAsync(token, File());
        Assert.Equal(200, status);
        Assert.True(ack!.Accepted);
        var add = Assert.Single(phone.Added);
        Assert.Equal("https://files.example/big.zip?key=1", add.Url);
        Assert.Equal("big.zip", add.FileName);
        Assert.Equal("session=secret", add.Headers["Cookie"]);
        Assert.Equal(1, add.Headers.Count);
        Assert.Equal("https://files.example/page", add.Referrer);
        Assert.Equal(StartModes.StartNow, add.StartMode);
        Assert.Null(add.DestinationDirectory);
        Assert.Null(add.PackageKey);
        Assert.Equal("r1", add.ClientRequestId);
    }

    [Fact] public async Task ARefusalByTheHostIsToldAndAFailureIsNotTakenAsAccepted()
    {
        await using var phone = new Phone { Host = _ => new AddJobResponse { Error = "No.", ErrorCode = "no" } };
        var token = await phone.PairAsync();
        var refused = (await phone.HandoffAsync(token, File())).Ack!;
        Assert.False(refused.Accepted);
        Assert.Equal("No.", refused.Error);
        phone.Host = _ => throw new InvalidOperationException("secret detail");
        var failed = (await phone.HandoffAsync(token, File())).Ack!;
        Assert.False(failed.Accepted);
        Assert.DoesNotContain("secret detail", failed.Error!);
        Assert.False((await phone.HandoffAsync(token, File("file:///sdcard/a"))).Ack!.Accepted);
        var bad = File(); bad.Headers["cookie"] = "a\r\nHost: x";
        Assert.False((await phone.HandoffAsync(token, bad)).Ack!.Accepted);
        Assert.Equal(2, phone.Added.Count);
    }

    [Fact] public async Task WithoutTheTokenFromThePairedExtensionNothingIsAdded()
    {
        await using var phone = new Phone();
        var token = await phone.PairAsync();
        Assert.Equal(401, (await phone.HandoffAsync(null, File())).Status);
        Assert.Equal(401, (await phone.HandoffAsync("ibt_wrong", File())).Status);
        Assert.Equal(401, (await phone.HandoffAsync(token, File(), OtherExtension)).Status);
        foreach (var origin in new[] { null, "null", "https://files.example", $"http://127.0.0.1:{phone.Server.Port}", "chrome-extension://short", Extension + ".evil.example", "moz-extension://abc" })
            Assert.Equal(403, (await phone.HandoffAsync(token, File(), origin)).Status);
        Assert.Empty(phone.Added);
    }

    [Fact] public async Task ARebindingNameAndUnknownPathsAreRefused()
    {
        await using var phone = new Phone();
        var token = await phone.PairAsync();
        foreach (var host in new[] { "evil.example", $"evil.example:{phone.Server.Port}", "127.0.0.1", "127.0.0.1:1" })
            Assert.Equal(403, (await phone.SendAsync("POST", "/api/ipc", "{}", token: token, host: host)).Status);
        Assert.Equal(404, (await phone.SendAsync("GET", "/", token: token)).Status);
        Assert.Equal(404, (await phone.SendAsync("GET", "/api/ipc", token: token)).Status);
        var other = JsonSerializer.Serialize(IpcMessage.Create(MessageTypes.JobsQuery, new EmptyPayload()), IpcJson.Options);
        Assert.Equal(403, (await phone.SendAsync("POST", "/api/ipc", other, token: token)).Status);
        var ping = JsonSerializer.Serialize(IpcMessage.Create(MessageTypes.HostPing, new EmptyPayload()), IpcJson.Options);
        var (status, head, _) = await phone.SendAsync("POST", "/api/ipc", ping, token: token);
        Assert.Equal(200, status);
        Assert.Contains("Access-Control-Allow-Origin: " + Extension, head);
    }

    [Fact] public async Task OnlyAnExtensionGetsAPreflightAnswer()
    {
        await using var phone = new Phone();
        var (ok, head, _) = await phone.SendAsync("OPTIONS", "/api/ipc");
        Assert.Equal(204, ok);
        Assert.Contains("Access-Control-Allow-Headers: Authorization, Content-Type", head);
        var (refused, page, _) = await phone.SendAsync("OPTIONS", "/api/ipc", origin: "https://evil.example");
        Assert.Equal(403, refused);
        Assert.DoesNotContain("Access-Control", page);
    }

    [Fact] public async Task MalformedAndOversizedRequestsEndWithoutHarm()
    {
        await using var phone = new Phone();
        var head = $"Host: 127.0.0.1:{phone.Server.Port}\r\nOrigin: {Extension}\r\n";
        Assert.Equal(400, (await phone.RawAsync("nonsense\r\n\r\n")).Status);
        Assert.Equal(400, (await phone.RawAsync($"POST /api/pair HTTP/1.1\r\n{head}{head}\r\n")).Status);
        Assert.Equal(400, (await phone.RawAsync($"POST /api/pair HTTP/1.1\r\n{head}Content-Length: -1\r\n\r\n")).Status);
        Assert.Equal(413, (await phone.RawAsync($"POST /api/pair HTTP/1.1\r\n{head}Content-Length: 999999\r\n\r\n")).Status);
        Assert.Equal(411, (await phone.RawAsync($"POST /api/pair HTTP/1.1\r\n{head}Transfer-Encoding: chunked\r\n\r\n")).Status);
        Assert.Equal(431, (await phone.RawAsync($"POST /api/pair HTTP/1.1\r\nX: {new string('a', 16 * 1024)}")).Status);
        Assert.Equal(403, (await phone.SendAsync("POST", "/api/pair", "not json")).Status);
        await phone.PairAsync(); // still serving
    }

    [Fact] public async Task TheAppProvesItselfWithTheTokensHash()
    {
        await using var phone = new Phone();
        const string nonce = "0123456789abcdef0123456789abcdef";
        Assert.Equal(401, (await phone.SendAsync("POST", "/api/hello", $$"""{"nonce":"{{nonce}}"}""")).Status);
        var token = await phone.PairAsync();
        var (status, _, body) = await phone.SendAsync("POST", "/api/hello", $$"""{"nonce":"{{nonce}}"}""");
        Assert.Equal(200, status);
        var expected = HMACSHA256.HashData(SHA256.HashData(Encoding.UTF8.GetBytes(token)), Encoding.UTF8.GetBytes($"inbound-phone\n{Extension}\n{nonce}"));
        Assert.Equal(Convert.ToHexStringLower(expected), JsonDocument.Parse(body).RootElement.GetProperty("proof").GetString());
        Assert.Equal(401, (await phone.SendAsync("POST", "/api/hello", $$"""{"nonce":"{{nonce}}"}""", OtherExtension)).Status);
        Assert.Equal(400, (await phone.SendAsync("POST", "/api/hello", """{"nonce":"short"}""")).Status);
    }

    [Fact] public async Task TheAppProvesThatItShowsTheCodeBeforeItIsSent()
    {
        await using var phone = new Phone();
        const string nonce = "0123456789abcdef0123456789abcdef";
        Assert.Equal(403, (await phone.SendAsync("POST", "/api/pair/hello", $$"""{"nonce":"{{nonce}}"}""")).Status);
        var code = phone.Pairing.NewCode();
        var (status, _, body) = await phone.SendAsync("POST", "/api/pair/hello", $$"""{"nonce":"{{nonce}}"}""");
        Assert.Equal(200, status);
        var key = Rfc2898DeriveBytes.Pbkdf2(code, "inbound-pair"u8, 100_000, HashAlgorithmName.SHA256, 32);
        var expected = HMACSHA256.HashData(key, Encoding.UTF8.GetBytes($"inbound-pair\n{Extension}\n{nonce}"));
        Assert.Equal(Convert.ToHexStringLower(expected), JsonDocument.Parse(body).RootElement.GetProperty("proof").GetString());
        Assert.Equal(400, (await phone.SendAsync("POST", "/api/pair/hello", """{"nonce":"short"}""")).Status);
        Assert.NotNull(phone.Pairing.Redeem(code, Extension, null)); // asking uses nothing up
        Assert.Null(phone.Pairing.ProveCode(nonce, Extension));
    }

    [Fact] public void APairingThatCouldNotBeReadJustNowIsNotForgotten()
    {
        var secrets = new Secrets();
        var first = new BrowserPairing(secrets);
        var token = first.Redeem(first.NewCode(), Extension, null);
        var restarted = new BrowserPairing(secrets);
        secrets.Unreadable = true;
        Assert.False(restarted.Authenticate(token, Extension));
        secrets.Unreadable = false;
        Assert.True(restarted.Authenticate(token, Extension));
    }

    [Fact] public async Task TheExtensionCanUnpairItselfAndANewPairingReplacesTheOld()
    {
        await using var phone = new Phone();
        var first = await phone.PairAsync();
        var second = await phone.PairAsync(OtherExtension);
        Assert.Equal(401, (await phone.HandoffAsync(first, File())).Status);
        Assert.True((await phone.HandoffAsync(second, File(), OtherExtension)).Ack!.Accepted);
        Assert.Equal(401, (await phone.SendAsync("DELETE", "/api/pair/self", token: first)).Status);
        Assert.Equal(204, (await phone.SendAsync("DELETE", "/api/pair/self", origin: OtherExtension, token: second)).Status);
        Assert.Null(phone.Pairing.Current);
        Assert.Equal(401, (await phone.HandoffAsync(second, File(), OtherExtension)).Status);
    }

    [Fact] public async Task NothingPrivateIsLoggedOrStored()
    {
        await using var phone = new Phone();
        var token = await phone.PairAsync();
        await phone.HandoffAsync(token, File());
        var log = string.Join('\n', phone.Log);
        foreach (var secret in new[] { token, "session=secret", "files.example", "big.zip" }) Assert.DoesNotContain(secret, log);
        Assert.DoesNotContain(token, string.Join('\n', phone.Secrets.Values.Values));
    }

    [Fact] public void ACodeWorksOnceForTenMinutesAndForTwentyTries()
    {
        var clock = new Clock();
        var secrets = new Secrets();
        var pairing = new BrowserPairing(secrets, clock);
        Assert.Null(pairing.Redeem("", Extension, null));
        var code = pairing.NewCode();
        var token = pairing.Redeem($" {code[..4].ToLowerInvariant()}-{code[4..]} ", Extension, "Edge\n on Android");
        Assert.True(pairing.Authenticate(token, Extension));
        Assert.Equal("Edge on Android", pairing.Current!.Name);
        Assert.Null(pairing.Redeem(code, Extension, null));

        code = pairing.NewCode();
        clock.Now += BrowserPairing.CodeLifetime;
        Assert.Null(pairing.Redeem(code, Extension, null));

        code = pairing.NewCode();
        for (var i = 0; i < BrowserPairing.MaxWrongTries; i++) Assert.Null(pairing.Redeem("WRONGWRO", Extension, null));
        Assert.Null(pairing.Redeem(code, Extension, null));

        code = pairing.NewCode();
        pairing.CancelCode();
        Assert.Null(pairing.Redeem(code, Extension, null));
        // The earlier pairing is untouched by all of that, and a new process still knows it.
        Assert.True(new BrowserPairing(secrets, clock).Authenticate(token, Extension));
    }

    [Fact] public void APairingThePhoneCannotStoreIsNotMade()
    {
        var secrets = new Secrets { Broken = true };
        var pairing = new BrowserPairing(secrets);
        var code = pairing.NewCode();
        try { pairing.Redeem(code, Extension, null); Assert.Fail("stored"); } catch (IOException) { }
        Assert.Null(pairing.Current);
        secrets.Broken = false;
        Assert.NotNull(pairing.Redeem(code, Extension, null));
    }
}
