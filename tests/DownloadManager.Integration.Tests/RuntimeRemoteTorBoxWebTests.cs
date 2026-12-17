using DownloadManager.Contracts;
using DownloadManager.Core.Providers;
using DownloadManager.Runtime.Remote;

namespace DownloadManager.Integration.Tests;

public sealed partial class RuntimeServiceTests
{
    private const string OrdinaryWebFile = "https://files.example.com/releases/sample.zip";

    private static string? WebRevision(RemoteRig rig) => rig.Box.Registry.Find("torbox")!.Account!.Revision;

    private static RemoteAddRequestDto WebRequest(RemoteRig rig, string input = OrdinaryWebFile) => new()
    {
        Input = input, Destination = rig.Destination, WebProvider = "torbox", ApproveUncached = true,
        ExpectedWebAccount = WebRevision(rig),
    };

    [Theory]
    [InlineData(OrdinaryWebFile)]
    [InlineData("http://files.example.com/public/Mock%20File.bin?part=2&revision=3")]
    public async Task RemoteAddTorBoxWebRequiresOptInAndSubmitsTheExactOrdinaryFile(string link)
    {
        await using var rig = await RemoteRig.CreateAsync(_server, loopbackHosters: false);
        using var commands = new RemoteCommands(rig.Box.Registry, rig.Jobs, rig.Time);
        var classified = await commands.ClassifyAsync(new RemoteClassifyRequest { Text = link });
        Assert.True(classified.Ok);
        Assert.Equal("torbox", classified.WebProvider);
        Assert.False(string.IsNullOrWhiteSpace(classified.WebAccountRevision));
        Assert.Equal(WebRevision(rig), classified.WebAccountRevision);

        // Approval alone must not change the route of an ordinary direct download.
        var request = WebRequest(rig, link);
        request.WebProvider = null;
        await AssertWebAddRefusedAsync(rig, commands, request);

        request.WebProvider = "other";
        await AssertWebAddRefusedAsync(rig, commands, request);
        request.WebProvider = "torbox";
        var result = await commands.AddAsync(request);
        Assert.True(result.Ok, result.Error);
        var job = Assert.IsType<RemoteJobDto>(result.Job);
        Assert.Equal("torbox", job.Provider);
        Assert.Equal("webdl", job.Kind);

        await rig.RunAsync();
        var submission = Assert.Single(rig.Mock.Submissions);
        Assert.Equal("createwebdownload", submission.Route);
        Assert.Equal(link, submission.Link);
        Assert.Null(submission.Password);
        Assert.False(submission.OnlyIfCached);
        var item = rig.Mock.FindItem(RemoteItemKind.WebDownload, RemoteRig.Md5Of(link));
        Assert.NotNull(item);
        Assert.Equal(item.Id.ToString(), rig.View(job.Id).ItemId);
        Assert.Empty(rig.Ctx.Service.GetSnapshot().Jobs);
    }

    [Theory]
    [InlineData("http://localhost/private.zip")]
    [InlineData("http://127.0.0.1/private.zip")]
    [InlineData("http://[::1]/private.zip")]
    [InlineData("https://192.168.1.2/private.zip")]
    [InlineData("https://files.example.com/")]
    [InlineData("https://files.example.com/releases/")]
    [InlineData("https://user:invented@files.example.com/sample.zip")]
    [InlineData("ftp://files.example.com/sample.zip")]
    [InlineData("https://pretend.invalid/hoster/sample.zip")]
    [InlineData("magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567")]
    [InlineData("https://torbox.app/download?id=123&type=torrents")]
    public async Task RemoteAddTorBoxWebRefusesIneligibleInputs(string input)
    {
        await using var rig = await RemoteRig.CreateAsync(_server, loopbackHosters: false);
        using var commands = new RemoteCommands(rig.Box.Registry, rig.Jobs, rig.Time);
        var classified = await commands.ClassifyAsync(new RemoteClassifyRequest { Text = input });
        Assert.Null(classified.WebAccountRevision);
        await AssertWebAddRefusedAsync(rig, commands, WebRequest(rig, input));
    }

    [Fact]
    public async Task RemoteAddTorBoxWebRefusesAnUnrelatedItemKindOnAnOrdinaryFile()
    {
        await using var rig = await RemoteRig.CreateAsync(_server, loopbackHosters: false);
        using var commands = new RemoteCommands(rig.Box.Registry, rig.Jobs, rig.Time);
        var request = WebRequest(rig);
        request.ItemKind = "torrents";
        await AssertWebAddRefusedAsync(rig, commands, request);
    }

    [Theory]
    [InlineData(false, null, true)]
    [InlineData(true, "invented-link-password", true)]
    [InlineData(true, null, false)]
    public async Task RemoteAddTorBoxWebRequiresApprovalNoLinkPasswordAndUsableAccount(
        bool approved, string? password, bool configured)
    {
        await using var rig = await RemoteRig.CreateAsync(_server, key: configured ? MockKey : null, loopbackHosters: false);
        using var commands = new RemoteCommands(rig.Box.Registry, rig.Jobs, rig.Time);
        if (!configured)
        {
            var classified = await commands.ClassifyAsync(new RemoteClassifyRequest { Text = OrdinaryWebFile });
            Assert.Null(classified.WebAccountRevision);
        }
        var request = WebRequest(rig);
        request.ApproveUncached = approved;
        request.LinkPassword = password;
        await AssertWebAddRefusedAsync(rig, commands, request);
    }

