using System.Diagnostics;
using System.Drawing;
using DownloadManager.Contracts;
using DownloadManager.Runtime;
using DownloadManager.Runtime.Ipc;
using DownloadManager.Tray;

namespace DownloadManager.Host;

public sealed class HostController : IHostPlatform
{
    private readonly DownloadManagerService _service;
    private readonly FileLogger _log;
    private int _folderPickerOpen;
    private bool _exitRequested;

    public HostController(DownloadManagerService service, FileLogger log)
    {
        _service = service;
        _log = log;
    }

    /// <summary>The desktop Host has a window, a folder dialog, a tray, an exit and the updater.</summary>
    public PlatformCapabilities Capabilities => PlatformCapabilities.Desktop;

    public SynchronizationContext? UiContext { get; set; }
    public bool UiAvailable { get; private set; }

    public void OpenUi(string? page = null) => LaunchUi(page, null);

    internal void OpenComparisonWinUi()
    {
        if (TrayComparison.FindWinUi(AppContext.BaseDirectory) is { } executable)
            StartUi(executable, []);
    }

    public void OpenDownload(Guid jobId) => LaunchUi(null, jobId);

    public void OpenPackage(Guid packageId) => LaunchUi(null, null, packageId);

    /// <summary>T10: the torrent dialog for finished .torrent downloads, through the window's <c>--open-torrent</c>.</summary>
    public void OpenTorrentFiles(IReadOnlyList<string> paths)
    {
        foreach (var launch in TorrentFileOffers.Launches(paths)) LaunchUi(null, null, arguments: TorrentFileOffers.Arguments(launch));
    }

    /// <summary>EXT.R12: the main window, at this download.</summary>
    public void ShowJob(Guid jobId) => LaunchUi(null, null, showJobId: jobId);

    public Task<FolderPickResult> PickFolderAsync(string? initialPath, CancellationToken cancellationToken)
    {
        var context = UiContext;
        if (context is null)
            return Task.FromResult(new FolderPickResult { Error = "The desktop Host is not ready. Try again." });
        if (Interlocked.CompareExchange(ref _folderPickerOpen, 1, 0) != 0)
            return Task.FromResult(new FolderPickResult { Error = "A folder selection dialog is already open." });
        var completion = new TaskCompletionSource<FolderPickResult>(TaskCreationOptions.RunContinuationsAsynchronously);
        context.Post(_ =>
        {
            try
            {
                if (cancellationToken.IsCancellationRequested)
                {
                    completion.TrySetCanceled(cancellationToken);
                    return;
                }
                using var picker = new FolderBrowserDialog
                {
                    Description = "Choose the destination for this download",
                    UseDescriptionForTitle = true,
                    ShowNewFolderButton = true,
                };
                var startingPath = string.IsNullOrWhiteSpace(initialPath)
                    ? _service.GetSettings().DefaultDownloadDirectory
                    : initialPath;
                if (Directory.Exists(startingPath)) picker.InitialDirectory = startingPath;
                // UI.B24: the Host has no window of its own, and a dialog without an owner opened behind the browser
                // that asked for it. Owned by a hidden topmost window, the dialog is topmost too and opens in front;
                // the browser's native host allowed this process the foreground (NativeBridgePolicy.ShowsWindow).
                using var owner = DialogOwner();
                owner.Show();
                owner.Activate();
                var accepted = picker.ShowDialog(owner) == DialogResult.OK;
                completion.TrySetResult(new FolderPickResult
                {
                    Ok = true, Cancelled = !accepted, Path = accepted ? picker.SelectedPath : null,
                });
            }
            catch (Exception ex)
            {
                completion.TrySetResult(new FolderPickResult { Error = ex.Message });
            }
            finally
            {
                Interlocked.Exchange(ref _folderPickerOpen, 0);
            }
        }, null);
        return completion.Task.WaitAsync(cancellationToken);
    }

    [System.Runtime.InteropServices.DllImport("user32.dll")]
    private static extern bool AllowSetForegroundWindow(int processId);

    /// <summary>An invisible topmost window at the middle of the screen the pointer is on, for a dialog to be owned by.</summary>
    private static Form DialogOwner()
    {
        var area = Screen.FromPoint(Cursor.Position).WorkingArea;
        return new Form
        {
            FormBorderStyle = FormBorderStyle.None,
            ShowInTaskbar = false,
            TopMost = true,
            Opacity = 0,
            StartPosition = FormStartPosition.Manual,
            Size = new Size(1, 1),
            Location = new Point(area.Left + area.Width / 2, area.Top + area.Height / 3),
            Text = "Inbound Download Manager",
        };
    }

    private void LaunchUi(string? page, Guid? jobId, Guid? packageId = null, IReadOnlyList<string>? arguments = null, Guid? showJobId = null)
    {
        var executable = FindUiExecutable();
        if (executable is null)
        {
            MessageBox.Show(
                "The desktop frontend was not found next to the host.\r\n\r\n" +
                "Build/publish DownloadManager.Desktop.WinUI and place it in the host directory.",
                "Inbound Download Manager",
                MessageBoxButtons.OK,
                MessageBoxIcon.Warning);
            return;
        }

        // Each argument on its own, and a page only when the window knows it: the page can come from a client's
        // host.openUi, and loose text would add arguments of its own (report 3, L2).
        arguments ??= showJobId is { } shown ? [UiArguments.ShowJob, shown.ToString("D")] :
            packageId is { } package ? ["--package", package.ToString("D")] :
            jobId is { } id ? ["--job", id.ToString("D")] :
            UiPages.Known(page) is { } known ? ["--page", known] : [];
        StartUi(executable, arguments);
    }

