using System.Drawing;
using System.Drawing.Drawing2D;
using System.Runtime.InteropServices;

namespace DownloadManager.Host;

/// <summary>
/// Issue #68: a small borderless, topmost tile near the pointer that shows one finished download's file, from which the
/// user starts a real OLE file drag (CF_HDROP through WinForms' <see cref="DataObject"/>) into Explorer, a mail or any
/// program. The browser popup can't start an OS file drag for a file it didn't download, so the Host does. Copy, Move
/// and Link are all allowed, so the target applies its normal rules (same-volume move, cross-volume copy, Ctrl/Shift).
/// One tile at a time: a new request closes the old one. It closes after a drop, on Esc, when another window is
/// activated, or after <see cref="IdleTime"/> without the pointer on it. Runs on the Host's STA tray thread only.
/// </summary>
internal sealed class DragTile : Form
{
    private static readonly TimeSpan IdleTime = TimeSpan.FromSeconds(30);
    private static DragTile? _current;

    private static readonly Color Back = ColorTranslator.FromHtml("#202020");
    private static readonly Color Edge = ColorTranslator.FromHtml("#3A3A3A");
    private static readonly Color Primary = ColorTranslator.FromHtml("#F3F3F3");
    private static readonly Color Secondary = ColorTranslator.FromHtml("#B8B8B8");
    private static readonly Color Accent = ColorTranslator.FromHtml("#4AA3F0");

    private readonly string _path;
    private readonly DragEnded _dragEnded;
    private readonly DownloadManager.Runtime.FileIdentity? _identity;
    private readonly Icon? _icon;
    private readonly Font _nameFont;
    private readonly Font _hintFont;
    private readonly System.Windows.Forms.Timer _idle;
    private readonly float _scale;
    private Point? _pressedAt;
    private bool _dragging;
    private bool _closeAfterDrag;
    private bool _escapePressed;
    private bool _hover;
    private bool _wasActive;
    private readonly long _shownAt = Environment.TickCount64;

    /// <summary>
    /// z.ai review #1: when the popup closes, the browser may take the focus back just after the tile appeared. A
    /// deactivation counts only once the tile has really been active, and not in its first moments.
    /// </summary>
    private static readonly TimeSpan DeactivateGrace = TimeSpan.FromMilliseconds(1500);

    /// <summary>
    /// What a drop did: the effect the target reported, and whether the drag was called off with Esc. The Host decides
    /// off the UI thread whether the file left (<see cref="HostController"/>).
    /// </summary>
    public delegate void DragEnded(DragTile tile, DownloadManager.Runtime.FileIdentity? identity, DragDropEffects effect);

    /// <summary>
    /// Shows a tile for <paramref name="path"/> over <paramref name="row"/> (the browser popup's row, physical screen
    /// pixels) when it is on a monitor, else near the pointer, replacing any tile shown before. UI thread only.
    /// <paramref name="icon"/> and <paramref name="identity"/> were read off the UI thread (a slow share must not freeze
    /// the tray); the tile owns the icon.
    /// </summary>
    public static void ShowFor(string path, Icon? icon, DownloadManager.Runtime.FileIdentity? identity, Rectangle? row, DragEnded dragEnded)
    {
        _current?.CloseSoon();
        var tile = new DragTile(path, icon, identity, row, dragEnded);
        _current = tile;
        tile.FormClosed += (_, _) => { if (ReferenceEquals(_current, tile)) _current = null; };
        tile.Show();
        tile.Activate();
        SetForegroundWindow(tile.Handle);
    }

