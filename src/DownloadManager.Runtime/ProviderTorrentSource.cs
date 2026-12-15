using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text;
using DownloadManager.Core;
using DownloadManager.Runtime.Remote;
using Microsoft.Win32.SafeHandles;

namespace DownloadManager.Runtime;

public sealed partial class DownloadManagerService
{
    private readonly byte[] _sourceKey = RandomNumberGenerator.GetBytes(32);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool SetFileInformationByHandle(SafeFileHandle handle, int infoClass, ref int disposition, uint size);

    // Only the local Windows client. Keep the exact file open, excluding replacement
    // and writes. The settings gate is never held while talking to the provider.
    internal async Task<T> WithProviderSourceAsync<T>(Guid id, string path, string? expected,
        Func<byte[], string, Task<T>> use, Func<T, bool> accepted, Action<T, bool> outcome,
        Func<string, T> fail, CancellationToken ct)
    {
        const string changed = "The source download changed or is unavailable. Review it again.";
        bool Current()
        {
            lock (_sync)
                return _jobs.TryGetValue(id, out var runtime) && !runtime.CancelledForRemoval
                    && runtime.Job is { State: DownloadState.Completed, TorrentFileReady: true, Torrent: null, FileRemovedAfterExtraction: false }
                    && runtime.Job.FinalFilePath == path
                    && !_jobs.Values.Any(other => other != runtime && string.Equals(other.Job.FinalFilePath, path, StringComparison.OrdinalIgnoreCase));
        }
        if (!OperatingSystem.IsWindows() || !Current() || !Path.IsPathFullyQualified(path)) return fail(changed);
        const uint read = 0x80000000, delete = 0x10000, openReparsePoint = 0x00200000;
        using var file = CreateFileW(path, read | delete, FileShare.Read, IntPtr.Zero, FileMode.Open, openReparsePoint, IntPtr.Zero);
        if (file.IsInvalid || !GetFileInformationByHandle(file, out var info)
            || (info.FileAttributes & (uint)(FileAttributes.Directory | FileAttributes.ReparsePoint)) != 0
            || info.NumberOfLinks != 1 || info.FileSizeHigh != 0 || info.FileSizeLow is 0 or > TorrentMetadata.MaxFileBytes)
            return fail(changed);
        var index = ((ulong)info.FileIndexHigh << 32) | info.FileIndexLow;
        if (index is 0 or ulong.MaxValue) return fail(changed);
        bool SamePath()
        {
            var buffer = new StringBuilder(32768);
            var n = GetFinalPathNameByHandleW(file, buffer, (uint)buffer.Capacity, 0);
            return n > 0 && n < buffer.Capacity && buffer.ToString().Equals(@"\\?\" + path, StringComparison.OrdinalIgnoreCase);
        }
        if (!SamePath()) return fail(changed);
        var bytes = new byte[info.FileSizeLow];
        try
        {
            for (var offset = 0; offset < bytes.Length;)
            {
                var count = await RandomAccess.ReadAsync(file, bytes.AsMemory(offset), offset, ct).ConfigureAwait(false);
                if (count == 0) return fail(changed);
                offset += count;
            }
        }
        catch (IOException) { return fail(changed); }
        if (TorrentFromBytes(bytes).Input is null) return fail(changed);
        var proof = Encoding.UTF8.GetBytes($"{id:N}:{info.VolumeSerialNumber}:{index}:{info.CreationTime.dwHighDateTime}:{info.CreationTime.dwLowDateTime}:{Convert.ToHexString(SHA256.HashData(bytes))}:{path}");
        var token = Convert.ToHexString(HMACSHA256.HashData(_sourceKey, proof));
        if (!Current() || (expected is not null && expected != token)) return fail(changed);
        var result = await use(bytes, token).ConfigureAwait(false);
        if (expected is null || !accepted(result)) return result;

        // No deletion-by-path marker: a crash must never authorize deleting a
        // replacement at restart. On any uncertainty leave the payload alone.
        bool removed = false;
        await _settingsUpdateGate.WaitAsync(CancellationToken.None).ConfigureAwait(false);
        try
        {
            if (Current() && SamePath() && accepted(result) && (await RemoveCoreAsync(id, false, CancellationToken.None).ConfigureAwait(false)).Ok)
            {
                int disposition = 1;
                removed = accepted(result) && SetFileInformationByHandle(file, 4, ref disposition, sizeof(int));
                RequestPackageCheck();
            }
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or InvalidOperationException)
        {
            _log?.Invoke($"Provider source cleanup failed: {e.GetType().Name}");
        }
        finally { _settingsUpdateGate.Release(); }
        outcome(result, removed);
        return result;
    }
}
