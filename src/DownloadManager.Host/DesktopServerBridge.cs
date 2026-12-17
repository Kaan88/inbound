using System.Runtime.InteropServices;
using DownloadManager.Core;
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
                await using var stream = OpenLocal(path);
                if (stream is null || stream.Length is <= 0 or > 16 * 1024 * 1024) return null;
                var bytes = new byte[(int)stream.Length];
                await stream.ReadExactlyAsync(bytes, cancellationToken);
                var upload = field == "path"
                    ? await RemoteServerHttp.UploadContainerAsync(target, bytes, name, cancellationToken)
                    : await RemoteServerHttp.UploadTorrentAsync(target, bytes, cancellationToken);
                if (upload.Reference is not { } reference || !UploadFolder.IsReference(reference) || reference != reference.Trim()) return null;
                uploads[key] = reference;
            }
            catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or ArgumentException or NotSupportedException or EntryPointNotFoundException or DllNotFoundException)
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

    internal static bool LocalInput(string path, bool container)
    {
        if (path.Length is <= 3 or > 32767 || (path[0] is '\\' or '/' && path[1] is '\\' or '/' or '?') ||
            path.Any(c => char.IsControl(c) || c is >= '\u202a' and <= '\u202e' or >= '\u2066' and <= '\u2069')) return false;
        var windows = OperatingSystem.IsWindows();
        if (windows)
        {
            if (!char.IsAsciiLetter(path[0]) || path[1] != ':' || path[2] is not ('\\' or '/')) return false;
        }
        else if ((!OperatingSystem.IsLinux() && !OperatingSystem.IsMacOS()) || path[0] != '/' || path.Contains('\\') ||
            path.StartsWith("/dev/", StringComparison.Ordinal) || path.StartsWith("/proc/", StringComparison.Ordinal) ||
            path.StartsWith("/sys/", StringComparison.Ordinal)) return false;

        var rest = path[(windows ? 3 : 1)..];
        if (rest.IndexOfAny([':', '?', '*', '"', '<', '>', '|']) >= 0 ||
            rest.Split('\\', '/').Any(p => p.Length == 0 || p.EndsWith('.') || p.EndsWith(' ') ||
                windows && FileNameResolver.IsReservedDeviceName(p))) return false;
        var extension = Path.GetExtension(path);
        return container ? UploadFolder.ContainerExtensions.Contains(extension, StringComparer.OrdinalIgnoreCase)
            : extension.Equals(UploadFolder.TorrentExtension, StringComparison.OrdinalIgnoreCase);
    }

    private static FileStream? OpenLocal(string path)
    {
        if (OperatingSystem.IsLinux()) return OpenLinux(path);
        if (OperatingSystem.IsMacOS()) return OpenMac(path);
        if (!OperatingSystem.IsWindows() || new DriveInfo(path[..3]).DriveType is not (DriveType.Fixed or DriveType.Removable))
            return null;
        for (string? item = path; item is not null; item = Path.GetDirectoryName(item))
            if ((File.GetAttributes(item) & (FileAttributes.ReparsePoint | FileAttributes.Device)) != 0) return null;
        return File.OpenRead(path);
    }

    // Darwin's 64-bit inode ABI uses suffixed entry points on Intel only.
    // Pin the parent without traversing links, then compare the inspected
    // directory entry to the open descriptor before handing it to FileStream.
    private static FileStream? OpenMac(string path)
    {
        if (RuntimeInformation.ProcessArchitecture is not (Architecture.Arm64 or Architecture.X64)) return null;
        var intel = RuntimeInformation.ProcessArchitecture == Architecture.X64;
        const int atFdcwd = -2, noFollowAny = 0x20000000, directory = 0x100000, closeOnExec = 0x1000000;
        const int atSymlinkNoFollow = 0x20, noFollow = 0x100, nonBlocking = 4, noCtty = 0x20000;
        const uint local = 0x1000;
        var parent = OpenAt(atFdcwd, Path.GetDirectoryName(path)!, directory | noFollowAny | closeOnExec);
        if (parent < 0) return null;
        try
        {
            var name = Path.GetFileName(path);
            MacStat before;
            if ((intel ? MacStatAtIntel(parent, name, out before, atSymlinkNoFollow)
                       : MacStatAt(parent, name, out before, atSymlinkNoFollow)) != 0 || !before.SingleFile) return null;

            var fd = OpenAt(parent, name, noFollow | nonBlocking | noCtty | closeOnExec);
            if (fd < 0) return null;
            var handle = new Microsoft.Win32.SafeHandles.SafeFileHandle((IntPtr)fd, ownsHandle: true);
            try
            {
                MacStat after;
                MacMount mount;
                if ((intel ? MacFStatIntel(fd, out after) : MacFStat(fd, out after)) != 0 || !after.SingleFile ||
                    before.Device != after.Device || before.Inode != after.Inode ||
                    (intel ? MacMountIntel(fd, out mount) : MacMountInfo(fd, out mount)) != 0 ||
                    (mount.Flags & local) == 0) return null;
                var stream = new FileStream(handle, FileAccess.Read);
                handle = null; // FileStream owns the validated descriptor.
                return stream;
            }
            finally { handle?.Dispose(); }
        }
        finally { Close(parent); }
    }

    [StructLayout(LayoutKind.Explicit, Size = 144)]
    private struct MacStat
    {
        [FieldOffset(0)] public int Device;
        [FieldOffset(4)] public ushort Mode;
        [FieldOffset(6)] public ushort Links;
        [FieldOffset(8)] public ulong Inode;
        public readonly bool SingleFile => (Mode & 0xf000) == 0x8000 && Links == 1;
    }

    [StructLayout(LayoutKind.Explicit, Size = 2168)]
    private struct MacMount
    {
        [FieldOffset(64)] public uint Flags;
    }

    [DllImport("libc", EntryPoint = "fstatat")]
    private static extern int MacStatAt(int dir, [MarshalAs(UnmanagedType.LPUTF8Str)] string name, out MacStat stat, int flags);
    [DllImport("libc", EntryPoint = "fstatat$INODE64")]
    private static extern int MacStatAtIntel(int dir, [MarshalAs(UnmanagedType.LPUTF8Str)] string name, out MacStat stat, int flags);
    [DllImport("libc", EntryPoint = "fstat")]
    private static extern int MacFStat(int fd, out MacStat stat);
    [DllImport("libc", EntryPoint = "fstat$INODE64")]
    private static extern int MacFStatIntel(int fd, out MacStat stat);
    [DllImport("libc", EntryPoint = "fstatfs")]
    private static extern int MacMountInfo(int fd, out MacMount mount);
    [DllImport("libc", EntryPoint = "fstatfs$INODE64")]
    private static extern int MacMountIntel(int fd, out MacMount mount);

    // O_PATH pins the inode without opening devices or waiting on FIFOs.
    // Walk from root by descriptor so replacing an ancestor cannot redirect the read.
    private static FileStream? OpenLinux(string path)
    {
        const int atFdcwd = -100, pathOnly = 0x200000, noFollow = 0x20000, closeOnExec = 0x80000, emptyPath = 0x1000;
        const uint typeAndLinks = 0x1 | 0x4;
        var fd = OpenAt(atFdcwd, "/", pathOnly | closeOnExec);
        if (fd < 0) return null;
        try
        {
            foreach (var part in path[1..].Split('/'))
            {
                var next = OpenAt(fd, part, pathOnly | noFollow | closeOnExec);
                if (next < 0) return null;
                Close(fd);
                fd = next;
            }
            if (StatX(fd, "", emptyPath, typeAndLinks, out var stat) != 0 || (stat.Mask & typeAndLinks) != typeAndLinks ||
                (stat.Mode & 0xf000) != 0x8000 || stat.Links != 1) return null;
            // Same local filesystems as Rust intake: ext, XFS, Btrfs, tmpfs, overlay, F2FS, ZFS, FAT, exFAT, NTFS.
            if (FileSystem(fd, out var fs) != 0 || unchecked((uint)fs.Type) is not
                (0xef53 or 0x58465342 or 0x9123683e or 0x01021994 or 0x794c7630 or
                 0xf2f52010 or 0x2fc12fc1 or 0x4d44 or 0x2011bab0 or 0x5346544e)) return null;
            return File.OpenRead($"/proc/self/fd/{fd}");
        }
        finally { Close(fd); }
    }

    [StructLayout(LayoutKind.Explicit, Size = 256)]
    private struct LinuxStat
    {
        [FieldOffset(0)] public uint Mask;
        [FieldOffset(16)] public uint Links;
        [FieldOffset(28)] public ushort Mode;
    }

    [StructLayout(LayoutKind.Explicit, Size = 256)]
    private struct LinuxFileSystem
    {
        [FieldOffset(0)] public nint Type;
    }

    [DllImport("libc", EntryPoint = "openat")]
    private static extern int OpenAt(int dir, [MarshalAs(UnmanagedType.LPUTF8Str)] string name, int flags);
    [DllImport("libc", EntryPoint = "close")]
    private static extern int Close(int fd);
    [DllImport("libc", EntryPoint = "statx")]
    private static extern int StatX(int fd, [MarshalAs(UnmanagedType.LPUTF8Str)] string name, int flags, uint mask, out LinuxStat stat);
    [DllImport("libc", EntryPoint = "fstatfs")]
    private static extern int FileSystem(int fd, out LinuxFileSystem stat);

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
