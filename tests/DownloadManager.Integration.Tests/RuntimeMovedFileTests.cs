using DownloadManager.Contracts;
using DownloadManager.Core;
using DownloadManager.Runtime;

namespace DownloadManager.Integration.Tests;

/// <summary>Issue #68: a completed download follows its file when a drag moves it, or gets the missing-file note.</summary>
public sealed partial class RuntimeServiceTests
{
    private async Task<(ServiceContext Ctx, JobDto Job)> CompletedJobAsync(string name)
    {
        var ctx = await ServiceContext.CreateAsync(_server);
        var response = await ctx.Service.AddJobAsync(new AddJobRequest
        {
            Url = $"{_server.BaseAddress}/file/{name}?size=4096&seed=5",
            DestinationDirectory = ctx.Destination,
            FileName = name,
            Source = "cli",
        });
        Assert.True(response.Accepted, response.Error);
        return (ctx, await ctx.WaitFor(response.Job!.Id, j => j.State == "completed"));
    }

    [Fact]
    public async Task ACompletedDownloadFollowsItsMovedFileAndAnnouncesIt()
    {
        var (ctx, job) = await CompletedJobAsync("follow.bin");
        await using var _ = ctx;
        var updated = 0;
        ctx.Service.JobChanged += (_, e) => { if (e.Job.Id == job.Id && e.ChangeType == "updated") Interlocked.Increment(ref updated); };
        var target = Path.Combine(ctx.Destination, "Elsewhere", "follow.bin");
        Directory.CreateDirectory(Path.GetDirectoryName(target)!);
        File.Move(job.FinalFilePath, target);

        var result = await ctx.Service.TryRelocateCompletedJobAsync(job.Id, target);

        Assert.True(result.Ok, result.Error);
        Assert.Equal(target, result.Job!.FinalFilePath);
        Assert.Equal(Path.GetDirectoryName(target), result.Job.DestinationDirectory);
        Assert.Equal("follow.bin", result.Job.FileName);
        Assert.Equal(1, updated);
        Assert.True(File.Exists(target), "The app touches nothing on disk.");
    }

    [Fact]
    public async Task RelocateRefusesAFolderAMissingPathAndAnUnfinishedDownload()
    {
        var (ctx, job) = await CompletedJobAsync("refuse.bin");
        await using var _ = ctx;

        Assert.False((await ctx.Service.TryRelocateCompletedJobAsync(job.Id, ctx.Destination)).Ok);
        Assert.False((await ctx.Service.TryRelocateCompletedJobAsync(job.Id, Path.Combine(ctx.Destination, "nope.bin"))).Ok);
        Assert.False((await ctx.Service.TryRelocateCompletedJobAsync(Guid.NewGuid(), job.FinalFilePath)).Ok);
        Assert.Equal(job.FinalFilePath, ctx.Service.GetJob(job.Id)!.FinalFilePath);

        var running = await ctx.Service.AddJobAsync(new AddJobRequest
        {
            Url = SlowLink("slow-relocate.bin"), DestinationDirectory = ctx.Destination, FileName = "slow-relocate.bin", Source = "cli",
        });
        Assert.True(running.Accepted, running.Error);
        var refused = await ctx.Service.TryRelocateCompletedJobAsync(running.Job!.Id, job.FinalFilePath);
        Assert.False(refused.Ok);
        await ctx.Service.CancelAsync(running.Job.Id);
    }

    [Fact]
    public async Task ADraggedFileMovedOnTheSameDriveIsFollowed()
    {
        var (ctx, job) = await CompletedJobAsync("drag.bin");
        await using var _ = ctx;
        var identity = MovedFileFinder.Capture(job.FinalFilePath);
        Assert.NotNull(identity);
        var target = Path.Combine(ctx.Destination, "Dropped", "drag.bin");
        Directory.CreateDirectory(Path.GetDirectoryName(target)!);
        File.Move(job.FinalFilePath, target);

        var result = await ctx.Service.FollowDraggedFileAsync(job.Id, identity, dropSaidMove: true);

        Assert.True(result.Ok, result.Error);
        Assert.True(PathNames.Same(target, result.Job!.FinalFilePath), result.Job.FinalFilePath);
        Assert.Null(result.Job.StatusNote);
    }

    [Fact]
    public async Task ADraggedFileThatIsGoneGetsTheMissingNote()
    {
        var (ctx, job) = await CompletedJobAsync("gone.bin");
        await using var _ = ctx;
        var identity = MovedFileFinder.Capture(job.FinalFilePath);
        File.Delete(job.FinalFilePath);

        var result = await ctx.Service.FollowDraggedFileAsync(job.Id, identity, dropSaidMove: true);

        Assert.True(result.Ok, result.Error);
        Assert.Equal("completed", result.Job!.State);
        Assert.Equal("File not found in its folder", result.Job.StatusNote);
        Assert.Equal(job.FinalFilePath, result.Job.FinalFilePath);
    }

    [Fact]
    public async Task ACopiedOrCancelledDragLeavesTheDownloadAlone()
    {
        var (ctx, job) = await CompletedJobAsync("copy.bin");
        await using var _ = ctx;
        var identity = MovedFileFinder.Capture(job.FinalFilePath);

        var result = await ctx.Service.FollowDraggedFileAsync(job.Id, identity, dropSaidMove: false);

        Assert.True(result.Ok);
        Assert.Equal(job.FinalFilePath, result.Job!.FinalFilePath);
        Assert.Null(result.Job.StatusNote);
    }

    [Fact]
    public void TheRecycleBinIsNotANewPlace()
    {
        Assert.True(MovedFileFinder.IsRecycleBin(@"C:\$Recycle.Bin\S-1-5-21\$R1.bin"));
        Assert.False(MovedFileFinder.IsRecycleBin(@"C:\Users\me\Downloads\a.bin"));
    }
}
