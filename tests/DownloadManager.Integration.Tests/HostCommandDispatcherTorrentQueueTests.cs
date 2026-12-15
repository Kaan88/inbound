using System.Security.Cryptography;
using DownloadManager.Contracts;
using DownloadManager.Runtime;
using DownloadManager.Runtime.Ipc;
using DownloadManager.Torrents;

namespace DownloadManager.Integration.Tests;

/// <summary>T2: seeding against queues, quotas, the scheduler and the shared speed limit, on the in-memory torrent engine.</summary>
public sealed partial class HostCommandDispatcherTests
{
    private async Task<JobDto> AddTorrentAsync(HostCommandDispatcher dispatcher, string name, int? queueId = null)
    {
        var hash = Convert.ToHexStringLower(RandomNumberGenerator.GetBytes(20));
        var result = (await AskAsync(dispatcher, Session(), TorrentMessageTypes.Add, new TorrentAddRequest
        {
            Input = $"magnet:?xt=urn:btih:{hash}&dn={name}", Destination = Path.Combine(_root, "down"), QueueId = queueId,
        })).GetPayload<TorrentAddResult>();
        Assert.True(result.Ok, result.Error);
        return result.Job!;
    }

    private async Task<JobDto> UntilTorrentCompletedAsync(DownloadManagerService service, Guid jobId)
        => await UntilAsync(() =>
        {
            foreach (var worker in _torrentWorkers.ToArray()) worker.Advance();
            return service.GetSnapshot().Jobs.FirstOrDefault(j => j.Id == jobId && j.State == "completed");
        });

    private bool SeedingNow(DownloadManagerService service, Guid jobId)
        => service.GetSnapshot().Jobs.Single(j => j.Id == jobId).Torrent!.Seeding;

    [Fact]
    public async Task AQueueStopStopsItsSeedingAndItsStartDoesNotBringItBack()
    {
        var (service, _, job) = await CompletedTorrentAsync();
        await UntilAsync(() => service.GetSnapshot().Jobs.FirstOrDefault(j => j.Id == job.Id && j.Torrent!.Seeding));
        var queueId = service.GetSettings().DefaultQueueId;

        Assert.True((await service.QueueActionAsync(new QueueActionRequest { QueueId = queueId, Action = "stop" })).Ok);
        await UntilAsync(() => service.GetSnapshot().Jobs.FirstOrDefault(j => j.Id == job.Id && !j.Torrent!.Seeding));
        await UntilAsync(() => _torrentWorkers.All(w => w.Torrents.Count == 0) ? "" : null);
        var seedAdds = _torrentWorkers.SelectMany(w => w.Adds).Count(add => add["seed"]?.GetValue<bool>() == true);

        // A start (by hand or by its schedule) starts what waits to download, not seeding that was stopped.
        Assert.True((await service.QueueActionAsync(new QueueActionRequest { QueueId = queueId, Action = "start" })).Ok);
        await Task.Delay(300);
        Assert.False(SeedingNow(service, job.Id));
        Assert.Equal(seedAdds, _torrentWorkers.SelectMany(w => w.Adds).Count(add => add["seed"]?.GetValue<bool>() == true));
        Assert.Equal("completed", service.GetSnapshot().Jobs.Single(j => j.Id == job.Id).State);
    }

