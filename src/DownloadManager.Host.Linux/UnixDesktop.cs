namespace DownloadManager.Host;

internal static class UnixDesktop
{
    internal const string Name = "inbound-desktop";

    internal static string? Find(string hostDirectory, string? overridden)
    {
        if (!string.IsNullOrWhiteSpace(overridden))
            return File.Exists(overridden) ? Path.GetFullPath(overridden) : null;

        // AppImage, Inbound.app (Resources/host), then a flat installation.
        string[] candidates =
        [
            Path.Combine(hostDirectory, "desktop", Name),
            Path.Combine(hostDirectory, "..", "window", Name),
            Path.Combine(hostDirectory, Name),
        ];
        return candidates.Select(Path.GetFullPath).FirstOrDefault(File.Exists);
    }
}
