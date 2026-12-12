using DownloadManager.Mobile;

namespace DownloadManager.Mobile.Tests;

/// <summary>UI audit 2026-12-07 F03 (tab cross-fade race) and F05 Android (predictive back under "Remove animations").</summary>
public sealed class ReducedMotionTests
{
    private sealed class Page(string name, bool visible) : IFadeTarget
    {
        public string Name { get; } = name;
        public float Alpha { get; set; } = 1f;
        public bool Visible { get; set; } = visible;
        public override string ToString() => Name;
    }

    private static (Page downloads, Page settings, Page queues, Page remote, Page[] all) Tabs()
    {
        var d = new Page("downloads", true);
        var s = new Page("settings", false);
        var q = new Page("queues", false);
        var r = new Page("remote", false);
        return (d, s, q, r, [d, s, q, r]);
    }

    [Fact]
    public void A_fade_runs_to_the_end_then_hides_the_page_it_left()
    {
        var (d, s, _, _, all) = Tabs();
        var fader = new TabFader();
        var run = fader.Begin(all, d, s, 150);
        Assert.True(s.Visible);
        Assert.Equal(0f, s.Alpha);
        Assert.True(run.Tick(75));
        Assert.Equal(0.5f, s.Alpha, 3);
        Assert.Equal(0.5f, d.Alpha, 3);
        Assert.False(run.Tick(150));
        Assert.False(d.Visible);
        Assert.True(s.Visible);
        Assert.Equal(1f, d.Alpha);
        Assert.Equal(1f, s.Alpha);
    }

    [Fact]
    public void Going_back_mid_fade_leaves_the_tab_chosen_last_shown_whichever_fade_ticks_last()
    {
        var (d, s, _, _, all) = Tabs();
        var fader = new TabFader();
        var first = fader.Begin(all, d, s, 150);
        first.Tick(60); // Downloads 0.6, Settings 0.4
        var second = fader.Begin(all, s, d, 150);
        Assert.Equal(0.6f, d.Alpha, 3); // takes over from where Downloads is: no jump
        Assert.Equal(0.4f, s.Alpha, 3);

        Assert.False(first.Tick(200)); // the older fade ends after the newer one started: it does nothing
        Assert.True(d.Visible);
        Assert.Equal(0.6f, d.Alpha, 3);

        second.Tick(75);
        Assert.Equal(0.8f, d.Alpha, 3);
        Assert.Equal(0.2f, s.Alpha, 3);
        Assert.False(second.Tick(150));
        Assert.True(d.Visible);
        Assert.Equal(1f, d.Alpha);
        Assert.False(s.Visible);
    }

    [Fact]
    public void A_third_tab_mid_fade_hides_the_page_the_first_fade_left()
    {
        var (d, s, q, r, all) = Tabs();
        var fader = new TabFader();
        var first = fader.Begin(all, d, s, 150);
        first.Tick(50);
        var second = fader.Begin(all, s, q, 150);
        Assert.False(d.Visible); // would otherwise stay part-faded, never hidden
        Assert.Equal(1f, d.Alpha);
        Assert.False(r.Visible);
        second.Tick(150);
        first.Tick(150);
        Assert.Equal(new[] { q }, all.Where(p => p.Visible));
        Assert.All(all, p => Assert.Equal(1f, p.Alpha));
    }

    private sealed class Surface { public float Alpha = 1f; public bool Visible; }

    /// <summary>As on the phone: each tab change wraps the same views in new wrappers, equal by the view they wrap.</summary>
    private sealed record Wrapped(Surface S) : IFadeTarget
    {
        public float Alpha { get => S.Alpha; set => S.Alpha = value; }
        public bool Visible { get => S.Visible; set => S.Visible = value; }
    }

    [Fact]
    public void Fresh_wrappers_for_each_change_still_recognise_the_two_pages_in_the_fade()
    {
        Surface d = new() { Visible = true }, s = new(), q = new();
        IFadeTarget[] Pages() => [new Wrapped(d), new Wrapped(s), new Wrapped(q)];
        var fader = new TabFader();
        var first = fader.Begin(Pages(), new Wrapped(d), new Wrapped(s), 150);
        first.Tick(60);
        var second = fader.Begin(Pages(), new Wrapped(s), new Wrapped(d), 150);
        Assert.True(d.Visible); // not hidden as an "other" page
        Assert.True(s.Visible);
        Assert.Equal(0.6f, d.Alpha, 3);
        second.Tick(150);
        first.Tick(150);
        Assert.True(d.Visible);
        Assert.False(s.Visible);
        Assert.False(q.Visible);
    }

    [Fact]
    public void A_change_without_the_fade_stops_a_running_one_and_restores_full_alpha()
    {
        var (d, s, q, _, all) = Tabs();
        var fader = new TabFader();
        var first = fader.Begin(all, d, s, 150);
        first.Tick(30);
        fader.Settle(all, s, q);
        Assert.False(d.Visible);
        Assert.Equal(1f, s.Alpha);
        Assert.Equal(1f, q.Alpha);
        Assert.False(first.Tick(150));
        Assert.False(d.Visible); // the stopped fade's end step never runs
        Assert.True(s.Visible); // the caller swaps from and to itself
    }

    [Fact]
    public void A_plain_cross_fade_starts_a_hidden_page_from_nothing_and_keeps_the_left_page_shown()
    {
        var column = new Page("column", true);
        var page = new Page("page", false) { Alpha = 1f };
        var done = 0;
        var run = new CrossFadeRun(column, page, 150, () => done++);
        Assert.Equal(0f, page.Alpha);
        Assert.True(page.Visible);
        run.Tick(150);
        Assert.Equal(1, done);
        Assert.True(column.Visible);
        Assert.Equal(1f, column.Alpha);
        run.Tick(300);
        Assert.Equal(1, done);
    }

    [Theory]
    [InlineData(true, 1f, 0.9f, 24f)]
    [InlineData(false, 0.5f, 0.95f, -12f)]
    [InlineData(true, 2f, 0.9f, 24f)]
    public void Back_preview_shrinks_and_slides_with_the_finger(bool left, float progress, float scale, float x)
    {
        var (s, tx) = BackPreview.Transform(progress, left, reducedMotion: false, slidePx: 24f);
        Assert.Equal(scale, s, 3);
        Assert.Equal(x, tx, 3);
        Assert.Equal(150, BackPreview.SpringBackMs(false));
    }

    [Theory]
    [InlineData(true, 0.5f)]
    [InlineData(false, 1f)]
    public void Back_preview_does_not_move_the_page_when_animations_are_removed(bool left, float progress)
    {
        Assert.Equal((1f, 0f), BackPreview.Transform(progress, left, reducedMotion: true, slidePx: 24f));
        Assert.Equal(0, BackPreview.SpringBackMs(true));
    }
}