    private DragTile(string path, Icon? icon, DownloadManager.Runtime.FileIdentity? identity, Rectangle? row, DragEnded dragEnded)
    {
        _path = path;
        _icon = icon;
        _identity = identity;
        _dragEnded = dragEnded;
        var cursor = Cursor.Position;
        // Issue #68: over the popup's row when the row is on a monitor, so the row itself seems to lift off.
        var rowArea = row is { Width: > 0, Height: > 0 } rect
            ? Screen.AllScreens.Select(screen => screen.WorkingArea).FirstOrDefault(area => area.IntersectsWith(rect))
            : Rectangle.Empty;
        var overRow = !rowArea.IsEmpty;
        var center = overRow ? new Point(row!.Value.X + row.Value.Width / 2, row.Value.Y + row.Value.Height / 2) : cursor;
        _scale = DpiOf(center) / 96f;

        FormBorderStyle = FormBorderStyle.None;
        ShowInTaskbar = false;
        TopMost = true;
        KeyPreview = true;
        StartPosition = FormStartPosition.Manual;
        AutoScaleMode = AutoScaleMode.None;
        BackColor = Back;
        DoubleBuffered = true;
        Text = "Inbound Download Manager - drag file";
        Cursor = Cursors.SizeAll;
        AccessibleName = $"Drag {Path.GetFileName(path)} to a folder or app";

        _nameFont = new Font("Segoe UI", 13.5f * _scale, FontStyle.Regular, GraphicsUnit.Pixel);
        _hintFont = new Font("Segoe UI", 12f * _scale, FontStyle.Regular, GraphicsUnit.Pixel);

        if (overRow)
        {
            // The row's place and size, kept big enough for the icon and some of the name, and inside its monitor.
            var width = Math.Min(Math.Max(row!.Value.Width, S(200)), rowArea.Width);
            var height = Math.Min(Math.Max(row.Value.Height, S(36)), Math.Min(rowArea.Height, S(120)));
            var left = Math.Clamp(row.Value.X, rowArea.Left, Math.Max(rowArea.Left, rowArea.Right - width));
            var top = Math.Clamp(row.Value.Y, rowArea.Top, Math.Max(rowArea.Top, rowArea.Bottom - height));
            Bounds = new Rectangle(left, top, width, height);
        }
        else
        {
            PlaceByPointer(cursor);
        }

        _idle = new System.Windows.Forms.Timer { Interval = (int)IdleTime.TotalMilliseconds };
        _idle.Tick += (_, _) => CloseSoon();
        _idle.Start();
    }

    private void PlaceByPointer(Point cursor)
    {
        var size = new Size(S(300), S(64));
        // The pointer lands on the tile, a little inside its left edge, so the user can press and drag straight away.
        var area = Screen.FromPoint(cursor).WorkingArea;
        var x = Math.Clamp(cursor.X - S(32), area.Left, Math.Max(area.Left, area.Right - size.Width));
        var y = Math.Clamp(cursor.Y - size.Height / 2, area.Top, Math.Max(area.Top, area.Bottom - size.Height));
        Bounds = new Rectangle(x, y, size.Width, size.Height);
    }

    private int S(int logical) => (int)Math.Round(logical * _scale);

    protected override CreateParams CreateParams
    {
        get
        {
            const int WS_EX_TOOLWINDOW = 0x00000080;
            var parameters = base.CreateParams;
            parameters.ExStyle |= WS_EX_TOOLWINDOW;
            return parameters;
        }
    }

    protected override void OnPaint(PaintEventArgs e)
    {
        var g = e.Graphics;
        g.SmoothingMode = SmoothingMode.AntiAlias;
        g.TextRenderingHint = System.Drawing.Text.TextRenderingHint.ClearTypeGridFit;
        using (var edge = new Pen(_hover ? Accent : Edge, Math.Max(1, S(1))))
            g.DrawRectangle(edge, 0, 0, Width - 1, Height - 1);

        // A short row (the popup's) gets one line: icon, name, and the hint at the right while there's room.
        var oneLine = Height < S(56);
        var iconSize = oneLine ? Math.Clamp(Height - S(16), S(16), S(32)) : S(32);
        var iconBox = new Rectangle(oneLine ? S(10) : S(14), (Height - iconSize) / 2, iconSize, iconSize);
        if (_icon is not null) g.DrawIcon(_icon, iconBox);

        var textLeft = iconBox.Right + (oneLine ? S(10) : S(12));
        var textWidth = Width - textLeft - S(12);
        var flags = TextFormatFlags.Left | TextFormatFlags.SingleLine | TextFormatFlags.EndEllipsis | TextFormatFlags.NoPrefix;
        const string hint = "Drag to a folder or app";
        if (oneLine)
        {
            var center = TextFormatFlags.VerticalCenter;
            var hintWidth = TextRenderer.MeasureText(g, hint, _hintFont, Size.Empty, TextFormatFlags.SingleLine | TextFormatFlags.NoPrefix).Width;
            var withHint = textWidth - hintWidth - S(12) >= S(90);
            var nameWidth = withHint ? textWidth - hintWidth - S(12) : textWidth;
            TextRenderer.DrawText(g, Path.GetFileName(_path), _nameFont, new Rectangle(textLeft, 0, nameWidth, Height), Primary, flags | center);
            if (withHint)
                TextRenderer.DrawText(g, hint, _hintFont, new Rectangle(Width - S(12) - hintWidth, 0, hintWidth, Height), Secondary, flags | center);
            return;
        }

        TextRenderer.DrawText(g, Path.GetFileName(_path), _nameFont, new Rectangle(textLeft, S(12), textWidth, S(20)), Primary, flags);
        TextRenderer.DrawText(g, hint, _hintFont, new Rectangle(textLeft, S(33), textWidth, S(18)), Secondary, flags);
    }

    protected override void OnMouseEnter(EventArgs e)
    {
        base.OnMouseEnter(e);
        _hover = true;
        Invalidate();
    }

