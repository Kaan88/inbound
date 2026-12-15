using System.IO.Pipes;
using DownloadManager.Contracts;

// MainWindow and its RemoteClient both use the main pipe, in either order.
// A disconnect invalidates the run; never accept a replacement.
sealed class Replay : IDisposable
{
    private const long MiB = 1 << 20, Total = 10240 * MiB;
    private static NamedPipeServerStream Listen() => new(PipeNames.HostPipe(), PipeDirection.InOut, 2,
        PipeTransmissionMode.Byte, PipeOptions.Asynchronous | PipeOptions.CurrentUserOnly);
    private readonly NamedPipeServerStream[] pipes = [Listen(), Listen()];
    private volatile bool history, archives;
    public bool Ready => history && archives;
    private readonly SemaphoreSlim writer = new(1);
    private readonly SnapshotDto snapshot;
    public Guid Selected => snapshot.Jobs[0].Id;
    public int Batches { get; private set; }

    public Replay(string root)
    {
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
        var clients = pipes.Select(p => ServeClientAsync(p, stop.Token)).ToArray();
        var ended = await Task.WhenAny(clients);
        await stop.CancelAsync();
        try { await Task.WhenAll(clients); }
        finally { await ended; }
    }

    private async Task ServeClientAsync(NamedPipeServerStream pipe, CancellationToken token)
    {
        await pipe.WaitForConnectionAsync(token);
        await IpcFraming.WriteAsync(pipe, IpcMessage.Create(MessageTypes.ServerHello, new HostHelloDto
        {
            HostKind = HostKinds.Windows, HostVersion = Protocol.HostVersion, ProtocolVersion = Protocol.Version,
            StartedAt = snapshot.Status.StartedAt, Capabilities = ["jobs", "status", "settings"]
        }), token);
        await IpcFraming.WriteAsync(pipe, IpcMessage.Create(MessageTypes.JobsSnapshot, snapshot), token);
        while (await IpcFraming.ReadAsync(pipe, token) is { } request)
        {
            await writer.WaitAsync(token);
            try
            {
                var reply = request.Type switch
                {
                    ArchiveMessageTypes.List => IpcMessage.Create(ArchiveMessageTypes.ListResult,
                        new ArchiveListResult(), request.Id),
                    ArchiveMessageTypes.SettingsGet => IpcMessage.Create(ArchiveMessageTypes.SettingsResult,
                        new ArchiveSettingsResult { Ok = true }, request.Id),
                    MessageTypes.SpeedHistoryGet => IpcMessage.Create(MessageTypes.SpeedHistoryResult,
                        new SpeedHistoryDto { Start = DateTimeOffset.UtcNow, BytesPerSecond = [160 * MiB] }, request.Id),
                    MessageTypes.JobsQuery => IpcMessage.Create(MessageTypes.JobsSnapshot, snapshot, request.Id),
                    MessageTypes.HostStatus => IpcMessage.Create(MessageTypes.HostStatusResult, snapshot.Status, request.Id),
                    MessageTypes.SettingsGet => IpcMessage.Create(MessageTypes.SettingsResult,
                        new SettingsResult { Ok = true, Settings = snapshot.Settings }, request.Id),
                    _ => throw new InvalidDataException($"Unexpected WinUI request: {request.Type}")
                };
                await IpcFraming.WriteAsync(pipe, reply, token);
                if (request.Type == MessageTypes.SpeedHistoryGet) history = true;
                if (request.Type == ArchiveMessageTypes.List) archives = true;
            }
            finally { writer.Release(); }
        }
        throw new EndOfStreamException("WinUI disconnected.");
    }

    public async Task TickAsync(CancellationToken token)
    {
        await writer.WaitAsync(token);
        try
        {
            // One pipe write for the five normal framed messages, matching Rust's one batch per wake.
            using var batch = new MemoryStream();
            var now = DateTimeOffset.UtcNow;
            foreach (var job in snapshot.Jobs.Take(5))
            {
                job.UpdatedAt = now;
                job.ReceivedBytes += 16 * MiB;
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
        writer.Dispose();
    }
}
