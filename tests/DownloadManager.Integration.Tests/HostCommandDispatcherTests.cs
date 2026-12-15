using System.Text.Json;
using DownloadManager.Contracts;
using DownloadManager.Core;
using DownloadManager.Persistence;
using DownloadManager.Tests.Shared;
using DownloadManager.Runtime;
using DownloadManager.Runtime.Ipc;
using DownloadManager.Runtime.Remote;

namespace DownloadManager.Integration.Tests;

/// <summary>
/// The Host's protocol with no pipe under it: a real <see cref="DownloadManagerService"/> on its own state folder, and
/// sessions that keep their frames in memory. Nothing here makes a network call.
/// </summary>
public sealed partial class HostCommandDispatcherTests : IAsyncLifetime
{
    private readonly string _root = Path.Combine(AppContext.BaseDirectory, "test-work", "dispatcher-" + Guid.NewGuid().ToString("N"));
    private readonly List<string> _timeline = [];
    private StoragePaths _paths = null!;
    private HttpDownloadEngine? _engine;
    private DownloadManagerService? _service;
    private readonly List<IAsyncDisposable> _cleanup = [];

    public Task InitializeAsync()
    {
        _paths = new StoragePaths(Path.Combine(_root, "state"));
        _paths.EnsureCreated();
        return Task.CompletedTask;
    }

