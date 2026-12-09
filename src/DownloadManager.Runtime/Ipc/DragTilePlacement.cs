using DownloadManager.Contracts;

namespace DownloadManager.Runtime.Ipc;

/// <summary>Issue #68: one monitor as the drag tile sees it (physical pixels, and its effective DPI).</summary>
public sealed record MonitorArea(ScreenBounds Bounds, ScreenBounds WorkingArea, uint Dpi);

/// <summary>Where the tile goes over a popup row, and the DPI of the monitor it goes on.</summary>
public sealed record DragTilePlace(ScreenBounds Bounds, uint Dpi);

/// <summary>
/// Issue #68: the drag tile's place over the popup's row, kept apart from WinForms so it can be tested. The monitor is
/// the one holding the row's centre, else the one it overlaps most (its full bounds, so a row over the taskbar counts);
/// the tile is then clamped to that monitor's work area and kept between 200x36 and (monitor width)x120 logical pixels.
/// </summary>
public static class DragTilePlacement
{
    public const int MinWidth = 200, MinHeight = 36, MaxHeight = 120;

    /// <summary>The range <c>NativeBridgePolicy</c> lets through; anything else from a pipe client goes by the pointer.</summary>
    public static bool InRange(ScreenBounds bounds) =>
        bounds.X is >= -1_000_000 and <= 1_000_000 && bounds.Y is >= -1_000_000 and <= 1_000_000 &&
        bounds.Width is >= 1 and <= NativeBridgePolicy.MaxDragBoundsSide && bounds.Height is >= 1 and <= NativeBridgePolicy.MaxDragBoundsSide;

    /// <summary>Null when the row is out of range or on no monitor: the tile then goes by the pointer.</summary>
    public static DragTilePlace? OverRow(ScreenBounds row, IReadOnlyList<MonitorArea> monitors)
    {
        if (!InRange(row)) return null;
        long centerX = row.X + row.Width / 2, centerY = row.Y + row.Height / 2;
        var monitor = monitors.FirstOrDefault(m => Contains(m.Bounds, centerX, centerY)) ??
            monitors.Select(m => (m, area: Overlap(m.Bounds, row))).Where(o => o.area > 0)
                .OrderByDescending(o => o.area).Select(o => o.m).FirstOrDefault();
        if (monitor is null) return null;

        var scale = monitor.Dpi / 96.0;
        int S(int logical) => (int)Math.Round(logical * scale);
        var work = monitor.WorkingArea;
        var width = Math.Min(Math.Max(row.Width, S(MinWidth)), work.Width);
        var height = Math.Min(Math.Max(row.Height, S(MinHeight)), Math.Min(work.Height, S(MaxHeight)));
        var left = Math.Clamp(row.X, work.X, Math.Max(work.X, work.X + work.Width - width));
        var top = Math.Clamp(row.Y, work.Y, Math.Max(work.Y, work.Y + work.Height - height));
        return new DragTilePlace(new ScreenBounds(left, top, width, height), monitor.Dpi);
    }

    private static bool Contains(ScreenBounds r, long x, long y) => x >= r.X && x < (long)r.X + r.Width && y >= r.Y && y < (long)r.Y + r.Height;

    private static long Overlap(ScreenBounds a, ScreenBounds b)
    {
        var w = Math.Min((long)a.X + a.Width, (long)b.X + b.Width) - Math.Max(a.X, b.X);
        var h = Math.Min((long)a.Y + a.Height, (long)b.Y + b.Height) - Math.Max(a.Y, b.Y);
        return w > 0 && h > 0 ? w * h : 0;
    }
}
