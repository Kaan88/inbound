using System.Text.Json;
using DownloadManager.Contracts;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Windows.Graphics;

namespace DownloadManager.Desktop.WinUI;

/// <summary>
/// Remembers where each kind of window was last placed. Kept in its own file (not ui-state.json)
/// because progress windows run in separate processes; each save re-reads the file and changes
/// only its own key, so windows never overwrite one another's placement or the main UI state.
/// </summary>
internal static class WindowPlacement
{
    private sealed record Placement(int X, int Y, int Width, int Height, bool Maximized);

    private static readonly JsonSerializerOptions Options = new(JsonSerializerDefaults.Web) { WriteIndented = true };

    private static string FilePath
    {
        get
        {
            var isolated = Environment.GetEnvironmentVariable("DOWNLOADMANAGER_DATA");
            return Path.Combine(string.IsNullOrWhiteSpace(isolated) ? AppFolders.DataRoot() : isolated, "window-placement.json");
        }
    }

    /// <summary>
    /// Restores the window's last position (and size when <paramref name="restoreSize"/>) if it
    /// is still on a connected display, then saves placement whenever the window moves or resizes.
    /// Windows whose height follows their content keep only their position.
    /// </summary>
    public static void Track(Window window, string key, bool restoreSize = true)
    {
        var appWindow = window.AppWindow;
        if (Load().TryGetValue(key, out var saved) && IsVisible(saved))
        {
            if (restoreSize && saved.Width >= 200 && saved.Height >= 150)
            {
#if HAS_UNO
                // Uno has no MoveAndResize, and before the window is shown it keeps only the first size it is given. A
                // placement saved on a bigger screen is cut down to this one and moved onto it.
                void Restore(object sender, WindowActivatedEventArgs args)
                {
                    window.Activated -= Restore;
                    var probe = Probe(saved);
                    var (x, y, size) = WindowSizeRules.OnScreen(saved.X, saved.Y, saved.Width, saved.Height, UnoScreens.WorkArea(probe.X, probe.Y));
                    // Never smaller than the window's minimum: a size saved while macOS windows opened at half size
                    // (fixed since) came back that small. The minimum is in points on macOS, in pixels elsewhere.
                    if (appWindow.Presenter is OverlappedPresenter { PreferredMinimumWidth: { } minWidth, PreferredMinimumHeight: { } minHeight })
                    {
                        var toPixels = OperatingSystem.IsMacOS() ? UnoScreens.Scale() : 1;
                        size = new PixelSize(Math.Max(size.Width, (int)Math.Round(minWidth * toPixels)), Math.Max(size.Height, (int)Math.Round(minHeight * toPixels)));
                    }
                    appWindow.Move(new PointInt32 { X = x, Y = y });
                    appWindow.Resize(new SizeInt32 { Width = size.Width, Height = size.Height });
                }
                window.Activated += Restore;
#else
                appWindow.MoveAndResize(new RectInt32 { X = saved.X, Y = saved.Y, Width = saved.Width, Height = saved.Height });
#endif
            }
            else
            {
#if HAS_UNO
                // A place saved on a bigger screen is moved onto this one.
                var probe = Probe(saved);
                var (x, y) = UnoScreens.WorkArea(probe.X, probe.Y) is { } work
                    ? WindowSizeRules.KeptInside(saved.X, saved.Y, new PixelSize(appWindow.Size.Width, appWindow.Size.Height), work.X, work.Y, work.Width, work.Height)
                    : (saved.X, saved.Y);
                appWindow.Move(new PointInt32 { X = x, Y = y });
#else
                appWindow.Move(new PointInt32 { X = saved.X, Y = saved.Y });
#endif
            }
            if (restoreSize && saved.Maximized && appWindow.Presenter is OverlappedPresenter presenter)
            {
#if HAS_UNO
                // Uno's macOS window stays ordered out until it is activated, and uno_window_activate only zooms a
                // maximized one: maximized before that, it is zoomed while hidden and never comes on screen (a window
                // zoomed by a double-click on its title bar opened invisible next time). Maximized once shown instead,
                // after Restore above, which was added to Activated first.
                if (OperatingSystem.IsMacOS())
                {
                    void Maximize(object sender, WindowActivatedEventArgs args)
                    {
                        window.Activated -= Maximize;
                        presenter.Maximize();
                    }
                    window.Activated += Maximize;
                }
                else presenter.Maximize();
#else
                presenter.Maximize();
#endif
            }
        }

        var timer = window.DispatcherQueue.CreateTimer();
        timer.Interval = TimeSpan.FromMilliseconds(600);
        timer.IsRepeating = false;
        timer.Tick += (_, _) => Save(key, appWindow);
        appWindow.Changed += (_, args) =>
        {
            if (args.DidPositionChange || args.DidSizeChange || args.DidPresenterChange) { timer.Stop(); timer.Start(); }
        };
        window.Closed += (_, _) => { timer.Stop(); Save(key, appWindow); };
    }