    [Fact]
    public async Task AQueueThatReachesItsQuotaStopsItsSeeding()
    {
        var service = await TorrentServiceAsync();
        var dispatcher = Dispatcher(service);
        var settings = service.GetSettings();
        var queue = settings.Queues.Single(q => q.Id == settings.DefaultQueueId);
        // Room for one torrent and a half: the first finishes and seeds, the second's download uses the rest up.
        var policy = await service.QueueActionAsync(new QueueActionRequest
        {
            QueueId = queue.Id, Action = "policy", Name = queue.Name, MaxConcurrentDownloads = queue.MaxConcurrentDownloads,
            QuotaEnabled = true, QuotaBytes = FakeTorrentEngine.FakeFileSize * 3 / 2, QuotaWindowHours = 24,
        });
        Assert.True(policy.Ok, policy.Error);

        var first = await AddTorrentAsync(dispatcher, "First");
        await UntilTorrentCompletedAsync(service, first.Id);
        await UntilAsync(() => service.GetSnapshot().Jobs.FirstOrDefault(j => j.Id == first.Id && j.Torrent!.Seeding));

        var second = await AddTorrentAsync(dispatcher, "Second");
        var paused = await UntilAsync(() =>
        {
            foreach (var worker in _torrentWorkers.ToArray()) worker.Advance();
            return service.GetSnapshot().Jobs.FirstOrDefault(j => j.Id == second.Id && j.State == "paused");
        });
        Assert.NotEqual("completed", paused.State);
        Assert.False(service.GetSettings().Queues.Single(q => q.Id == queue.Id).IsRunning);
        await UntilAsync(() => service.GetSnapshot().Jobs.FirstOrDefault(j => j.Id == first.Id && !j.Torrent!.Seeding));
        Assert.Equal("completed", service.GetSnapshot().Jobs.Single(j => j.Id == first.Id).State);
    }

    [Fact]
    public async Task AScheduledStopStopsSeedingInAStoppedQueueAndTheNextStartLeavesItStopped()
    {
        var service = await TorrentServiceAsync();
        var dispatcher = Dispatcher(service);
        var settings = service.GetSettings();
        settings.TorrentSeedAfterDownload = false;
        settings.Queues.Add(new QueueDto { Id = 7, Name = "Night", IsRunning = true, MaxConcurrentDownloads = 1, Order = 7 });
        Assert.True((await service.UpdateSettingsAsync(settings)).Ok);

        var job = await AddTorrentAsync(dispatcher, "Night", queueId: 7);
        await UntilTorrentCompletedAsync(service, job.Id);
        // The queue is stopped by hand; the finished torrent is then seeded by hand.
        Assert.True((await service.QueueActionAsync(new QueueActionRequest { QueueId = 7, Action = "stop" })).Ok);
        var on = await service.SetTorrentSeedingAsync(new TorrentSeedRequest { JobId = job.Id, On = true });
        Assert.True(on.Ok, on.Error);
        Assert.True(SeedingNow(service, job.Id));

        settings = service.GetSettings();
        settings.Schedules.Add(new ScheduleDto
        {
            Id = Guid.NewGuid(), Name = "Night window", QueueId = 7, Enabled = true,
            Kind = "daily", Days = "Mon,Tue,Wed,Thu,Fri,Sat,Sun", StartTime = "22:00", StopTime = "06:00",
        });
        Assert.True((await service.UpdateSettingsAsync(settings)).Ok);

        // The next morning: it has seeded since before the stop time.
        var day = DateTime.UtcNow.Date.AddDays(2);
        var stop = await service.EvaluateSchedulesAsync(new DateTimeOffset(day.AddHours(7), TimeSpan.Zero));
        Assert.Equal("stop", Assert.Single(stop).Action);
        await UntilAsync(() => service.GetSnapshot().Jobs.FirstOrDefault(j => j.Id == job.Id && !j.Torrent!.Seeding));
        await UntilAsync(() => _torrentWorkers.All(w => w.Torrents.Count == 0) ? "" : null);

        // Nothing seeds now, so the next evening's stop time has nothing to do; its start doesn't seed it again.
        var start = await service.EvaluateSchedulesAsync(new DateTimeOffset(day.AddHours(22), TimeSpan.Zero));
        Assert.Equal("start", Assert.Single(start).Action);
        await Task.Delay(300);
        Assert.False(SeedingNow(service, job.Id));
        Assert.All(_torrentWorkers, w => Assert.Empty(w.Torrents));
    }

