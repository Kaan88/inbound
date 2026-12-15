using System.Diagnostics;
using System.Globalization;
using System.Text.Json;
using DownloadManager.Contracts;

CultureInfo.DefaultThreadCurrentCulture = CultureInfo.InvariantCulture;
if (args.Length == 0 || args[0] == "--help")
{
    Console.WriteLine("WinUiBenchmark.exe <DownloadManager.Desktop.WinUI.exe> [--rust-sha256 HASH] [--at X Y] [--graph-off] [--full-history] [--vary-rate]");
    return args.Length == 0 ? 2 : 0;
}

try
{
    (int X, int Y)? at = null;
    bool graph = true;
    bool fullHistory = false, varyRate = false;
    string? rustHash = null;
    for (int i = 1; i < args.Length; i++)
    {
        if (args[i] == "--at" && i + 2 < args.Length)
            at = (int.Parse(args[++i]), int.Parse(args[++i]));
        else if (args[i] == "--graph-off") graph = false;
        else if (args[i] == "--full-history") fullHistory = true;
        else if (args[i] == "--vary-rate") varyRate = true;
        else if (args[i] == "--rust-sha256" && i + 1 < args.Length) rustHash = args[++i];
        else throw new ArgumentException($"Unknown or incomplete argument: {args[i]}");
    }

    string exe = Path.GetFullPath(args[0]);
    bool rust = rustHash != null;
    var binary = File.ReadAllBytes(exe);
    if (!Path.GetFileName(exe).Equals("DownloadManager.Desktop.WinUI.exe", StringComparison.OrdinalIgnoreCase))
        throw new ArgumentException("Expected the desktop executable.");
    bool apphost = binary.AsSpan().IndexOf("DownloadManager.Desktop.WinUI.dll\0"u8) >= 0;
    if (rust && (apphost || !Convert.ToHexString(System.Security.Cryptography.SHA256.HashData(binary))
        .Equals(rustHash, StringComparison.OrdinalIgnoreCase)))
        throw new ArgumentException("Expected the hash-pinned Rust preview.");
    if (!rust && (!apphost || !File.Exists(Path.ChangeExtension(exe, ".pri")) || !File.Exists(Path.ChangeExtension(exe, ".dll"))))
        throw new ArgumentException("Expected the genuine WinUI .NET apphost with adjacent .dll and .pri.");

    WindowProbe.UsePhysicalPixels();
    var root = Directory.CreateTempSubdirectory("inbound-winui-bench-");
    try
    {
        Environment.SetEnvironmentVariable("DOWNLOADMANAGER_INSTANCE", Guid.NewGuid().ToString("N"));
        Environment.SetEnvironmentVariable("DOWNLOADMANAGER_DATA", root.FullName);
        File.WriteAllText(Path.Combine(root.FullName, "ui-state.json"), JsonSerializer.Serialize(new
        {
            windowWidth = 2400, windowHeight = 1500, theme = "Dark", category = "all",
            sortKey = "added", sortAscending = false, showSpeedGraph = graph, speedGraphExpanded = true,
            extensionHintDone = true, whatsNewSeen = Protocol.HostVersion
        }));
        if (rust)
        {
            File.WriteAllText(Path.Combine(root.FullName, "rust-layout-local.json"), JsonSerializer.Serialize(new
            {
                graph, extensionHintDone = true, seenVersion = Protocol.HostVersion,
                folded = new[] { "all", "unf", "tor" },
                table = new { version = 2, widths = Enumerable.Repeat(new { }, 3),
                    toggles = Enumerable.Repeat(Array.Empty<string>(), 3),
                    sorts = Enumerable.Repeat(new object?[] { null, false }, 3),
                    expanded = Array.Empty<string>(), torrents = Array.Empty<string>() }
            }));
        }
        Console.WriteLine($"Client={(rust ? "Rust" : "WinUI")} graph={graph} fullHistory={fullHistory} varyRate={varyRate}");
        // HostLauncher checks existence, not ownership. Keep this handle open until the child is gone.
        using var mutex = new Mutex(false, PipeNames.MutexName(), out bool created);
        if (!created) throw new InvalidOperationException("Unexpected instance collision.");
        using var replay = new Replay(root.FullName, rust, fullHistory, varyRate);
        using var timeout = new CancellationTokenSource(TimeSpan.FromMinutes(2));
        Console.CancelKeyPress += (_, e) => { e.Cancel = true; timeout.Cancel(); };
        var serving = replay.ServeAsync(timeout.Token);
        using var app = Process.Start(new ProcessStartInfo(exe)
        {
            UseShellExecute = false, WorkingDirectory = Path.GetDirectoryName(exe)!,
            ArgumentList = { UiArguments.ShowJob, replay.Selected.ToString() }
        }) ?? throw new InvalidOperationException("Cannot start WinUI.");
        try
        {
            var trace = Path.Combine(root.FullName, "logs", "ui-trace.log");
            var startup = Stopwatch.StartNew();
            while (true)
            {
                app.Refresh();
                if (app.HasExited) throw new InvalidOperationException($"WinUI exited: {app.ExitCode}.");
                if (serving.IsCompleted) await serving;
                if (rust && replay.Ready && app.MainWindowHandle != 0) break;
                if (!rust && replay.Ready && app.MainWindowHandle != 0 && File.Exists(trace))
                {
                    using var reader = new StreamReader(File.Open(trace, FileMode.Open, FileAccess.Read, FileShare.ReadWrite));
                    var log = reader.ReadToEnd();
                    if (log.Contains("First frame with the list"))
                    {
                        if (!log.Contains("First snapshot applied: 500 jobs, 500 rows"))
                            throw new InvalidOperationException("First snapshot did not display 500 rows.");
                        break;
                    }
                }
                if (startup.Elapsed.TotalSeconds > 40) throw new TimeoutException("Waiting for the replay client and initial reads.");
                await Task.Delay(100, timeout.Token);
            }

            using var window = new WindowProbe(app);
            await window.PositionAsync(at, timeout.Token);
            await Task.Delay(4000, timeout.Token); // Let --show-job's two-second highlight and DPI layout settle.
            await MeasureAsync(window, replay, serving, graph, timeout.Token);
        }
        finally
        {
            if (!app.HasExited && (!app.CloseMainWindow() || !app.WaitForExit(3000)))
            {
                if (!app.HasExited) app.Kill();
                app.WaitForExit();
            }
            await timeout.CancelAsync();
            try { await serving; }
            catch (Exception) when (app.HasExited) { } // Closing the window ends both pipes.
        }
    }
    finally { root.Delete(recursive: true); }
    return 0;
}
catch (Exception error)
{
    Console.Error.WriteLine($"INVALID: {error.Message}");
    return 1;
}

