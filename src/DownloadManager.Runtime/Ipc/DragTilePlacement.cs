using System.Text.Json;
using DownloadManager.Contracts;

namespace DownloadManager.Runtime.Ipc;

/// <summary>Issue #68: one monitor as the drag tile sees it (physical pixels, and its effective DPI).</summary>
public sealed record MonitorArea(ScreenBounds Bounds, ScreenBounds WorkingArea, uint Dpi);

/// <summary>Where the tile goes over a popup row, and the DPI of the monitor it goes on.</summary>
public sealed record DragTilePlace(ScreenBounds Bounds, uint Dpi);

/// <summary>
/// Issue #68: the popup row a <c>job.drag</c> names. <see cref="Bounds"/> is the row in physical screen pixels as the popup
/// worked it out; <see cref="Anchor"/>, when the Drag button was clicked, is where in the row (physical pixels from its
/// top-left) the pointer was, so the Host can place the row from the pointer exactly, whatever the zoom or monitor.
/// </summary>
public sealed record DragTileRow(ScreenBounds Bounds, ScreenPoint? Anchor);

/// <summary>
/// Issue #68: the drag tile's place over the popup's row, kept apart from WinForms so it can be tested. The monitor is
/// the one holding the row's centre, else the one it overlaps most (its full bounds, so a row over the taskbar counts);
/// the tile is then clamped to that monitor's work area and kept between 200x36 and (monitor width)x120 logical pixels.
/// </summary>
public static class DragTilePlacement
{
    public const int MinWidth = 200, MinHeight = 36, MaxHeight = 120;

    /// <summary>
    /// How far (logical pixels) the pointer may be from a row placed without an anchor (the keyboard or the menu) before
    /// the popup's own sum is not trusted and the tile goes by the pointer.
    /// </summary>
    public const int PointerReach = 300;

    /// <summary>The range <c>NativeBridgePolicy</c> lets through; anything else from a pipe client goes by the pointer.</summary>
    public static bool InRange(ScreenBounds bounds) =>
        bounds.X is >= -1_000_000 and <= 1_000_000 && bounds.Y is >= -1_000_000 and <= 1_000_000 &&
        bounds.Width is >= 1 and <= NativeBridgePolicy.MaxDragBoundsSide && bounds.Height is >= 1 and <= NativeBridgePolicy.MaxDragBoundsSide;

    /// <summary>An anchor inside the row.</summary>
    public static bool InRow(ScreenPoint anchor, ScreenBounds bounds) =>
        anchor.X >= 0 && anchor.X < bounds.Width && anchor.Y >= 0 && anchor.Y < bounds.Height;

    /// <summary>
    /// Review of #70: the row from a <c>job.drag</c> payload, read leniently: anything missing, of the wrong type or out
    /// of range is no row (the tile then goes by the pointer), never a failed drag. A bad anchor drops only the anchor.
    /// </summary>
    public static DragTileRow? Read(JsonElement? payload)
    {
        if (payload is not { ValueKind: JsonValueKind.Object } body) return null;
        if (Member(body, "bounds") is not { ValueKind: JsonValueKind.Object } bounds) return null;
        if (Int(bounds, "x") is not { } x || Int(bounds, "y") is not { } y || Int(bounds, "width") is not { } width ||
            Int(bounds, "height") is not { } height) return null;
        var row = new ScreenBounds(x, y, width, height);
        if (!InRange(row)) return null;
        ScreenPoint? anchor = null;
        if (Member(body, "anchor") is { ValueKind: JsonValueKind.Object } at && Int(at, "x") is { } ax && Int(at, "y") is { } ay &&
            InRow(new ScreenPoint(ax, ay), row))
        {
            anchor = new ScreenPoint(ax, ay);
        }
        return new DragTileRow(row, anchor);
    }

    private static JsonElement? Member(JsonElement body, string name)
    {
        foreach (var property in body.EnumerateObject())
            if (property.Name.Equals(name, StringComparison.OrdinalIgnoreCase)) return property.Value;
        return null;
    }

    private static int? Int(JsonElement body, string name) =>
        Member(body, name) is { ValueKind: JsonValueKind.Number } value && value.TryGetInt32(out var number) ? number : null;

    /// <summary>Null when the row is out of range, on no monitor, or (without an anchor) far from the pointer.</summary>
    public static DragTilePlace? OverRow(DragTileRow request, ScreenPoint cursor, IReadOnlyList<MonitorArea> monitors)
    {
        var given = request.Bounds;
        if (!InRange(given)) return null;
        var anchored = request.Anchor is { } anchor && InRow(anchor, given);
        // With an anchor the pointer is on the row by construction, so the row is put where the pointer says.
        var row = anchored ? given with { X = cursor.X - request.Anchor!.X, Y = cursor.Y - request.Anchor.Y } : given;

        long centerX = row.X + row.Width / 2, centerY = row.Y + row.Height / 2;
        var monitor = monitors.FirstOrDefault(m => Contains(m.Bounds, centerX, centerY)) ??
            monitors.Select(m => (m, area: Overlap(m.Bounds, row))).Where(o => o.area > 0)
                .OrderByDescending(o => o.area).Select(o => o.m).FirstOrDefault();
        if (monitor is null) return null;

        var scale = monitor.Dpi / 96.0;
        int S(int logical) => (int)Math.Round(logical * scale);
        if (!anchored)
        {
            // The popup's own sum is off with page zoom or mixed DPI; a row far from the pointer is not trusted.
            var reach = S(PointerReach);
            var near = new ScreenBounds(row.X - reach, row.Y - reach, row.Width + 2 * reach, row.Height + 2 * reach);
            if (!Contains(near, cursor.X, cursor.Y)) return null;
        }

        var work = monitor.WorkingArea;
        var width = Math.Min(Math.Max(row.Width, S(MinWidth)), work.Width);
        var height = Math.Min(Math.Max(row.Height, S(MinHeight)), Math.Min(work.Height, S(MaxHeight)));
        // A row taller than the tile gets the tile in its middle; a shorter one keeps its top.
        var wantedTop = row.Height > height ? row.Y + (row.Height - height) / 2 : row.Y;
        var left = Math.Clamp(row.X, work.X, Math.Max(work.X, work.X + work.Width - width));
        var top = Math.Clamp(wantedTop, work.Y, Math.Max(work.Y, work.Y + work.Height - height));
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
