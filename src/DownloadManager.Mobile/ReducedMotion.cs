namespace DownloadManager.Mobile;

/// <summary>A page as a cross-fade sees it: its alpha and whether it is shown.</summary>
public interface IFadeTarget
{
    float Alpha { get; set; }

    bool Visible { get; set; }
}

/// <summary>
/// One cross-fade between two pages, driven by elapsed time, so it runs while the system's animators are off ("Remove
/// animations"). It starts from where the pages are: a page still part-way through an earlier fade keeps its alpha, so a
/// fade that takes over from another one does not jump.
/// </summary>
public sealed class CrossFadeRun
{
    private readonly IFadeTarget _from, _to;
    private readonly float _fromStart, _toStart;
    private readonly int _ms;
    private Action? _done;

    public CrossFadeRun(IFadeTarget from, IFadeTarget to, int ms, Action? done = null)
    {
        _from = from;
        _to = to;
        _ms = Math.Max(1, ms);
        _done = done;
        _fromStart = from.Visible ? from.Alpha : 0f;
        _toStart = to.Visible ? to.Alpha : 0f;
        to.Alpha = _toStart;
        to.Visible = true;
    }

    /// <summary>The fade ended, or was abandoned for a newer one.</summary>
    public bool Finished { get; private set; }

    /// <summary>Moves the fade to <paramref name="elapsedMs"/> after its start. Returns false once it has ended (the caller stops ticking).</summary>
    public bool Tick(long elapsedMs)
    {
        if (Finished) return false;
        var t = Math.Clamp(elapsedMs / (float)_ms, 0f, 1f);
        _to.Alpha = _toStart + (1f - _toStart) * t;
        _from.Alpha = _fromStart * (1f - t);
        if (t < 1f) return true;
        Finished = true;
        _from.Alpha = 1f;
        _to.Alpha = 1f;
        var done = _done;
        _done = null;
        done?.Invoke();
        return false;
    }

    /// <summary>Stops where it is, without its end step: the pages keep their alphas for whatever takes over.</summary>
    public void Abandon()
    {
        Finished = true;
        _done = null;
    }
}

/// <summary>
/// The tab pages under "Remove animations": one cross-fade at a time (UI audit F03). A tab chosen while the last change is
/// still fading stops that fade where it is and fades on from there, and every page but the two in the new fade is hidden.
/// Without this, a quick Downloads, Settings, Downloads let the first fade's end hide Downloads, the tab being shown.
/// </summary>
public sealed class TabFader
{
    private CrossFadeRun? _run;

    /// <summary>Starts the fade from <paramref name="from"/> to <paramref name="to"/>; <paramref name="from"/> is hidden at its end.</summary>
    public CrossFadeRun Begin(IEnumerable<IFadeTarget> pages, IFadeTarget from, IFadeTarget to, int ms)
    {
        _run?.Abandon();
        HideOthers(pages, from, to);
        _run = new CrossFadeRun(from, to, ms, () => from.Visible = false);
        return _run;
    }

    /// <summary>
    /// Before a change without the fade (animations on): stops a fade still running, hides every page but
    /// <paramref name="from"/> and <paramref name="to"/>, and leaves all of them at full alpha. The caller then swaps the two.
    /// </summary>
    public void Settle(IEnumerable<IFadeTarget> pages, IFadeTarget from, IFadeTarget to)
    {
        _run?.Abandon();
        _run = null;
        HideOthers(pages, from, to);
        from.Alpha = 1f;
        to.Alpha = 1f;
    }

    private static void HideOthers(IEnumerable<IFadeTarget> pages, IFadeTarget from, IFadeTarget to)
    {
        foreach (var page in pages)
        {
            if (Equals(page, from) || Equals(page, to)) continue;
            page.Visible = false;
            page.Alpha = 1f;
        }
    }
}

/// <summary>
/// The predictive back preview of an open page: it shrinks a little and slides with the finger. Under "Remove animations"
/// nothing moves (UI audit F05): the page stays put until the back is finished, then cross-fades like every other change.
/// </summary>
public static class BackPreview
{
    public const float Shrink = 0.1f;

    /// <param name="progress">0 to 1, as the system reports it.</param>
    /// <param name="fromLeftEdge">The gesture started at the left edge (the page moves right).</param>
    /// <param name="slidePx">How far the page slides at full progress.</param>
    public static (float Scale, float TranslationX) Transform(float progress, bool fromLeftEdge, bool reducedMotion, float slidePx)
    {
        if (reducedMotion) return (1f, 0f);
        var p = Math.Clamp(progress, 0f, 1f);
        return (1f - Shrink * p, (fromLeftEdge ? 1f : -1f) * p * slidePx);
    }

    /// <summary>How long a cancelled back takes to spring back: at once under "Remove animations".</summary>
    public static int SpringBackMs(bool reducedMotion) => reducedMotion ? 0 : 150;
}
