using System.Diagnostics;
using System.Reflection;
using DownloadManager.Sites;

namespace DownloadManager.Integration.Tests;

public sealed class RcloneExitConfirmationTests
{
    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task Failed_wait_reports_exit_only_after_the_child_ends(bool forceStop)
    {
        var start = new ProcessStartInfo
        {
            FileName = OperatingSystem.IsWindows() ? "cmd.exe" : "/bin/sh",
            UseShellExecute = false,
            RedirectStandardInput = true,
            CreateNoWindow = true,
        };
        var arguments = OperatingSystem.IsWindows()
            ? new[] { "/d", "/q", "/c", "set /p inbound=" }
            : new[] { "-c", "read -r inbound" };
        foreach (var argument in arguments) start.ArgumentList.Add(argument);

        using var child = Process.Start(start)!;
        var pidFile = Path.GetTempFileName();
        try
        {
            await File.WriteAllTextAsync(pidFile, FormattableString.Invariant($"{child.Id}\n1"));
            var exited = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
            using var client = new RcloneClient(new Uri("http://127.0.0.1:1/"), "test", "test");
            // Exercise the production observer and StopAsync without needing rclone or relying on an OS wait failure.
            var lifetime = typeof(RcloneProcess).Assembly.GetType("DownloadManager.Sites.ChildLifetime")!
                .GetMethod("Tie")!.Invoke(null, [child]);
            var constructor = Assert.Single(typeof(RcloneProcess).GetConstructors(BindingFlags.NonPublic | BindingFlags.Instance));
            await using var rclone = (RcloneProcess)constructor.Invoke([child, lifetime, client, pidFile, null, exited]);
            var observer = typeof(RcloneProcess).GetMethod("ObserveExitAsync", BindingFlags.NonPublic | BindingFlags.Static)!;
            Func<Task> failedWait = () => Task.FromException(new InvalidOperationException("Injected wait failure."));
            var observe = (Task)observer.Invoke(null, [child, exited, failedWait])!;

            try
            {
                Assert.False(child.HasExited);
                Assert.False(rclone.Exited.IsCompleted);
                Assert.True(File.Exists(pidFile));

                if (forceStop)
                    Assert.False(await rclone.StopAsync(TimeSpan.Zero));
                else
                    await child.StandardInput.WriteLineAsync("exit");

                await rclone.Exited.WaitAsync(TimeSpan.FromSeconds(5));
                await observe.WaitAsync(TimeSpan.FromSeconds(5));
                Assert.True(child.HasExited);
                if (!forceStop) Assert.True(await rclone.StopAsync(TimeSpan.Zero));
                Assert.False(File.Exists(pidFile));
            }
            finally
            {
                if (!child.HasExited) await rclone.StopAsync(TimeSpan.Zero);
            }
        }
        finally
        {
            File.Delete(pidFile);
        }
    }
}
