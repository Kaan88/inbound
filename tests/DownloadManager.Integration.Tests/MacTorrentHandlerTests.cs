using DownloadManager.Host;
using Xunit;

namespace DownloadManager.Integration.Tests;

/// <summary>
/// MAC.5: the Mac's magnet and .torrent handler record. The helper is recorded, not run, and the state file is a
/// throwaway one: the Mac's real defaults are never touched. Setting the defaults themselves (the helper's
/// --handler, NSWorkspace) was tried by hand on a Mac (2026-12-05), not here.
/// </summary>
public sealed class MacTorrentHandlerTests : IDisposable
{
    private const string Transmission = "/Applications/Transmission.app";
    private readonly string _root = Path.Combine(Path.GetTempPath(), "inbound-mac-handler-" + Guid.NewGuid().ToString("N"));
    private readonly List<IReadOnlyList<string>> _calls = [];

    private string StatePath => Path.Combine(_root, MacTorrentHandler.StateFileName);

    public void Dispose()
    {
        try { Directory.Delete(_root, recursive: true); }
        catch (DirectoryNotFoundException) { }
    }

    private MacTorrentHandler Handler(params string[] lines) => Handler(new MacTorrentHandler.HelperRun(0, lines));

    private MacTorrentHandler Handler(MacTorrentHandler.HelperRun? run) => new(StatePath, arguments =>
    {
        _calls.Add(arguments);
        return run;
    });

    [Fact]
    public void Ticking_asks_once_and_the_apps_that_had_them_are_given_back_when_cleared()
    {
        Assert.True(Handler($"previous magnet {Transmission}", "previous torrent -", "ok").Register(out var failure));
        Assert.Null(failure);
        Assert.Equal(["on"], _calls.Single());

        // A later start: macOS isn't asked again, so a default the user has since given another app stays theirs.
        Assert.False(Handler("ok").Register(out _));
        Assert.Single(_calls);

        Assert.True(Handler("ok").Remove(out failure));
        Assert.Null(failure);
        Assert.Equal(["off", Transmission, "-"], _calls[1]);
        Assert.False(File.Exists(StatePath));
    }

    [Fact]
    public void With_no_app_before_clearing_asks_nothing()
    {
        Handler("previous magnet -", "previous torrent -", "ok").Register(out _);
        Assert.True(Handler("ok").Remove(out _));
        Assert.Single(_calls); // only "on": macOS has no "no default", so there is nothing to give back
        Assert.False(File.Exists(StatePath));
    }

    [Fact]
    public void A_declined_question_is_recorded_so_it_is_not_asked_at_every_start()
    {
        Assert.True(Handler(new MacTorrentHandler.HelperRun(1, ["previous magnet -", "previous torrent -", "failed magnet: declined"]))
            .Register(out var failure));
        Assert.Equal("magnet: declined", failure);
        Assert.True(File.Exists(StatePath));
        Assert.False(Handler("ok").Register(out _));
    }

    [Fact]
    public void A_helper_that_could_not_run_or_answer_leaves_it_to_be_tried_again()
    {
        Assert.Throws<IOException>(() => Handler((MacTorrentHandler.HelperRun?)null).Register(out _));
        Assert.Throws<IOException>(() => Handler(new MacTorrentHandler.HelperRun(134, ["previous magnet -"])).Register(out _));
        Assert.False(File.Exists(StatePath));
        Assert.True(Handler("previous magnet -", "previous torrent -", "ok").Register(out _));
    }

    [Fact]
    public void Clearing_when_it_was_never_set_does_nothing()
    {
        Assert.False(Handler("ok").Remove(out _));
        Assert.Empty(_calls);
    }

    [Fact]
    public void A_helper_that_could_not_run_when_clearing_keeps_the_record()
    {
        Handler($"previous magnet {Transmission}", $"previous torrent {Transmission}", "ok").Register(out _);
        Assert.Throws<IOException>(() => Handler((MacTorrentHandler.HelperRun?)null).Remove(out _));
        Assert.True(File.Exists(StatePath));
    }
}
