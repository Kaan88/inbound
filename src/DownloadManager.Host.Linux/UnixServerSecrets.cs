using DownloadManager.Host;
using DownloadManager.Persistence;

// The shared ServerStore binds ServerSecrets.For in this namespace.
namespace DownloadManager.Desktop.WinUI;

/// <summary>The stdio child may open the Host's existing key, never provision a second one.</summary>
internal sealed class ServerSecrets(string dataFolder) : ISecretProtector
{
    private ISecretProtector? _opened;

    internal static ISecretProtector For(string dataFolder) => new ServerSecrets(dataFolder);

    public string Prefix => AesGcmSecretProtector.BlobPrefix;

    public string Protect(string plaintext, ReadOnlySpan<byte> purpose) =>
        (_opened ??= Open()).Protect(plaintext, purpose);

    public string? Unprotect(string protectedValue, ReadOnlySpan<byte> purpose) =>
        string.IsNullOrEmpty(protectedValue) ? null : (_opened ??= Open()).Unprotect(protectedValue, purpose);

    private ISecretProtector Open()
    {
        var file = Path.Combine(dataFolder, AesGcmSecretProtector.DefaultFileName);
        var hasFile = File.Exists(file);
        using var keyring = !hasFile && OperatingSystem.IsLinux()
            ? SecretServiceKeyStore.TryOpen(dataFolder, _ => { }) : null;
        ISecretKeyStore? store = hasFile ? new ExistingFile(file)
            : OperatingSystem.IsMacOS() ? MacKeychainKeyStore.TryOpen(dataFolder, _ => { }) : keyring;
        return (store is null ? null : AesGcmSecretProtector.OpenExisting(store))
            ?? throw new IOException("Start Inbound before saving a server.");
    }

    private sealed class ExistingFile(string path) : ISecretKeyStore
    {
        public string Describe => path;
        public byte[] TryRead() => File.ReadAllBytes(path);
        public void Create(byte[] key) => throw new NotSupportedException();
    }
}
