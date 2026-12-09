using System.Runtime.InteropServices;
using System.Text;
using Microsoft.Win32.SafeHandles;

namespace DownloadManager.Runtime;

/// <summary>Who a file is on its volume (Windows file ID), so it can be found again after a move or rename.</summary>
public sealed record FileIdentity(uint VolumeSerial, ulong FileId, long Length);

public enum DraggedFileOutcomeKind
{
    /// <summary>The file is still at its path (a copy, a cancelled drag, or a move that hasn't happened yet).</summary>
    StillThere,
    /// <summary>The file is at <see cref="DraggedFileOutcome.NewPath"/> now.</summary>
    Moved,
    /// <summary>The file left its path and can't be found: moved to another drive, deleted, or to the Recycle Bin.</summary>
    Gone,
}

public sealed record DraggedFileOutcome(DraggedFileOutcomeKind Kind, string? NewPath = null);

/// <summary>
/// Issue #68: where a dragged file went. Explorer reports no destination for a drop, and an optimized move may even
/// report no effect at all, so the file is found by identity instead: before the drag <see cref="Capture"/> reads its
/// volume serial and file ID; afterwards, when the old path is empty, <c>OpenFileById</c> on that volume plus
/// <c>GetFinalPathNameByHandle</c> give its new path. That works for any move or rename on the same NTFS/ReFS volume
/// and costs nothing while idle: no watcher, no lasting polling. NTFS only in practice: FAT and exFAT have no stable
/// file IDs, so a move there isn't followed (the file is <see cref="DraggedFileOutcomeKind.Gone"/>); a ReFS file whose
/// ID needs 128 bits has no 64-bit ID (<see cref="InvalidFileId"/>) and isn't followed either. A move to another drive
/// makes a new file (a new ID) and deletes the old one, so it is Gone, as is the Recycle Bin.
/// </summary>
public static class MovedFileFinder
{
    /// <summary>
    /// The waits between looks while the file is still at its old path, when the drop said Move: the drop target may
    /// finish the move a moment after the drag returns. About 7 seconds in all, then it stops.
    /// </summary>
    private static readonly TimeSpan[] MoveWaits =
        [TimeSpan.FromMilliseconds(250), TimeSpan.FromSeconds(1), TimeSpan.FromSeconds(2), TimeSpan.FromSeconds(4)];

    /// <summary>The one wait when the drop didn't say Move (an optimized move reports none).</summary>
    private static readonly TimeSpan[] OtherWaits = [TimeSpan.FromMilliseconds(500)];

    /// <summary>The identity of the file at <paramref name="path"/>, or null when it can't be read or off Windows.</summary>
    public static FileIdentity? Capture(string path)
    {
        if (!OperatingSystem.IsWindows()) return null;
        try
        {
            using var handle = CreateFileW(path, 0, FileShare.ReadWrite | FileShare.Delete, IntPtr.Zero, FileMode.Open, 0, IntPtr.Zero);
            if (handle.IsInvalid || !GetFileInformationByHandle(handle, out var info)) return null;
            if ((info.FileAttributes & 0x10) != 0) return null; // a folder
            return IdentityOf(info.VolumeSerialNumber, ((ulong)info.FileIndexHigh << 32) | info.FileIndexLow,
                ((long)info.FileSizeHigh << 32) | info.FileSizeLow);
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or ArgumentException or DllNotFoundException or EntryPointNotFoundException)
        {
            return null;
        }
    }

    /// <summary>
    /// The 64-bit file ID <c>GetFileInformationByHandle</c> gives when a file's real ID needs 128 bits (ReFS):
    /// FILE_INVALID_FILE_ID. It names no file, and opening it by ID could find another one, so such a file has no identity
    /// (review of #69, item 8); after a drag it is then followed only by its old path (gone means the missing-file note).
    /// </summary>
    internal const ulong InvalidFileId = ulong.MaxValue;

    internal static FileIdentity? IdentityOf(uint volumeSerial, ulong fileId, long length) =>
        fileId == InvalidFileId ? null : new FileIdentity(volumeSerial, fileId, length);

    /// <summary>
    /// Where the file captured as <paramref name="identity"/> from <paramref name="originalPath"/> is now: the old path
    /// is looked at right away and then after each of a few short waits (longer when <paramref name="dropSaidMove"/>),
    /// stopping at the first change. Pass dropSaidMove when the drag's effect included Move.
    /// </summary>
    public static async Task<DraggedFileOutcome> FindAsync(
        string originalPath, FileIdentity? identity, bool dropSaidMove, CancellationToken cancellationToken = default)
    {
        var waits = dropSaidMove ? MoveWaits : OtherWaits;
        for (var look = 0; ; look++)
        {
            if (!File.Exists(originalPath) || (identity is not null && Capture(originalPath) is { } now && now.FileId != identity.FileId))
                return Locate(originalPath, identity) is { } found
                    ? new DraggedFileOutcome(DraggedFileOutcomeKind.Moved, found)
                    : new DraggedFileOutcome(DraggedFileOutcomeKind.Gone);
            if (look >= waits.Length) return new DraggedFileOutcome(DraggedFileOutcomeKind.StillThere);
            await Task.Delay(waits[look], cancellationToken).ConfigureAwait(false);
        }
    }