    [Fact]
    public async Task SeedingStartedByHandAfterAStoppedQueuesStopTimeIsLeftAlone()
    {
        var service = await TorrentServiceAsync();
        var dispatcher = Dispatcher(service);
        var settings = service.GetSettings();
        settings.TorrentSeedAfterDownload = false;
        settings.Queues.Add(new QueueDto { Id = 8, Name = "Day", IsRunning = true, MaxConcurrentDownloads = 1, Order = 8 });
        settings.Schedules.Add(new ScheduleDto
        {
            Id = Guid.NewGuid(), Name = "Day window", QueueId = 8, Enabled = true,
            Kind = "daily", Days = "Mon,Tue,Wed,Thu,Fri,Sat,Sun", StartTime = "09:00", StopTime = "17:00",
        });
        Assert.True((await service.UpdateSettingsAsync(settings)).Ok);

        var job = await AddTorrentAsync(dispatcher, "Day", queueId: 8);
        await UntilTorrentCompletedAsync(service, job.Id);
        // Stopped by hand before its stop time; hours after the stop time the finished torrent is seeded by hand.
        Assert.True((await service.QueueActionAsync(new QueueActionRequest { QueueId = 8, Action = "stop" })).Ok);
        var on = await service.SetTorrentSeedingAsync(new TorrentSeedRequest { JobId = job.Id, On = true });
        Assert.True(on.Ok, on.Error);

        // The stop stays due until midnight; passes after the seeding began leave it seeding.
        var day = DateTime.UtcNow.Date.AddDays(-2);
        Assert.Empty(await service.EvaluateSchedulesAsync(new DateTimeOffset(day.AddHours(20), TimeSpan.Zero)));
        Assert.Empty(await service.EvaluateSchedulesAsync(new DateTimeOffset(day.AddHours(23), TimeSpan.Zero)));
        await Task.Delay(300);
        Assert.True(SeedingNow(service, job.Id));
    }

    [Fact]
    public async Task SeedingFromBeforeTheStopTimeIsStoppedWhenTheClockMovedOnBetweenTheStopAndTheEvaluation()
    {
        // A zone with US-style summer time: on 2027-03-14 the clock goes from 02:00 to 03:00 (UTC-5 to UTC-4).
        var zone = TimeZoneInfo.CreateCustomTimeZone("Review summer time", TimeSpan.FromHours(-5), "Review summer time", "Review standard",
            "Review summer", [TimeZoneInfo.AdjustmentRule.CreateAdjustmentRule(new DateTime(2000, 1, 1), new DateTime(2099, 12, 31),
                TimeSpan.FromHours(1),
                TimeZoneInfo.TransitionTime.CreateFloatingDateRule(new DateTime(1, 1, 1, 2, 0, 0), 3, 2, DayOfWeek.Sunday),
                TimeZoneInfo.TransitionTime.CreateFloatingDateRule(new DateTime(1, 1, 1, 2, 0, 0), 11, 1, DayOfWeek.Sunday))]);
        var time = new ZoneClock(zone) { Now = new DateTimeOffset(2027, 3, 14, 5, 45, 0, TimeSpan.Zero) }; // 00:45 local
        var service = await TorrentServiceAsync(timeProvider: time, settings: saved => saved.TorrentSeedAfterDownload = false);
        var dispatcher = Dispatcher(service);
        var settings = service.GetSettings();
        settings.Queues.Add(new QueueDto { Id = 9, Name = "Early", IsRunning = true, MaxConcurrentDownloads = 1, Order = 9 });
        settings.Schedules.Add(new ScheduleDto
        {
            Id = Guid.NewGuid(), Name = "Early window", QueueId = 9, Enabled = true,
            Kind = "daily", Days = "Mon,Tue,Wed,Thu,Fri,Sat,Sun", StartTime = "00:30", StopTime = "01:30",
        });
        Assert.True((await service.UpdateSettingsAsync(settings)).Ok);
        var job = await AddTorrentAsync(dispatcher, "Early", queueId: 9);
        await UntilTorrentCompletedAsync(service, job.Id);
        Assert.True((await service.QueueActionAsync(new QueueActionRequest { QueueId = 9, Action = "stop" })).Ok);

        // Seeded by hand at 01:00, half an hour before the stop time (01:30, UTC-5).
        time.Now = new DateTimeOffset(2027, 3, 14, 6, 0, 0, TimeSpan.Zero);
        Assert.True((await service.SetTorrentSeedingAsync(new TorrentSeedRequest { JobId = job.Id, On = true })).Ok);
        Assert.True(SeedingNow(service, job.Id));

        // 03:30 by the clock after the change (UTC-4): the stop is due, and the seeding began before it.
        time.Now = new DateTimeOffset(2027, 3, 14, 7, 30, 0, TimeSpan.Zero);
        Assert.Equal(TimeSpan.FromHours(-4), time.GetLocalNow().Offset);
        Assert.Equal("stop", Assert.Single(await service.EvaluateSchedulesAsync(time.GetLocalNow())).Action);
        await UntilAsync(() => service.GetSnapshot().Jobs.FirstOrDefault(j => j.Id == job.Id && !j.Torrent!.Seeding));
    }

