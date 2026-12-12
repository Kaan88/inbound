using DownloadManager.Contracts;
using DownloadManager.Core;

namespace DownloadManager.Runtime;

/// <summary>
/// T2 repair of a finished torrent whose files were damaged after it finished. Seeding checks such a torrent without
/// writing into its files, so it stopped with a note and nothing could fix it (walk 2026-11-12). <c>torrent.recheck</c> on
/// a completed torrent that is not on the worker now repairs it: the worker checks every piece and downloads the damaged
/// or missing ones again. The job stays completed throughout (no completion actions run twice) and takes no download
/// slot; it seeds again afterwards when it was seeding, or when seeding had stopped over the damage.
/// </summary>
public sealed partial class DownloadManagerService
{
    /// <summary>Repairs that seed when they are done (under <c>_sync</c>).</summary>
    private readonly HashSet<Guid> _seedAfterRepair = [];

    /// <summary>Repairs a stop was asked for while they were still starting (under <c>_sync</c>).</summary>
    private readonly HashSet<Guid> _repairStopAsked = [];

    public const string TorrentRepairingText = "The torrent is being repaired.";

    /// <summary>Starts the repair of a completed torrent; the job's files are on disk (checked by the caller).</summary>
    private async Task<TorrentActionResult> RepairTorrentAsync(JobRuntime runtime, CancellationToken cancellationToken)
    {
        var jobId = runtime.Job.Id;
        var engine = _torrentEngine!;
        bool wasSeeding;
        lock (_sync)
        {
            if (runtime.Job.Torrent is not { } info || runtime.Job.State != DownloadState.Completed || !info.Finalized)
                return new TorrentActionResult { Error = "Only a finished torrent can be repaired." };
            if (!TorrentsOn) return new TorrentActionResult { Error = TorrentsOffText };
            if (runtime.Job.FileRemovedAfterExtraction) return new TorrentActionResult { Error = RemovedAfterExtractionRefusal };
            if (info.Repairing) return new TorrentActionResult { Error = TorrentRepairingText };
            if (TorrentNetworkHoldsLocked())
                return new TorrentActionResult { Error = "Torrents download only on Wi-Fi, so the repair waits for Wi-Fi. Try again then." };
            wasSeeding = info.Seeding || _seedPending.Contains(jobId);
        }

        // A seed held back by the phone's rules is not on the worker; it leaves the seeding state first all the same.
        if (wasSeeding) await StopTorrentSeedingAsync(runtime).ConfigureAwait(false);

        lock (_sync)
        {
            var info = runtime.Job.Torrent!;
            if (info.Repairing) return new TorrentActionResult { Error = TorrentRepairingText };
            if (runtime.CancelledForRemoval || !_jobs.ContainsKey(jobId)) return new TorrentActionResult { Error = TorrentNotListedText };
            info.Repairing = true;
            _repairStopAsked.Remove(jobId);
            info.RepairChecked = false;
            info.RepairDone = 0;
            info.RepairWanted = info.WantedBytes;
            info.RepairRate = 0;
            // Seeding goes on afterwards when it ran before, or when it stopped over the damage being repaired now.
            if (wasSeeding || info.SeedingStoppedNote is { Length: > 0 } && TorrentSeedGoals.Seeds(info, _settings.TorrentSeedAfterDownload))
                _seedAfterRepair.Add(jobId);
            runtime.Job.Touch();
        }

        Raise(runtime, "updated");
        string? error;
        try
        {
            error = await engine.StartRepairAsync(runtime.Job, cancellationToken).ConfigureAwait(false);
        }
        catch (Exception ex)
        {
            // An engine that throws, even a cancellation, must not leave the row marked as repairing.
            error = ex is OperationCanceledException ? "The repair was cancelled." : ex.Message;
        }

        if (error is null)
        {
            // Removed, turned off or stopped while the repair was starting: the stop found nothing to stop then.
            bool stale;
            lock (_sync)
                stale = _repairStopAsked.Remove(jobId) | runtime.CancelledForRemoval || !_jobs.ContainsKey(jobId) || !TorrentsOn;
            if (!stale) return new TorrentActionResult { Ok = true };
            await engine.StopRepairAsync(jobId).ConfigureAwait(false);
            return new TorrentActionResult { Error = "The repair was stopped." };
        }

        _log?.Invoke($"Torrent job {jobId}: the repair did not start: {error}");
        bool seedAgain;
        lock (_sync)
        {
            var info = runtime.Job.Torrent!;
            info.Repairing = false;
            info.RepairChecked = false;
            _seedAfterRepair.Remove(jobId);
            // A stop asked while the repair was starting (Stop Seeding, Stop All) also means: don't seed again.
            var stopAsked = _repairStopAsked.Remove(jobId);
            seedAgain = wasSeeding && !stopAsked && TorrentsOn && _jobs.ContainsKey(jobId) && !runtime.CancelledForRemoval &&
                        _seedPending.Add(jobId);
            runtime.Job.Touch();
        }

        Raise(runtime, "updated");
        if (seedAgain) _ = BeginSeedingAsync(runtime, CancellationToken.None);
        return new TorrentActionResult { Error = error };
    }