    private void StartUi(string executable, IReadOnlyList<string> arguments)
    {
        try
        {
            // The tray click gave the Host the foreground; pass it on so the window comes to the front (UI.B4).
            AllowSetForegroundWindow(-1);
            var start = new ProcessStartInfo
            {
                FileName = executable,
                UseShellExecute = false,
                // Not app\: what a window opens inherits this, and it would hold that folder (see Program.LeaveProgramFolder).
                WorkingDirectory = Environment.CurrentDirectory,
            };
            foreach (var argument in arguments) start.ArgumentList.Add(argument);
            Process.Start(start);
            _log.Info($"Opened desktop UI '{executable}'.");
        }
        catch (Exception ex)
        {
            _log.Error($"Could not open the desktop UI: {ex.Message}");
            MessageBox.Show($"Could not open the desktop UI:\r\n{ex.Message}",
                "Inbound Download Manager", MessageBoxButtons.OK, MessageBoxIcon.Error);
        }
    }

    /// <summary>EXT.R11: Explorer with the file selected, or the folder. A failure to start Explorer throws, and the client is told so.</summary>
    public void RevealFile(string path)
    {
        using var _ = ShellActions.Start(ShellActions.RevealFile(path));
    }

    /// <summary>
    /// EXT.R13: the file with its program, or a folder in Explorer. The native host allowed the Host the foreground first,
    /// so the program's window (or Windows' security warning for a file from the web) can come in front of the browser.
    /// </summary>
    public void OpenFile(string path)
    {
        using var _ = ShellActions.Start(Directory.Exists(path) ? ShellActions.OpenFolder(path) : ShellActions.OpenFile(path));
    }

    /// <summary>
    /// Issue #68: the drag tile for <paramref name="path"/>, on the tray's STA thread (OLE drag needs it). Done once the
    /// tile is shown. The native host allowed this process the foreground first, so the tile comes in front of the browser.
    /// </summary>
    public Task ShowDragTileAsync(Guid jobId, string path, DragTileRow? row, CancellationToken cancellationToken)
    {
        var context = UiContext;
        if (context is null) throw new InvalidOperationException("The desktop Host is not ready. Try again.");
        // Review of #69, item 6: the disk is read here, off the tray's UI thread (the dispatcher calls this from a worker).
        Icon? icon = null;
        try { icon = Icon.ExtractAssociatedIcon(path); }
        catch (Exception ex) when (ex is ArgumentException or IOException or UnauthorizedAccessException) { icon = null; }
        // Who the file is before any drop, so a move can be followed to its new place afterwards.
        var identity = MovedFileFinder.Capture(path);
        var shown = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        context.Post(_ =>
        {
            try
            {
                // Checked right before showing: the request may have timed out (review of #69, item 5).
                if (cancellationToken.IsCancellationRequested)
                {
                    icon?.Dispose();
                    shown.TrySetCanceled(cancellationToken);
                    return;
                }
                DragTile.ShowFor(path, icon, identity, row, (tile, captured, effect) => FollowDraggedFile(jobId, path, tile, captured, effect));
                shown.TrySetResult();
            }
            catch (Exception ex)
            {
                _log.Error($"Could not show the drag tile: {ex.Message}");
                shown.TrySetException(ex);
            }
        }, null);
        return shown.Task;
    }

    /// <summary>
    /// Issue #68: after a drop, off the UI thread, looks whether the file left its place. When the drop said Move or
    /// the file is gone, the job follows it on the same volume (<see cref="DownloadManagerService.FollowDraggedFileAsync"/>),
    /// or gets the missing-file note when it went to another volume or the Recycle Bin; a tile still open for a file that
    /// left is closed. A failure is only logged.
    /// </summary>
    private void FollowDraggedFile(Guid jobId, string path, DragTile tile, FileIdentity? identity, DragDropEffects effect)
    {
        var context = UiContext;
        _ = Task.Run(async () =>
        {
            try
            {
                var moved = effect.HasFlag(DragDropEffects.Move);
                var gone = !File.Exists(path);
                if (gone && effect == DragDropEffects.None) context?.Post(_ => tile.CloseSoon(), null);
                if (!moved && !gone) return;
                var result = await _service.FollowDraggedFileAsync(jobId, identity, moved).ConfigureAwait(false);
                if (!result.Ok) _log.Warn($"After a drag, the download's file could not be followed: {result.Error}");
            }
            catch (Exception ex)
            {
                _log.Error($"After a drag, the download's file could not be followed: {ex.Message}");
            }
        });
    }

    public void RequestShutdown()
    {
        _log.Info("Exit requested from the tray or IPC.");

        // Written before UiContext is read, and Program sets UiContext before reading this, so one of the two always sees the other.
        Volatile.Write(ref _exitRequested, true);
        UiContext?.Post(_ => Application.ExitThread(), null);
    }

    /// <summary>An exit came before there was a message loop for it to end, as a client can ask as soon as the pipe is open.</summary>
    public bool ExitWasRequested => Volatile.Read(ref _exitRequested);

    internal static string? FindUiExecutable()
    {
        var candidates = new[]
        {
            Path.Combine(AppContext.BaseDirectory, "DownloadManager.Desktop.WinUI.exe"),
            Path.Combine(AppContext.BaseDirectory, "desktop", "DownloadManager.Desktop.WinUI.exe"),
            Path.Combine(AppContext.BaseDirectory, "..", "DownloadManager.Desktop.WinUI.exe"),
        };

        return candidates.Select(Path.GetFullPath).FirstOrDefault(File.Exists);
    }
}
