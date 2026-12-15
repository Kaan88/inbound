using System.Text.Json;
using System.Text.Json.Nodes;
using DownloadManager.Contracts;
using DownloadManager.Runtime.Remote;
using DownloadManager.Desktop.WinUI;

namespace DownloadManager.Host;

// A private stdio child, never a named-pipe command. Its first frame selects
// one management operation OR an immutable connection. Remote replies never
// enter the management dispatcher, even if the peer spoofs a message type.
internal static class DesktopServerBridge
{
    internal static async Task<int> RunAsync(Stream input, Stream output)
    {
        try
        {
            var request = await IpcFraming.ReadAsync(input);
            if (request is not { V: Protocol.Version, Payload: { ValueKind: JsonValueKind.Object } body }) return 1;
            var store = ServerStore.ForThisUser();
            if (request.Type == "server.connect")
            {
                var target = Locked(() => Target(store, body));
                if (target is null) return 1;
                var events = Flag(body, "events");
                await using var connection = await ServerConnector.ConnectAsync(target,
                    new ClientHelloDto { Events = events, Snapshot = events });
                using var stop = new CancellationTokenSource();
                var uploads = new Dictionary<string, string>(StringComparer.Ordinal);
                using var writer = new SemaphoreSlim(1);
                async Task EmitAsync(IpcMessage reply)
                {
                    await writer.WaitAsync(stop.Token);
                    try { await IpcFraming.WriteAsync(output, reply, stop.Token); }
                    finally { writer.Release(); }
                }
                async Task ForwardAsync()
                {
                    while (await IpcFraming.ReadAsync(input, stop.Token) is { } command)
                    {
                        if (command.V != Protocol.Version || command.Type.StartsWith("server.", StringComparison.Ordinal)) return;
                        if (command.Type == "desktop.file")
                        {
                            if (events) return;
                            var prepared = await PrepareFileAsync(command, target, uploads, stop.Token);
                            if (prepared is null)
                            {
                                await EmitAsync(IpcMessage.Create("error", new { ok = false, error = "Check the local file and inspect it again." }, command.Id));
                                continue;
                            }
                            await connection.SendAsync(prepared, stop.Token);
                        }
                        else await connection.SendAsync(command, stop.Token);
                    }
                }
                async Task ReceiveAsync()
                {
                    while (await connection.ReadAsync(stop.Token) is { } frame)
                        await EmitAsync(frame);
                }
                var finished = await Task.WhenAny(ReceiveAsync(), ForwardAsync());
                stop.Cancel();
                await finished;
                return 0;
            }
            var reply = await ManageAsync(store, request.Type, body);
            await IpcFraming.WriteAsync(output, IpcMessage.Create("server.result", reply, request.Id));
            return 0;
        }
        catch (RemotePairingEndedException) { return 2; } // Private child exit status only; no remote frame can signal this.
        catch (Exception) { return 1; } // Never print frames, exception data or credential material.
    }