    // Windows moved off another of the app's windows when they opened: where to, and where from (one per process here).
    private static readonly Dictionary<ulong, (PointInt32 To, PointInt32 From)> Cascaded = new();

    /// <summary>
    /// Shows a window of which several can be open at once, each in its own process (progress, package, completion),
    /// off the app's other windows (<see cref="WindowCascade"/>, U-WL-4). Several finishing together start together,
    /// so one at a time places and shows itself, under a lock all of them share, and each sees the ones shown before it.
    /// The move is not remembered: while the window stays where it was put, the place it came from is what is saved.
    /// </summary>
    public static void ActivateCascaded(Window window)
    {
        var appWindow = window.AppWindow;
        Mutex? gate = null;
        var owned = false;
        try
        {
            gate = new Mutex(false, $"Local\\DownloadManager.UI.Cascade.{PipeNames.CurrentUserKey()}");
            try
            {
                owned = gate.WaitOne(TimeSpan.FromSeconds(3));
            }
            catch (AbandonedMutexException)
            {
                owned = true;
            }

            // On the main window's screen first; that place, not the cascade's step from it, is what is remembered.
            WindowCascade.OntoMainScreen(window);
            var from = appWindow.Position;
            WindowCascade.Apply(window);
            var to = appWindow.Position;
            if (to.X != from.X || to.Y != from.Y) Cascaded[appWindow.Id.Value] = (to, from);
            window.Activate();
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or WaitHandleCannotBeOpenedException)
        {
            window.Activate();
        }
        finally
        {
            if (owned) gate?.ReleaseMutex();
            gate?.Dispose();
        }
    }

    private static void Save(string key, AppWindow appWindow)
    {
        try
        {
            if (!appWindow.IsVisible) return;
            var presenter = appWindow.Presenter as OverlappedPresenter;
            if (presenter?.State == OverlappedPresenterState.Minimized) return;
            var maximized = presenter?.State == OverlappedPresenterState.Maximized;
            var all = Load();
            // Still where the cascade put it: the place it came from, so windows don't drift down the screen.
            var position = Cascaded.TryGetValue(appWindow.Id.Value, out var moved) && moved.To.X == appWindow.Position.X && moved.To.Y == appWindow.Position.Y
                ? moved.From
                : appWindow.Position;
            // A maximized window keeps its last normal bounds so un-maximizing restores them.
            var bounds = maximized && all.TryGetValue(key, out var previous)
                ? previous with { Maximized = true }
                : new Placement(position.X, position.Y, appWindow.Size.Width, appWindow.Size.Height, maximized);
            all[key] = bounds;
            var path = FilePath;
            Directory.CreateDirectory(Path.GetDirectoryName(path)!);
            var temp = path + "." + Environment.ProcessId + ".tmp";
            File.WriteAllText(temp, JsonSerializer.Serialize(all, Options));
            File.Move(temp, path, overwrite: true);
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or JsonException)
        {
            // Placement is a convenience; never fail a window over it.
        }
    }

    private static Dictionary<string, Placement> Load()
    {
        try
        {
            var path = FilePath;
            if (File.Exists(path))
                return JsonSerializer.Deserialize<Dictionary<string, Placement>>(File.ReadAllText(path), Options) ?? [];
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or JsonException) { }
        return [];
    }

    /// <summary>A point in the title bar of a placed window: what tells which display it is on.</summary>
    private static PointInt32 Probe(Placement placement)
        => new() { X = placement.X + Math.Min(120, Math.Max(1, placement.Width / 2)), Y = placement.Y + 16 };

    /// <summary>True when the title-bar area is on a display that is connected now.</summary>
    private static bool IsVisible(Placement placement)
    {
#if HAS_UNO
        // Uno has no DisplayArea lookups (they throw); a place off this screen is moved onto it in Track.
        return true;
#endif
        var probe = Probe(placement);
        var area = DisplayArea.GetFromPoint(probe, DisplayAreaFallback.None);
        if (area is null) return false;
        var work = area.WorkArea;
        return probe.X >= work.X && probe.X < work.X + work.Width && probe.Y >= work.Y && probe.Y < work.Y + work.Height;
    }
}
