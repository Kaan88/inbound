using System.Text.Json;

namespace DownloadManager.Host;

/// <summary>
/// MAC.5: Options › Torrents › "Open magnet links and .torrent files with Inbound" on a Mac, as
/// <see cref="LinuxTorrentHandler"/> does it on Linux. The menu-bar helper's bundle declares both types (its Info.plist,
/// rank Alternate: only under Open With by itself) and takes the Apple events that open them; ticked, the helper is run
/// as <c>inbound-menu --handler on</c>, which makes it the default for both and says which apps had them. Those are kept
/// in <see cref="StatePath"/>; cleared, <c>--handler off</c> gives each back where Inbound is still the default.
/// macOS asks the user to confirm each change, so the helper runs only when the wanted state changes, never at every
/// start: a default the user has since given another app stays theirs. The helper and the state file are given, so
/// tests never touch the real defaults.
/// </summary>
public sealed class MacTorrentHandler(string statePath, Func<IReadOnlyList<string>, MacTorrentHandler.HelperRun?> runHelper)
{
    public const string StateFileName = "mac-torrent-handler.json";

    /// <summary>What the helper printed and its exit code; null when it couldn't be run.</summary>
    public sealed record HelperRun(int ExitCode, IReadOnlyList<string> Lines);

    private sealed record State(string Magnet, string Torrent);

    public string StatePath => statePath;

    /// <summary>
    /// Makes Inbound the default once. True when the helper ran. A refusal (the user declined macOS's question) is
    /// still recorded, so the question isn't asked again at the next start: clearing and ticking the box asks again.
    /// Throws <see cref="IOException"/> when the helper couldn't run; nothing is recorded, so the next start tries again.
    /// </summary>
    public bool Register(out string? failure)
    {
        failure = null;
        if (File.Exists(statePath)) return false;
        var run = runHelper(["on"]) ?? throw new IOException("The menu-bar helper could not be run.");
        string Previous(string kind) => run.Lines
            .Where(line => line.StartsWith($"previous {kind} ", StringComparison.Ordinal))
            .Select(line => line[$"previous {kind} ".Length..].Trim())
            .FirstOrDefault(path => path.Length > 0) ?? "-";
        // Without "ok" or "failed" the helper ended before it answered: not recorded, so it is tried again.
        var answer = run.Lines.FirstOrDefault(line => line == "ok" || line.StartsWith("failed", StringComparison.Ordinal))
            ?? throw new IOException($"The menu-bar helper ended with {run.ExitCode} before it answered.");
        if (answer != "ok") failure = answer["failed".Length..].Trim();
        Directory.CreateDirectory(Path.GetDirectoryName(statePath)!);
        var temp = statePath + ".tmp";
        File.WriteAllText(temp, JsonSerializer.Serialize(new State(Previous("magnet"), Previous("torrent"))));
        File.Move(temp, statePath, overwrite: true);
        return true;
    }

    /// <summary>
    /// Gives magnet links and .torrent files back to the apps that had them, where Inbound is still the default (macOS
    /// has no "no default": with no app before, Inbound keeps them). True when the helper ran. The record goes whatever
    /// the answer; throws <see cref="IOException"/> when the helper couldn't run, and the record stays for the next try.
    /// </summary>
    public bool Remove(out string? failure)
    {
        failure = null;
        if (!File.Exists(statePath)) return false;
        State? state = null;
        try { state = JsonSerializer.Deserialize<State>(File.ReadAllText(statePath)); }
        catch (JsonException) { /* a damaged record: nothing to give back */ }
        var magnet = state?.Magnet is { Length: > 0 } m ? m : "-";
        var torrent = state?.Torrent is { Length: > 0 } t ? t : "-";
        if (magnet != "-" || torrent != "-")
        {
            var run = runHelper(["off", magnet, torrent]) ?? throw new IOException("The menu-bar helper could not be run.");
            var answer = run.Lines.FirstOrDefault(line => line == "ok" || line.StartsWith("failed", StringComparison.Ordinal));
            if (answer != "ok") failure = answer is null ? $"exit {run.ExitCode}" : answer["failed".Length..].Trim();
        }

        File.Delete(statePath);
        return true;
    }
}
