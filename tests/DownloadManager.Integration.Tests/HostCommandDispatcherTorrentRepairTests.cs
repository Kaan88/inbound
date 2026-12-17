using System.Text.Json.Nodes;
using DownloadManager.Contracts;
using DownloadManager.Core;
using DownloadManager.Persistence;
using DownloadManager.Runtime;
using DownloadManager.Runtime.Ipc;
using DownloadManager.Torrents;

namespace DownloadManager.Integration.Tests;

/// <summary>T2: Force Recheck on a finished torrent that doesn't seed repairs it (checked in full, damaged pieces
/// downloaded again), through the dispatcher on the in-memory torrent engine.</summary>
public sealed partial class HostCommandDispatcherTests
{
    /// <summary>Puts the finished file of the job's one file on disk (the in-memory worker writes nothing).</summary>
    private async Task FinishedOnDiskAsync(HostCommandDispatcher dispatcher, JobDto job)
    {
        var files = (await AskAsync(dispatcher, Session(), TorrentMessageTypes.Files, new TorrentFilesRequest { JobId = job.Id })).GetPayload<TorrentFilesResult>();
        var path = Path.Combine(job.DestinationDirectory, Assert.Single(files.Files).Path);
        Directory.CreateDirectory(Path.GetDirectoryName(path)!);
        await File.WriteAllBytesAsync(path, new byte[16]);
    }

    private async Task<JsonObject> RepairAddAsync(Guid jobId)
    {
        var id = jobId.ToString("N");
        return await UntilAsync(() =>
        {
            lock (_torrentWorkers)
                return _torrentWorkers.SelectMany(w => w.Adds).FirstOrDefault(a => a["id"]?.GetValue<string>() == id && a["repair"]?.GetValue<bool>() == true);
        });
    }

    [Fact]
    public async Task ADamagedFinishedTorrentIsRepairedAndSeedsAgain()
    {
        // ROADMAP T2: Start Seeding failed again over damaged pieces, and Resume and Force Recheck were refused.
        var (service, dispatcher, job) = await CompletedTorrentAsync();
        await UntilAsync(() => service.GetSnapshot().Jobs.FirstOrDefault(j => j.Id == job.Id && j.Torrent!.Seeding));
        var seeder = await UntilAsync(() => _torrentWorkers.FirstOrDefault(w => w.Torrents.Count == 1));
        seeder.Inject(new JsonObject
        {
            ["event"] = "error", ["kind"] = "torrent", ["id"] = job.Id.ToString("N"), ["message"] = "the file check found damaged or missing pieces",
        });
        await UntilAsync(() => service.GetSnapshot().Jobs.FirstOrDefault(j => j.Id == job.Id && j.Torrent is { Seeding: false } && j.StatusNote is not null));

        // Nothing on disk: nothing to repair from.
        var nothing = (await AskAsync(dispatcher, Session(), TorrentMessageTypes.Recheck, new TorrentJobRequest { JobId = job.Id })).GetPayload<TorrentActionResult>();
        Assert.False(nothing.Ok);
        Assert.Contains("Nothing of this torrent is on disk", nothing.Error);

        await FinishedOnDiskAsync(dispatcher, job);
        var repair = (await AskAsync(dispatcher, Session(), TorrentMessageTypes.Recheck, new TorrentJobRequest { JobId = job.Id })).GetPayload<TorrentActionResult>();
        Assert.True(repair.Ok, repair.Error);
        var add = await RepairAddAsync(job.Id);
        Assert.True(add["finalized"]?.GetValue<bool>());
        Assert.Null(add["seed"]);

        // The check found a quarter of it damaged: the row says the damaged pieces download again, and stays Completed.
        var repairing = await UntilAsync(() => service.GetSnapshot().Jobs.FirstOrDefault(j => j.Id == job.Id
            && j.Torrent!.Repairing && j.StatusNote == "Repairing: downloading damaged pieces (75%)"));
        Assert.Equal("completed", repairing.State);
        Assert.False(repairing.Torrent!.Seeding);

        // A second recheck (a second repair) is refused while it runs; Announce reaches the worker.
        var again = (await AskAsync(dispatcher, Session(), TorrentMessageTypes.Recheck, new TorrentJobRequest { JobId = job.Id })).GetPayload<TorrentActionResult>();
        Assert.False(again.Ok);
        Assert.Equal(DownloadManagerService.TorrentRepairingText, again.Error);
        var announced = (await AskAsync(dispatcher, Session(), TorrentMessageTypes.Announce, new TorrentJobRequest { JobId = job.Id })).GetPayload<TorrentActionResult>();
        Assert.True(announced.Ok, announced.Error);

        var worker = await UntilAsync(() => _torrentWorkers.FirstOrDefault(w => w.Torrents.Contains(job.Id.ToString("N")) && w.Adds.Any(a => a["repair"] is not null)));
        // The service sets Seeding before the worker receives the next add.
        // Only count commands for this job, across worker restarts.
        var id = job.Id.ToString("N");
        JsonObject[] JobAdds()
        {
            lock (_torrentWorkers)
                return _torrentWorkers.SelectMany(w => w.Adds).Where(a => a["id"]?.GetValue<string>() == id).ToArray();
        }
        var before = JobAdds().Length;
        worker.Advance();

        // Repaired: the note is gone (also on disk) and it seeds again, as it did before the damage.
        var repaired = await UntilAsync(() => service.GetSnapshot().Jobs.FirstOrDefault(j => j.Id == job.Id
            && j.Torrent is { Repairing: false, Seeding: true }));
        Assert.Equal("completed", repaired.State);
        Assert.Null(repaired.StatusNote);
        var saved = await UntilAsync(() => new JsonJobStore(_paths).LoadAllAsync().GetAwaiter().GetResult().FirstOrDefault(j => j.Id == job.Id
            && j.Torrent is { SeedingStoppedNote: null }));
        Assert.Equal(DownloadState.Completed, saved.State);
        var seedAdd = await UntilAsync(() => JobAdds().ElementAtOrDefault(before));
        Assert.True(seedAdd["seed"]?.GetValue<bool>());
        Assert.Null(seedAdd["repair"]);
    }