    protected override void OnMouseLeave(EventArgs e)
    {
        base.OnMouseLeave(e);
        _hover = false;
        Invalidate();
    }

    protected override void OnMouseDown(MouseEventArgs e)
    {
        base.OnMouseDown(e);
        if (e.Button == MouseButtons.Left) _pressedAt = e.Location;
    }

    protected override void OnMouseUp(MouseEventArgs e)
    {
        base.OnMouseUp(e);
        _pressedAt = null;
    }

    protected override void OnMouseMove(MouseEventArgs e)
    {
        base.OnMouseMove(e);
        RestartIdle();
        if (_pressedAt is not { } start || e.Button != MouseButtons.Left) return;
        var drag = SystemInformation.DragSize;
        if (Math.Abs(e.X - start.X) < drag.Width / 2 && Math.Abs(e.Y - start.Y) < drag.Height / 2) return;
        _pressedAt = null;
        StartDrag();
    }

    private void StartDrag()
    {
        // Nothing here touches the disk: the UI thread is the tray's, and a share that hangs would freeze it. A file gone
        // since the tile opened makes the drop fail in the target, which is all that can happen.
        _dragging = true;
        _escapePressed = false;
        DragDropEffects effect;
        try
        {
            var data = new DataObject(DataFormats.FileDrop, new[] { _path });
            effect = DoDragDrop(data, DragDropEffects.Copy | DragDropEffects.Move | DragDropEffects.Link);
        }
        finally
        {
            _dragging = false;
        }

        // Owner decision (review of #69, item 9): Copy, Move and Link stay offered. Only Explorer-style optimized moves
        // (the target moves the file itself) are followed; a target that copies, reports Move and expects the source to
        // delete gets a copy, and the original stays. A target that moves the file later than the follow-up's short
        // looks after a None effect (z.ai #7) isn't followed either; the start-up check then gives the missing-file note.
        // The Host looks at the file off this thread: after a Move, or Explorer's optimized move that reports None while
        // the file is gone, it follows the file (HostController.FollowDraggedFile) and closes this tile when it left.
        _dragEnded(this, _identity, effect);
        if (effect != DragDropEffects.None || _escapePressed || _closeAfterDrag) Close();
        else RestartIdle();
    }

    /// <summary>Esc during the OLE drag cancels it (the default); the tile then closes too.</summary>
    protected override void OnQueryContinueDrag(QueryContinueDragEventArgs e)
    {
        base.OnQueryContinueDrag(e);
        if (e.EscapePressed) _escapePressed = true;
    }

    /// <summary>Closes now, or right after a drag still running inside <see cref="Control.DoDragDrop"/> returns.</summary>
    public void CloseSoon()
    {
        if (IsDisposed) return;
        if (_dragging) _closeAfterDrag = true;
        else Close();
    }

    private void RestartIdle()
    {
        _idle.Stop();
        _idle.Start();
    }

    protected override void OnKeyDown(KeyEventArgs e)
    {
        base.OnKeyDown(e);
        if (e.KeyCode == Keys.Escape) CloseSoon();
    }

    protected override void OnActivated(EventArgs e)
    {
        base.OnActivated(e);
        _wasActive = true;
    }

    protected override void OnDeactivate(EventArgs e)
    {
        base.OnDeactivate(e);
        if (!_wasActive || Environment.TickCount64 - _shownAt < (long)DeactivateGrace.TotalMilliseconds) return;
        // A click elsewhere closes the tile; not while a drag runs, as the drop target may take the focus then.
        // Checked again when the close runs: a drag may have started in between.
        if (!_dragging) BeginInvoke(() => { if (!_dragging && !IsDisposed) Close(); });
    }

    protected override void Dispose(bool disposing)
    {
        if (disposing)
        {
            _idle.Dispose();
            _icon?.Dispose();
            _nameFont.Dispose();
            _hintFont.Dispose();
        }
        base.Dispose(disposing);
    }

    private static uint DpiOf(Point point)
    {
        try
        {
            var monitor = MonitorFromPoint(point, 2 /* MONITOR_DEFAULTTONEAREST */);
            return GetDpiForMonitor(monitor, 0 /* MDT_EFFECTIVE_DPI */, out var dpi, out _) == 0 && dpi > 0 ? dpi : 96;
        }
        catch (Exception ex) when (ex is DllNotFoundException or EntryPointNotFoundException)
        {
            return 96;
        }
    }

    [DllImport("user32.dll")]
    private static extern IntPtr MonitorFromPoint(Point point, uint flags);

    [DllImport("shcore.dll")]
    private static extern int GetDpiForMonitor(IntPtr monitor, int dpiType, out uint dpiX, out uint dpiY);

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool SetForegroundWindow(IntPtr window);
}
