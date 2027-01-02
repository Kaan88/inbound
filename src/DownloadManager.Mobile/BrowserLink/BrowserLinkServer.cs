using System.Globalization;
using System.Net;
using System.Net.Sockets;
using System.Text;
using System.Text.Json;
using DownloadManager.Contracts;

namespace DownloadManager.Mobile.BrowserLink;

/// <summary>
/// The phone app's listener for the browser extension on the same phone: a small HTTP/1.1 server on 127.0.0.1 only, speaking
/// the part of the server's protocol the extension needs (<c>/api/pair</c>, <c>/api/ipc</c> with <c>host.ping</c> and
/// <c>handoff.request</c>, <c>DELETE /api/pair/self</c>) plus <c>/api/hello</c> and <c>/api/pair/hello</c>, where the app proves itself first.
/// <para>Every app and web page on the phone can reach a loopback port. So a request is answered only when it addresses
/// 127.0.0.1 by that name (no DNS rebinding) and comes from an extension's origin, which no web page can claim; and a command
/// runs only with the paired token from the paired origin. Anything else gets an error and changes nothing. Addresses, cookies
/// and tokens are never logged.</para>
/// </summary>
public sealed class BrowserLinkServer : IAsyncDisposable
{
    /// <summary>The port the extension knows.</summary>
    public const int DefaultPort = 47631;
    private const int MaxHead = 16 * 1024;
    private const int MaxBody = 128 * 1024;
    private const int MaxConnections = 16;
    private static readonly TimeSpan ReadTimeout = TimeSpan.FromSeconds(3);

    private readonly BrowserPairing _pairing;
    private readonly Func<AddJobRequest, CancellationToken, Task<AddJobResponse>> _add;
    private readonly Action<string> _log;
    private readonly TcpListener _listener;
    private readonly CancellationTokenSource _stop = new();
    private readonly SemaphoreSlim _slots = new(MaxConnections, MaxConnections);
    private Task? _accepting;

    /// <param name="add">Adds to this phone's Host; its answer comes after the job is stored.</param>
    public BrowserLinkServer(BrowserPairing pairing, Func<AddJobRequest, CancellationToken, Task<AddJobResponse>> add, Action<string> log, int port = DefaultPort)
    {
        _pairing = pairing;
        _add = add;
        _log = log;
        _listener = new TcpListener(IPAddress.Loopback, port);
    }

    public int Port => ((IPEndPoint)_listener.LocalEndpoint).Port;

    /// <summary>Starts listening. Throws <see cref="SocketException"/> when the port is taken.</summary>
    public void Start()
    {
        _listener.Start(MaxConnections);
        _accepting = Task.Run(AcceptAsync);
    }

    public async ValueTask DisposeAsync()
    {
        await _stop.CancelAsync().ConfigureAwait(false);
        _listener.Stop();
        if (_accepting is not null) await _accepting.ConfigureAwait(false);
    }

    private async Task AcceptAsync()
    {
        while (!_stop.IsCancellationRequested)
        {
            TcpClient client;
            try
            {
                await _slots.WaitAsync(_stop.Token).ConfigureAwait(false);
            }
            catch (OperationCanceledException) { return; }

            try { client = await _listener.AcceptTcpClientAsync(_stop.Token).ConfigureAwait(false); }
            catch (Exception e) when (e is OperationCanceledException or SocketException or ObjectDisposedException)
            {
                _slots.Release();
                if (_stop.IsCancellationRequested) return;
                _log("browser link: accept failed (" + e.GetType().Name + ")");
                try { await Task.Delay(250, _stop.Token).ConfigureAwait(false); } catch (OperationCanceledException) { return; }
                continue;
            }

            _ = Task.Run(async () =>
            {
                try
                {
                    using (client) await ServeAsync(client.GetStream()).ConfigureAwait(false);
                }
                catch (Exception e) when (e is IOException or OperationCanceledException or SocketException or ObjectDisposedException) { }
                catch (Exception e) { _log("browser link: a request failed (" + e.GetType().Name + ")"); }
                finally { _slots.Release(); }
            });
        }
    }

    private sealed record Request(string Method, string Path, Dictionary<string, string> Headers, byte[] Body)
    {
        public string Header(string name) => Headers.GetValueOrDefault(name, "");
    }

    private sealed record Answer(int Status, string? Json = null);

    private async Task ServeAsync(NetworkStream stream)
    {
        Request? request;
        Answer answer;
        using (var reading = CancellationTokenSource.CreateLinkedTokenSource(_stop.Token))
        {
            reading.CancelAfter(ReadTimeout);
            (request, var refused) = await ReadAsync(stream, reading.Token).ConfigureAwait(false);
            answer = new Answer(refused);
        }

        string? origin = null;
        if (request is not null)
        {
            origin = request.Header("Origin");
            answer = !IsOwnHost(request.Header("Host")) || !IsExtensionOrigin(origin)
                ? new Answer(403, Error("Only the paired browser extension can use this."))
                : await AnswerAsync(request, origin).ConfigureAwait(false);
            if (!IsExtensionOrigin(origin)) origin = null;
        }

        await WriteAsync(stream, answer, origin, request?.Method == "OPTIONS").ConfigureAwait(false);
    }