    // Only an explicit desktop intake request can select a file. Reuse the
    // inspected reference for the write; never reopen a changed local file
    // at submission or forward the path as a fallback.
    internal static async Task<IpcMessage?> PrepareFileAsync(IpcMessage frame, ServerTarget target,
        Dictionary<string, string> uploads, CancellationToken cancellationToken)
    {
        if (frame.Payload is not { } wrapper || !wrapper.TryGetProperty("body", out var body)) return null;
        var kind = Text(wrapper, "command");
        var field = kind switch
        {
            "torrent.inspect" or "torrent.add" or "remote.add" => "input",
            "remote.classify" => "text",
            "remote.container.preview" or "remote.container.sendToJd" => "path",
            _ => null,
        };
        if (field is null || Text(body, field) is not { } path || !LocalInput(path, field == "path")) return null;
        var name = Path.GetFileName(path);
        if (Text(wrapper, "session") is not { Length: > 0 and <= 32 } session || session.Any(char.IsControl)) return null;
        var prefix = session + "\n";
        var key = prefix + path;
        if (kind is "torrent.inspect" or "remote.classify" or "remote.container.preview")
        {
            if (uploads.Count != 0 && !uploads.Keys.First().StartsWith(prefix, StringComparison.Ordinal)) uploads.Clear();
            uploads.Remove(key);
            if (uploads.Count >= UploadFolder.MaxFiles) return null;
            try
            {
                if (new DriveInfo(path[..3]).DriveType is not (DriveType.Fixed or DriveType.Removable)) return null;
                for (string? item = path; item is not null; item = Path.GetDirectoryName(item))
                    if (File.GetAttributes(item).HasFlag(FileAttributes.ReparsePoint)) return null;
                await using var stream = File.OpenRead(path);
                if (stream.Length is <= 0 or > 16 * 1024 * 1024) return null;
                var bytes = new byte[(int)stream.Length];
                await stream.ReadExactlyAsync(bytes, cancellationToken);
                var upload = field == "path"
                    ? await RemoteServerHttp.UploadContainerAsync(target, bytes, name, cancellationToken)
                    : await RemoteServerHttp.UploadTorrentAsync(target, bytes, cancellationToken);
                if (upload.Reference is not { } reference || !UploadFolder.IsReference(reference) || reference != reference.Trim()) return null;
                uploads[key] = reference;
            }
            catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or ArgumentException or NotSupportedException)
            {
                return null;
            }
        }
        if (!uploads.TryGetValue(key, out var sent)) return null;
        var args = JsonNode.Parse(body.GetRawText())!.AsObject();
        args[field] = sent;
        if (kind == "remote.container.preview") args["fileName"] = name;
        return frame with { Type = kind!, Payload = JsonSerializer.SerializeToElement(args) };
    }

    internal static bool LocalInput(string path, bool container) =>
        path.Length is > 3 and <= 32767 && char.IsAsciiLetter(path[0]) && path[1] == ':' &&
        path[2] is '\\' or '/' && !path[2..].Contains(':') && !path.Any(char.IsControl) &&
        !path[3..].Split('\\', '/').Any(p => p.Length == 0 || p.EndsWith('.') || p.EndsWith(' ')) &&
        (container ? Path.GetExtension(path).ToLowerInvariant() is ".ccf" or ".dlc" or ".rsdf" :
            path.EndsWith(".torrent", StringComparison.OrdinalIgnoreCase));

    private static T Locked<T>(Func<T> action)
    {
        using var guard = new Mutex(false, PipeNames.MutexName() + "-desktop-servers");
        try { if (!guard.WaitOne(TimeSpan.FromSeconds(5))) throw new IOException(); }
        catch (AbandonedMutexException) { }
        try { return action(); }
        finally { guard.ReleaseMutex(); }
    }

    private static string? Text(JsonElement body, string key) =>
        body.TryGetProperty(key, out var field) && field.ValueKind == JsonValueKind.String ? field.GetString() : null;
    private static bool Flag(JsonElement body, string key) =>
        body.TryGetProperty(key, out var field) && field.ValueKind == JsonValueKind.True;

    private static SavedServer Checked(ServerStore store, JsonElement body)
    {
        if (Text(body, "id") is not { } id || store.Find(id) is not { } row ||
            row.Address != Text(body, "expectedAddress") || row.PairedAt.ToString("O") != Text(body, "expectedPairing"))
            throw new IOException();
        return row;
    }

    private static ServerTarget? Target(ServerStore store, JsonElement body)
    {
        var entry = Checked(store, body);
        var target = store.Target(entry.Id);
        return target?.Address?.AbsoluteUri == entry.Address ? target : null;
    }

    internal static async Task<object> ManageAsync(ServerStore store, string kind, JsonElement body)
    {
        object Result(string? id = null, bool unpaired = true) => new
        {
            ok = true, id, unpaired,
            servers = store.Load().Select(s => new
            {
                s.Id, s.Name, s.Address, s.PlainHttpConfirmed, s.LastVersion, pairing = s.PairedAt.ToString("O"),
            }).ToArray(),
        };
        if (kind == "server.list") return Locked(() => Result());
        if (kind == "server.remove")
        {
            var target = Locked(() =>
            {
                var old = Target(store, body);
                store.Remove(Checked(store, body).Id);
                return old;
            });
            var unpaired = target is not null && await RemoteServerHttp.UnpairAsync(target);
            return Locked(() => Result(unpaired: unpaired));
        }
        var consent = Flag(body, "plainHttpConfirmed");
        if (kind is not ("server.test" or "server.save") ||
            !ServerAddress.TryNormalize(Text(body, "address"), out var origin, out _) ||
            !ServerAddress.MaySend(origin, consent)) return new { ok = false };
        if (kind == "server.test")
            return new { ok = await RemoteServerHttp.HostKindAsync(origin, null, default) is not null };

        var id = Text(body, "id");
        var name = ServerStore.CleanName(Text(body, "name"), origin);
        var password = Text(body, "password");
        if (string.IsNullOrEmpty(password))
        {
            return Locked(() =>
            {
                var current = Checked(store, body);
                if (current.Address != origin.ToString()) return (object)new { ok = false };
                store.Update(current.Id, name, consent);
                return Result(current.Id);
            });
        }
        var adding = id is null;
        var previous = adding ? null : Locked(() => Target(store, body));
        var pair = await RemoteServerHttp.PairAsync(origin, password, Environment.MachineName, consent);
        if (!pair.Ok || pair.Token is null) return new { ok = false };
        try
        {
            id = Locked(() =>
            {
                if (id is null) return store.Add(name, origin, pair.Token, pair.TokenId, consent, pair.HostKind).Id;
                var current = Checked(store, body);
                store.Repair(current.Id, origin, pair.Token, pair.TokenId, consent, pair.HostKind, name);
                return current.Id;
            });
        }
        catch
        {
            await RemoteServerHttp.ForgetTokenAsync(origin, pair.Token, consent);
            throw;
        }
        var revoked = adding || previous is not null &&
            (previous.Token == pair.Token || await RemoteServerHttp.UnpairAsync(previous));
        return Locked(() => Result(id, revoked));
    }
}
