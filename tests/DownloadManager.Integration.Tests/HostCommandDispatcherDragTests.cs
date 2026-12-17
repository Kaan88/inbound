using DownloadManager.Contracts;
using DownloadManager.Core;
using DownloadManager.Runtime.Ipc;

namespace DownloadManager.Integration.Tests;

/// <summary>Issue #68: <c>job.drag</c>, the extension popup's Drag button, through a fake platform.</summary>
public sealed partial class HostCommandDispatcherTests
{
    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public async Task PingReflectsFileDragCapability(bool enabled)
    {
        var (service, _) = await SeededAsync(Finished("drag.bin"));
        var platform = new FakePlatform(PlatformCapabilities.Desktop with { SupportsFileDrag = enabled }, _timeline);
        var reply = await AskAsync(Dispatcher(service, platform), Session(), MessageTypes.HostPing, new { });
        var pong = reply.GetPayload<HostActionResult>();
        Assert.True(pong.Ok);
        Assert.Equal(enabled, pong.FileDrag);

        // Exercise both steps used by NativeHost before writing the browser frame.
        var allowed = Assert.IsType<IpcMessage>(NativeBridgePolicy.ToExtension(reply));
        var frame = Assert.IsType<byte[]>(NativeBridgePolicy.FrameForBrowser(allowed, out _));
        using var json = System.Text.Json.JsonDocument.Parse(frame);
        var root = json.RootElement;
        Assert.Equal(reply.ReplyTo, root.GetProperty("replyTo").GetString());
        Assert.Equal(enabled, root.GetProperty("payload").GetProperty("fileDrag").GetBoolean());
    }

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
    public async Task DragRequiresPlatformSupportAndIsExcludedFromWebSessions()
    {
        var (service, jobs) = await SeededAsync(Finished("linux.bin"));
        // A desktop without a drag helper.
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

    /// <summary>Issue #68: job.drag may carry the popup row's bounds, four integers in range, and nothing more.</summary>
    [Fact]
    public void DragMayCarryTheRowsBoundsAndNothingElse()
    {
        var id = Guid.NewGuid().ToString();
        static IpcMessage Message(string type, string json) =>
            new(Protocol.Version, type, "m", null, System.Text.Json.JsonDocument.Parse(json).RootElement.Clone());
        bool Allowed(string json) => NativeBridgePolicy.AllowFromExtension(Message(MessageTypes.JobDrag, json.Replace("ID", id)));

        Assert.True(Allowed("""{"jobId":"ID","bounds":{"x":2262,"y":151,"width":516,"height":78}}"""));
        Assert.True(Allowed("""{"jobId":"ID","bounds":{"x":-1900,"y":-20,"width":1,"height":4000}}"""));
        Assert.True(Allowed("""{"jobId":"ID","Bounds":{"X":0,"Y":0,"Width":10,"Height":10}}"""));
        Assert.True(Allowed("""{"jobId":"ID","bounds":{"x":0,"y":0,"width":600,"height":96},"anchor":{"x":599,"y":0}}"""));
        Assert.True(Allowed("""{"jobId":"ID","anchor":{"X":0,"Y":95},"bounds":{"x":0,"y":0,"width":600,"height":96}}"""));
        foreach (var bad in new[]
        {
            """{"jobId":"ID","bounds":null}""",
            """{"jobId":"ID","bounds":[1,2,3,4]}""",
            """{"jobId":"ID","bounds":{"x":1,"y":2,"width":3}}""",
            """{"jobId":"ID","bounds":{"x":1,"y":2,"width":3,"height":4,"path":"C:\\x"}}""",
            """{"jobId":"ID","bounds":{"x":1,"y":2,"width":3,"height":4,"X":5}}""",
            """{"jobId":"ID","bounds":{"x":1.5,"y":2,"width":3,"height":4}}""",
            """{"jobId":"ID","bounds":{"x":1.0,"y":2,"width":3,"height":4}}""",
            """{"jobId":"ID","bounds":{"x":1e2,"y":2,"width":3,"height":4}}""",
            """{"jobId":"ID","bounds":{"x":"1","y":2,"width":3,"height":4}}""",
            """{"jobId":"ID","bounds":{"x":1,"y":2,"width":0,"height":4}}""",
            """{"jobId":"ID","bounds":{"x":1,"y":2,"width":3,"height":4001}}""",
            """{"jobId":"ID","bounds":{"x":3000000,"y":2,"width":3,"height":4}}""",
            """{"jobId":"ID","bounds":{"x":1,"y":2,"width":3,"height":4},"bounds":{"x":1,"y":2,"width":3,"height":4}}""",
            """{"bounds":{"x":1,"y":2,"width":3,"height":4}}""",
            """{"jobId":"ID","anchor":{"x":1,"y":1}}""",
            """{"jobId":"ID","bounds":{"x":0,"y":0,"width":600,"height":96},"anchor":{"x":600,"y":1}}""",
            """{"jobId":"ID","bounds":{"x":0,"y":0,"width":600,"height":96},"anchor":{"x":1,"y":96}}""",
            """{"jobId":"ID","bounds":{"x":0,"y":0,"width":600,"height":96},"anchor":{"x":-1,"y":1}}""",
            """{"jobId":"ID","bounds":{"x":0,"y":0,"width":600,"height":96},"anchor":{"x":1.5,"y":1}}""",
            """{"jobId":"ID","bounds":{"x":0,"y":0,"width":600,"height":96},"anchor":{"x":1}}""",
            """{"jobId":"ID","bounds":{"x":0,"y":0,"width":600,"height":96},"anchor":{"x":1,"y":1,"z":1}}""",
            """{"jobId":"ID","bounds":{"x":0,"y":0,"width":600,"height":96},"anchor":{"x":1,"y":1},"anchor":{"x":1,"y":1}}""",
            """{"jobId":"ID","bounds":{"x":0,"y":0,"width":600,"height":96},"anchor":null}""",
        })
        {
            Assert.False(Allowed(bad), bad);
        }

        // Only job.drag takes bounds.
        Assert.False(NativeBridgePolicy.AllowFromExtension(Message(MessageTypes.JobReveal,
            $$$"""{"jobId":"{{{id}}}","bounds":{"x":1,"y":2,"width":3,"height":4}}""")));
    }

    [Fact]
    public async Task DragPassesTheRowsBoundsToThePlatform()
    {
        var (service, jobs) = await SeededAsync(Finished("row.pdf"));
        var platform = new FakePlatform(PlatformCapabilities.Desktop, _timeline);
        var dispatcher = Dispatcher(service, platform);
        var over = (await AskAsync(dispatcher, Session(), MessageTypes.JobDrag,
            new { jobId = jobs[0].Id, bounds = new { x = 100, y = 200, width = 344, height = 52 } })).GetPayload<HostActionResult>();
        Assert.True(over.Ok, over.Message);
        var near = (await AskAsync(dispatcher, Session(), MessageTypes.JobDrag, new { jobId = jobs[0].Id })).GetPayload<HostActionResult>();
        Assert.True(near.Ok, near.Message);
        Assert.Equal([new DragTileRow(new ScreenBounds(100, 200, 344, 52), null), null], platform.DragBounds);
    }

    /// <summary>Review of #70, F2 and F11: the Host reads any spelling, and goes by the pointer for bounds out of range.</summary>
    [Fact]
    public async Task DragReadsAnySpellingAndDropsBoundsOutOfRange()
    {
        var (service, jobs) = await SeededAsync(Finished("range.pdf"));
        var platform = new FakePlatform(PlatformCapabilities.Desktop, _timeline);
        var dispatcher = Dispatcher(service, platform);
        var session = Session();
        async Task Ask(string json)
        {
            var payload = System.Text.Json.JsonDocument.Parse(json.Replace("ID", jobs[0].Id.ToString())).RootElement.Clone();
            var reply = (await AskAsync(dispatcher, session, MessageTypes.JobDrag, payload)).GetPayload<HostActionResult>();
            Assert.True(reply.Ok, reply.Message);
        }
        await Ask("""{"JobId":"ID","Bounds":{"X":-10,"Y":20,"Width":300,"Height":48}}""");
        await Ask("""{"jobId":"ID","bounds":{"x":1,"y":2,"width":300}}""");
        await Ask("""{"jobId":"ID","bounds":{"x":1,"y":2,"width":4001,"height":48}}""");
        await Ask("""{"jobId":"ID","bounds":{"x":2000000,"y":2,"width":300,"height":48}}""");
        await Ask("""{"jobId":"ID","bounds":{"x":1,"y":2,"width":-5,"height":48}}""");
        // Review of #70: types that don't fit an integer don't fail the drag either.
        await Ask("""{"jobId":"ID","bounds":{"x":1.5,"y":2,"width":300,"height":48}}""");
        await Ask("""{"jobId":"ID","bounds":{"x":3000000000,"y":2,"width":300,"height":48}}""");
        await Ask("""{"jobId":"ID","bounds":{"x":"1","y":2,"width":300,"height":48}}""");
        await Ask("""{"jobId":"ID","bounds":"row"}""");
        // An anchor is kept only inside the row.
        await Ask("""{"jobId":"ID","bounds":{"x":1,"y":2,"width":300,"height":48},"anchor":{"x":299,"y":47}}""");
        await Ask("""{"jobId":"ID","bounds":{"x":1,"y":2,"width":300,"height":48},"anchor":{"x":300,"y":"a"}}""");
        Assert.Equal([new DragTileRow(new ScreenBounds(-10, 20, 300, 48), null), null, null, null, null, null, null, null, null,
            new DragTileRow(new ScreenBounds(1, 2, 300, 48), new ScreenPoint(299, 47)), new DragTileRow(new ScreenBounds(1, 2, 300, 48), null)],
            platform.DragBounds);
    }

    // Review of #70, F4: where the tile goes over a row. Two 1920x1080 monitors, A at 100% (taskbar 48 high at the
    // bottom), B to its right at 150% (taskbar 72 high).
    private static readonly MonitorArea MonitorA = new(new ScreenBounds(0, 0, 1920, 1080), new ScreenBounds(0, 0, 1920, 1032), 96);
    private static readonly MonitorArea MonitorB = new(new ScreenBounds(1920, 0, 1920, 1080), new ScreenBounds(1920, 0, 1920, 1008), 144);
    private static readonly MonitorArea[] Monitors = [MonitorA, MonitorB];

    /// <summary>A row without an anchor, the pointer on its centre.</summary>
    private static DragTilePlace? Place(ScreenBounds row, IReadOnlyList<MonitorArea> monitors) =>
        DragTilePlacement.OverRow(new DragTileRow(row, null), new ScreenPoint(row.X + row.Width / 2, row.Y + row.Height / 2), monitors);

    /// <summary>Review of #70: with an anchor the row goes where the pointer says, whatever the popup's own sum was.</summary>
    [Fact]
    public void AnAnchoredRowIsPlacedFromThePointerOnEitherMonitor()
    {
        // The popup's sum said x=0,y=0 (unknown, or off by zoom); the pointer at 1600,300 on A, 500,40 into the row.
        Assert.Equal(new DragTilePlace(new ScreenBounds(1100, 260, 600, 96), 96),
            DragTilePlacement.OverRow(new DragTileRow(new ScreenBounds(0, 0, 600, 96), new ScreenPoint(500, 40)), new ScreenPoint(1600, 300), Monitors));
        // On B at 150%: B's DPI and minimum (300x54) apply.
        Assert.Equal(new DragTilePlace(new ScreenBounds(2900, 480, 300, 54), 144),
            DragTilePlacement.OverRow(new DragTileRow(new ScreenBounds(5, 5, 200, 30), new ScreenPoint(100, 20)), new ScreenPoint(3000, 500), Monitors));
        // The row crosses onto B by its centre: B, clamped into it.
        Assert.Equal(new DragTilePlace(new ScreenBounds(1920, 380, 516, 78), 144),
            DragTilePlacement.OverRow(new DragTileRow(new ScreenBounds(0, 0, 516, 78), new ScreenPoint(10, 20)), new ScreenPoint(1900, 400), Monitors));
        // An anchor outside the row is ignored: the sum is used, and here the pointer is far from it, so by the pointer.
        Assert.Null(DragTilePlacement.OverRow(new DragTileRow(new ScreenBounds(0, 0, 600, 96), new ScreenPoint(600, 40)), new ScreenPoint(1600, 300), Monitors));
    }

    /// <summary>Review of #70: without an anchor (keyboard, menu), a sum far from the pointer is not trusted.</summary>
    [Fact]
    public void AnUnanchoredRowFarFromThePointerGoesByThePointer()
    {
        var row = new DragTileRow(new ScreenBounds(1000, 100, 344, 52), null);
        Assert.NotNull(DragTilePlacement.OverRow(row, new ScreenPoint(1000 + 344 + 299, 100), Monitors));
        Assert.Null(DragTilePlacement.OverRow(row, new ScreenPoint(1000 + 344 + 301, 100), Monitors));
        Assert.Null(DragTilePlacement.OverRow(row, new ScreenPoint(1100, 100 + 52 + 301), Monitors));
    }

    [Fact]
    public void TheTileCoversTheRowOnTheMonitorOfItsCentre()
    {
        Assert.Equal(new DragTilePlace(new ScreenBounds(1500, 100, 344, 52), 96), Place(new ScreenBounds(1500, 100, 344, 52), Monitors));
        Assert.Equal(new DragTilePlace(new ScreenBounds(2500, 100, 516, 78), 144), Place(new ScreenBounds(2500, 100, 516, 78), Monitors));
        // Spanning both, its centre on B (a sliver on A must not win): B's DPI, clamped into B.
        Assert.Equal(new DragTilePlace(new ScreenBounds(1920, 100, 516, 78), 144), Place(new ScreenBounds(1700, 100, 516, 78), Monitors));
        // Centre off every monitor (above them), most of it over A.
        Assert.Equal(new DragTilePlace(new ScreenBounds(100, 0, 344, 52), 96), Place(new ScreenBounds(100, -40, 344, 52), Monitors));
    }

    [Fact]
    public void ARowOffEveryMonitorOrOutOfRangeGoesByThePointer()
    {
        Assert.Null(Place(new ScreenBounds(5000, 100, 344, 52), Monitors));
        Assert.Null(Place(new ScreenBounds(100, 2000, 344, 52), Monitors));
        Assert.Null(Place(new ScreenBounds(100, 100, 0, 52), Monitors));
        Assert.Null(Place(new ScreenBounds(100, 100, 344, 4001), Monitors));
        Assert.Null(Place(new ScreenBounds(2_000_000, 100, 344, 52), Monitors));
        Assert.Null(Place(new ScreenBounds(100, 100, 344, 52), []));
    }

    [Fact]
    public void TheTileKeepsItsMinimumAndMaximumSize()
    {
        // At 100%: at least 200x36; at 150%: at least 300x54; never taller than 120 logical.
        Assert.Equal(new ScreenBounds(10, 10, 200, 36), Place(new ScreenBounds(10, 10, 50, 10), Monitors)!.Bounds);
        Assert.Equal(new ScreenBounds(2000, 10, 300, 54), Place(new ScreenBounds(2000, 10, 50, 10), Monitors)!.Bounds);
        Assert.Equal(new ScreenBounds(10, 150, 344, 120), Place(new ScreenBounds(10, 10, 344, 400), Monitors)!.Bounds);
        Assert.Equal(new ScreenBounds(2000, 120, 344, 180), Place(new ScreenBounds(2000, 10, 344, 400), Monitors)!.Bounds);
        // Wider than the monitor: its width, from its left edge.
        Assert.Equal(new ScreenBounds(0, 10, 1920, 52), Place(new ScreenBounds(-100, 10, 4000, 52), [MonitorA])!.Bounds);
    }

    [Fact]
    public void ARowOverTheTaskbarIsLiftedIntoTheWorkArea()
    {
        // Review of #70, F13: the row counts by the monitor's full bounds and is clamped to its work area.
        Assert.Equal(new DragTilePlace(new ScreenBounds(300, 980, 344, 52), 96), Place(new ScreenBounds(300, 1040, 344, 52), Monitors));
        Assert.Equal(new ScreenBounds(2300, 930, 516, 78), Place(new ScreenBounds(2300, 1000, 516, 78), Monitors)!.Bounds);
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