    private sealed class ZoneClock(TimeZoneInfo zone) : TimeProvider
    {
        public DateTimeOffset Now { get; set; }
        public override DateTimeOffset GetUtcNow() => Now;
        public override TimeZoneInfo LocalTimeZone => zone;
    }

    // ----- One speed budget for HTTP downloads, torrent downloads and torrent uploads -----

    private async Task<DownloadManagerService> LimitedTorrentServiceAsync(long limit, long uploadLimit = 0)
    {
        var service = await TorrentServiceAsync();
        var settings = service.GetSettings();
        settings.GlobalSpeedLimitBytesPerSecond = limit;
        settings.TorrentUploadLimit = uploadLimit;
        Assert.True((await service.UpdateSettingsAsync(settings)).Ok);
        return service;
    }

    private long HttpBudget => _engine!.SpeedBudget.BytesPerSecond;

    [Fact]
    public async Task MeetingCeilingExpiresWithoutAClientAndPreservesNewerSettings()
    {
        var clock = new StepTime();
        var service = await TorrentServiceAsync(timeProvider: clock);
        var dispatcher = Dispatcher(service);
        async Task<MeetingState> Send(MeetingRequest request) =>
            (await AskAsync(dispatcher, Session(), MessageTypes.Meeting, request)).GetPayload<MeetingState>();
        var initial = await Send(new());
        Assert.False(initial.Enabled);
        Assert.False((await Send(new(true))).Ok);
        var start = await Send(new(true, initial.Revision));
        Assert.True(start.Ok && start.Enabled);
        Assert.Equal(clock.GetUtcNow().AddMinutes(15), start.UntilUtc);
        Assert.Equal(2 * 1024 * 1024, HttpBudget);
        Assert.Null(service.GetSettings().GlobalSpeedLimitBytesPerSecond);
        Assert.False((await Send(new(false, initial.Revision))).Ok);
        var settings = service.GetSettings();
        settings.GlobalSpeedLimitBytesPerSecond = 100_000;
        Assert.True((await service.UpdateSettingsAsync(settings)).Ok);
        Assert.Equal(100_000, HttpBudget);
        settings = service.GetSettings();
        settings.GlobalSpeedLimitBytesPerSecond = 8_000_000;
        Assert.True((await service.UpdateSettingsAsync(settings)).Ok);
        clock.Advance(TimeSpan.FromSeconds(899));
        Assert.Equal(2 * 1024 * 1024, HttpBudget);
        clock.Advance(TimeSpan.FromSeconds(1));
        Assert.Equal(8_000_000, HttpBudget);
        var expired = await Send(new());
        Assert.False(expired.Enabled);
        Assert.Null(expired.UntilUtc);
        Assert.True(expired.Revision > start.Revision);
    }

