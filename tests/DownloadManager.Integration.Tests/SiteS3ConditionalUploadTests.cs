using System.Diagnostics;
using System.Security.Cryptography;
using DownloadManager.Contracts;
using DownloadManager.Sites;

namespace DownloadManager.Integration.Tests;

public sealed partial class SiteTransfersEndToEndTests
{
    private static SiteSaveRequest S3UploadSite(string endpoint) => new()
    {
        Name = "Conditional S3 fixture", Kind = SiteKinds.S3, Provider = "Other", Endpoint = endpoint,
        Region = "us-east-1", User = AccessKey, Password = SecretKey,
    };

    [SiteTransfersFact]
    public async Task ConditionalS3UploadRequiresDefaultAwsEndpointOutsideProbe()
    {
        var (_, endpoint) = await StartConditionalS3FixtureAsync();
        var (commands, site) = await SaveKindAsync(S3UploadSite(endpoint));
        Assert.False(site.DeviceCreateLimitBytes > 0);
        var browse = await Call<SiteBrowseResultDto>(commands, SitesMessageTypes.Browse,
            new SiteBrowseRequest { Id = site.Id, Path = "/bucket" });
        Assert.True(browse.Ok, browse.Message);
        var refused = await Call<SiteDeviceStreamDto>(commands, SitesMessageTypes.DeviceCreateOpen,
            new SiteDeviceOpenRequest { Id = site.Id, Folder = "/bucket", Listing = browse.Listing, Name = "blocked.bin", Size = 1 });
        Assert.False(refused.Ok);
        Assert.Null(refused.StreamId);

        // Save only: exercise capability reporting without connecting to AWS.
        var aws = await Call<SiteResultDto>(commands, SitesMessageTypes.Save, new SiteSaveRequest
        {
            Name = "Offline AWS", Kind = SiteKinds.S3, Provider = "AWS", Region = "us-east-1",
            User = AccessKey, Password = SecretKey,
        });
        Assert.True(aws.Ok, aws.Message);
        Assert.Equal(1024 * 1024, aws.Site!.DeviceCreateLimitBytes);
    }

