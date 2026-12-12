using System.Collections.Concurrent;
using System.Text.Json.Nodes;
using DownloadManager.Core;

namespace DownloadManager.Torrents;

/// <summary>
/// T2 repair of a finished torrent whose files were damaged since. Seeding checks a finished torrent in upload mode and
/// never writes into its files, so a damaged one stops with an error and stays that way. A repair adds it with
/// <c>finalized</c> and <c>repair</c>: the worker checks every piece, then downloads the damaged or missing ones into the
/// finished files, and the torrent leaves the worker when it reports <c>completed</c>. The job stays completed throughout;
/// the service seeds it again afterwards when it should.
/// </summary>
public sealed partial class TorrentDownloadEngine
{
    private readonly ConcurrentDictionary<Guid, RepairRun> _repairing = new();

    private sealed class RepairRun(Guid jobId, string hashKey, HashRun claim)
    {
        public Guid JobId { get; } = jobId;
        public string HashKey { get; } = hashKey;
        public HashRun Claim { get; } = claim;
        public TorrentSession? Session { get; set; }
        public CancellationTokenSource Stop { get; } = new();
        public TaskCompletionSource Done { get; } = new(TaskCreationOptions.RunContinuationsAsynchronously);
    }

    public bool IsRepairing(Guid jobId) => _repairing.ContainsKey(jobId);

    public async Task<string?> StartRepairAsync(DownloadJob job, CancellationToken cancellationToken)
    {
        if (_disposing) return "The torrent engine is closing.";
        if (job.Torrent is not { } info) return "The job is not a torrent.";
        if (!info.Finalized || !info.HasMetadata) return "Only a finished torrent can be repaired.";
        var jobId = job.Id;
        if (_repairing.ContainsKey(jobId)) return null;
        if (_running.ContainsKey(jobId)) return "The torrent is still downloading.";
        if (_seeding.ContainsKey(jobId)) return "Stop seeding the torrent first.";
        var hashKey = info.InfoHash.ToLowerInvariant();
        if (hashKey.Length > 0 && _seeding.Values.Any(run => run.HashKey == hashKey))
            return "This torrent is seeding from another download. Stop that first.";

        // The same claim a download run takes, so no other run of this torrent joins the worker while it repairs.
        var claim = new HashRun(jobId);
        if (hashKey.Length > 0 && !_hashRuns.TryAdd(hashKey, claim)) return "Another download of this torrent is running.";
        var run = new RepairRun(jobId, hashKey, claim);
        if (!_repairing.TryAdd(jobId, run))
        {
            ReleaseClaim(run);
            return null;
        }

        var destination = job.DestinationDirectory;
        var partSuffix = string.IsNullOrEmpty(info.PartSuffix) ? TorrentJobInfo.PartSuffixFor(jobId) : info.PartSuffix;
        var rootName = info.RootName;
        var magnet = info.Magnet ?? job.Url;

        async Task<JsonObject> AddArgumentsAsync(CancellationToken token)
        {
            var arguments = new JsonObject
            {
                ["savePath"] = destination,
                ["partSuffix"] = partSuffix,
                ["finalized"] = true,
                ["repair"] = true,
            };
            if (!string.IsNullOrEmpty(rootName)) arguments["rootName"] = rootName;
            var resume = await _store.LoadResumeAsync(jobId, token).ConfigureAwait(false);
            var metadata = resume is null ? await _store.LoadMetadataAsync(jobId, token).ConfigureAwait(false) : null;
            if (resume is not null) arguments["resume"] = Convert.ToBase64String(resume);
            else if (metadata is not null) arguments["torrent"] = Convert.ToBase64String(metadata);
            else arguments["magnet"] = magnet;
            if (await _store.LoadFilesAsync(jobId, token).ConfigureAwait(false) is { Count: > 0 } files)
                arguments["filePriorities"] = new JsonArray(TorrentLayout.PrioritiesOf(files).Select(p => (JsonNode)p).ToArray());
            AddOptions(arguments, info);
            return arguments;
        }

        string? refusal = null;
        TorrentSession? session = null;
        // A stop asked for while the torrent is still being added ends the add too.
        using var attachStop = CancellationTokenSource.CreateLinkedTokenSource(cancellationToken, run.Stop.Token);
        for (var attempt = 1; session is null && refusal is null; attempt++)
        {
            try
            {
                session = await _supervisor.AttachAsync(jobId.ToString("N"), AddArgumentsAsync, attachStop.Token).ConfigureAwait(false);
            }
            catch (TorrentCommandException e) when (e.Reason.StartsWith("could not add", StringComparison.Ordinal) && attempt < SeedAddAttempts)
            {
                // The seeding run's torrent may still be leaving libtorrent.
                try { await Task.Delay(TimeSpan.FromMilliseconds(300 * attempt), attachStop.Token).ConfigureAwait(false); }
                catch (OperationCanceledException) { refusal = "The repair was cancelled."; }
            }
            catch (TorrentCommandException e)
            {
                refusal = $"The torrent engine did not take this torrent: {e.Reason}";
            }
            catch (OperationCanceledException)
            {
                refusal = "The repair was cancelled.";
            }
            catch (Exception e) when (e is TorrentEngineExitedException or InvalidOperationException or System.ComponentModel.Win32Exception or IOException)
            {
                refusal = $"The torrent engine could not start: {e.Message}";
            }
            catch (Exception e)
            {
                // Anything else (a resume file that can't be read, say) must not leave the run and its claim behind.
                refusal = $"The repair could not start: {e.Message}";
                _log?.Invoke($"Torrent {jobId:N}: starting the repair failed: {e.GetType().Name}: {e.Message}");
            }
        }

        if (session is not null && (!session.RepairQueued || run.Stop.IsCancellationRequested))
        {
            // An older worker took the add as a plain finished torrent (upload mode, nothing written): no repair.
            refusal = run.Stop.IsCancellationRequested ? "The repair was stopped." : "The torrent program is too old to repair a torrent. Update the app.";
            try
            {
                await PauseAndRemoveAsync(session, jobId).ConfigureAwait(false);
                await session.DisposeAsync().ConfigureAwait(false);
            }
            catch (Exception e) { _log?.Invoke($"Torrent {jobId:N}: taking the torrent off the worker failed: {e.Message}"); }
            session = null;
        }

        if (session is null)
        {
            _repairing.TryRemove(new KeyValuePair<Guid, RepairRun>(jobId, run));
            ReleaseClaim(run);
            run.Done.TrySetResult();
            return refusal ?? "The torrent engine did not take this torrent.";
        }

        run.Session = session;
        _ = Task.Run(() => RepairLoopAsync(run, session, info.WantedBytes));
        return null;
    }