    [Fact]
    public async Task ResumeAfterMeetingDeadlineReleasesTheBudgetBeforeTimerDelivery()
    {
        var clock = new StepTime();
        var service = await TorrentServiceAsync(timeProvider: clock);
        var dispatcher = Dispatcher(service);
        await AskAsync(dispatcher, Session(), MessageTypes.Meeting, new MeetingRequest(true, 0));
        Assert.Equal(2 * 1024 * 1024, HttpBudget);
        clock.JumpWithoutTimers(TimeSpan.FromMinutes(20));
        service.NotifyClockChanged();
        Assert.Equal(0, HttpBudget);
    }

    [Fact]
    public async Task EndingAMeetingEarlyRestoresUnlimitedAndDoesNotCancelTheNextMeeting()
    {
        var clock = new StepTime();
        var service = await TorrentServiceAsync(timeProvider: clock);
        var dispatcher = Dispatcher(service);
        async Task<MeetingState> Set(bool on, long revision) =>
            (await AskAsync(dispatcher, Session(), MessageTypes.Meeting, new MeetingRequest(on, revision))).GetPayload<MeetingState>();
        var first = await Set(true, 0);
        clock.Advance(TimeSpan.FromMinutes(10));
        var ended = await Set(false, first.Revision);
        Assert.Equal(0, HttpBudget);
        Assert.True((await Set(true, ended.Revision)).Ok);
        Assert.False((await Set(false, first.Revision)).Ok);
        clock.Advance(TimeSpan.FromMinutes(5));
        Assert.Equal(2 * 1024 * 1024, HttpBudget);
        clock.Advance(TimeSpan.FromMinutes(10));
        Assert.Equal(0, HttpBudget);
    }

    [Fact]
    public async Task WithNoTorrentOnTheWorkerHttpDownloadsHaveTheWholeLimit()
    {
        var service = await LimitedTorrentServiceAsync(100_000);
        Assert.Equal(100_000, HttpBudget);
        Assert.Empty(_torrentWorkers);
        Assert.Equal(100_000, service.CurrentSpeedShares!.Value.Http);

        // No limit: nothing is capped, and the torrent upload limit still caps uploads.
        var settings = service.GetSettings();
        settings.GlobalSpeedLimitBytesPerSecond = null;
        settings.TorrentUploadLimit = 5_000;
        Assert.True((await service.UpdateSettingsAsync(settings)).Ok);
        Assert.Equal(0, HttpBudget);
        Assert.Null(service.CurrentSpeedShares);
        var dispatcher = Dispatcher(service);
        await AddTorrentAsync(dispatcher, "Unlimited");
        var worker = await UntilAsync(() => _torrentWorkers.FirstOrDefault(w => w.Torrents.Count == 1 && w.Limits is not null));
        Assert.Equal((0L, 5_000L), worker.Limits);
    }

