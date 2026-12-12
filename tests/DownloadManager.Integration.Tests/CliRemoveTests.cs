using DownloadManager.Cli;
using DownloadManager.Contracts;
using TestServer;

namespace DownloadManager.Integration.Tests;

/// <summary>
/// AUDIT.Q1 (audit L10, owner 2026-12-12: the safer default): <c>dm remove</c> keeps a finished download's file unless
/// <c>--delete-file</c> is given, and an unfinished one's partial data goes unless <c>--keep-file</c>, as Delete does in
/// the window and the web UI.
/// </summary>
public sealed class CliRemoveRulesTests
{
    private static JobDto Job(string state, bool archiveRemoved = false)
        => new() { Id = Guid.NewGuid(), State = state, FileRemovedAfterExtraction = archiveRemoved };

    [Fact]
    public void AFinishedFileStaysUnlessDeleteFileIsGiven()
    {
        var done = Job("completed");
        Assert.False(RemoveRules.DeleteFileFor(done, deleteFile: false, keepFile: false));
        Assert.True(RemoveRules.DeleteFileFor(done, deleteFile: true, keepFile: false));
        Assert.False(RemoveRules.DeleteFileFor(done, deleteFile: false, keepFile: true));
        // A state word in other case is still finished, so the file isn't deleted by mistake.
        Assert.False(RemoveRules.DeleteFileFor(Job("Completed"), deleteFile: false, keepFile: false));
    }

    [Theory]
    [InlineData("queued")]
    [InlineData("downloading")]
    [InlineData("paused")]
    [InlineData("failed")]
    [InlineData("cancelled")]
    public void AnUnfinishedDownloadLosesItsPartialDataUnlessKeepFileIsGiven(string state)
    {
        var job = Job(state);
        Assert.True(RemoveRules.DeleteFileFor(job, deleteFile: false, keepFile: false));
        Assert.True(RemoveRules.DeleteFileFor(job, deleteFile: true, keepFile: false));
        Assert.False(RemoveRules.DeleteFileFor(job, deleteFile: false, keepFile: true));
    }

    [Fact]
    public void NothingIsDeletedForAnIdTheListDoesNotHaveOrAFileThatWentAfterExtraction()
    {
        Assert.False(RemoveRules.DeleteFileFor(null, deleteFile: true, keepFile: false));
        // Its archive is gone on purpose; a file now at that path isn't the download's.
        Assert.False(RemoveRules.DeleteFileFor(Job("completed", archiveRemoved: true), deleteFile: true, keepFile: false));
    }

    [Fact]
    public void AMixedListIsTwoRemovalsDataFirstInTheOrderGiven()
    {
        var done = Job("completed");
        var part = Job("paused");
        var other = Job("failed");
        var missing = Guid.NewGuid();
        var batches = RemoveRules.Batches([done.Id, part.Id, missing, other.Id, part.Id], [done, part, other], deleteFile: false, keepFile: false);
        Assert.Equal(2, batches.Count);
        Assert.Equal([part.Id, other.Id], batches[0].Ids);
        Assert.True(batches[0].DeleteFile);
        Assert.Equal([done.Id, missing], batches[1].Ids);
        Assert.False(batches[1].DeleteFile);

        // --delete-file: one removal that deletes everything; --keep-file: one that deletes nothing.
        var all = Assert.Single(RemoveRules.Batches([done.Id, part.Id], [done, part], deleteFile: true, keepFile: false));
        Assert.True(all.DeleteFile);
        Assert.Equal([done.Id, part.Id], all.Ids);
        var none = Assert.Single(RemoveRules.Batches([done.Id, part.Id], [done, part], deleteFile: false, keepFile: true));
        Assert.False(none.DeleteFile);
    }
}

/// <summary>The same through the real CLI and Host.</summary>
[Trait("Platform", "Windows")]
public sealed class CliRemoveTests : IAsyncLifetime
{
    private TestServerHost _server = null!;

    public async Task InitializeAsync() => _server = await TestServerHost.StartAsync();

    public async Task DisposeAsync() => await _server.DisposeAsync();