    public async Task StopRepairAsync(Guid jobId)
    {
        if (!_repairing.TryGetValue(jobId, out var run)) return;
        run.Stop.Cancel();
        try
        {
            await run.Done.Task.WaitAsync(SeedStopWait).ConfigureAwait(false);
        }
        catch (TimeoutException)
        {
            _log?.Invoke($"Torrent {jobId:N}: the repair is still stopping.");
        }
    }

    private async Task StopAllRepairsQuietlyAsync()
    {
        var runs = _repairing.Values.ToList();
        foreach (var run in runs) run.Stop.Cancel();
        await Task.WhenAll(runs.Select(run => StopRepairAsync(run.JobId))).ConfigureAwait(false);
    }

    private void ReleaseClaim(RepairRun run)
    {
        if (run.HashKey.Length > 0) _hashRuns.TryRemove(new KeyValuePair<string, HashRun>(run.HashKey, run.Claim));
        run.Claim.Ended.TrySetResult();
    }

    private async Task RepairLoopAsync(RepairRun run, TorrentSession session, long wanted)
    {
        var jobId = run.JobId;
        var end = TorrentRepairEnd.Failed;
        var message = "The torrent engine stopped.";
        var leave = true;
        var filesChecked = false;
        long done = 0;
        try
        {
            try
            {
                var stop = false;
                while (!stop)
                {
                    try
                    {
                        if (!await session.Events.WaitToReadAsync(run.Stop.Token).ConfigureAwait(false))
                        {
                            leave = false;
                            break;
                        }
                    }
                    catch (OperationCanceledException)
                    {
                        end = TorrentRepairEnd.Stopped;
                        message = "The repair was stopped.";
                        break;
                    }

                    while (!stop && session.Events.TryRead(out var m))
                    {
                        switch (m["event"]?.GetValue<string>())
                        {
                            case "progress":
                                NoteState(jobId, m);
                                done = m["done"]?.GetValue<long>() ?? done;
                                wanted = m["wanted"]?.GetValue<long>() is > 0 and var w ? w : wanted;
                                _sink?.RepairProgress(jobId, new TorrentRepairProgress(filesChecked, done, wanted, m["downRate"]?.GetValue<double>() ?? 0));
                                break;
                            case "repairChecked":
                                filesChecked = true;
                                done = m["done"]?.GetValue<long>() ?? done;
                                wanted = m["wanted"]?.GetValue<long>() is > 0 and var all ? all : wanted;
                                _log?.Invoke($"Torrent {jobId:N}: the repair's check found {wanted - done} bytes to download again.");
                                _sink?.RepairProgress(jobId, new TorrentRepairProgress(true, done, wanted, 0));
                                break;
                            case "completed":
                                end = TorrentRepairEnd.Repaired;
                                message = "The torrent was repaired.";
                                stop = true;
                                break;
                            case "resumeBlob":
                                await SaveBlobAsync(jobId, m).ConfigureAwait(false);
                                break;
                            case "error" when m["kind"]?.GetValue<string>() is "torrent" or "file":
                                message = "Repair stopped: " + (m["message"]?.GetValue<string>() ?? "unknown error");
                                stop = true;
                                break;
                            case TorrentWorkerSupervisor.WorkerLostEvent:
                                message = m["message"]?.GetValue<string>() ?? message;
                                leave = false;
                                stop = true;
                                break;
                        }
                    }
                }
            }
            catch (Exception e) when (e is TorrentEngineExitedException or InvalidOperationException)
            {
                message = e.Message;
            }
            catch (Exception e)
            {
                message = "Repair stopped after a fault: " + e.Message;
                _log?.Invoke($"Torrent {jobId:N}: the repair loop failed: {e.GetType().Name}: {e.Message}");
            }

            try
            {
                // The worker paused it already when it completed; pausing again asks for the resume data that says so.
                if (leave) await PauseAndRemoveAsync(session, jobId).ConfigureAwait(false);
            }
            catch (Exception e)
            {
                _log?.Invoke($"Torrent {jobId:N}: taking the repaired torrent off the worker failed: {e.Message}");
            }

            await session.DisposeAsync().ConfigureAwait(false);
        }
        catch (Exception e)
        {
            _log?.Invoke($"Torrent {jobId:N}: closing the repair run failed: {e.Message}");
        }
        finally
        {
            _repairing.TryRemove(new KeyValuePair<Guid, RepairRun>(jobId, run));
            _states.TryRemove(jobId, out _);
            ReleaseClaim(run);
            if (!_disposing && _sink is { } sink)
            {
                try { await sink.RepairEndedAsync(jobId, end, message).ConfigureAwait(false); }
                catch (Exception e) { _log?.Invoke($"Torrent {jobId:N}: recording the end of the repair failed: {e.Message}"); }
            }

            run.Done.TrySetResult();
        }
    }
}
