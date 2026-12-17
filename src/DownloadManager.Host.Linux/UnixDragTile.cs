using System.Diagnostics;
using System.Text;

namespace DownloadManager.Host;

internal sealed class UnixDragTile
{
    private static readonly string Helper = Path.Combine(AppContext.BaseDirectory, "inbound-drag");
    private int _active;

    internal static bool Available { get; } = Installed && (!OperatingSystem.IsLinux() || Probe());

    private static bool Installed
    {
        get
        {
            if (!OperatingSystem.IsLinux() && !OperatingSystem.IsMacOS()) return false;
            try
            {
                var file = new FileInfo(Helper);
                return file.Exists && file.LinkTarget is null &&
                    (file.UnixFileMode & (UnixFileMode.UserExecute | UnixFileMode.GroupExecute | UnixFileMode.OtherExecute)) != 0;
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException) { return false; }
        }
    }

    // Probe once per desktop Host. GTK is optional; a missing library or
    // inaccessible display should leave the folder action available.
    private static bool Probe()
    {
        try
        {
            using var probe = Process.Start(new ProcessStartInfo(Helper)
            {
                UseShellExecute = false,
                ArgumentList = { "--probe" },
                RedirectStandardInput = true,
                RedirectStandardOutput = true,
                RedirectStandardError = true
            });
            if (probe is null) return false;
            probe.StandardInput.Close();
            if (probe.WaitForExit(2000)) return probe.ExitCode == 0;
            Stop(probe);
        }
        catch (Exception e) when (e is InvalidOperationException or IOException or System.ComponentModel.Win32Exception) { }
        return false;
    }

    internal async Task ShowAsync(string path, CancellationToken request, CancellationToken exit)
    {
        if (!Available || !Installed || !Path.IsPathFullyQualified(path)) throw new NotSupportedException();
        if (Interlocked.Exchange(ref _active, 1) != 0) throw new InvalidOperationException("A drag tile is already open.");
        Process? child = null;
        try
        {
            using var ready = CancellationTokenSource.CreateLinkedTokenSource(request, exit);
            ready.CancelAfter(TimeSpan.FromSeconds(10));
            ready.Token.ThrowIfCancellationRequested();
            child = Process.Start(new ProcessStartInfo(Helper)
            {
                UseShellExecute = false, RedirectStandardInput = true, RedirectStandardOutput = true,
                StandardInputEncoding = new UTF8Encoding(false)
            }) ?? throw new IOException("Drag helper did not start.");
            using var stop = ready.Token.Register(() => Stop(child));
            var line = Convert.ToBase64String(new UTF8Encoding(false, true).GetBytes(path));
            await child.StandardInput.WriteLineAsync(line.AsMemory(), ready.Token).ConfigureAwait(false);
            child.StandardInput.Close();
            if (await child.StandardOutput.ReadLineAsync(ready.Token).ConfigureAwait(false) != "READY")
                throw new IOException("Drag helper did not open.");
            ready.Token.ThrowIfCancellationRequested();
            _ = ObserveAsync(child, exit);
        }
        catch
        {
            if (child != null) { Stop(child); child.Dispose(); }
            Volatile.Write(ref _active, 0);
            throw;
        }
    }

    private async Task ObserveAsync(Process process, CancellationToken exit)
    {
        using (process)
        using (var lifetime = CancellationTokenSource.CreateLinkedTokenSource(exit))
        {
            lifetime.CancelAfter(TimeSpan.FromMinutes(2));
            using var stop = lifetime.Token.Register(() => Stop(process));
            try { await process.WaitForExitAsync().ConfigureAwait(false); }
            finally { Volatile.Write(ref _active, 0); }
        }
    }

    private static void Stop(Process child)
    {
        try { child.Kill(); }
        catch (Exception e) when (e is InvalidOperationException or System.ComponentModel.Win32Exception) { }
    }
}
