using DownloadManager.Contracts;
using DownloadManager.Core;

namespace DownloadManager.Runtime;

/// <summary>
/// Issue #68: a completed download's file dragged out of the app (the Host's drag tile) may be moved by the drop target.
/// These keep the job right afterwards: it follows the file to its new place, or, when the new place can't be found,
/// it gets the existing "File not found in its folder" note (<see cref="DownloadJob.FileMissing"/>).
/// </summary>
public sealed partial class DownloadManagerService
{
    /// <summary>
    /// Points a completed download at <paramref name="newFullPath"/>, where its file now is (moved by something other
    /// than the app). Nothing on disk is touched. Refused for a download that isn't completed, a torrent, a path that
    /// isn't an existing file, and a folder. The record is saved atomically and an "updated" change is announced.
    /// </summary>
    public async Task<JobActionResponse> TryRelocateCompletedJobAsync(Guid jobId, string newFullPath, CancellationToken cancellationToken = default)
    {
        string path;
        try { path = Path.GetFullPath(newFullPath.Trim()); }
        catch (Exception ex) when (ex is ArgumentException or NotSupportedException or PathTooLongException or NullReferenceException)
        {
            return new JobActionResponse { Ok = false, Error = "That isn't a file path.", Job = GetJob(jobId) };
        }

        if (Directory.Exists(path)) return new JobActionResponse { Ok = false, Error = "That is a folder, not the download's file.", Job = GetJob(jobId) };
        if (!File.Exists(path)) return new JobActionResponse { Ok = false, Error = "There is no file at that path.", Job = GetJob(jobId) };

        await _persistGate.WaitAsync(cancellationToken).ConfigureAwait(false);
        try
        {
            JobRuntime? runtime;
            DownloadJob before;
            lock (_sync)
            {
                if (!_jobs.TryGetValue(jobId, out runtime)) return new JobActionResponse { Ok = false, Error = "Job not found." };
                var job = runtime.Job;
                if (job.State != DownloadState.Completed)
                    return new JobActionResponse { Ok = false, Error = "Only a completed download can follow its file.", Job = Map(job) };
                if (job.Torrent is not null)
                    return new JobActionResponse { Ok = false, Error = "A torrent's files can't be followed one by one.", Job = Map(job) };
                if (PathNames.Same(job.FinalFilePath, path) && !job.FileMissing)
                    return new JobActionResponse { Ok = true, Job = Map(job) };

                before = job.Clone();
                SetFinalPathLocked(job, path);
                job.FileMissing = false;
                job.FileRemovedAfterExtraction = false;
                job.Touch();
            }

            try { await PersistAsync(runtime, cancellationToken, requireSuccess: true, gateHeld: true).ConfigureAwait(false); }
            catch
            {
                lock (_sync)
                {
                    runtime.Job.FinalFilePath = before.FinalFilePath;
                    runtime.Job.WrittenFinalPath = before.WrittenFinalPath;
                    runtime.Job.FileName = before.FileName;
                    runtime.Job.NameFromAddress = before.NameFromAddress;
                    runtime.Job.DestinationDirectory = before.DestinationDirectory;
                    runtime.Job.PartFilePath = before.PartFilePath;
                    runtime.Job.FileMissing = before.FileMissing;
                    runtime.Job.FileRemovedAfterExtraction = before.FileRemovedAfterExtraction;
                    // The failed save already took the new name's automatic category; the old name's comes back with it.
                    runtime.Job.CategoryIsAutomatic = before.CategoryIsAutomatic;
                    runtime.Job.CategoryId = before.CategoryId;
                    runtime.CategoryFileName = before.FileName;
                    runtime.Job.Touch();
                }
                throw;
            }

            _log?.Invoke($"Job {jobId}: its file was moved outside the app; the download follows it.");
            Raise(runtime, "updated");
            return new JobActionResponse { Ok = true, Job = GetJob(jobId) };
        }
        finally { _persistGate.Release(); }
    }

    /// <summary>
    /// Looks again at a completed download's file and sets or clears the "File not found in its folder" note the same
    /// way the start-up check does; announces "updated" when that changed. Ok is false only for an unknown job.
    /// </summary>
    public async Task<JobActionResponse> RecheckCompletedFileAsync(Guid jobId, CancellationToken cancellationToken = default)
    {
        await _persistGate.WaitAsync(cancellationToken).ConfigureAwait(false);
        try
        {
            JobRuntime? runtime;
            bool changed;
            lock (_sync)
            {
                if (!_jobs.TryGetValue(jobId, out runtime)) return new JobActionResponse { Ok = false, Error = "Job not found." };
                var job = runtime.Job;
                if (job.State != DownloadState.Completed || job.Torrent is not null || job.FileRemovedAfterExtraction)
                    return new JobActionResponse { Ok = true, Job = Map(job) };
                var missing = !File.Exists(job.FinalFilePath) && FolderReachable(job.FinalFilePath);
                changed = missing != job.FileMissing;
                if (changed)
                {
                    job.FileMissing = missing;
                    job.Touch();
                }
            }

            if (changed)
            {
                // The note is shown, not relied on: a failed save is corrected by the next start's check.
                await PersistAsync(runtime, cancellationToken, gateHeld: true).ConfigureAwait(false);
                Raise(runtime, "updated");
            }
            return new JobActionResponse { Ok = true, Job = GetJob(jobId) };
        }
        finally { _persistGate.Release(); }
    }

    /// <summary>
    /// After a drag of a completed download's file ends: when the file left its place, finds where it went by its
    /// identity (<see cref="MovedFileFinder"/>) and follows it there, or else gives the download the missing-file note.
    /// <paramref name="identity"/> is what <see cref="MovedFileFinder.Capture"/> returned before the drag (null when it
    /// couldn't be read). Waits only briefly and a bounded number of times (see <see cref="MovedFileFinder.FindAsync"/>).
    /// </summary>
    public async Task<JobActionResponse> FollowDraggedFileAsync(
        Guid jobId, FileIdentity? identity, bool dropSaidMove, CancellationToken cancellationToken = default)
    {
        var job = GetJob(jobId);
        if (job is null) return new JobActionResponse { Ok = false, Error = "Job not found." };
        var outcome = await MovedFileFinder.FindAsync(job.FinalFilePath, identity, dropSaidMove, cancellationToken).ConfigureAwait(false);
        return outcome.Kind switch
        {
            // Looked up again: the search waited, and the download may have changed meanwhile.
            DraggedFileOutcomeKind.StillThere => GetJob(jobId) is { } now
                ? new JobActionResponse { Ok = true, Job = now }
                : new JobActionResponse { Ok = false, Error = "Job not found." },
            DraggedFileOutcomeKind.Moved => await TryRelocateCompletedJobAsync(jobId, outcome.NewPath!, cancellationToken).ConfigureAwait(false),
            _ => await RecheckCompletedFileAsync(jobId, cancellationToken).ConfigureAwait(false),
        };
    }

    private static void SetFinalPathLocked(DownloadJob job, string path)
    {
        job.FinalFilePath = path;
        job.WrittenFinalPath = path;
        job.FileName = Path.GetFileName(path);
        job.NameFromAddress = false;
        job.DestinationDirectory = Path.GetDirectoryName(path)!;
        job.PartFilePath = Path.Combine(job.DestinationDirectory, $"{job.FileName}.{job.Id:N}.part");
    }
}
