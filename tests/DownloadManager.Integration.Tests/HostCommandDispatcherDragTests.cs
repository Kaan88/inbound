using DownloadManager.Contracts;
using DownloadManager.Core;
using DownloadManager.Runtime.Ipc;

namespace DownloadManager.Integration.Tests;

/// <summary>Issue #68: <c>job.drag</c>, the extension popup's Drag button, through a fake platform.</summary>
public sealed partial class HostCommandDispatcherTests
{
    [Fact]
    public async Task DragShowsTheTileOnlyForAFinishedFileThatIsThere()
    {
        var unfinished = Finished("half.bin");
        unfinished.State = DownloadState.Paused;
        var (service, jobs) = await SeededAsync(Finished("photo.jpg"), unfinished);
        var platform = new FakePlatform(PlatformCapabilities.Desktop, _timeline);
        var dispatcher = Dispatcher(service, platform);
        var session = Session();
        async Task<HostActionResult> Drag(Guid id) =>
            (await AskAsync(dispatcher, session, MessageTypes.JobDrag, new { jobId = id })).GetPayload<HostActionResult>();

        var shown = await Drag(jobs[0].Id);
        Assert.True(shown.Ok, shown.Message);
        Assert.Equal([jobs[0].FinalFilePath], platform.Dragged);

        var notDone = await Drag(jobs[1].Id);
        Assert.False(notDone.Ok);
        Assert.Equal("This download hasn't finished.", notDone.Message);

        var unknown = await Drag(Guid.NewGuid());
        Assert.False(unknown.Ok);
        Assert.Equal("Job not found.", unknown.Message);

        File.Delete(jobs[0].FinalFilePath);
        var gone = await Drag(jobs[0].Id);
        Assert.False(gone.Ok);
        Assert.Equal("The file isn't there any more.", gone.Message);
        Assert.Single(platform.Dragged);
    }

    [Fact]
    public async Task DragRefusesAFolder()
    {
        var torrent = Finished("pack");
        File.Delete(torrent.FinalFilePath);
        Directory.CreateDirectory(torrent.FinalFilePath);
        var (service, jobs) = await SeededAsync(torrent);
        var platform = new FakePlatform(PlatformCapabilities.Desktop, _timeline);
        var reply = (await AskAsync(Dispatcher(service, platform), Session(), MessageTypes.JobDrag, new { jobId = jobs[0].Id }))
            .GetPayload<HostActionResult>();
        Assert.False(reply.Ok);
        Assert.Contains("folder", reply.Message);
        Assert.Empty(platform.Dragged);
    }

    [Fact]
    public async Task DragIsNotSupportedOffWindowsNorForAWebSessionAndOnlyTheDesktopHelloListsIt()
    {
        var (service, jobs) = await SeededAsync(Finished("linux.bin"));
        // A Linux or macOS Host, or a server: no drag tile.
        var platform = new FakePlatform(PlatformCapabilities.Desktop with { SupportsFileDrag = false }, _timeline);
        var reply = (await AskAsync(Dispatcher(service, platform), Session(), MessageTypes.JobDrag, new { jobId = jobs[0].Id }))
            .GetPayload<HostActionResult>();
        Assert.False(reply.Ok);
        Assert.Equal(HostCommandDispatcher.DragUnavailable, reply.Message);
        Assert.DoesNotContain(HostCommandDispatcher.FileDragCapability, Dispatcher(service, platform).Capabilities);

        var web = await WebAsync(service: service);
        var fromWeb = (await AskAsync(web.Dispatcher, web.Session, MessageTypes.JobDrag, new { jobId = jobs[0].Id })).GetPayload<HostActionResult>();
        Assert.False(fromWeb.Ok);
        Assert.Empty(platform.Dragged);
        Assert.Empty(web.Platform.Dragged);
        Assert.False(WebSessionProfile.WebCapabilities(PlatformCapabilities.Desktop).SupportsFileDrag);

        var desktop = new FakePlatform(PlatformCapabilities.Desktop, _timeline);
        Assert.Contains(HostCommandDispatcher.FileDragCapability, Dispatcher(service, desktop).Capabilities);
    }

    [Fact]
    public void DragGoesOnlyFromTheBrowsersNativeHostWithAJobIdAndMayTakeTheForeground()
    {
        var id = Guid.NewGuid();
        Assert.True(NativeBridgePolicy.AllowFrom(BridgeRole.BrowserExtension, MessageTypes.JobDrag));
        Assert.False(NativeBridgePolicy.AllowFrom(BridgeRole.ServerExtension, MessageTypes.JobDrag));
        Assert.True(NativeBridgePolicy.ShowsWindow(MessageTypes.JobDrag));
        Assert.True(NativeBridgePolicy.AllowFromExtension(IpcMessage.Create(MessageTypes.JobDrag, new { jobId = id })));
        Assert.False(NativeBridgePolicy.AllowFromExtension(IpcMessage.Create(MessageTypes.JobDrag, new { jobId = id, path = @"C:\x"})));
    }

    /// <summary>Review of #69, item 5: a tile that isn't shown by the deadline is called off, so it never appears late.</summary>
    [Fact]
    public async Task ADragThatTimesOutNeverShowsItsTileLater()
    {
        var (service, jobs) = await SeededAsync(Finished("late.bin"));
        var platform = new FakePlatform(PlatformCapabilities.Desktop, _timeline);
        var released = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var cancelledAtDeadline = new TaskCompletionSource<bool>(TaskCreationOptions.RunContinuationsAsynchronously);
        platform.DragGate = async token =>
        {
            await released.Task;
            cancelledAtDeadline.TrySetResult(token.IsCancellationRequested);
        };
        var before = HostCommandDispatcher.DragTimeout;
        HostCommandDispatcher.DragTimeout = TimeSpan.FromMilliseconds(200);
        try
        {
            var reply = (await AskAsync(Dispatcher(service, platform), Session(), MessageTypes.JobDrag, new { jobId = jobs[0].Id }))
                .GetPayload<HostActionResult>();
            Assert.False(reply.Ok);
        }
        finally
        {
            HostCommandDispatcher.DragTimeout = before;
        }
        released.SetResult();
        Assert.True(await cancelledAtDeadline.Task.WaitAsync(TimeSpan.FromSeconds(10)));
        Assert.Empty(platform.Dragged);
    }

    /// <summary>Review of #69 (z.ai #2): a single-file torrent is refused, as the service can't follow its file.</summary>
    [Fact]
    public async Task DragRefusesATorrent()
    {
        var torrent = Finished("seeded.iso");
        torrent.Torrent = new TorrentJobInfo { InfoHash = new string('a', 40), Name = "seeded.iso", HasMetadata = true, FileCount = 1 };
        var (service, jobs) = await SeededAsync(torrent);
        var platform = new FakePlatform(PlatformCapabilities.Desktop, _timeline);
        var reply = (await AskAsync(Dispatcher(service, platform), Session(), MessageTypes.JobDrag, new { jobId = jobs[0].Id }))
            .GetPayload<HostActionResult>();
        Assert.False(reply.Ok);
        Assert.Contains("torrent", reply.Message);
        Assert.Empty(platform.Dragged);
    }
}