    /// <summary>
    /// The current path of the file with <paramref name="identity"/>, opened through a folder on the volume of
    /// <paramref name="originalPath"/>; null when it isn't there, is another file, or is in the Recycle Bin.
    /// </summary>
    public static string? Locate(string originalPath, FileIdentity? identity)
    {
        if (identity is null || !OperatingSystem.IsWindows()) return null;
        try
        {
            var hint = HintFolder(originalPath);
            if (hint is null) return null;
            using var volume = CreateFileW(hint, 0, FileShare.ReadWrite | FileShare.Delete, IntPtr.Zero, FileMode.Open, BackupSemantics, IntPtr.Zero);
            if (volume.IsInvalid) return null;
            var descriptor = new FileIdDescriptor { Size = (uint)Marshal.SizeOf<FileIdDescriptor>(), Type = 0, FileId = (long)identity.FileId };
            using var file = OpenFileById(volume, ref descriptor, 0, FileShare.ReadWrite | FileShare.Delete, IntPtr.Zero, 0);
            if (file.IsInvalid || !GetFileInformationByHandle(file, out var info)) return null;
            if (info.VolumeSerialNumber != identity.VolumeSerial || (info.FileAttributes & 0x10) != 0) return null;
            if ((((long)info.FileSizeHigh << 32) | info.FileSizeLow) != identity.Length) return null;
            var path = FinalPath(file);
            if (path is null || IsRecycleBin(path) || !File.Exists(path)) return null;
            return path;
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or ArgumentException or DllNotFoundException or EntryPointNotFoundException)
        {
            return null;
        }
    }

    internal static bool IsRecycleBin(string path) =>
        path.Split(Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar)
            .Any(part => part.Equals("$Recycle.Bin", StringComparison.OrdinalIgnoreCase) || part.Equals("RECYCLER", StringComparison.OrdinalIgnoreCase));

    private static string? HintFolder(string originalPath)
    {
        for (var folder = Path.GetDirectoryName(Path.GetFullPath(originalPath)); folder is not null; folder = Path.GetDirectoryName(folder))
            if (Directory.Exists(folder)) return folder;
        return null;
    }

    private static string? FinalPath(SafeFileHandle handle)
    {
        var buffer = new StringBuilder(1024);
        var length = GetFinalPathNameByHandleW(handle, buffer, (uint)buffer.Capacity, 0);
        if (length >= buffer.Capacity)
        {
            buffer = new StringBuilder((int)length + 1);
            length = GetFinalPathNameByHandleW(handle, buffer, (uint)buffer.Capacity, 0);
        }
        if (length == 0 || length >= buffer.Capacity) return null;
        var path = buffer.ToString();
        if (path.StartsWith(@"\\?\UNC\", StringComparison.OrdinalIgnoreCase)) return @"\\" + path[8..];
        return path.StartsWith(@"\\?\", StringComparison.Ordinal) ? path[4..] : path;
    }

    private const uint BackupSemantics = 0x02000000;

    [StructLayout(LayoutKind.Sequential)]
    private struct FileIdDescriptor
    {
        public uint Size;
        public int Type;
        public long FileId;
        public long ExtendedPart; // the union is 16 bytes (FILE_ID_128)
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct ByHandleFileInformation
    {
        public uint FileAttributes;
        public System.Runtime.InteropServices.ComTypes.FILETIME CreationTime;
        public System.Runtime.InteropServices.ComTypes.FILETIME LastAccessTime;
        public System.Runtime.InteropServices.ComTypes.FILETIME LastWriteTime;
        public uint VolumeSerialNumber;
        public uint FileSizeHigh;
        public uint FileSizeLow;
        public uint NumberOfLinks;
        public uint FileIndexHigh;
        public uint FileIndexLow;
    }

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool GetFileInformationByHandle(SafeFileHandle handle, out ByHandleFileInformation info);

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern SafeFileHandle CreateFileW(string name, uint access, FileShare share, IntPtr security,
        FileMode mode, uint flags, IntPtr template);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern SafeFileHandle OpenFileById(SafeFileHandle volumeHint, ref FileIdDescriptor fileId, uint access,
        FileShare share, IntPtr security, uint flags);

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern uint GetFinalPathNameByHandleW(SafeFileHandle handle, StringBuilder path, uint length, uint flags);
}
