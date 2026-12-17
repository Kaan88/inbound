using System.Diagnostics;
using DownloadManager.Contracts;
using DownloadManager.Host;

namespace DownloadManager.Integration.Tests;

public sealed class UnixDesktopTests : IDisposable
{
    private readonly string _root = Directory.CreateTempSubdirectory("inbound desktop ").FullName;

    public void Dispose() => Directory.Delete(_root, recursive: true);

    private string MakeFile(string folder, string name)
    {
        Directory.CreateDirectory(folder);
        var path = Path.Combine(folder, name);
        File.WriteAllText(path, "");
        return path;
    }

    [Fact]
    public void AppImage_prefers_packaged_window_and_respects_explicit_override()
    {
        var flat = MakeFile(_root, "inbound-desktop");
        Assert.Equal(flat, UnixDesktop.Find(_root, null));
        var packaged = MakeFile(Path.Combine(_root, "desktop"), "inbound-desktop");
        Assert.Equal(packaged, UnixDesktop.Find(_root, " "));
        var other = MakeFile(_root, "custom window");
        Assert.Equal(other, UnixDesktop.Find(_root, other));
        File.Delete(other);
        Assert.Null(UnixDesktop.Find(_root, other));
    }

    [Fact]
    public void Mac_host_finds_sibling_window()
    {
        var resources = Path.Combine(_root, "Inbound.app", "Contents", "Resources");
        var host = Directory.CreateDirectory(Path.Combine(resources, "host"));
        var window = MakeFile(Path.Combine(resources, "window"), "inbound-desktop");
        Assert.Equal(window, UnixDesktop.Find(host.FullName, null));
    }

    [Theory]
    [InlineData("--desktop-socket")]
    [InlineData("--desktop-server-bridge")]
    public async Task Desktop_helpers_exit_without_creating_host_state(string mode)
    {
        if (!OperatingSystem.IsLinux() && !OperatingSystem.IsMacOS()) return;
        var start = new ProcessStartInfo(SandboxHost.UnixHostExecutable, mode)
        {
            UseShellExecute = false,
            RedirectStandardInput = true,
            RedirectStandardOutput = true,
        };
        // Keep the parent's pipe identity while isolating state.
        if (string.IsNullOrWhiteSpace(Environment.GetEnvironmentVariable("DOWNLOADMANAGER_DATA")))
            start.Environment.Remove("DOWNLOADMANAGER_INSTANCE");
        start.Environment["DOWNLOADMANAGER_DATA"] = Path.Combine(_root, "data");
        using var child = Process.Start(start)!;
        using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(15));
        try
        {
            var request = IpcMessage.Create("server.list", new { });
            if (mode == "--desktop-server-bridge")
                await IpcFraming.WriteAsync(child.StandardInput.BaseStream, request, timeout.Token);
            child.StandardInput.Close();
            await child.WaitForExitAsync(timeout.Token);
            Assert.Equal(0, child.ExitCode);
            if (mode == "--desktop-socket")
            {
                Assert.Equal(UnixSockets.PathFor(PipeNames.HostPipe()) + Environment.NewLine,
                    await child.StandardOutput.ReadToEndAsync(timeout.Token));
            }
            else
            {
                var output = child.StandardOutput.BaseStream;
                var reply = Assert.IsType<IpcMessage>(await IpcFraming.ReadAsync(output, timeout.Token));
                Assert.Equal("server.result", reply.Type);
                Assert.Equal(request.Id, reply.ReplyTo);
                Assert.True(reply.Payload!.Value.GetProperty("ok").GetBoolean());
                Assert.Empty(reply.Payload.Value.GetProperty("servers").EnumerateArray());
                Assert.Null(await IpcFraming.ReadAsync(output, timeout.Token));
            }
            Assert.Empty(Directory.EnumerateFileSystemEntries(_root));
        }
        finally
        {
            if (!child.HasExited) child.Kill(entireProcessTree: true);
        }
    }
}
