using System.Text.Json.Nodes;

namespace DownloadManager.Torrents.Tests;

/// <summary>
/// T2 repair against the native worker on loopback: a finished torrent whose file was damaged afterwards is added with
/// <c>repair</c>, checked in full, and downloads the damaged pieces again into its finished file.
/// </summary>
public sealed class WorkerRepairTests(ITestOutputHelper output) : IDisposable
{
    private static readonly TimeSpan Long = TimeSpan.FromSeconds(60);
    private const int Piece = 64 * 1024;
    private readonly string _root = Directory.CreateTempSubdirectory("inbound-repair-").FullName;

    public void Dispose()
    {
        try { Directory.Delete(_root, recursive: true); }
        catch (IOException) { }
        catch (UnauthorizedAccessException) { }
    }

    // remove acknowledges the request before libtorrent's disk thread necessarily closes its write handle.
    private static async Task<byte[]> ReadAfterRemoveAsync(string path)
    {
        var elapsed = System.Diagnostics.Stopwatch.StartNew();
        while (true)
        {
            try { return await File.ReadAllBytesAsync(path); }
            catch (IOException ex) when (ex.HResult == unchecked((int)0x80070020) && elapsed.Elapsed < Long)
            {
                // ERROR_SHARING_VIOLATION only. Keep the normal read sharing and surface persistent locks.
                await Task.Delay(50);
            }
        }
    }

    [WorkerFact]
    public async Task ARepairChecksTheFinishedFileAndDownloadsItsDamagedPiecesAgain()
    {
        var payload = new byte[Piece * 8 + 123];
        Random.Shared.NextBytes(payload);
        var source = Path.Combine(_root, "source");
        Directory.CreateDirectory(source);
        File.WriteAllBytes(Path.Combine(source, "data.bin"), payload);
        var torrent = TestTorrent.Create("data.bin", payload);

        await using var seeder = Worker.Start(output, "repair-seeder");
        var port = await seeder.ListenOnLoopbackAsync();
        await seeder.Process.SendAsync("setProgressInterval", new JsonObject { ["ms"] = 200 });
        await seeder.Process.SendAsync("add", new JsonObject
        {
            ["id"] = "t", ["savePath"] = source, ["torrent"] = Convert.ToBase64String(torrent), ["seed"] = true, ["finalized"] = true,
        });
        await seeder.WaitForProgressAsync("t", r => r["state"]!.GetValue<string>() == "seeding", Long, "seeding");

        // The finished copy: two pieces damaged after it finished.
        var finished = Path.Combine(_root, "finished");
        Directory.CreateDirectory(finished);
        var damaged = (byte[])payload.Clone();
        Array.Clear(damaged, Piece + 100, 4096);
        Array.Clear(damaged, Piece * 5, 10);
        File.WriteAllBytes(Path.Combine(finished, "data.bin"), damaged);

        await using var worker = Worker.Start(output, "repair");
        await worker.ListenOnLoopbackAsync();
        await worker.Process.SendAsync("setProgressInterval", new JsonObject { ["ms"] = 200 });

        // Only a finished torrent with its file list is repaired.
        var notFinished = await Assert.ThrowsAsync<TorrentCommandException>(() => worker.Process.SendAsync("add", new JsonObject
        {
            ["id"] = "u", ["savePath"] = finished, ["torrent"] = Convert.ToBase64String(torrent), ["repair"] = true,
        }));
        Assert.Equal("repair is only for a finalized torrent", notFinished.Reason);

        var added = await worker.Process.SendAsync("add", new JsonObject
        {
            ["id"] = "t", ["savePath"] = finished, ["torrent"] = Convert.ToBase64String(torrent), ["finalized"] = true, ["repair"] = true,
            ["partSuffix"] = ".0f8fad5bd9cb469fa165707ef7d3e1c1.part",
        });
        Assert.True(added["repairQueued"]?.GetValue<bool>());
        Assert.True(added["recheckQueued"]?.GetValue<bool>());

        var check = await worker.WaitForEventAsync("repairChecked", "t", Long);
        Assert.Equal(payload.Length, check["wanted"]!.GetValue<long>());
        Assert.Equal(payload.Length - 2 * Piece, check["done"]!.GetValue<long>());

        await worker.Process.SendAsync("addPeer", new JsonObject { ["id"] = "t", ["address"] = "127.0.0.1", ["port"] = port });
        await worker.WaitForEventAsync("completed", "t", Long);
        Assert.DoesNotContain(worker.Seen, e => e["event"]?.GetValue<string>() == "error" && e["id"]?.GetValue<string>() == "t");

        // The finished file is whole again, under its own name, with no part file beside it.
        await worker.Process.SendAsync("pause", new JsonObject { ["id"] = "t" });
        await worker.Process.SendAsync("remove", new JsonObject { ["id"] = "t" });
        Assert.Equal(payload, await ReadAfterRemoveAsync(Path.Combine(finished, "data.bin")));
        Assert.Equal(["data.bin"], Directory.GetFiles(finished).Select(Path.GetFileName));
    }