    [Fact]
    public async Task WhileATorrentRunsTheLimitIsSharedAndGoesBackWhenItLeaves()
    {
        const long limit = 120_000;
        var service = await LimitedTorrentServiceAsync(limit);
        var dispatcher = Dispatcher(service);
        var job = await AddTorrentAsync(dispatcher, "Shared");
        var worker = await UntilAsync(() => _torrentWorkers.FirstOrDefault(w => w.Torrents.Count == 1 && w.Limits is not null));

        // From the start, HTTP and the torrent's download and upload stay within the one limit together.
        await UntilAsync(() => HttpBudget < limit ? "" : null);
        var (download, upload) = worker.Limits!.Value;
        Assert.InRange(HttpBudget + download + upload, 3, limit);
        Assert.True(download > 0 && upload > 0);

        // A torrent that downloads at its share and uploads little: the download gets more, the upload keeps some room.
        var id = job.Id.ToString("N");
        var before = download;
        for (var i = 0; i < 4; i++)
        {
            await Task.Delay(1100); // the split runs on progress, at most once a second
            worker.Rates(id, downRate: worker.Limits!.Value.Download, upRate: 100);
        }

        var shared = await UntilAsync(() => worker.Limits is { } now && now.Download > before ? (object)now : null);
        var limits = ((long Download, long Upload))shared;
        Assert.InRange(HttpBudget + limits.Download + limits.Upload, 3, limit);
        Assert.True(limits.Upload >= limit / SpeedBudgetSplit.FloorDivisor);
        Assert.True(HttpBudget >= limit / SpeedBudgetSplit.FloorDivisor);

        // Once it is done and the worker has closed, HTTP downloads have the whole limit again.
        await UntilTorrentCompletedAsync(service, job.Id);
        Assert.True((await service.SetTorrentSeedingAsync(new TorrentSeedRequest { JobId = job.Id, On = false })).Ok);
        await UntilAsync(() => worker.Exited.IsCompleted ? worker : null);
        await UntilAsync(() => HttpBudget == limit ? "" : null);
        Assert.Equal(limit, service.CurrentSpeedShares!.Value.Http);
    }

    [Fact]
    public async Task TheTorrentUploadLimitOnlyEverLowersTheUploadsShare()
    {
        const long limit = 90_000;
        var (service, _, job) = await CompletedTorrentAsync();
        var settings = service.GetSettings();
        settings.GlobalSpeedLimitBytesPerSecond = limit;
        settings.TorrentUploadLimit = 2_000;
        Assert.True((await service.UpdateSettingsAsync(settings)).Ok);
        await UntilAsync(() => service.GetSnapshot().Jobs.FirstOrDefault(j => j.Id == job.Id && j.Torrent!.Seeding));
        var worker = await UntilAsync(() => _torrentWorkers.FirstOrDefault(w => w.Torrents.Count == 1 && w.Limits is { Upload: 2_000 }));

        // Seeding at its cap: the cap holds, and what it can't use stays with the others.
        var id = job.Id.ToString("N");
        for (var i = 0; i < 3; i++)
        {
            await Task.Delay(1100);
            worker.Rates(id, downRate: 0, upRate: 2_000);
        }

        await Task.Delay(200);
        Assert.Equal(2_000, worker.Limits!.Value.Upload);
        Assert.InRange(HttpBudget + worker.Limits!.Value.Download + worker.Limits!.Value.Upload, limit - 3, limit);
    }

    [Fact]
    public void TheSplitKeepsTheLimitAndFollowsWhatEachKindUses()
    {
        const long limit = 100_000;
        var first = SpeedBudgetSplit.Initial(limit, uploadCap: 0);
        Assert.InRange(first.Total, limit - 3, limit);
        Assert.InRange(first.Http, 33_000, 34_000);

        // HTTP uses all of its share, the torrent download half, the upload almost nothing.
        var next = SpeedBudgetSplit.Split(limit, 0, first,
            new SpeedDemand(true, first.Http), new SpeedDemand(true, first.TorrentDownload / 2), new SpeedDemand(true, 100));
        Assert.InRange(next.Total, limit - 3, limit);
        Assert.True(next.Http > first.Http);
        Assert.True(next.TorrentDownload >= first.TorrentDownload / 2 * SpeedBudgetSplit.Headroom - 1);
        Assert.True(next.TorrentUpload >= limit / SpeedBudgetSplit.FloorDivisor);

        // Two kinds that both want more share evenly; an idle one keeps its small share.
        var even = SpeedBudgetSplit.Split(limit, 0, next,
            new SpeedDemand(true, next.Http), new SpeedDemand(true, next.TorrentDownload), new SpeedDemand(false, 0));
        Assert.Equal(even.Http, even.TorrentDownload, tolerance: 2);
        Assert.Equal(limit / SpeedBudgetSplit.FloorDivisor, even.TorrentUpload);

        // An upload cap below its share holds, and the rest goes to the others.
        var capped = SpeedBudgetSplit.Split(limit, 1_000, first,
            new SpeedDemand(true, 0), new SpeedDemand(false, 0), new SpeedDemand(true, 1_000));
        Assert.Equal(1_000, capped.TorrentUpload);
        Assert.InRange(capped.Total, limit - 3, limit);

        // A share never reaches 0 (no cap), even with a tiny limit.
        var tiny = SpeedBudgetSplit.Initial(3, 0);
        Assert.True(tiny.Http > 0 && tiny.TorrentDownload > 0 && tiny.TorrentUpload > 0);

        Assert.False(SpeedBudgetSplit.Differs(first, first with { Http = first.Http + 10 }));
        Assert.True(SpeedBudgetSplit.Differs(first, first with { Http = first.Http * 2 }));
    }