    [Fact]
    public async Task RemoveKeepsAFinishedFileUnlessDeleteFileIsGiven()
    {
        await using var host = await SandboxHost.StartAsync(_server.TorBox.ApiBase);
        await using var connection = await host.ConnectAsync();
        var kept = await FinishedAsync(host, connection, "kept.bin");
        var deleted = await FinishedAsync(host, connection, "deleted.bin");

        var both = await host.RunCliAsync(null, "remove", kept.Id.ToString(), "--delete-file", "--keep-file");
        Assert.Equal(2, both.ExitCode);
        Assert.Contains(RemoveRules.BothFlags, both.Error, StringComparison.Ordinal);
        Assert.Equal(2, (await JobsAsync(connection)).Count);

        var plain = await host.RunCliAsync(null, "remove", kept.Id.ToString());
        Assert.True(plain.ExitCode == 0, plain.All);
        await WaitForAsync(async () => (await JobsAsync(connection)).All(job => job.Id != kept.Id));
        Assert.True(File.Exists(kept.FinalFilePath), "dm remove keeps a finished file by default.");

        var withFile = await host.RunCliAsync(null, "remove", deleted.Id.ToString(), "--delete-file");
        Assert.True(withFile.ExitCode == 0, withFile.All);
        await WaitForAsync(async () => (await JobsAsync(connection)).Count == 0);
        Assert.False(File.Exists(deleted.FinalFilePath), "--delete-file deletes it.");
    }

    [Fact]
    public async Task AMixedRemoveDeletesOnlyThePartialData()
    {
        await using var host = await SandboxHost.StartAsync(_server.TorBox.ApiBase);
        await using var connection = await host.ConnectAsync();
        var done = await FinishedAsync(host, connection, "done.bin");
        var added = await connection.AskAsync<AddJobResponse>(MessageTypes.JobAdd, new AddJobRequest
        {
            Url = $"{_server.BaseAddress}/slow/part.bin?size={8 * 1024 * 1024}&seed=5&bps=262144",
            DestinationDirectory = host.Destination,
            Source = "cli",
        });
        Assert.True(added.Accepted, added.Error);
        var partId = added.Job!.Id;
        await WaitForAsync(async () => (await JobsAsync(connection)).Single(job => job.Id == partId).ReceivedBytes > 0);
        var paused = await connection.AskAsync<JobActionResponse>(MessageTypes.JobPause, new JobActionRequest { JobId = partId });
        Assert.True(paused.Ok, paused.Error);
        var part = paused.Job!.PartFilePath;
        Assert.True(File.Exists(part), part);

        // An id the list doesn't have is skipped, as before, even when it is the only one in its kind's removal.
        var removed = await host.RunCliAsync(null, "remove", done.Id.ToString(), partId.ToString(), Guid.NewGuid().ToString());
        Assert.True(removed.ExitCode == 0, removed.All);
        Assert.Contains("ok: removed 2 downloads", removed.Output, StringComparison.Ordinal);
        await WaitForAsync(async () => (await JobsAsync(connection)).Count == 0);
        Assert.True(File.Exists(done.FinalFilePath), "The finished file stays.");
        Assert.False(File.Exists(part), "The partial data goes, as Delete does in the window.");
    }

    private async Task<JobDto> FinishedAsync(SandboxHost host, HostConnection connection, string name)
    {
        var added = await connection.AskAsync<AddJobResponse>(MessageTypes.JobAdd, new AddJobRequest
        {
            Url = $"{_server.BaseAddress}/file/{name}?size=65536&seed=3",
            DestinationDirectory = host.Destination,
            Source = "cli",
        });
        Assert.True(added.Accepted, added.Error);
        JobDto? job = null;
        await WaitForAsync(async () => (job = (await JobsAsync(connection)).Single(j => j.Id == added.Job!.Id)).State == "completed");
        Assert.True(File.Exists(job!.FinalFilePath), job.FinalFilePath);
        return job;
    }

    private static async Task<IReadOnlyList<JobDto>> JobsAsync(HostConnection connection)
        => (await connection.AskAsync<SnapshotDto>(MessageTypes.JobsQuery, new { })).Jobs;

    private static async Task WaitForAsync(Func<Task<bool>> condition)
    {
        var deadline = DateTimeOffset.UtcNow + TimeSpan.FromSeconds(20);
        while (!await condition())
        {
            Assert.True(DateTimeOffset.UtcNow < deadline, "The condition was not met in time.");
            await Task.Delay(100);
        }
    }
}
