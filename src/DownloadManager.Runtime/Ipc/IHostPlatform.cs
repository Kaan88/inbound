using DownloadManager.Contracts;

namespace DownloadManager.Runtime.Ipc;

/// <summary>
/// What the machine the Host runs on can do for a client. The desktop Host can do all of it; a headless server
/// has no window to open, no dialog to show and no installer to run, and its commands answer that instead.
/// </summary>
public sealed record PlatformCapabilities
{
    /// <summary><c>host.openUi</c> opens a window, and an update's download shows its progress window.</summary>
    public bool SupportsOpenUi { get; init; }

    /// <summary><c>host.pickFolder</c> shows a folder dialog to the person at the machine.</summary>
    public bool SupportsFolderPicker { get; init; }

    /// <summary>A tray icon is there. The hello lists <c>tray</c> only then.</summary>
    public bool SupportsTray { get; init; }

    /// <summary>
    /// MAC.6: the Host sees a costly network (a phone hotspot, Low Data Mode) and Low Power Mode, so
    /// <c>pauseOnCostlyNetworkOrLowPower</c> does something. The hello lists <c>savingPauses</c> only then.
    /// </summary>
    public bool SupportsSavingPauses { get; init; }

    /// <summary><c>host.shutdown</c> ends the process. A server's lifetime belongs to its service manager.</summary>
    public bool SupportsShutdown { get; init; }

    /// <summary>
    /// The platform can tell metered networks apart and reports them (<c>DownloadManagerService.SetNetworkMeteredAsync</c>), so
    /// <c>downloadOnlyOnUnmeteredNetwork</c> means something. Only the phone; desktop and server leave it off.
    /// </summary>
    public bool SupportsMeteredNetworkRule { get; init; }

    /// <summary>The platform reports charging and battery saver before initialization and on changes.</summary>
    public bool SupportsQueueConditions { get; init; }

    /// <summary>The platform consumes queue-finished notices and can show a summary notification.</summary>
    public bool SupportsQueueCompletionNotifications { get; init; }

    /// <summary><c>update.*</c> check, download and install the signed Windows installer.</summary>
    public bool SupportsUpdater { get; init; }

    /// <summary>
    /// A client may change what the Host runs or trusts: <c>settings.update</c>'s <c>postDownloadCommand</c>,
    /// <c>updateManifestUrl</c>, <c>updatePublicKey</c> and <c>allowSystemCompletionActions</c>, and a
    /// download's completion program in <c>job.update</c>. The desktop pipe admits only the user who could start those
    /// programs anyway. A network transport's client can't be assumed to be that person, so a server leaves this off
    /// and those changes are refused; the rest of the settings still apply.
    /// </summary>
    public bool SupportsProgramSettings { get; init; }

    /// <summary>
    /// Folders on the Host's own disk can be listed and created for a client that can't show a dialog there:
    /// <c>folders.browse</c> and <c>folders.create</c>, under the server's allowed roots only (<see cref="FolderBrowser"/>).
    /// The hello then offers <c>folders</c>.
    /// </summary>
    public bool SupportsFolderBrowse { get; init; }

    /// <summary>
    /// What a finished download or schedule may do on this machine may be set: open the file, a system action (shut
    /// down, sleep, exit), and a schedule's when-done actions. The server runs none of these, and a browser on another
    /// device may not set them on the desktop (they would run as this machine's user).
    /// </summary>
    public bool SupportsCompletionActions { get; init; }

    /// <summary>
    /// EXT.R11: <c>job.reveal</c> shows a download's file in this machine's file manager. Only where the person at the
    /// machine is the client's user: the desktop Host, never a server or a web session (the window would open on a
    /// screen nobody asking can see).
    /// </summary>
    public bool SupportsReveal { get; init; }

    /// <summary>
    /// Issue #68: <c>job.drag</c> shows a drag tile for a download's file on this machine's screen. Only the Windows
    /// desktop Host so far; the hello lists <c>fileDrag</c> when on.
    /// </summary>
    public bool SupportsFileDrag { get; init; }

    /// <summary>The hello's <c>hostKind</c> (<see cref="HostKinds"/>). Null leaves it out.</summary>
    public string? HostKind { get; init; }

