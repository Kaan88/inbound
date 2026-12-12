using DownloadManager.Contracts;

namespace DownloadManager.Cli;

/// <summary>
/// What <c>dm remove</c> deletes (AUDIT.Q1, owner 2026-12-12: the safer default). A finished download's file stays unless
/// <c>--delete-file</c> is given. An unfinished download's partial data goes, as Delete does in the window and the web UI
/// (UI.B19), unless <c>--keep-file</c> keeps it. Nothing here talks to the Host.
/// </summary>
internal static class RemoveRules
{
    public const string BothFlags = "--delete-file and --keep-file can't be used together.";

    /// <summary>
    /// What remove sends as deleteFile for one download. <paramref name="job"/> is null when the list doesn't have that
    /// id; the Host answers that, and nothing is asked to be deleted. A finished download whose archive went after
    /// extraction has no file of its own left, so a file now at that path is never deleted with it.
    /// </summary>
    public static bool DeleteFileFor(JobDto? job, bool deleteFile, bool keepFile)
    {
        if (job is null || keepFile) return false;
        if (!string.Equals(job.State, "completed", StringComparison.OrdinalIgnoreCase)) return true;
        return deleteFile && !job.FileRemovedAfterExtraction;
    }

    /// <summary>
    /// The ids split by what <see cref="DeleteFileFor"/> sends, one Host removal each, in the order given: those whose
    /// data goes first, then those whose file stays, as the window does. Empty batches are left out.
    /// </summary>
    public static IReadOnlyList<(IReadOnlyList<Guid> Ids, bool DeleteFile)> Batches(
        IReadOnlyList<Guid> ids, IReadOnlyCollection<JobDto> jobs, bool deleteFile, bool keepFile)
    {
        var byId = new Dictionary<Guid, JobDto>();
        foreach (var job in jobs) byId.TryAdd(job.Id, job);
        var unique = ids.Distinct().ToList();
        var withData = unique.Where(id => DeleteFileFor(byId.GetValueOrDefault(id), deleteFile, keepFile)).ToList();
        var keep = unique.Where(id => !withData.Contains(id)).ToList();
        var batches = new List<(IReadOnlyList<Guid>, bool)>();
        if (withData.Count > 0) batches.Add((withData, true));
        if (keep.Count > 0) batches.Add((keep, false));
        return batches;
    }
}
