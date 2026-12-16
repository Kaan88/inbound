using System.IO.Pipes;
using DownloadManager.Contracts;

// MainWindow and its RemoteClient both use the main pipe, in either order.
// A disconnect invalidates the run; never accept a replacement.
sealed class Replay : IDisposable
{
    private const long MiB = 1 << 20, Total = 10240 * MiB;
    private static NamedPipeServerStream Listen(bool hello = false) => new(hello ? PipeNames.HostHelloPipe() : PipeNames.HostPipe(), PipeDirection.InOut, 2,
        PipeTransmissionMode.Byte, PipeOptions.Asynchronous | PipeOptions.CurrentUserOnly);
    private readonly NamedPipeServerStream[] pipes;
    private volatile bool history, archives, selected;
    private readonly NamedPipeServerStream? commands;
    public bool Ready => commands != null ? selected : history && archives;
    private readonly SemaphoreSlim writer = new(1);
    private readonly SnapshotDto snapshot;
    public Guid Selected => snapshot.Jobs[0].Id;
    public int Batches { get; private set; }
    private int globalReads;
    public int GlobalReads => Volatile.Read(ref globalReads);
    public bool RequiresSparkline => commands != null;

    private readonly bool fullHistory, varyRate;
    private readonly long startSecond = DateTimeOffset.UtcNow.ToUnixTimeSeconds();
    private readonly Dictionary<long, long> rates = new();

    private SpeedHistoryDto History(Guid? job)
    {
        long end = DateTimeOffset.UtcNow.ToUnixTimeSeconds();
        int count = fullHistory ? 3600 : 1;
        var result = new SpeedHistoryDto { JobId = job, Start = DateTimeOffset.FromUnixTimeSeconds(end - count + 1) };
        for (long second = end - count + 1; second <= end; second++)
        {
            long age = startSecond - second;
            long rate = age > 0 ? (20 + age % 24) * MiB : rates.GetValueOrDefault(second, 32 * MiB);
            result.BytesPerSecond.Add((job.HasValue ? 1 : 5) * rate);
        }
        return result;
    }

    public Replay(string root, bool rust, bool fullHistory, bool varyRate)
    {
        this.fullHistory = fullHistory;
        this.varyRate = varyRate;
        pipes = rust ? [Listen()] : [Listen(), Listen()];
        commands = rust ? Listen(true) : null;
        var now = DateTimeOffset.UtcNow;
        snapshot = new()
        {
            Settings = new() { Theme = "Dark", DefaultDownloadDirectory = root },
            Status = new()
            {
                StartedAt = now, HostVersion = Protocol.HostVersion, ProtocolVersion = Protocol.Version,
                TotalJobs = 500, ActiveDownloads = 5, StateDirectory = root
            }
        };
        for (int i = 1; i <= 500; i++)
        {
            bool active = i <= 5;
            string name = $"dataset-{i:000}.tar.gz";
            snapshot.Jobs.Add(new()
            {
                Id = Guid.Parse($"00000000-0000-4000-8000-{i:000000000000}"),
                FileName = name, Url = $"https://example.invalid/{name}",
                DestinationDirectory = @"C:\Synthetic", FinalFilePath = $@"C:\Synthetic\{name}",
                CreatedAt = now.AddSeconds(-i), UpdatedAt = now,
                IsQueued = false, State = active ? "downloading" : "completed",
                TotalBytes = Total, ReceivedBytes = active ? Total / 10 : Total,
                Progress = active ? .1 : 1, BytesPerSecond = active ? 32 * MiB : 0,
                CanPause = active, ResumeSupported = true, RequestedConnections = 8,
                ActiveConnections = active ? 8 : 0
            });
        }
    }

    public async Task ServeAsync(CancellationToken token)
    {
        using var stop = CancellationTokenSource.CreateLinkedTokenSource(token);
        var clients = pipes.Select(p => ServeClientAsync(p, stop.Token)).ToList();
        if (commands != null) clients.Add(ServeClientAsync(commands, stop.Token));
        var ended = await Task.WhenAny(clients);
        await stop.CancelAsync();
        try { await Task.WhenAll(clients); }
        finally { await ended; }
    }