    [Fact]
    public async Task AFinishedTorrentThatNeverSeededIsRepairedAndStaysOff()
    {
        var (service, dispatcher, job) = await CompletedTorrentAsync(seedAfterDownload: false);
        await FinishedOnDiskAsync(dispatcher, job);
        var repair = (await AskAsync(dispatcher, Session(), TorrentMessageTypes.Recheck, new TorrentJobRequest { JobId = job.Id })).GetPayload<TorrentActionResult>();
        Assert.True(repair.Ok, repair.Error);
        await RepairAddAsync(job.Id);
        var worker = await UntilAsync(() => _torrentWorkers.FirstOrDefault(w => w.Torrents.Contains(job.Id.ToString("N"))));
        await UntilAsync(() => service.GetSnapshot().Jobs.FirstOrDefault(j => j.Id == job.Id && j.StatusNote is not null && j.StatusNote.StartsWith("Repairing", StringComparison.Ordinal)));
        worker.Advance();

        var repaired = await UntilAsync(() => service.GetSnapshot().Jobs.FirstOrDefault(j => j.Id == job.Id && !j.Torrent!.Repairing));
        Assert.Equal("completed", repaired.State);
        Assert.False(repaired.Torrent!.Seeding);
        Assert.Null(repaired.StatusNote);
        await UntilAsync(() => _torrentWorkers.All(w => w.Torrents.Count == 0) ? "" : null);
    }

