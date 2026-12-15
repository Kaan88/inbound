using DownloadManager.Contracts;
using DownloadManager.Runtime.Ipc;
using DownloadManager.TestSupport;

sealed class UploadFixture(HostCommandDispatcher dispatcher, Func<FakeTorrentEngine?> worker, string destination) : IDisposable
{
    private const long Down = 512 * 1024;
    private const long Up = 192 * 1024;
    private Timer? _pulse;
    public bool Verified { get; private set; }

    public async Task StartAsync()
    {
        using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(15));
        async Task<T> Ask<T>(string type, object payload)
        {
            var request = IpcMessage.Create(type, payload);
            var session = new ReplySession(request.Id);
            await dispatcher.DispatchAsync(session, request, timeout.Token);
            var reply = await session.Reply.Task.WaitAsync(timeout.Token);
            return reply.GetPayload<T>() ?? throw new InvalidOperationException($"Unexpected {reply.Type} for {type}.");
        }

        var added = await Ask<TorrentAddResult>(TorrentMessageTypes.Add, new TorrentAddRequest
        {
            Input = "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567&dn=QA%20Upload",
            Destination = destination,
        });
        var id = added.Job?.Id ?? throw new InvalidOperationException("Synthetic torrent was not accepted.");
        var key = id.ToString("N");
        while (worker()?.Torrents.Contains(key) != true) await Task.Delay(50, timeout.Token);

        // Keep the fake file incomplete and refresh both channels beyond the history hold window.
        _pulse?.Dispose();
        _pulse = new Timer(_ => worker()?.Rates(key, Down, Up), null, 0, 500);
        while (true)
        {
            await Task.Delay(250, timeout.Token);
            var snapshot = await Ask<SnapshotDto>(MessageTypes.JobsSnapshot, new { });
            if (snapshot.Jobs is not [{ State: "downloading", BytesPerSecond: Down, Torrent.UploadRate: Up } job]
                || job.Id != id) continue;
            var history = await Ask<SpeedHistoryDto>(MessageTypes.SpeedHistoryGet, new { });
            if (history.UploadBytesPerSecond is not { Count: >= 3 } rates || rates.Count != history.BytesPerSecond.Count
                || rates.TakeLast(3).Any(rate => rate != Up) || history.BytesPerSecond.TakeLast(3).Any(rate => rate != Down))
                continue;
            Verified = true;
            Console.WriteLine($"PASS downloading job={id} down={Down} B/s up={Up} B/s history=3 matching samples");
            return;
        }
    }

    public void Dispose() => _pulse?.Dispose();

    private sealed class ReplySession(string requestId) : IClientSession
    {
        public Guid Id { get; } = Guid.NewGuid();
        public TaskCompletionSource<IpcMessage> Reply { get; } = new(TaskCreationOptions.RunContinuationsAsynchronously);

        public bool Enqueue(IpcMessage message)
        {
            if (message.ReplyTo == requestId) Reply.TrySetResult(message);
            return true;
        }

        public Task SendDirectAsync(IpcMessage message, CancellationToken cancellationToken)
        {
            Enqueue(message);
            return Task.CompletedTask;
        }
    }
}