static async Task MeasureAsync(WindowProbe window, Replay replay, Task serving, bool graph, CancellationToken token)
{
    var idle = new List<Counters>();
    var active = new List<Counters>();
    double worstLate = 0;
    var historyReads = new List<int>();
    for (int round = 1; round <= 3; round++)
    {
        idle.Add(await PhaseAsync(false));
        active.Add(await PhaseAsync(true));
    }
    if (replay.Batches != 30) throw new InvalidDataException("Incomplete replay.");
    Console.WriteLine($"Global history replies per frozen/active interval: {string.Join(", ", historyReads)}");
    if (replay.RequiresSparkline && historyReads.Any(n => n == 0))
        throw new InvalidDataException("Rust stopped refreshing global history during replay.");
    Console.WriteLine($"500/5 2400x1500 graph={graph} 3x5s focused 30 batches/150 events max_late={worstLate:F1}ms");
    Report("idle/5s", idle, 1);
    Report("active/update", active, 10);

    async Task<Counters> PhaseAsync(bool updating)
    {
        window.Check();
        int reads = replay.GlobalReads;
        var before = window.Read();
        var clock = Stopwatch.StartNew();
        for (int tick = 0; tick <= 10; tick++)
        {
            int due = tick * 500;
            while (clock.Elapsed.TotalMilliseconds < due)
            {
                await Task.Delay(Math.Clamp(due - (int)clock.ElapsedMilliseconds, 1, 25), token);
                window.Check();
                if (serving.IsCompleted) await serving;
            }
            if (updating && tick < 10) await replay.TickAsync(token);
            double late = clock.Elapsed.TotalMilliseconds - due;
            worstLate = Math.Max(worstLate, late);
            if (late > 100) throw new TimeoutException($"Missed replay deadline by {late:F1} ms.");
        }
        var after = window.Read();
        historyReads.Add(replay.GlobalReads - reads);
        return new(after.ProcessTime - before.ProcessTime, after.UiTime - before.UiTime,
            after.ProcessCycles - before.ProcessCycles, after.UiCycles - before.UiCycles);
    }
}

static void Report(string phase, List<Counters> samples, int divisor)
{
    string Pair(Func<Counters, double> value)
    {
        var ordered = samples.Select(value).Order().ToArray();
        return $"{ordered[1] / divisor:F3}/{ordered[2] / divisor:F3}";
    }
    Console.WriteLine($"{phase} median/worst CPU ms process={Pair(c => c.ProcessTime / 10000d)} " +
        $"UI={Pair(c => c.UiTime / 10000d)} Mcycles process={Pair(c => c.ProcessCycles / 1e6)} UI={Pair(c => c.UiCycles / 1e6)}");
}