    [WorkerFact]
    public async Task ATorrentWhoseSeedingStoppedOverDamageIsRepairedFromItsResumeData()
    {
        // The ROADMAP T2 case: Start Seeding (finalized, seed) finds the damage and stops; its resume data, saved paused
        // and in upload mode, is what the Host adds the repair from.
        var payload = new byte[Piece * 6 + 77];
        Random.Shared.NextBytes(payload);
        var source = Path.Combine(_root, "good");
        Directory.CreateDirectory(source);
        File.WriteAllBytes(Path.Combine(source, "data.bin"), payload);
        var torrent = TestTorrent.Create("data.bin", payload);
        await using var seeder = Worker.Start(output, "resume-seeder");
        var port = await seeder.ListenOnLoopbackAsync();
        await seeder.Process.SendAsync("add", new JsonObject
        {
            ["id"] = "t", ["savePath"] = source, ["torrent"] = Convert.ToBase64String(torrent), ["seed"] = true, ["finalized"] = true,
        });

        var finished = Path.Combine(_root, "hurt");
        Directory.CreateDirectory(finished);
        var damaged = (byte[])payload.Clone();
        Array.Clear(damaged, Piece * 2 + 9, 3000);
        File.WriteAllBytes(Path.Combine(finished, "data.bin"), damaged);

        await using var worker = Worker.Start(output, "resume-repair");
        await worker.ListenOnLoopbackAsync();
        await worker.Process.SendAsync("setProgressInterval", new JsonObject { ["ms"] = 200 });
        await worker.Process.SendAsync("add", new JsonObject
        {
            ["id"] = "t", ["savePath"] = finished, ["torrent"] = Convert.ToBase64String(torrent), ["seed"] = true, ["finalized"] = true,
        });
        var stopped = await worker.WaitForAsync(e => e["event"]?.GetValue<string>() == "error" && e["id"]?.GetValue<string>() == "t", Long, "damage error");
        Assert.Equal("the file check found damaged or missing pieces", stopped["message"]!.GetValue<string>());
        var mark = worker.Mark();
        await worker.Process.SendAsync("saveResume");
        await worker.WaitForAsync(e => e["event"]?.GetValue<string>() == "resumeBlob" && e["id"]?.GetValue<string>() == "t", Long, "resume blob", mark);
        var blob = worker.Blob("t");
        Assert.NotNull(blob);
        await worker.Process.SendAsync("remove", new JsonObject { ["id"] = "t" });

        mark = worker.Mark();
        var added = await worker.Process.SendAsync("add", new JsonObject
        {
            ["id"] = "t", ["savePath"] = finished, ["resume"] = blob, ["finalized"] = true, ["repair"] = true,
        });
        Assert.True(added["repairQueued"]?.GetValue<bool>());
        var check = await worker.WaitForAsync(e => e["event"]?.GetValue<string>() == "repairChecked" && e["id"]?.GetValue<string>() == "t", Long, "repairChecked", mark);
        Assert.Equal(payload.Length - Piece, check["done"]!.GetValue<long>());
        await worker.Process.SendAsync("addPeer", new JsonObject { ["id"] = "t", ["address"] = "127.0.0.1", ["port"] = port });
        await worker.WaitForAsync(e => e["event"]?.GetValue<string>() == "completed" && e["id"]?.GetValue<string>() == "t", Long, "completed", mark);
        await worker.Process.SendAsync("remove", new JsonObject { ["id"] = "t" });
        Assert.Equal(payload, await ReadAfterRemoveAsync(Path.Combine(finished, "data.bin")));
    }

    [WorkerFact]
    public async Task ARepairOfAnUndamagedFileSaysSoAndCompletesWithoutAPeer()
    {
        var payload = new byte[Piece * 3 + 5];
        Random.Shared.NextBytes(payload);
        var finished = Path.Combine(_root, "whole");
        Directory.CreateDirectory(finished);
        File.WriteAllBytes(Path.Combine(finished, "data.bin"), payload);
        var torrent = TestTorrent.Create("data.bin", payload);

        await using var worker = Worker.Start(output, "repair-whole");
        await worker.ListenOnLoopbackAsync();
        var added = await worker.Process.SendAsync("add", new JsonObject
        {
            ["id"] = "t", ["savePath"] = finished, ["torrent"] = Convert.ToBase64String(torrent), ["finalized"] = true, ["repair"] = true,
        });
        Assert.True(added["repairQueued"]?.GetValue<bool>());
        var check = await worker.WaitForEventAsync("repairChecked", "t", Long);
        Assert.Equal(check["wanted"]!.GetValue<long>(), check["done"]!.GetValue<long>());
        await worker.WaitForEventAsync("completed", "t", Long);
    }
}