    [Fact]
    public void SiteTransfersTakeAShareOnlyWhileOneRuns()
    {
        const long limit = 100_000;
        // Worker off: HTTP and sites split the limit; the torrent shares stay the even split for when the worker starts.
        var two = SpeedBudgetSplit.Initial(limit, 0, torrents: false, sites: true);
        Assert.Equal(two.Http, two.Sites, tolerance: 1);
        Assert.InRange(two.Http + two.Sites, limit - 2, limit);
        Assert.Equal(SpeedBudgetSplit.Initial(limit, 0).TorrentDownload, two.TorrentDownload);

        // All four: each starts with a quarter.
        var four = SpeedBudgetSplit.Initial(limit, 0, torrents: true, sites: true);
        Assert.InRange(four.Total, limit - 4, limit);
        Assert.InRange(four.Sites, 24_000, 25_000);

        // Sites use all of theirs, HTTP is idle: sites get most of the limit, HTTP keeps its floor.
        var busy = SpeedBudgetSplit.Split(limit, 0, two, new SpeedDemand(false, 0), default, default,
            new SpeedDemand(true, two.Sites), torrents: false);
        Assert.Equal(limit / SpeedBudgetSplit.FloorDivisor, busy.Http);
        Assert.InRange(busy.Sites, limit - limit / SpeedBudgetSplit.FloorDivisor - 2, limit);

        // Without sites, nothing changes from the three-way split.
        Assert.Equal(0, SpeedBudgetSplit.Initial(limit, 0).Sites);
        Assert.True(SpeedBudgetSplit.Differs(four, four with { Sites = four.Sites * 2 }));
    }

    [Fact]
    public async Task SiteTransfersShareTheLimitWithHttpWhileOneRuns()
    {
        var service = await LimitedTorrentServiceAsync(100_000);
        var demand = new SpeedDemand(false, 0);
        long? sites = -1;
        service.AttachSiteTransfers(() => demand, limit => sites = limit);
        // None runs: sites keep only the floor, HTTP has the whole limit.
        Assert.Equal(100_000 / SpeedBudgetSplit.FloorDivisor, sites);
        Assert.Equal(100_000, HttpBudget);

        // One starts: HTTP and sites split the limit.
        demand = new SpeedDemand(true, 0);
        service.OnSiteTransfersActivityChanged();
        Assert.InRange(sites!.Value, 49_000, 50_000);
        Assert.InRange(HttpBudget + sites.Value, 99_998, 100_000);

        // It ends: HTTP has the whole limit again.
        demand = new SpeedDemand(false, 0);
        service.OnSiteTransfersActivityChanged();
        Assert.Equal(100_000, HttpBudget);
        Assert.Equal(100_000 / SpeedBudgetSplit.FloorDivisor, sites);

        // No limit: nothing is capped.
        var settings = service.GetSettings();
        settings.GlobalSpeedLimitBytesPerSecond = null;
        Assert.True((await service.UpdateSettingsAsync(settings)).Ok);
        Assert.Null(sites);
    }
}
