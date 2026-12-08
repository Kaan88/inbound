using Uno.UI.Hosting;

namespace DownloadManager.Desktop.WinUI;

internal static class Program
{
    [STAThread]
    public static void Main(string[] args)
    {
        UiTrace.Write("Uno Program.Main begin");
        if (Environment.GetEnvironmentVariable("DOWNLOADMANAGER_UNO_TRACE") == "1")
            AppDomain.CurrentDomain.FirstChanceException += (_, e) => UiTrace.Write("first chance: " + e.Exception.GetType().Name + ": " + e.Exception.Message + " | " + e.Exception.StackTrace);
        // Uno keeps ApplicationData under %LOCALAPPDATA%\<assembly>; a test instance keeps it in its own data folder.
        var data = Environment.GetEnvironmentVariable("DOWNLOADMANAGER_DATA");
        if (!string.IsNullOrWhiteSpace(data))
            Uno.WinRTFeatureConfiguration.ApplicationData.ApplicationDataPathOverride = Path.Combine(data, "uno-appdata");
        // Software rendering, to compare with the GPU path (D7 on KDE Wayland with NVIDIA). Uno 7 sets it per host.
        var software = Environment.GetEnvironmentVariable("DOWNLOADMANAGER_UNO_SOFTWARE") == "1";
        try
        {
            var host = UnoPlatformHostBuilder.Create()
                .App(() => new App())
                // Uno 7.2 test: the native Wayland host first; Uno uses it only when WAYLAND_DISPLAY is set and the
                // compositor has what it needs, otherwise X11 (through XWayland) runs as before.
                .UseWayland(b => { if (software) b.ForceRenderingBackend(WaylandRenderingBackend.Software); })
                .UseX11(b => { if (software) b.ForceRenderingBackend(X11RenderingBackend.Software); })
                .UseLinuxFrameBuffer()
                .UseMacOS()
                .UseWin32()
                .Build();
            // Which host Uno picked (WaylandApplicationHost or X11ApplicationHost); stderr too, so a test run shows it.
            var hostName = host.GetType().Name;
            UiTrace.Write("Uno host built: " + hostName);
            Console.Error.WriteLine("Inbound window host: " + hostName);
            // Uno names windows for X in Latin-1 only; this gives them their UTF-8 titles (em dashes, file names).
            if (!hostName.Contains("Wayland", StringComparison.Ordinal))
                X11Titles.Start();
            if (Environment.GetEnvironmentVariable("DOWNLOADMANAGER_UNO_TRACE") == "1")
            {
                try { UiTrace.Write("MicaController.IsSupported: " + Microsoft.UI.Composition.SystemBackdrops.MicaController.IsSupported()); }
                catch (Exception ex) { UiTrace.Write("MicaController.IsSupported threw " + ex.GetType().Name); }
            }
            host.Run();
        }
        catch (Exception ex)
        {
            UiTrace.Write("Uno host failed: " + ex);
            throw;
        }
    }
}