    [Fact]
    public async Task RemoteAddTorBoxWebRefusesMissingAccountRevision()
    {
        await using var rig = await RemoteRig.CreateAsync(_server, loopbackHosters: false);
        using var commands = new RemoteCommands(rig.Box.Registry, rig.Jobs, rig.Time);
        var request = WebRequest(rig);
        request.ExpectedWebAccount = null;
        await AssertWebAddRefusedAsync(rig, commands, request);
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task RemoteAddTorBoxWebNeverSubmitsToAReplacementAccount(bool replaceAfterIntent)
    {
        await using var rig = await RemoteRig.CreateAsync(_server, loopbackHosters: false);
        using var commands = new RemoteCommands(rig.Box.Registry, rig.Jobs, rig.Time);
        var request = WebRequest(rig);
        var classified = await commands.ClassifyAsync(new RemoteClassifyRequest { Text = OrdinaryWebFile });
        Assert.Equal(request.ExpectedWebAccount, classified.WebAccountRevision);
        if (replaceAfterIntent)
        {
            var added = await commands.AddAsync(request);
            Assert.True(added.Ok, added.Error);
            Assert.Equal("intended", added.Job!.State);
            Assert.Empty(rig.Mock.Submissions);
        }

        // The replacement key must work: authentication failure could mask a submission.
        rig.Mock.ApiKey = "ffffffff-ffff-4fff-8fff-ffffffffffff";
        await rig.Box.Account.SetKeyAsync(rig.Mock.ApiKey);
        var replacement = await commands.ClassifyAsync(new RemoteClassifyRequest { Text = OrdinaryWebFile });
        Assert.NotEqual(request.ExpectedWebAccount, WebRevision(rig));
        Assert.Equal(WebRevision(rig), replacement.WebAccountRevision);

        if (!replaceAfterIntent)
        {
            await AssertWebAddRefusedAsync(rig, commands, request);
        }
        else
        {
            await rig.RunAsync();
            await rig.Jobs.CheckNowAsync();
            await rig.RunAsync();
            Assert.Empty(rig.Mock.Submissions);
            Assert.Empty(rig.Ctx.Service.GetSnapshot().Jobs);
        }
        Assert.Equal(0, rig.Mock.Calls(CreateWeb));
    }

    [Theory]
    [InlineData(true, null)]
    [InlineData(false, null)]
    [InlineData(false, "prior-account")]
    public async Task RemoteAddTorBoxWebCannotApproveADuplicateWithAnotherReview(bool held, string? prior)
    {
        await using var rig = await RemoteRig.CreateAsync(_server, loopbackHosters: false);
        using (var first = new RemoteCommands(rig.Box.Registry, rig.Jobs, rig.Time))
            Assert.True((await first.AddAsync(WebRequest(rig))).Ok);

        // Simulate a previously classified hoster job or a review on an older account.
        var record = Assert.Single(await rig.Store.LoadAllAsync());
        await rig.Store.SaveAsync(record with
        {
            ReviewedWebAccount = prior, ApprovedUncached = false, ApprovalNeeded = true,
            HeldForApproval = held, NextCheckAt = null,
        });
        await rig.RestartCoordinatorOnlyAsync();
        using var commands = new RemoteCommands(rig.Box.Registry, rig.Jobs, rig.Time);
        var result = await commands.AddAsync(WebRequest(rig));
        Assert.False(result.Ok);
        var kept = Assert.Single(await rig.Store.LoadAllAsync());
        Assert.Equal(record.Id, kept.Id);
        Assert.Equal(prior, kept.ReviewedWebAccount);
        Assert.Equal(held, kept.HeldForApproval);
        Assert.False(kept.ApprovedUncached);
        Assert.True(kept.ApprovalNeeded);
        Assert.Empty(rig.Mock.Submissions);
    }

    [Fact]
    public async Task RemoteAddTorBoxWebRefusesAccountWithoutProviderEvenForKnownHoster()
    {
        await using var rig = await RemoteRig.CreateAsync(_server, loopbackHosters: false);
        using var commands = new RemoteCommands(rig.Box.Registry, rig.Jobs, rig.Time);
        var request = WebRequest(rig, "https://pretend.invalid/hoster/sample.zip");
        request.WebProvider = null;
        await AssertWebAddRefusedAsync(rig, commands, request);
    }

    private static async Task AssertWebAddRefusedAsync(RemoteRig rig, RemoteCommands commands, RemoteAddRequestDto request)
    {
        var result = await commands.AddAsync(request);
        Assert.False(result.Ok);
        Assert.Null(result.Job);
        Assert.False(string.IsNullOrWhiteSpace(result.Error));
        await rig.RunAsync();
        Assert.Empty(rig.Jobs.List());
        Assert.Empty(rig.Ctx.Service.GetSnapshot().Jobs);
        Assert.Empty(rig.Mock.Submissions);
    }
}