    [Fact]
    public async Task AnErrorDuringARepairIsSaidOnTheRowAndARepairCanStartAgain()
    {
        var (service, dispatcher, job) = await CompletedTorrentAsync(seedAfterDownload: false);
        await FinishedOnDiskAsync(dispatcher, job);
        Assert.True((await AskAsync(dispatcher, Session(), TorrentMessageTypes.Recheck, new TorrentJobRequest { JobId = job.Id })).GetPayload<TorrentActionResult>().Ok);
        await RepairAddAsync(job.Id);
        var worker = await UntilAsync(() => _torrentWorkers.FirstOrDefault(w => w.Torrents.Contains(job.Id.ToString("N"))));
        await UntilAsync(() => service.GetSnapshot().Jobs.FirstOrDefault(j => j.Id == job.Id && j.Torrent!.Repairing));
        worker.Inject(new JsonObject
        {
            ["event"] = "error", ["kind"] = "file", ["id"] = job.Id.ToString("N"), ["message"] = "disk full",
        });

        var failed = await UntilAsync(() => service.GetSnapshot().Jobs.FirstOrDefault(j => j.Id == job.Id && !j.Torrent!.Repairing));
        Assert.Equal("completed", failed.State);
        Assert.Equal("Repair stopped: disk full", failed.StatusNote);
        await UntilAsync(() => _torrentWorkers.All(w => w.Torrents.Count == 0) ? "" : null);

        var again = (await AskAsync(dispatcher, Session(), TorrentMessageTypes.Recheck, new TorrentJobRequest { JobId = job.Id })).GetPayload<TorrentActionResult>();
        Assert.True(again.Ok, again.Error);
        Assert.True(service.GetSnapshot().Jobs.Single(j => j.Id == job.Id).Torrent!.Repairing);
    }

    [Fact]
    public async Task RemovingARepairingTorrentStopsTheRepair()
    {
        var (service, dispatcher, job) = await CompletedTorrentAsync(seedAfterDownload: false);
        await FinishedOnDiskAsync(dispatcher, job);
        Assert.True((await AskAsync(dispatcher, Session(), TorrentMessageTypes.Recheck, new TorrentJobRequest { JobId = job.Id })).GetPayload<TorrentActionResult>().Ok);
        await RepairAddAsync(job.Id);
        await UntilAsync(() => service.GetSnapshot().Jobs.FirstOrDefault(j => j.Id == job.Id && j.Torrent!.Repairing));

        Assert.True((await service.RemoveAsync(job.Id, deleteFile: false)).Ok);
        await UntilAsync(() => service.GetSnapshot().Jobs.All(j => j.Id != job.Id) ? "" : null);
        await UntilAsync(() => _torrentWorkers.All(w => w.Torrents.Count == 0) ? "" : null);
    }

    [Fact]
    public async Task StopSeedingStopsARepair()
    {
        var (service, dispatcher, job) = await CompletedTorrentAsync(seedAfterDownload: false);
        await FinishedOnDiskAsync(dispatcher, job);
        Assert.True((await AskAsync(dispatcher, Session(), TorrentMessageTypes.Recheck, new TorrentJobRequest { JobId = job.Id })).GetPayload<TorrentActionResult>().Ok);
        await RepairAddAsync(job.Id);
        await UntilAsync(() => service.GetSnapshot().Jobs.FirstOrDefault(j => j.Id == job.Id && j.Torrent!.Repairing));

        var off = (await AskAsync(dispatcher, Session(), TorrentMessageTypes.Seed, new TorrentSeedRequest { JobId = job.Id, On = false })).GetPayload<TorrentActionResult>();
        Assert.True(off.Ok, off.Error);
        var stopped = await UntilAsync(() => service.GetSnapshot().Jobs.FirstOrDefault(j => j.Id == job.Id && !j.Torrent!.Repairing));
        Assert.Equal("completed", stopped.State);
        Assert.False(stopped.Torrent!.Seeding);
        await UntilAsync(() => _torrentWorkers.All(w => w.Torrents.Count == 0) ? "" : null);
    }

    [Fact]
    public async Task AnOlderWorkerThatCannotRepairIsSaidAndNothingChanges()
    {
        var (service, dispatcher, job) = await CompletedTorrentAsync(seedAfterDownload: false, ignoresAddRepair: true);
        await FinishedOnDiskAsync(dispatcher, job);
        var refused = (await AskAsync(dispatcher, Session(), TorrentMessageTypes.Recheck, new TorrentJobRequest { JobId = job.Id })).GetPayload<TorrentActionResult>();
        Assert.False(refused.Ok);
        Assert.Contains("too old to repair", refused.Error);
        var after = service.GetSnapshot().Jobs.Single(j => j.Id == job.Id);
        Assert.Equal("completed", after.State);
        Assert.False(after.Torrent!.Repairing);
        Assert.False(after.Torrent.Seeding);
        await UntilAsync(() => _torrentWorkers.All(w => w.Torrents.Count == 0) ? "" : null);
    }
}
