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
    private readonly Action<DownloadManager.Runtime.FileIdentity?, bool> _dragEnded;
    private readonly Icon? _icon;
    private readonly Font _nameFont;
    private readonly Font _hintFont;
    private readonly System.Windows.Forms.Timer _idle;
    private readonly float _scale;
    private Point? _pressedAt;
    private bool _dragging;
    private bool _hover;

    /// <summary>Shows a tile for <paramref name="path"/> near the pointer, replacing any tile shown before. UI thread only.</summary>
    public static void ShowFor(string path, Action<DownloadManager.Runtime.FileIdentity?, bool> dragEnded)
    {
        _current?.Close();
        var tile = new DragTile(path, dragEnded);
        _current = tile;
        tile.FormClosed += (_, _) => { if (ReferenceEquals(_current, tile)) _current = null; };
        tile.Show();
        tile.Activate();
        SetForegroundWindow(tile.Handle);
    }

    private DragTile(string path, Action<DownloadManager.Runtime.FileIdentity?, bool> dragEnded)
    {
        _path = path;
        _dragEnded = dragEnded;
        var cursor = Cursor.Position;
        _scale = DpiOf(cursor) / 96f;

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
        try { _icon = Icon.ExtractAssociatedIcon(path); }
        catch (Exception ex) when (ex is ArgumentException or IOException or UnauthorizedAccessException) { _icon = null; }

        var size = new Size(S(300), S(64));
        // The pointer lands on the tile, a little inside its left edge, so the user can press and drag straight away.
        var area = Screen.FromPoint(cursor).WorkingArea;
        var x = Math.Clamp(cursor.X - S(32), area.Left, Math.Max(area.Left, area.Right - size.Width));
        var y = Math.Clamp(cursor.Y - size.Height / 2, area.Top, Math.Max(area.Top, area.Bottom - size.Height));
        Bounds = new Rectangle(x, y, size.Width, size.Height);

        _idle = new System.Windows.Forms.Timer { Interval = (int)IdleTime.TotalMilliseconds };
        _idle.Tick += (_, _) => { if (!_dragging) Close(); };
        _idle.Start();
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

        var iconSize = S(32);
        var iconBox = new Rectangle(S(14), (Height - iconSize) / 2, iconSize, iconSize);
        if (_icon is not null) g.DrawIcon(_icon, iconBox);

        var textLeft = iconBox.Right + S(12);
        var textWidth = Width - textLeft - S(12);
        var flags = TextFormatFlags.Left | TextFormatFlags.SingleLine | TextFormatFlags.EndEllipsis | TextFormatFlags.NoPrefix;
        TextRenderer.DrawText(g, Path.GetFileName(_path), _nameFont, new Rectangle(textLeft, S(12), textWidth, S(20)), Primary, flags);
        TextRenderer.DrawText(g, "Drag to a folder or app", _hintFont, new Rectangle(textLeft, S(33), textWidth, S(18)), Secondary, flags);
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
        if (!File.Exists(_path))
        {
            Close();
            return;
        }

        // Who the file is before the drop, so a move can be followed to its new place afterwards.
        var identity = DownloadManager.Runtime.MovedFileFinder.Capture(_path);
        _dragging = true;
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

        // A drop that moved the file (effect Move, or Explorer's optimized move that reports None while the file is gone):
        // the Host follows it off this thread (HostController.FollowDraggedFile), so the job points at the new place on the
        // same volume, or carries the missing-file note when it went elsewhere or to the Recycle Bin.
        var gone = !File.Exists(_path);
        if (effect.HasFlag(DragDropEffects.Move) || gone) _dragEnded(identity, effect.HasFlag(DragDropEffects.Move));
        if (effect != DragDropEffects.None || gone) Close();
        else RestartIdle();
    }

    private void RestartIdle()
    {
        _idle.Stop();
        _idle.Start();
    }

    protected override void OnKeyDown(KeyEventArgs e)
    {
        base.OnKeyDown(e);
        if (e.KeyCode == Keys.Escape) Close();
    }

    protected override void OnDeactivate(EventArgs e)
    {
        base.OnDeactivate(e);
        // A click elsewhere closes the tile; not while a drag runs, as the drop target may take the focus then.
        if (!_dragging) BeginInvoke(Close);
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