    public async Task DisposeAsync()
    {
        foreach (var item in _cleanup) await item.DisposeAsync();
        if (_service is not null) await _service.ShutdownAsync();
        _engine?.Dispose();
        try { Directory.Delete(_root, recursive: true); }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException) { /* best effort */ }
    }

    private async Task<DownloadManagerService> ServiceAsync(Func<JsonJobStore, Task>? seed = null)
    {
        var store = new JsonJobStore(_paths);
        if (seed is not null)
        {
            await store.InitializeAsync();
            await seed(store);
        }

        var checkpoints = new JsonCheckpointStore(_paths);
        _engine = new HttpDownloadEngine(new EngineOptions { MaxAttempts = 1, AllowLocalNetwork = true }, checkpoints: checkpoints);
        _service = new DownloadManagerService(_paths, store, checkpoints, new JsonSettingsStore(_paths), _engine, enableSchedulerTimer: false);
        await _service.InitializeAsync();
        return _service;
    }

    private HostCommandDispatcher Dispatcher(DownloadManagerService service, FakePlatform? platform = null, RemoteCommands? remote = null)
        => new(service, platform ?? new FakePlatform(PlatformCapabilities.Desktop, _timeline), new ListLog(), remote);

    private MemorySession Session(bool runWriter = true)
    {
        var session = new MemorySession(_timeline);
        if (runWriter) session.Writer = session.RunWriterAsync(CancellationToken.None);
        _cleanup.Add(session);
        return session;
    }

    private static async Task<IpcMessage> AskAsync(HostCommandDispatcher dispatcher, MemorySession session, string type, object payload)
    {
        var request = IpcMessage.Create(type, payload);
        await dispatcher.DispatchAsync(session, request, CancellationToken.None);
        return await session.ReplyToAsync(request.Id);
    }

    [Fact]
    public async Task TheHelloListsTheDesktopCapabilitiesInTheirOrderAndRemoteOnlyWhenThereIsOne()
    {
        var service = await ServiceAsync();
        var plain = Dispatcher(service);
        var session = Session();
        await plain.OpenSessionAsync(session, CancellationToken.None);
        var hello = session.Frames[0];
        Assert.Equal(MessageTypes.ServerHello, hello.Type);
        // The names from protocol 1 first, in their order; the ones added later only after them (D8).
        string[] machine = ["updater", "programSettings", "folderPicker", "openUi", "shutdown", "completionActions"];
        Assert.Equal(["jobs", "settings", "handoff", "tray", "status", .. machine, "browserRefresh", "queueSpeedLimit", "settingsCompareAndSwap", "queueDeleteSchedules", "queueConditionalMove", "queueIdentity", JobQueueRequest.UnqueuedPreconditionCapability, JobActionRequest.StopUnfinishedCapability, "moveSourceGuard", "removeSelectionGuard", "remoteRemovalGuard", "torrentSourceGuard", "sitesReviewGuard", "groupMembershipGuard", "orphanScanGuard", HostCommandDispatcher.FileDragCapability, "remoteOrdinaryWeb", "meetingLimit", "queueMoveNext"], hello.GetPayload<HostHelloDto>().Capabilities);
        Assert.Equal(Protocol.Version, hello.GetPayload<HostHelloDto>().ProtocolVersion);
        Assert.Equal(HostKinds.Windows, hello.GetPayload<HostHelloDto>().HostKind);

        var registry = new RemoteProviderRegistry();
        await using var jobs = new RemoteJobCoordinator(registry, new JsonRemoteJobStore(_paths), service, new RemoteCoordinatorOptions { RunLoops = false });
        using var remote = new RemoteCommands(registry, jobs);
        Assert.Equal(["jobs", "settings", "handoff", "tray", "status", "remote", .. machine, "browserRefresh", "queueSpeedLimit", "settingsCompareAndSwap", "queueDeleteSchedules", "queueConditionalMove", "queueIdentity", JobQueueRequest.UnqueuedPreconditionCapability, JobActionRequest.StopUnfinishedCapability, "moveSourceGuard", "removeSelectionGuard", "remoteRemovalGuard", "torrentSourceGuard", "sitesReviewGuard", "groupMembershipGuard", "orphanScanGuard", HostCommandDispatcher.FileDragCapability, "remoteOrdinaryWeb", "meetingLimit", "queueMoveNext"], Dispatcher(service, remote: remote).Capabilities);

        // Somewhere without a tray leaves it out, so the names after it move up: clients look a name up, never a position.
        Assert.Equal(["jobs", "settings", "handoff", "status", "browserRefresh", "queueSpeedLimit", "settingsCompareAndSwap", "queueDeleteSchedules", "queueConditionalMove", "queueIdentity", JobQueueRequest.UnqueuedPreconditionCapability, JobActionRequest.StopUnfinishedCapability, "moveSourceGuard", "removeSelectionGuard", "remoteRemovalGuard", "torrentSourceGuard", "sitesReviewGuard", "groupMembershipGuard", "remoteOrdinaryWeb"], Dispatcher(service, new FakePlatform(new PlatformCapabilities(), _timeline)).Capabilities);
    }

    [Fact]
    public async Task TheSnapshotComesBeforeAnyEventEvenOneRaisedWhileTheHelloIsBeingWritten()
    {
        var service = await ServiceAsync();
        var dispatcher = Dispatcher(service);
        var session = Session(runWriter: false);
        var job = new JobDto { Id = Guid.NewGuid(), FileName = "early.bin" };
        session.BeforeWrite = message =>
        {
            // Registered before the hello, so this one is not missed; queued, so it can't go ahead of the snapshot.
            if (message.Type == MessageTypes.ServerHello) dispatcher.BroadcastJobChanged(new JobChangeEventArgs(job, "updated"));
        };

        await dispatcher.OpenSessionAsync(session, CancellationToken.None);
        session.Writer = session.RunWriterAsync(CancellationToken.None);
        await session.UntilAsync(frames => frames.Count >= 3);

        Assert.Equal([MessageTypes.ServerHello, MessageTypes.JobsSnapshot, MessageTypes.JobEvent], session.Frames.Select(f => f.Type).Take(3));
        Assert.Equal(job.Id, session.Frames[2].GetPayload<JobEventDto>().Job.Id);
    }

    // ---- PERF.7: what a client.hello asks for ------------------------------------------------------

    [Fact]
    public async Task AClientThatAsksForNoSnapshotGetsTheHelloThenItsEventsAndReplies()
    {
        var service = await ServiceAsync();
        var dispatcher = Dispatcher(service);
        var session = Session();

        await dispatcher.OpenSessionAsync(session, new ClientHelloDto { Snapshot = false }, CancellationToken.None);
        var job = new JobDto { Id = Guid.NewGuid(), FileName = "after.bin" };
        dispatcher.BroadcastJobChanged(new JobChangeEventArgs(job, "updated"));
        var reply = await AskAsync(dispatcher, session, MessageTypes.HostPing, new { });

        Assert.Equal(MessageTypes.HostActionResult, reply.Type);
        Assert.Equal([MessageTypes.ServerHello, MessageTypes.JobEvent, MessageTypes.HostActionResult], session.Frames.Select(f => f.Type));
        Assert.Equal(job.Id, session.Frames[1].GetPayload<JobEventDto>().Job.Id);
    }

    [Fact]
    public async Task AClientThatAsksForNoEventsGetsNoBroadcastsNotEvenTheExitButStillItsReplies()
    {
        var service = await ServiceAsync();
        var dispatcher = Dispatcher(service);
        var session = Session();

        await dispatcher.OpenSessionAsync(session, new ClientHelloDto { Snapshot = false, Events = false }, CancellationToken.None);
        dispatcher.BroadcastJobChanged(new JobChangeEventArgs(new JobDto { Id = Guid.NewGuid(), FileName = "unseen.bin" }, "updated"));
        await dispatcher.NotifyExitingAsync(TimeSpan.FromSeconds(2));
        var query = await AskAsync(dispatcher, session, MessageTypes.JobsQuery, new { });

        // The list is still there for the asking, as the CLI's list asks for it.
        Assert.Equal(MessageTypes.JobsSnapshot, query.Type);
        Assert.Equal([MessageTypes.ServerHello, MessageTypes.JobsSnapshot], session.Frames.Select(f => f.Type));
        Assert.Equal(query.Id, session.Frames[1].Id);
        dispatcher.CloseSession(session);
    }

    [Fact]
    public async Task AClientHelloLeftAtItsDefaultsGetsWhatTheMainPipeGives()
    {
        var service = await ServiceAsync();
        var dispatcher = Dispatcher(service);
        var defaults = Session();
        var none = Session();

        // As a client.hello with an empty payload ({}) reads.
        await dispatcher.OpenSessionAsync(defaults, JsonSerializer.Deserialize<ClientHelloDto>("{}", IpcJson.Options), CancellationToken.None);
        await dispatcher.OpenSessionAsync(none, null, CancellationToken.None);
        var job = new JobDto { Id = Guid.NewGuid(), FileName = "both.bin" };
        dispatcher.BroadcastJobChanged(new JobChangeEventArgs(job, "updated"));

        foreach (var session in new[] { defaults, none })
        {
            await session.UntilAsync(frames => frames.Count >= 3);
            Assert.Equal([MessageTypes.ServerHello, MessageTypes.JobsSnapshot, MessageTypes.JobEvent], session.Frames.Select(f => f.Type));
        }
    }

    [Fact]
    public async Task ASnapshotTooLargeForAFrameIsSentWithoutTheFailureWords()
    {
        var service = await ServiceAsync(store => store.SaveAsync(new DownloadJob
        {
            Url = "http://127.0.0.1:9/huge.bin",
            FileName = "huge.bin",
            DestinationDirectory = _root,
            FinalFilePath = Path.Combine(_root, "huge.bin"),
            PartFilePath = Path.Combine(_root, "huge.bin.part"),
            State = DownloadState.Failed,
            StartMode = StartMode.Later,
            Failure = new JobFailure(FailureKind.Unknown, new string('x', Protocol.MaxFrameBytes + 1024), false, false, DateTimeOffset.UtcNow),
        }));
        var dispatcher = Dispatcher(service);
        var session = Session();

        await dispatcher.OpenSessionAsync(session, CancellationToken.None);

        var snapshot = Assert.Single(session.Frames, f => f.Type == MessageTypes.JobsSnapshot).GetPayload<SnapshotDto>();
        var job = Assert.Single(snapshot.Jobs);
        Assert.Equal("huge.bin", job.FileName);
        Assert.Equal("Too long to show.", job.Failure!.Message);
        Assert.Equal(1, session.Refused);
    }

    [Fact]
    public async Task Audit3N5_AJobsQueryWithALimitReadsOnlyTheNewestJobsInTheSameOrder()
    {
        var start = new DateTimeOffset(2026, 11, 1, 0, 0, 0, TimeSpan.Zero);
        var service = await ServiceAsync(async store =>
        {
            for (var i = 0; i < 6; i++)
            {
                var name = $"n{i}.bin";
                await store.SaveAsync(new DownloadJob
                {
                    Url = $"http://127.0.0.1:9/{name}",
                    FileName = name,
                    DestinationDirectory = _root,
                    FinalFilePath = Path.Combine(_root, name),
                    PartFilePath = Path.Combine(_root, name + ".part"),
                    State = DownloadState.Paused,
                    StartMode = StartMode.Later,
                    // Two share the newest time.
                    CreatedAt = start.AddMinutes(Math.Min(i, 4)),
                });
            }
        });
        var dispatcher = Dispatcher(service);
        var session = Session();
        var query = IpcMessage.Create(MessageTypes.JobsQuery, new JobsQueryRequest { Limit = 3 });

        var expected = HostCommandDispatcher.LimitJobs(service.GetSnapshot(), query).Jobs.Select(job => job.Id).ToList();
        Assert.Equal(expected, service.GetSnapshot(3).Jobs.Select(job => job.Id));
        Assert.Equal(6, service.GetSnapshot(null).Jobs.Count);
        Assert.Equal(6, service.GetSnapshot(0).Jobs.Count);

        var reply = await AskAsync(dispatcher, session, MessageTypes.JobsQuery, new JobsQueryRequest { Limit = 3 });
        // The dispatcher asked the service for the three newest alone, not for every job trimmed afterwards.
        Assert.Equal(3, service.LastSnapshotJobsMapped);
        var jobs = reply.GetPayload<SnapshotDto>().Jobs;
        Assert.Equal(expected, jobs.Select(job => job.Id));
        Assert.DoesNotContain(jobs, job => job.FileName is "n0.bin" or "n1.bin" or "n2.bin");

        // Without a limit every job is read.
        await AskAsync(dispatcher, session, MessageTypes.JobsQuery, new JobsQueryRequest());
        Assert.Equal(6, service.LastSnapshotJobsMapped);
    }

    [Fact]
    public async Task Audit3N5_AWebSessionsLimitedQueryGetsTheNewestJobsWithThoseOutsideItsFoldersHidden()
    {
        var start = new DateTimeOffset(2026, 11, 1, 0, 0, 0, TimeSpan.Zero);
        var web = await WebAsync(async store =>
        {
            for (var i = 0; i < 3; i++)
            {
                var inside = SeededJob(Inside, $"in{i}.bin");
                inside.CreatedAt = start.AddMinutes(i);
                await store.SaveAsync(inside);
            }

            // Newer than every job in the session's folders.
            for (var i = 0; i < 3; i++)
            {
                var outside = SeededJob(Outside, $"out{i}.bin");
                outside.CreatedAt = start.AddMinutes(10 + i);
                await store.SaveAsync(outside);
            }
        });
        var query = IpcMessage.Create(MessageTypes.JobsQuery, new JobsQueryRequest { Limit = 4 });
        var expected = HostCommandDispatcher.LimitJobs(web.Service.GetSnapshot(), query).Jobs.Select(job => job.Id).ToList();

        var reply = await AskAsync(web.Dispatcher, web.Session, MessageTypes.JobsQuery, new JobsQueryRequest { Limit = 4 });
        Assert.Equal(4, web.Service.LastSnapshotJobsMapped);
        var jobs = reply.GetPayload<SnapshotDto>().Jobs;
        // The same jobs as with every job listed and then cut: the newest, whatever their folder.
        Assert.Equal(expected, jobs.Select(job => job.Id));
        Assert.Equal(["out2.bin", "out1.bin", "out0.bin", "in2.bin"], jobs.Select(job => job.FileName));
        // Those outside its folders are still hidden from the web session; the one inside is not.
        Assert.All(jobs.Take(3), job => Assert.Equal(string.Empty, job.FinalFilePath));
        Assert.Equal(Path.Combine(Inside, "in2.bin"), jobs[3].FinalFilePath);

        var pipeReply = await AskAsync(web.Dispatcher, web.Pipe, MessageTypes.JobsQuery, new JobsQueryRequest { Limit = 4 });
        Assert.Equal(4, web.Service.LastSnapshotJobsMapped);
        Assert.Equal(expected, pipeReply.GetPayload<SnapshotDto>().Jobs.Select(job => job.Id));
        Assert.Equal(Path.Combine(Outside, "out2.bin"), pipeReply.GetPayload<SnapshotDto>().Jobs[0].FinalFilePath);
    }

    [Fact]
    public async Task ShutdownRepliesDirectlyThenSaysExitingThenShutsDown()
    {
        var service = await ServiceAsync();
        var dispatcher = Dispatcher(service);
        var asking = Session(runWriter: false);
        var other = Session(runWriter: false);
        await dispatcher.OpenSessionAsync(asking, CancellationToken.None);
        await dispatcher.OpenSessionAsync(other, CancellationToken.None);
        _timeline.Clear();

        // No writer runs, so only what is written directly reaches the timeline.
        await dispatcher.DispatchAsync(asking, IpcMessage.Create(MessageTypes.HostShutdown, new { }), CancellationToken.None);

        var ordered = _timeline.ToList();
        Assert.Equal($"{asking.Id}:{MessageTypes.HostActionResult}", ordered[0]);
        Assert.Equal("platform:shutdown", ordered[^1]);
        Assert.Equal(2, ordered.Count(entry => entry.EndsWith(":" + MessageTypes.HostExiting, StringComparison.Ordinal)));
        Assert.Equal(4, ordered.Count);
    }

    /// <summary>
    /// UI.B12 on a clean exit: a Host started while this one is exiting must not get the hello, or it takes this one
    /// for a running copy, asks it for a window and quits, and then no Host is left.
    /// </summary>
    [Fact]
    public async Task ASessionOpenedAfterAnExitWasAskedForGetsExitingInsteadOfTheHello()
    {
        var service = await ServiceAsync();
        var dispatcher = Dispatcher(service);
        var asking = Session();
        await dispatcher.OpenSessionAsync(asking, CancellationToken.None);
        await dispatcher.DispatchAsync(asking, IpcMessage.Create(MessageTypes.HostShutdown, new { }), CancellationToken.None);

        var late = Session();
        await dispatcher.OpenSessionAsync(late, CancellationToken.None);

        Assert.Equal([MessageTypes.HostExiting], late.Frames.Select(f => f.Type));
    }

    [Fact]
    public async Task AWindowAskedForAfterAnExitBeganIsNotOpenedAndTheAskerIsToldItIsExiting()
    {
        var service = await ServiceAsync();
        var platform = new FakePlatform(PlatformCapabilities.Desktop, _timeline);
        var dispatcher = Dispatcher(service, platform);
        // A probe that asked for no events is not registered, so the exiting broadcast can't reach it.
        var probe = Session();
        await dispatcher.OpenSessionAsync(probe, new ClientHelloDto { Snapshot = false, Events = false }, CancellationToken.None);
        var asking = Session();
        await dispatcher.OpenSessionAsync(asking, CancellationToken.None);
        await dispatcher.DispatchAsync(asking, IpcMessage.Create(MessageTypes.HostShutdown, new { }), CancellationToken.None);

        await dispatcher.DispatchAsync(probe, IpcMessage.Create(MessageTypes.HostOpenUi, new HostActionRequest { Action = string.Empty }), CancellationToken.None);
        await probe.UntilAsync(frames => frames.Any(f => f.Type == MessageTypes.HostExiting));

        Assert.Empty(platform.Opened);
        Assert.DoesNotContain(probe.Frames, f => f.Type == MessageTypes.HostActionResult);
    }

    [Fact]
    public async Task ABurstOfSettingsChangesAnnouncesThePackagesOnceAndNotAgainWhenNothingChanged()
    {
        var service = await ServiceAsync();
        var dispatcher = Dispatcher(service);
        var session = Session();
        await dispatcher.OpenSessionAsync(session, CancellationToken.None);

        for (var i = 0; i < 25; i++) dispatcher.ScheduleGroupsBroadcast();
        await session.UntilAsync(frames => frames.Any(f => f.Type == MessageTypes.GroupsChanged));
        await Task.Delay(400);
        Assert.Single(session.Frames, f => f.Type == MessageTypes.GroupsChanged);

        for (var i = 0; i < 25; i++) dispatcher.ScheduleGroupsBroadcast();
        await Task.Delay(400);
        Assert.Single(session.Frames, f => f.Type == MessageTypes.GroupsChanged);
    }

    [Fact]
    public async Task AnUnknownTypeIsAnsweredWithAnError()
    {
        var service = await ServiceAsync();
        var dispatcher = Dispatcher(service);
        var session = Session();

        var reply = await AskAsync(dispatcher, session, "nope.nothing", new { });

        Assert.Equal(MessageTypes.HostActionResult, reply.Type);
        var result = reply.GetPayload<HostActionResult>();
        Assert.False(result.Ok);
        Assert.Equal("Unknown message type 'nope.nothing'.", result.Message);
    }

    [Fact]
    public async Task WithoutAWindowDialogExitOrUpdaterThoseCommandsSayTheyAreUnavailable()
    {
        var service = await ServiceAsync();
        var platform = new FakePlatform(new PlatformCapabilities(), _timeline);
        var dispatcher = Dispatcher(service, platform);
        var session = Session();

        var picked = await AskAsync(dispatcher, session, MessageTypes.HostPickFolder, new FolderPickRequest());
        Assert.Equal(MessageTypes.HostFolderPicked, picked.Type);
        var pick = picked.GetPayload<FolderPickResult>();
        Assert.False(pick.Ok);
        Assert.Contains("unavailable", pick.Error);

        var opened = (await AskAsync(dispatcher, session, MessageTypes.HostOpenUi, new HostActionRequest())).GetPayload<HostActionResult>();
        Assert.False(opened.Ok);
        Assert.Contains("not available here", opened.Message);

        var shutdown = (await AskAsync(dispatcher, session, MessageTypes.HostShutdown, new { })).GetPayload<HostActionResult>();
        Assert.False(shutdown.Ok);

        var check = await AskAsync(dispatcher, session, MessageTypes.UpdateCheck, new { });
        Assert.Equal(MessageTypes.UpdateCheckResult, check.Type);
        Assert.False(check.GetPayload<UpdateCheckResult>().Ok);
        Assert.Equal("Updates are not available here.", check.GetPayload<UpdateCheckResult>().Error);
        Assert.False((await AskAsync(dispatcher, session, MessageTypes.UpdateDownload, new { })).GetPayload<UpdateDownloadResult>().Ok);
        Assert.False((await AskAsync(dispatcher, session, MessageTypes.UpdateInstall, new UpdateInstallRequest())).GetPayload<UpdateInstallResult>().Ok);
        var defer = await AskAsync(dispatcher, session, MessageTypes.UpdateDefer, new UpdateDeferRequest { Version = "9.9.9" });
        Assert.Equal(MessageTypes.SettingsResult, defer.Type);
        Assert.False(defer.GetPayload<SettingsResult>().Ok);

        // None of them reached the machine.
        Assert.DoesNotContain(_timeline, entry => entry.StartsWith("platform:", StringComparison.Ordinal));
    }

    [Fact]
    public async Task WithTheDesktopsCapabilitiesThoseCommandsReachTheMachine()
    {
        var service = await ServiceAsync();
        var platform = new FakePlatform(PlatformCapabilities.Desktop, _timeline);
        var dispatcher = Dispatcher(service, platform);
        var session = Session();

        var opened = (await AskAsync(dispatcher, session, MessageTypes.HostOpenUi, new HostActionRequest { Action = "settings" })).GetPayload<HostActionResult>();
        Assert.True(opened.Ok);
        Assert.Equal(["settings"], platform.Opened);

        var picked = (await AskAsync(dispatcher, session, MessageTypes.HostPickFolder, new FolderPickRequest())).GetPayload<FolderPickResult>();
        Assert.True(picked.Ok);
        Assert.Contains("platform:pick", _timeline);

        // The service's own answer, not the gate's: a test build is not an installed one.
        var check = (await AskAsync(dispatcher, session, MessageTypes.UpdateCheck, new { })).GetPayload<UpdateCheckResult>();
        Assert.Equal("notInstalled", check.Status);
        var defer = (await AskAsync(dispatcher, session, MessageTypes.UpdateDefer, new UpdateDeferRequest { Version = "9.9.9" })).GetPayload<SettingsResult>();
        Assert.True(defer.Ok);
        Assert.Equal("9.9.9", defer.Settings.SkippedUpdateVersion);
    }

    [Fact]
    [Trait("Platform", "Windows")]
    public void TheDesktopHostClaimsTheDesktopCapabilities()
    {
        // The Host assembly is Windows-only and not referenced, so its controller is read from the build the other
        // tests start. Its getter touches no field, so an object without a constructor run is enough.
        var hostDll = Path.ChangeExtension(SandboxHost.HostExecutable, ".dll");
        var type = System.Reflection.Assembly.LoadFrom(hostDll).GetType("DownloadManager.Host.HostController", throwOnError: true)!;
        var controller = (IHostPlatform)System.Runtime.CompilerServices.RuntimeHelpers.GetUninitializedObject(type);
        Assert.Equal(PlatformCapabilities.Desktop, controller.Capabilities);
        Assert.True(controller.Capabilities is
        {
            SupportsOpenUi: true, SupportsFolderPicker: true, SupportsTray: true, SupportsShutdown: true,
            SupportsUpdater: true, SupportsProgramSettings: true, SupportsFolderBrowse: false,
        });
    }

    [Fact]
    public async Task WithoutProgramSettingsAClientCantSetWhatTheHostRunsButTheRestStillApplies()
    {
        var service = await ServiceAsync();
        var dispatcher = Dispatcher(service, new FakePlatform(new PlatformCapabilities(), _timeline));
        var session = Session();
        var current = service.GetSnapshot().Settings;

        // Sent back as it came, with one ordinary change: applied.
        current.MaxConcurrentDownloads = current.MaxConcurrentDownloads == 3 ? 4 : 3;
        var ordinary = (await AskAsync(dispatcher, session, MessageTypes.SettingsUpdate, new SettingsUpdateRequest { Settings = current })).GetPayload<SettingsResult>();
        Assert.True(ordinary.Ok);
        Assert.Equal(current.MaxConcurrentDownloads, service.GetSnapshot().Settings.MaxConcurrentDownloads);

        foreach (var change in new Action<SettingsDto>[]
                 {
                     s => s.PostDownloadCommand = @"C:\Windows\System32\cmd.exe /c echo",
                     s => s.UpdateManifestUrl = "https://example.invalid/manifest.json",
                     s => s.UpdatePublicKey = "not the key",
                     s => s.AllowSystemCompletionActions = !s.AllowSystemCompletionActions,
                 })
        {
            var settings = service.GetSnapshot().Settings;
            settings.MaxConcurrentDownloads = 7;
            change(settings);
            var refused = (await AskAsync(dispatcher, session, MessageTypes.SettingsUpdate, new SettingsUpdateRequest { Settings = settings })).GetPayload<SettingsResult>();
            Assert.False(refused.Ok);
            Assert.Contains("can't be changed from here", refused.Error);
            // Nothing of a refused update applies, the ordinary change with it included.
            Assert.NotEqual(7, service.GetSnapshot().Settings.MaxConcurrentDownloads);
        }

        var added = await service.AddJobAsync(new AddJobRequest { Url = "http://127.0.0.1:9/after.bin", DestinationDirectory = _root, StartMode = "later" });
        var jobId = added.Job!.Id;
        var program = (await AskAsync(dispatcher, session, MessageTypes.JobUpdate, new JobUpdateRequest
        {
            JobId = jobId,
            CompletionOptions = new JobCompletionOptionsDto { ProgramPath = @"C:\Tools\after.exe" },
        })).GetPayload<JobActionResponse>();
        Assert.False(program.Ok);
        Assert.Equal("A completion program can't be set from here.", program.Error);
        Assert.Null(service.GetJob(jobId)!.CompletionOptions.ProgramPath);

        // No program ("" or the default) is still a choice a client can make.
        var none = (await AskAsync(dispatcher, session, MessageTypes.JobUpdate, new JobUpdateRequest
        {
            JobId = jobId,
            CompletionOptions = new JobCompletionOptionsDto { ProgramPath = "" },
        })).GetPayload<JobActionResponse>();
        Assert.True(none.Ok, none.Error);
    }

    [Fact]
    public async Task TheDesktopAcceptsProgramSettings()
    {
        var service = await ServiceAsync();
        var dispatcher = Dispatcher(service);
        var session = Session();
        var settings = service.GetSnapshot().Settings;
        settings.PostDownloadCommand = TestPaths.Native(@"C:\Tools\after.exe");

        var result = (await AskAsync(dispatcher, session, MessageTypes.SettingsUpdate, new SettingsUpdateRequest { Settings = settings })).GetPayload<SettingsResult>();
        Assert.True(result.Ok, result.Error);
        Assert.Equal(settings.PostDownloadCommand, service.GetSnapshot().Settings.PostDownloadCommand);

        var added = await service.AddJobAsync(new AddJobRequest { Url = "http://127.0.0.1:9/after.bin", DestinationDirectory = _root, StartMode = "later" });
        var program = (await AskAsync(dispatcher, session, MessageTypes.JobUpdate, new JobUpdateRequest
        {
            JobId = added.Job!.Id,
            CompletionOptions = new JobCompletionOptionsDto { ProgramPath = TestPaths.Native(@"C:\Tools\after.exe") },
        })).GetPayload<JobActionResponse>();
        Assert.True(program.Ok, program.Error);
    }

    [Fact]
    public async Task AnUpdatesDownloadOpensItsWindowOnceAndAgainOnlyAfterItEnded()
    {
        var service = await ServiceAsync();
        var platform = new FakePlatform(PlatformCapabilities.Desktop, _timeline);
        var dispatcher = Dispatcher(service, platform);
        var session = Session();
        await dispatcher.OpenSessionAsync(session, CancellationToken.None);

        for (var i = 0; i < 3; i++) dispatcher.BroadcastUpdateProgress(new UpdateProgressDto { Stage = "downloading", ReceivedBytes = i });
        Assert.Equal(["update-progress"], platform.Opened);

        dispatcher.BroadcastUpdateProgress(new UpdateProgressDto { Stage = "failed" });
        dispatcher.BroadcastUpdateProgress(new UpdateProgressDto { Stage = "downloading" });
        Assert.Equal(["update-progress", "update-progress"], platform.Opened);

        // UI.R40: the install opens it once more (the update dialog kept it shut during a download it showed itself), so
        // it is on screen while the install closes the main window; "installing" after "staging" doesn't open a third.
        dispatcher.BroadcastUpdateProgress(new UpdateProgressDto { Stage = "staging" });
        dispatcher.BroadcastUpdateProgress(new UpdateProgressDto { Stage = "installing" });
        Assert.Equal(["update-progress", "update-progress", "update-progress"], platform.Opened);
        dispatcher.BroadcastUpdateProgress(new UpdateProgressDto { Stage = "failed" });
        dispatcher.BroadcastUpdateProgress(new UpdateProgressDto { Stage = "installing" });
        Assert.Equal(4, platform.Opened.Count);

        // Every one of them still went to the client.
        await session.UntilAsync(frames => frames.Count(f => f.Type == MessageTypes.UpdateProgress) == 9);

        var headless = new FakePlatform(new PlatformCapabilities(), _timeline);
        Dispatcher(service, headless).BroadcastUpdateProgress(new UpdateProgressDto { Stage = "downloading" });
        Assert.Empty(headless.Opened);
    }

    [Fact]
    public async Task AnotherProtocolVersionIsRefusedWithItsReplyQueued()
    {
        var service = await ServiceAsync();
        var dispatcher = Dispatcher(service);
        var session = Session();
        var request = IpcMessage.Create(MessageTypes.HostPing, new { }) with { V = Protocol.Version + 1 };

        Assert.False(dispatcher.RejectIfIncompatible(session, IpcMessage.Create(MessageTypes.HostPing, new { })));
        Assert.True(dispatcher.RejectIfIncompatible(session, request));

        var reply = await session.ReplyToAsync(request.Id);
        Assert.Equal(MessageTypes.ServerIncompatible, reply.Type);
    }

    [Theory]
    [InlineData(MessageTypes.FileMetadata, true)]
    [InlineData(MessageTypes.JobRefreshUrl, true)]
    [InlineData(MessageTypes.RemoteAdd, true)]
    [InlineData(MessageTypes.RemoteList, false)]
    [InlineData(MessageTypes.HostPing, false)]
    [InlineData(MessageTypes.JobAdd, false)]
    public void OnlyCommandsThatWaitGetTheClientsLifetime(string type, bool expected)
        => Assert.Equal(expected, HostCommandDispatcher.NeedsLifetime(type));

    /// <summary>The real queue and writer, with frames kept in memory and the same size limit as a pipe frame.</summary>
    private sealed class MemorySession(List<string> timeline) : QueuedClientSession(new ListLog())
    {
        private readonly List<IpcMessage> _frames = [];

        public Task? Writer { get; set; }
        public Action<IpcMessage>? BeforeWrite { get; set; }
        public int Refused { get; private set; }

        public IReadOnlyList<IpcMessage> Frames
        {
            get
            {
                lock (_frames) return _frames.ToList();
            }
        }

        protected override Task WriteFrameAsync(IpcMessage message, CancellationToken cancellationToken)
        {
            if (JsonSerializer.SerializeToUtf8Bytes(message, IpcJson.Options).Length > Protocol.MaxFrameBytes)
            {
                Refused++;
                throw new InvalidDataException("Too large for a frame.");
            }

            BeforeWrite?.Invoke(message);
            lock (_frames) _frames.Add(message);
            lock (timeline) timeline.Add($"{Id}:{message.Type}");
            return Task.CompletedTask;
        }

        public async Task UntilAsync(Func<IReadOnlyList<IpcMessage>, bool> done)
        {
            var deadline = DateTimeOffset.UtcNow + TimeSpan.FromSeconds(10);
            while (!done(Frames))
            {
                if (DateTimeOffset.UtcNow > deadline) throw new TimeoutException($"Frames so far: {string.Join(", ", Frames.Select(f => f.Type))}");
                await Task.Delay(10);
            }
        }

        public async Task<IpcMessage> ReplyToAsync(string id)
        {
            await UntilAsync(frames => frames.Any(f => f.ReplyTo == id));
            return Frames.First(f => f.ReplyTo == id);
        }

        public override async ValueTask DisposeAsync()
        {
            Complete();
            if (Writer is not null) await Writer;
            await base.DisposeAsync();
        }
    }

    private sealed class FakePlatform(PlatformCapabilities capabilities, List<string> timeline) : IHostPlatform
    {
        public PlatformCapabilities Capabilities { get; } = capabilities;
        public List<string?> Opened { get; } = [];

        public void OpenUi(string? page = null)
        {
            Opened.Add(page);
            lock (timeline) timeline.Add($"platform:open:{page}");
        }

        public void RequestShutdown()
        {
            lock (timeline) timeline.Add("platform:shutdown");
        }

        public Task<FolderPickResult> PickFolderAsync(string? initialPath, CancellationToken cancellationToken)
        {
            lock (timeline) timeline.Add("platform:pick");
            return Task.FromResult(Picks is { } path
                ? new FolderPickResult { Ok = true, Path = path }
                : new FolderPickResult { Ok = true, Cancelled = true });
        }

        /// <summary>The folder the dialog returns; null: the user cancels it.</summary>
        public string? Picks { get; set; }

        public List<string> Revealed { get; } = [];

        /// <summary>EXT.R12: downloads the main window was asked to open at.</summary>
        public List<Guid> Shown { get; } = [];

        public void ShowJob(Guid jobId)
        {
            Shown.Add(jobId);
            lock (timeline) timeline.Add("platform:show");
        }

        public void RevealFile(string path)
        {
            Revealed.Add(path);
            lock (timeline) timeline.Add("platform:reveal");
        }

        /// <summary>EXT.R13: files the popup's double-click opened.</summary>
        public List<string> OpenedFiles { get; } = [];

        public void OpenFile(string path)
        {
            lock (OpenedFiles) OpenedFiles.Add(path);
            lock (timeline) timeline.Add("platform:open");
        }

        /// <summary>Issue #68: files a drag tile was shown for.</summary>
        public List<string> Dragged { get; } = [];

        /// <summary>Review of #69, item 5: when set, the tile waits for this before it shows (a slow UI thread).</summary>
        public Func<CancellationToken, Task>? DragGate { get; set; }

        /// <summary>Issue #68: the bounds each tile was asked to cover.</summary>
        public List<DragTileRow?> DragBounds { get; } = [];

        public async Task ShowDragTileAsync(Guid jobId, string path, DragTileRow? bounds, CancellationToken cancellationToken)
        {
            if (DragGate is { } gate)
            {
                await gate(cancellationToken);
                // What the Host does right before it shows the tile.
                if (cancellationToken.IsCancellationRequested) return;
            }
            lock (Dragged) { Dragged.Add(path); DragBounds.Add(bounds); }
            lock (timeline) timeline.Add("platform:drag");
        }
    }

    private sealed class ListLog : IHostLog
    {
        public List<string> Lines { get; } = [];
        public void Info(string message) { lock (Lines) Lines.Add("INFO " + message); }
        public void Warn(string message) { lock (Lines) Lines.Add("WARN " + message); }
        public void Error(string message) { lock (Lines) Lines.Add("ERROR " + message); }
    }
}