    [SiteTransfersFact]
    public async Task ConditionalS3UploadAtLimitPreservesCompetingWriterAndRejectsStaleOrWrongLengthWrites()
    {
        var (fixture, endpoint) = await StartConditionalS3FixtureAsync();
        var draft = S3UploadSite(endpoint);
        var (commands, site) = await SaveKindAsync(draft, uploadProbe: true);
        const int limit = RcloneClient.MaxConditionalS3UploadBytes;
        var bytes = RandomNumberGenerator.GetBytes(limit);

        async Task<string> Browse()
        {
            var result = await Call<SiteBrowseResultDto>(commands, SitesMessageTypes.Browse,
                new SiteBrowseRequest { Id = site.Id, Path = "/bucket", Refresh = true });
            Assert.True(result.Ok, result.Message);
            Assert.False(string.IsNullOrEmpty(result.Listing));
            return result.Listing!;
        }

        Task<SiteDeviceStreamDto> Create(string name, string listing, int size) =>
            Call<SiteDeviceStreamDto>(commands, SitesMessageTypes.DeviceCreateOpen, new SiteDeviceOpenRequest
            { Id = site.Id, Folder = "/bucket", Name = name, Size = size, Listing = listing });
        Task<SiteDeviceChunkDto> Write(string id, byte[] data, bool last) =>
            Call<SiteDeviceChunkDto>(commands, SitesMessageTypes.DeviceWrite,
                new SiteDeviceChunkRequest { StreamId = id, Data = data, Last = last });
        async Task<string> Stage(string name, string listing, int size)
        {
            var opened = await Create(name, listing, size);
            Assert.True(opened.Ok, opened.Message);
            var first = await Write(opened.StreamId!, bytes[..(limit / 2)], false);
            Assert.True(first.Ok, first.Message);
            Assert.False(first.Done);
            return opened.StreamId!;
        }

        var listing = await Browse();
        Assert.Equal(SiteProblems.ListingChanged, (await Create("invalid.bin", "unissued", limit)).Problem);
        foreach (int size in new[] { -1, limit + 1 })
        {
            var invalid = await Create("invalid.bin", listing, size);
            Assert.False(invalid.Ok);
            Assert.Null(invalid.StreamId);
        }

        var tail = bytes[(limit / 2)..];
        var shortId = await Stage("short.bin", listing, limit);
        Assert.False((await Write(shortId, tail[..^1], true)).Ok);
        var longId = await Stage("long.bin", listing, limit - 1);
        Assert.False((await Write(longId, tail, true)).Ok);

        var published = await Write(await Stage("fresh.bin", listing, limit), tail, true);
        Assert.True(published.Ok && published.Done, published.Message);
        using var client = new HttpClient { BaseAddress = new Uri(endpoint) };
        Assert.Equal(bytes, await client.GetByteArrayAsync("/bucket/fresh.bin"));
        Assert.Equal(SiteProblems.ListingChanged, (await Create("stale.bin", listing, limit)).Problem);

        var race = await Stage("race.bin", await Browse(), limit);
        var conflict = await Write(race, tail, true);
        Assert.False(conflict.Ok);
        Assert.Contains("not replaced", conflict.Message);
        Assert.Equal("independent writer", await client.GetStringAsync("/bucket/race.bin"));

        listing = await Browse();
        var edited = await Stage("edited.bin", listing, limit);
        draft.Id = site.Id;
        draft.Region = "us-west-2";
        var saved = await Call<SiteResultDto>(commands, SitesMessageTypes.Save, draft);
        Assert.True(saved.Ok, saved.Message);
        Assert.Equal(SiteProblems.ListingChanged, (await Create("old-revision.bin", listing, limit)).Problem);
        var blocked = await Write(edited, tail, true);
        Assert.False(blocked.Ok);
        Assert.Contains("destination changed", blocked.Message);

        // Include rejected requests: no staging PUTs, retries or unconditional fallback.
        await fixture.StandardInput.WriteLineAsync("report");
        var hash = Convert.ToHexStringLower(SHA256.HashData(bytes));
        Assert.Equal($"fresh.bin:*:True:{hash},race.bin:*:True:{hash}",
            await fixture.StandardOutput.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(10)));
    }

    private async Task<(Process Server, string Endpoint)> StartConditionalS3FixtureAsync()
    {
        var root = new DirectoryInfo(AppContext.BaseDirectory);
        while (root is not null && !File.Exists(Path.Combine(root.FullName, "tools", "AndroidApp", "s3-conditional-upload-fixture.py")))
            root = root.Parent;
        Assert.NotNull(root);
        // Reuse the Android race barrier: the competitor writes after receipt of the complete
        // signed PUT, immediately before the endpoint checks If-None-Match.
        const string runner = """
            import hashlib, runpy, threading
            server = runpy.run_path('s3-conditional-upload-fixture.py')['serve']()
            state = server.fixture
            state.race_enabled = True
            def compete():
                state.race_arrived.wait()
                state.competitor_write('race.bin', b'independent writer')
                state.race_release.set()
            threading.Thread(target=compete, daemon=True).start()
            threading.Thread(target=server.serve_forever, daemon=True).start()
            print('http://127.0.0.1:' + str(server.server_port))
            input()
            with state.lock:
                print(','.join(f"{p['key']}:{p['if_none_match']}:{p['authorization_shape']}:{hashlib.sha256(p['bytes']).hexdigest()}" for p in state.puts))
            """;
        var server = Process.Start(new ProcessStartInfo
        {
            FileName = OperatingSystem.IsWindows() ? "python" : "python3",
            WorkingDirectory = Path.Combine(root.FullName, "tools", "AndroidApp"),
            ArgumentList = { "-I", "-u", "-c", runner },
            RedirectStandardInput = true, RedirectStandardOutput = true, UseShellExecute = false, CreateNoWindow = true,
        })!;
        _servers.Add(server);
        var endpoint = await server.StandardOutput.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(10));
        Assert.StartsWith("http://127.0.0.1:", endpoint);
        return (server, endpoint!);
    }
}
