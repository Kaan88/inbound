using DownloadManager.Contracts;

namespace DownloadManager.Mobile.TorBox;

/// <summary>What the files sheet shows after reading an item's or a job's files: the files, or the words that stand in for them.</summary>
public sealed record TorBoxFilesRead(IReadOnlyList<RemoteFileDto> Files, string? Words, RemoteItemDto? Item)
{
    public bool HasFiles => Files.Count > 0;
}

/// <summary>What came of Add to Downloads: done, or the words to show under the files.</summary>
public sealed record TorBoxAddOutcome(bool Done, string? Words);

/// <summary>The files sheet's reading and adding, for a job (remote.files, remote.select) or an item of the account (remote.item.get, remote.add).</summary>
public static class TorBoxItemFiles
{
    public const string NotListedYet = "TorBox hasn't listed the files yet. Try again in a moment.";
    public const string NoFiles = "TorBox lists no files for this item.";
    public const string AlreadyAdded = "This is already in Downloads.";

    public static TorBoxFilesRead FromJob(RemoteFilesResultDto files) =>
        !files.Ok ? new([], TorBoxText.Failure(files.Error), null)
        : files.Pending ? new([], NotListedYet, null)
        : files.Files.Count == 0 ? new([], NoFiles, null)
        : new(files.Files, null, null);

    /// <param name="result">The answer to <c>remote.item.get</c> for one item.</param>
    public static TorBoxFilesRead FromItem(RemoteItemResult result)
    {
        if (!result.Ok) return new([], TorBoxText.Failure(result.Error, result.FailureKind), null);
        var item = result.Items.FirstOrDefault();
        if (item is null) return new([], TorBoxText.Failure(null, "notFound"), null);
        if (item.Files is { Count: > 0 } files) return new(files, null, item);
        return new([], item.Stage == "ready" ? NoFiles : NotListedYet, item);
    }

    /// <summary>
    /// The add of an item: started, or why not. An answer that only returns a job already covering the item (with a note) is not a start:
    /// the note says what happened instead, as the desktop's and the web UI's Download do.
    /// </summary>
    public static TorBoxAddOutcome FromAdd(RemoteAddResultDto result)
    {
        if (!result.Ok) return new(false, TorBoxText.Failure(result.Error));
        if (!string.IsNullOrWhiteSpace(result.Note)) return new(false, result.Note.Trim());
        if (result.Job is not { } job) return new(false, TorBoxText.Failure(null));
        if (result.Existing) return new(false, AlreadyAdded);
        if (job.State is "failed" or "blocked" or "removed") return new(false, TorBoxText.Failure(job.FailureMessage, job.FailureKind));
        return new(true, null);
    }

    public static TorBoxAddOutcome FromSelect(RemoteActionResultDto result) =>
        result.Ok ? new(true, null) : new(false, TorBoxText.Failure(result.Error));

    /// <summary>Every choosable file ticked is sent as "all", as the desktop and the web UI send it.</summary>
    public static bool AllChosen(TorBoxFileTree tree) => tree.SelectedCount > 0 && tree.SelectedCount == tree.ChoosableCount;
}
