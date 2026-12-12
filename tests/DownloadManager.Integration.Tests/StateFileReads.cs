namespace DownloadManager.Integration.Tests;

/// <summary>
/// CI.5: reading a state file while the running service saves it. A store writes a temporary file and moves it over the
/// old one; on Windows a read that meets that move fails with "being used by another process" (IOException) or
/// "access denied" (UnauthorizedAccessException) for a moment, as the app's own reads expect (JsonJobStore reads
/// patiently). A test that reads the files while the service runs does the same.
/// </summary>
internal static class StateFileReads
{
    /// <summary>The file's text, or null when it is gone (a save replaced it, or it was deleted).</summary>
    public static async Task<string?> ReadAsync(string path)
    {
        for (var attempt = 1; ; attempt++)
        {
            try
            {
                return await File.ReadAllTextAsync(path);
            }
            catch (Exception ex) when (ex is FileNotFoundException or DirectoryNotFoundException)
            {
                return null;
            }
            catch (Exception ex) when (ex is IOException or UnauthorizedAccessException && attempt < 40)
            {
                await Task.Delay(25);
            }
        }
    }

    /// <summary>Every file of the folder that matches, as it reads after any save in progress.</summary>
    public static async Task<string> ReadAllAsync(string directory, string pattern)
    {
        var texts = new List<string>();
        foreach (var file in Directory.GetFiles(directory, pattern))
        {
            if (await ReadAsync(file) is { } text) texts.Add(text);
        }

        return string.Concat(texts);
    }
}