    private async Task ServeClientAsync(NamedPipeServerStream pipe, CancellationToken token)
    {
        await pipe.WaitForConnectionAsync(token);
        if (pipe == commands && (await IpcFraming.ReadAsync(pipe, token))?.Type != MessageTypes.ClientHello)
            throw new InvalidDataException("Expected client.hello on command pipe.");
        await IpcFraming.WriteAsync(pipe, IpcMessage.Create(MessageTypes.ServerHello, new HostHelloDto
        {
            HostKind = HostKinds.Windows, HostVersion = Protocol.HostVersion, ProtocolVersion = Protocol.Version,
            StartedAt = snapshot.Status.StartedAt, Capabilities = ["jobs", "status", "settings"]
        }), token);
        if (pipe != commands)
            await IpcFraming.WriteAsync(pipe, IpcMessage.Create(MessageTypes.JobsSnapshot, snapshot), token);
        while (await IpcFraming.ReadAsync(pipe, token) is { } request)
        {
            await writer.WaitAsync(token);
            try
            {
                Guid? job = request.Type == MessageTypes.SpeedHistoryGet &&
                    request.Payload is { ValueKind: System.Text.Json.JsonValueKind.Object }
                    ? request.GetPayload<SpeedHistoryRequest>().JobId : null;
                var reply = request.Type switch
                {
                    ArchiveMessageTypes.List => IpcMessage.Create(ArchiveMessageTypes.ListResult,
                        new ArchiveListResult(), request.Id),
                    ArchiveMessageTypes.SettingsGet => IpcMessage.Create(ArchiveMessageTypes.SettingsResult,
                        new ArchiveSettingsResult { Ok = true }, request.Id),
                    MessageTypes.SpeedHistoryGet => IpcMessage.Create(MessageTypes.SpeedHistoryResult,
                        History(job), request.Id),
                    MessageTypes.JobSegments => IpcMessage.Create(MessageTypes.JobSegmentsResult,
                        Array.Empty<SegmentDto>(), request.Id),
                    MessageTypes.JobConnections => IpcMessage.Create(MessageTypes.JobConnectionsResult,
                        Array.Empty<ConnectionTelemetryDto>(), request.Id),
                    MessageTypes.JobsQuery => IpcMessage.Create(MessageTypes.JobsSnapshot, snapshot, request.Id),
                    MessageTypes.FolderSpace when request.GetPayload<FolderSpaceRequest>().Paths is [var folder]
                        && folder == snapshot.Settings.DefaultDownloadDirectory =>
                        IpcMessage.Create(MessageTypes.FolderSpaceResult, new FolderSpaceResult
                        {
                            Ok = true, Folders = [new() { Path = folder, FreeBytes = 64L << 30, TotalBytes = 256L << 30 }]
                        }, request.Id),
                    MessageTypes.HostStatus => IpcMessage.Create(MessageTypes.HostStatusResult, snapshot.Status, request.Id),
                    MessageTypes.SettingsGet => IpcMessage.Create(MessageTypes.SettingsResult,
                        new SettingsResult { Ok = true, Settings = snapshot.Settings }, request.Id),
                    _ => throw new InvalidDataException($"Unexpected desktop request: {request.Type}")
                };
                await IpcFraming.WriteAsync(pipe, reply, token);
                if (request.Type == MessageTypes.SpeedHistoryGet)
                {
                    history = true;
                    if (job is null) Interlocked.Increment(ref globalReads);
                }
                if (job == Selected) selected = true;
                if (request.Type == ArchiveMessageTypes.List) archives = true;
            }
            finally { writer.Release(); }
        }
        throw new EndOfStreamException("Desktop disconnected.");
    }

    public async Task TickAsync(CancellationToken token)
    {
        await writer.WaitAsync(token);
        try
        {
            // One pipe write for the five normal framed messages, matching Rust's one batch per wake.
            using var batch = new MemoryStream();
            var now = DateTimeOffset.UtcNow;
            long rate = (varyRate ? 24 + Batches % 9 * 2 : 32) * MiB;
            rates[now.ToUnixTimeSeconds()] = rate;
            foreach (var job in snapshot.Jobs.Take(5))
            {
                job.UpdatedAt = now;
                job.BytesPerSecond = rate;
                job.ReceivedBytes += rate / 2;
                job.Progress = (double)job.ReceivedBytes / Total;
                await IpcFraming.WriteAsync(batch, IpcMessage.Create(MessageTypes.JobEvent,
                    new JobEventDto { Job = job, EventType = "updated" }), token);
            }
            foreach (var pipe in pipes)
                await pipe.WriteAsync(batch.GetBuffer().AsMemory(0, (int)batch.Length), token);
            Batches++;
        }
        finally { writer.Release(); }
    }

    public void Dispose()
    {
        foreach (var pipe in pipes) pipe.Dispose();
        commands?.Dispose();
        writer.Dispose();
    }
}