    /// <summary>
    /// The desktop Host: a window, a dialog, a tray, an exit, the updater, the program settings and the completion
    /// actions, and no folder listing.
    /// </summary>
    public static PlatformCapabilities Desktop { get; } = new()
    {
        SupportsOpenUi = true,
        SupportsFolderPicker = true,
        SupportsTray = true,
        SupportsShutdown = true,
        SupportsUpdater = true,
        SupportsProgramSettings = true,
        SupportsCompletionActions = true,
        SupportsReveal = true,
        SupportsFileDrag = true,
        HostKind = HostKinds.Windows,
    };
}

/// <summary>The machine-side actions behind a few commands. Replaces the Host's own <c>IHostController</c>.</summary>
public interface IHostPlatform
{
    PlatformCapabilities Capabilities { get; }

    /// <summary>Opens the frontend, at <paramref name="page"/> when one is named. Only called when <see cref="PlatformCapabilities.SupportsOpenUi"/>.</summary>
    void OpenUi(string? page = null);

    /// <summary>
    /// EXT.R12: opens the main window at <paramref name="jobId"/>, selected and briefly highlighted. The dispatcher has
    /// checked the download is on the list. Only called when <see cref="PlatformCapabilities.SupportsOpenUi"/>; a platform
    /// that can't name a row opens the main window.
    /// </summary>
    void ShowJob(Guid jobId) => OpenUi();

    /// <summary>Ends the process soon after. Only called when <see cref="PlatformCapabilities.SupportsShutdown"/>.</summary>
    void RequestShutdown();

    /// <summary>Only called when <see cref="PlatformCapabilities.SupportsFolderPicker"/>.</summary>
    Task<FolderPickResult> PickFolderAsync(string? initialPath, CancellationToken cancellationToken);

    /// <summary>
    /// EXT.R11: shows <paramref name="path"/> selected in the file manager, or its folder when the file is gone. The
    /// dispatcher has checked that one of them exists. Only called when <see cref="PlatformCapabilities.SupportsReveal"/>.
    /// </summary>
    void RevealFile(string path) => throw new NotSupportedException("Showing files is not available here.");

    /// <summary>
    /// EXT.R13: opens <paramref name="path"/>, an existing file the dispatcher has checked is not a program, with its
    /// program, or an existing folder in the file manager. May block while Windows asks about the file (its security
    /// warning), so the dispatcher calls it off its thread. Only called when <see cref="PlatformCapabilities.SupportsReveal"/>.
    /// </summary>
    void OpenFile(string path) => throw new NotSupportedException("Opening files is not available here.");

    /// <summary>
    /// Issue #68: shows a drag tile for <paramref name="path"/>, download <paramref name="jobId"/>'s existing file the
    /// dispatcher has checked, over <paramref name="row"/> (the popup row, see <see cref="DragTilePlacement"/>) when given and on a
    /// monitor, else near the pointer; the user drags the file from it. Returns once the tile is shown (not when
    /// it closes). After a drop the platform follows a moved file itself (<c>DownloadManagerService.FollowDraggedFileAsync</c>).
    /// Only called when <see cref="PlatformCapabilities.SupportsFileDrag"/>.
    /// </summary>
    Task ShowDragTileAsync(Guid jobId, string path, DragTileRow? row, CancellationToken cancellationToken) =>
        throw new NotSupportedException("Dragging files is not supported on this system.");

    /// <summary>
    /// T10: opens the window's torrent dialog with these finished .torrent files (full paths), as the Explorer association
    /// does: one launch of the window with <c>--open-torrent</c> before each path, which a running window takes over
    /// (<see cref="TorrentFileOffers"/> batches them). Only called when <see cref="PlatformCapabilities.SupportsOpenUi"/>.
    /// </summary>
    void OpenTorrentFiles(IReadOnlyList<string> paths) => throw new NotSupportedException("Opening the torrent dialog is not available here.");
}

/// <summary>The window pages <see cref="IHostPlatform.OpenUi"/> knows. Any other text opens the main window.</summary>
public static class UiPages
{
    /// <summary>Options.</summary>
    public const string Settings = "settings";

    /// <summary>An update's progress window; the Host opens it itself, never for a client.</summary>
    public const string UpdateProgress = "update-progress";

    /// <summary>UI.R40: the main window's Check for Updates dialog; the tray's update entries open it, never a client.</summary>
    public const string Updates = "updates";

    /// <summary>The page as the window's command line names it, or null for one it doesn't know.</summary>
    public static string? Known(string? page) => page?.Trim().ToLowerInvariant() switch
    {
        Settings => Settings,
        UpdateProgress => UpdateProgress,
        Updates => Updates,
        _ => null,
    };
}
