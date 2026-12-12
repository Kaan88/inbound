using System.Globalization;
using DownloadManager.Contracts;
using DownloadManager.Mobile.Torrents;

namespace DownloadManager.Mobile;

/// <summary>What a long-press copies (F07): the exact value behind a shortened line, and the words Android 12 and older show for it.</summary>
/// <param name="Sensitive">The text may hold a secret (an address with a token): Android 13+ masks it in its preview.</param>
public sealed record CopyValue(string Text, string Copied, bool Sensitive = false)
{
    /// <summary>Nothing to copy: the press does nothing, so the clipboard is not wiped.</summary>
    public bool IsEmpty => string.IsNullOrWhiteSpace(Text);
}

/// <summary>
/// F07 (UI audit 2026-12-07, mockup f-copy-values.html): a long-press on Details' title or on a line of its list copies the exact
/// value; the screen keeps the short one. Android 13 and newer show the system's own clipboard preview, so the app says nothing there.
/// </summary>
public static class CopyValues
{
    /// <summary>Android 13 (API 33) is the first version that shows its own preview of what was copied.</summary>
    public const int SystemPreviewApi = 33;

    /// <summary>True when the app should name what was copied: below Android 13, where the system shows nothing.</summary>
    public static bool AppConfirms(int sdk) => sdk < SystemPreviewApi;

    /// <summary>The title: the whole file name (the title is cut to fit).</summary>
    public static CopyValue Title(string name) => new(name, "File name copied");

    /// <summary>A line of a download's Details list.</summary>
    public static CopyValue Detail(InfoLine line, JobDto job) => line.Label switch
    {
        // A hidden address stays hidden: the site, as the line shows it.
        "From" => job.AddressHidden || string.IsNullOrWhiteSpace(job.Url) ? new(line.Value, "Site copied") : new(job.Url, "Address copied", Sensitive: true),
        "Saved to" => Folder(job.DestinationDirectory, line.Value),
        "Queue" => new(line.Value, "Queue name copied"),
        "Added" => new(Exact(job.CreatedAt) + (DetailsInfo.BrowserName(job.Source) is { } b ? ", from " + b : ""), "Time added copied"),
        _ => AsShown(line.Label, line.Value),
    };

    /// <summary>A line of a torrent's Overview tab: Saved to and Added are exact, the figures are copied as shown.</summary>
    public static CopyValue Torrent(TorrentLine line, JobDto job, TorrentDetailsResult? details) => line.Label switch
    {
        "Saved to" => Folder(string.IsNullOrWhiteSpace(details?.DestinationDirectory) ? job.DestinationDirectory : details.DestinationDirectory, line.Value),
        "Added" => new(Exact(details?.AddedAt is { } at && at != default ? at : job.CreatedAt) + ", " +
            ((job.Torrent?.Source) == "file" ? "torrent file" : "magnet"), "Time added copied"),
        _ => AsShown(line.Label, line.Value),
    };

    /// <summary>"2026-12-12 14:01:37": the local time to the second.</summary>
    /// <param name="zone">The phone's own zone when null (as the line shows it).</param>
    public static string Exact(DateTimeOffset at, TimeZoneInfo? zone = null) =>
        TimeZoneInfo.ConvertTime(at, zone ?? TimeZoneInfo.Local).ToString("yyyy-MM-dd HH:mm:ss", CultureInfo.InvariantCulture);

    /// <summary>The whole folder on the Host that holds the file, as that machine writes it; the line's words when the Host gave none.</summary>
    public static CopyValue Folder(string? path, string shown)
    {
        if (string.IsNullOrWhiteSpace(path)) return new(shown, "Folder copied");
        var trimmed = path.TrimEnd('/', '\\');
        // A root keeps its separator: "/" and "D:\" are folders, "" and "D:" are not.
        if (trimmed.Length == 0) trimmed = path[..1];
        else if (trimmed.Length == 2 && trimmed[1] == ':' && path.Length > 2) trimmed = path[..3];
        return new(trimmed, "Full path copied");
    }

    private static CopyValue AsShown(string label, string value) => new(value, label + " copied");
}