    /// <summary>Stops the job's repair, when it runs (removal, Stop All, a stop of its seeding, turning torrents off).</summary>
    private async Task StopTorrentRepairAsync(JobRuntime runtime)
    {
        bool repairing;
        lock (_sync)
        {
            repairing = runtime.Job.Torrent is { Repairing: true };
            // Stopped by the user: it does not seed afterwards either.
            _seedAfterRepair.Remove(runtime.Job.Id);
            // A repair still starting is not in the engine yet; its start sees this and stops it.
            if (repairing) _repairStopAsked.Add(runtime.Job.Id);
        }

        if (_torrentEngine is not { } engine || !repairing && !engine.IsRepairing(runtime.Job.Id)) return;
        try
        {
            await engine.StopRepairAsync(runtime.Job.Id).ConfigureAwait(false);
        }
        catch (Exception ex)
        {
            _log?.Invoke($"Torrent job {runtime.Job.Id}: stopping its repair failed: {ex.Message}");
        }
    }

    void ITorrentJobSink.RepairProgress(Guid jobId, TorrentRepairProgress progress)
    {
        JobRuntime? runtime;
        bool checkedNow;
        lock (_sync)
        {
            if (!_jobs.TryGetValue(jobId, out runtime) || runtime.Job.Torrent is not { Repairing: true } info) return;
            checkedNow = progress.FilesChecked && !info.RepairChecked;
            info.RepairChecked |= progress.FilesChecked;
            info.RepairDone = progress.Done;
            if (progress.Wanted > 0) info.RepairWanted = progress.Wanted;
            info.RepairRate = progress.DownloadRate;
        }

        Raise(runtime, checkedNow ? "updated" : "progress");
        // A repair downloads within the global limit's torrent share, which follows its rate.
        SplitSpeedBudgetSoon();
    }

    async Task ITorrentJobSink.RepairEndedAsync(Guid jobId, TorrentRepairEnd end, string message)
    {
        if (_shuttingDown) return;
        JobRuntime? runtime;
        bool seed;
        lock (_sync)
        {
            if (!_jobs.TryGetValue(jobId, out runtime) || runtime.Job.Torrent is not { } info) return;
            var seedAfter = _seedAfterRepair.Remove(jobId);
            _repairStopAsked.Remove(jobId);
            info.Repairing = false;
            info.RepairChecked = false;
            info.RepairRate = 0;
            info.WorkerState = null;
            switch (end)
            {
                case TorrentRepairEnd.Repaired:
                    info.SeedingStoppedNote = null;
                    break;
                case TorrentRepairEnd.Failed:
                    info.SeedingStoppedNote = message.StartsWith("Repair stopped", StringComparison.Ordinal) ? message : "Repair stopped: " + message;
                    break;
            }

            runtime.Job.Touch();
            seed = end == TorrentRepairEnd.Repaired && seedAfter && runtime.Job.State == DownloadState.Completed &&
                   !runtime.CancelledForRemoval && info.SeedGoal != TorrentSeedGoals.Never && TorrentsAvailable && _settings.TorrentsEnabled &&
                   _seedPending.Add(jobId);
        }

        _log?.Invoke($"Torrent job {jobId}: repair ended ({end}): {message}");
        await PersistAsync(runtime, CancellationToken.None).ConfigureAwait(false);
        Raise(runtime, "updated");
        if (seed) _ = BeginSeedingAsync(runtime, CancellationToken.None);
    }
}