    private bool IsOwnHost(string host) => host == $"127.0.0.1:{Port}" || host == $"localhost:{Port}";

    /// <summary>A Chromium extension: the scheme no web page has, and an ID of 32 letters a to p.</summary>
    public static bool IsExtensionOrigin(string? origin)
    {
        const string scheme = "chrome-extension://";
        return origin is not null && origin.Length == scheme.Length + 32 && origin.StartsWith(scheme, StringComparison.Ordinal)
            && origin.AsSpan(scheme.Length).IndexOfAnyExceptInRange('a', 'p') < 0;
    }

    private async Task<Answer> AnswerAsync(Request request, string origin)
    {
        switch (request.Method, request.Path)
        {
            case ("OPTIONS", "/api/pair" or "/api/pair/hello" or "/api/pair/self" or "/api/hello" or "/api/ipc"):
                return new Answer(204);

            case ("POST", "/api/pair/hello"):
            {
                var nonce = Text(request.Body, "nonce");
                if (nonce is not { Length: >= 16 and <= 128 }) return new Answer(400, Error("A nonce is needed."));
                return _pairing.ProveCode(nonce, origin) is { } proof
                    ? new Answer(200, Json(w => w.WriteString("proof", proof)))
                    : new Answer(403, Error("Inbound shows no code now."));
            }

            case ("POST", "/api/pair"):
            {
                if (_pairing.Redeem(Text(request.Body, "code"), origin, Text(request.Body, "name")) is not { } token)
                    return new Answer(403, Error("That code is wrong or has expired. Show a new one in Inbound."));
                _log("browser link: paired");
                return new Answer(200, Json(w =>
                {
                    w.WriteBoolean("ok", true);
                    w.WriteString("token", token);
                    w.WriteString("serverName", "Inbound on this phone");
                }));
            }

            case ("POST", "/api/hello"):
            {
                var nonce = Text(request.Body, "nonce");
                if (nonce is not { Length: >= 16 and <= 128 }) return new Answer(400, Error("A nonce is needed."));
                return _pairing.Prove(nonce, origin) is { } proof
                    ? new Answer(200, Json(w => w.WriteString("proof", proof)))
                    : new Answer(401, Error("This browser isn't paired with Inbound. Pair it again."));
            }

            case ("DELETE", "/api/pair/self"):
                if (!Authorized(request, origin)) return Unpaired();
                _pairing.Remove();
                return new Answer(204);

            case ("POST", "/api/ipc"):
                return Authorized(request, origin) ? await CommandAsync(request.Body).ConfigureAwait(false) : Unpaired();

            default:
                return new Answer(404, Error("Not found."));
        }
    }

    private static Answer Unpaired() => new(401, Error("This browser isn't paired with Inbound. Pair it again."));

    private bool Authorized(Request request, string origin)
    {
        const string bearer = "Bearer ";
        var value = request.Header("Authorization");
        return value.StartsWith(bearer, StringComparison.OrdinalIgnoreCase) && _pairing.Authenticate(value[bearer.Length..].Trim(), origin);
    }

    private async Task<Answer> CommandAsync(byte[] body)
    {
        IpcMessage? message;
        try { message = JsonSerializer.Deserialize<IpcMessage>(body, IpcJson.Options); }
        catch (JsonException) { message = null; }
        if (message is not { V: Protocol.Version, Type.Length: > 0, Id.Length: > 0 }) return new Answer(400, Error("The request is not valid."));

        if (message.Type == MessageTypes.HostPing)
            return Reply(MessageTypes.HostActionResult, new HostActionResult { Ok = true, Message = "pong" }, message.Id);
        // Nothing else is open to the browser, whatever the Host could do.
        if (message.Type != MessageTypes.HandoffRequest) return new Answer(403, Error("The browser can only send downloads."));

        HandoffRequest handoff;
        try { handoff = message.GetPayload<HandoffRequest>(); }
        catch (Exception e) when (e is JsonException or InvalidDataException) { return new Answer(400, Error("The request is not valid.")); }

        if (BrowserHandoff.ToAdd(handoff, out var error) is not { } add)
            return Reply(MessageTypes.HandoffAck, new HandoffAck { Error = error, ErrorCode = "invalid_handoff" }, message.Id);

        HandoffAck ack;
        try
        {
            // Not stopped halfway when the listener is turned off: a job stored but not answered for would be added twice.
            var result = await _add(add, CancellationToken.None).ConfigureAwait(false);
            // The job itself stays here: the browser only needs to know that it was taken.
            ack = new HandoffAck { Accepted = result.Accepted, Duplicate = result.Duplicate, JobId = result.Job?.Id ?? Guid.Empty, Error = result.Error, ErrorCode = result.ErrorCode };
        }
        catch (Exception e) when (e is not OperationCanceledException)
        {
            _log("browser link: the download was not added (" + e.GetType().Name + ")");
            ack = new HandoffAck { Error = "Inbound could not add the download.", ErrorCode = "add_failed" };
        }

        _log("browser link: download " + (ack.Accepted ? "accepted" : "refused (" + ack.ErrorCode + ")"));
        return Reply(MessageTypes.HandoffAck, ack, message.Id);
    }

    private static Answer Reply<T>(string type, T payload, string to) =>
        new(200, JsonSerializer.Serialize(IpcMessage.Create(type, payload, to), IpcJson.Options));

    private static string Json(Action<Utf8JsonWriter> write)
    {
        using var buffer = new MemoryStream();
        using (var writer = new Utf8JsonWriter(buffer))
        {
            writer.WriteStartObject();
            write(writer);
            writer.WriteEndObject();
        }

        return Encoding.UTF8.GetString(buffer.ToArray());
    }

    private static string Error(string words) => Json(w => w.WriteString("error", words));

    private static string? Text(byte[] body, string name)
    {
        try
        {
            using var document = JsonDocument.Parse(body);
            return document.RootElement.ValueKind == JsonValueKind.Object && document.RootElement.TryGetProperty(name, out var value)
                && value.ValueKind == JsonValueKind.String ? value.GetString() : null;
        }
        catch (JsonException) { return null; }
    }

    /// <summary>One request, or the status that refuses it. A body needs its length said up front; nothing is read past the limits.</summary>
    private static async Task<(Request? Request, int Refused)> ReadAsync(NetworkStream stream, CancellationToken cancellationToken)
    {
        var buffer = new byte[MaxHead];
        int length = 0, end;
        while ((end = buffer.AsSpan(0, length).IndexOf("\r\n\r\n"u8)) < 0)
        {
            if (length == buffer.Length) return (null, 431);
            var read = await stream.ReadAsync(buffer.AsMemory(length), cancellationToken).ConfigureAwait(false);
            if (read == 0) throw new IOException("closed");
            length += read;
        }

        var lines = Encoding.Latin1.GetString(buffer, 0, end).Split("\r\n");
        var first = lines[0].Split(' ');
        if (first.Length != 3 || !first[2].StartsWith("HTTP/1.", StringComparison.Ordinal)) return (null, 400);
        var headers = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
        foreach (var line in lines.Skip(1))
        {
            var colon = line.IndexOf(':');
            // The same header twice has no single meaning (two Hosts, two lengths), so it is refused.
            if (colon <= 0 || !headers.TryAdd(line[..colon], line[(colon + 1)..].Trim())) return (null, 400);
        }

        if (headers.ContainsKey("Transfer-Encoding")) return (null, 411);
        var size = 0;
        if (headers.TryGetValue("Content-Length", out var said) && !int.TryParse(said, NumberStyles.None, CultureInfo.InvariantCulture, out size)) return (null, 400);
        if (size > MaxBody) return (null, 413);
        var body = new byte[size];
        var have = Math.Min(size, length - end - 4);
        buffer.AsSpan(end + 4, have).CopyTo(body);
        await stream.ReadExactlyAsync(body.AsMemory(have), cancellationToken).ConfigureAwait(false);
        return (new Request(first[0], first[1], headers, body), 0);
    }

    private async Task WriteAsync(NetworkStream stream, Answer answer, string? origin, bool preflight)
    {
        var body = Encoding.UTF8.GetBytes(answer.Json ?? "");
        var head = new StringBuilder($"HTTP/1.1 {answer.Status} {(answer.Status < 300 ? "OK" : "Refused")}\r\n");
        head.Append("Connection: close\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\n");
        if (answer.Status != 204) head.Append($"Content-Type: application/json; charset=utf-8\r\nContent-Length: {body.Length}\r\n");
        if (origin is not null)
        {
            head.Append($"Access-Control-Allow-Origin: {origin}\r\nVary: Origin\r\n");
            if (preflight)
                head.Append("Access-Control-Allow-Methods: POST, DELETE\r\nAccess-Control-Allow-Headers: Authorization, Content-Type\r\nAccess-Control-Allow-Private-Network: true\r\n");
        }

        head.Append("\r\n");
        using var writing = CancellationTokenSource.CreateLinkedTokenSource(_stop.Token);
        writing.CancelAfter(ReadTimeout);
        await stream.WriteAsync((byte[])[.. Encoding.ASCII.GetBytes(head.ToString()), .. body], writing.Token).ConfigureAwait(false);
        await stream.FlushAsync(writing.Token).ConfigureAwait(false);
    }
}
