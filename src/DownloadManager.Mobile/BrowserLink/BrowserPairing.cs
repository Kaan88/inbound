using System.Globalization;
using System.Security.Cryptography;
using System.Text;
using DownloadManager.Mobile.Remote;

namespace DownloadManager.Mobile.BrowserLink;

/// <summary>The browser this phone's app is paired with, as the settings page shows it.</summary>
public sealed record PairedBrowser(string Name, DateTimeOffset PairedAt);

/// <summary>
/// The one browser that may send downloads to this app on the same phone. A code from the app's settings (8 characters,
/// 10 minutes, one use, 20 wrong tries) gives the extension a random token; only its SHA-256 is kept, sealed by the phone's
/// secret store, together with the extension's origin. A new pairing replaces the old one.
/// </summary>
public sealed class BrowserPairing(ISecretStore store, TimeProvider? time = null)
{
    // The server's alphabet and token prefix (DownloadManager.Server.Auth.Pairing): the extension checks both.
    private const string Alphabet = "ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    public const int CodeLength = 8;
    public const string TokenPrefix = "ibt_";
    public const int MaxWrongTries = 20;
    public static readonly TimeSpan CodeLifetime = TimeSpan.FromMinutes(10);
    private const string SecretName = "edge-link";

    private sealed record Saved(byte[] Hash, string Origin, string Name, DateTimeOffset PairedAt);

    private readonly TimeProvider _time = time ?? TimeProvider.System;
    private readonly object _gate = new();
    private string? _code;
    private byte[]? _codeKey;
    private DateTimeOffset _codeExpires;
    private int _wrongTries;
    private Saved? _saved;
    private bool _read;

    /// <summary>A pairing was made or removed. Raised on the thread that did it.</summary>
    public event Action? Changed;

    public PairedBrowser? Current
    {
        get { lock (_gate) return Read() is { } saved ? new PairedBrowser(saved.Name, saved.PairedAt) : null; }
    }

    /// <summary>A new code, which ends any earlier one.</summary>
    public string NewCode()
    {
        var code = RandomNumberGenerator.GetString(Alphabet, CodeLength);
        lock (_gate)
        {
            _code = code;
            _codeKey = null;
            _codeExpires = _time.GetUtcNow() + CodeLifetime;
            _wrongTries = 0;
        }

        return code;
    }

    public void CancelCode()
    {
        lock (_gate) _code = null;
    }

    /// <summary>
    /// Proves to an extension that this app shows the code, before the extension sends it: another app that took the port would
    /// otherwise get the code, pair itself and be handed every link. The key is made slowly from the code, so that the answer
    /// does not help anyone guess it. Null when no code is shown.
    /// </summary>
    public string? ProveCode(string nonce, string origin)
    {
        lock (_gate)
        {
            if (_code is null || _time.GetUtcNow() >= _codeExpires) return null;
            _codeKey ??= Rfc2898DeriveBytes.Pbkdf2(Encoding.UTF8.GetBytes(_code), "inbound-pair"u8.ToArray(), 100_000, HashAlgorithmName.SHA256, 32);
            return Convert.ToHexStringLower(HMACSHA256.HashData(_codeKey, Encoding.UTF8.GetBytes($"inbound-pair\n{origin}\n{nonce}")));
        }
    }

    /// <summary>The token for the extension at <paramref name="origin"/>, or null for a wrong, used or expired code.</summary>
    public string? Redeem(string? code, string origin, string? name)
    {
        var given = (code ?? "").Replace(" ", "").Replace("-", "").ToUpperInvariant();
        string token;
        lock (_gate)
        {
            if (_code is null) return null;
            if (_time.GetUtcNow() >= _codeExpires) { _code = null; return null; }
            if (!CryptographicOperations.FixedTimeEquals(Encoding.UTF8.GetBytes(given), Encoding.UTF8.GetBytes(_code)))
            {
                if (++_wrongTries >= MaxWrongTries) _code = null;
                return null;
            }

            token = TokenPrefix + Convert.ToBase64String(RandomNumberGenerator.GetBytes(32)).TrimEnd('=').Replace('+', '-').Replace('/', '_');
            var saved = new Saved(Hash(token), origin, CleanName(name), _time.GetUtcNow());
            // Written first: a token the phone could not keep is never handed out, and the code stays usable.
            store.Write(SecretName, string.Join('\n', Convert.ToHexString(saved.Hash), saved.Origin,
                saved.PairedAt.ToUnixTimeSeconds().ToString(CultureInfo.InvariantCulture), saved.Name));
            _code = null;
            _saved = saved;
            _read = true;
        }

        Changed?.Invoke();
        return token;
    }

    /// <summary>Whether this is the paired extension: its token, sent from the origin that paired.</summary>
    public bool Authenticate(string? token, string origin)
    {
        if (string.IsNullOrEmpty(token) || token.Length > 128) return false;
        lock (_gate)
            return Read() is { } saved && saved.Origin == origin && CryptographicOperations.FixedTimeEquals(Hash(token), saved.Hash);
    }

    /// <summary>
    /// Proves to the paired extension that it reached this app, before it sends a link or a cookie: another app could take the
    /// port while this one is not listening. Keyed with the token's hash, which only the two of them know. Null when that
    /// extension is not paired.
    /// </summary>
    public string? Prove(string nonce, string origin)
    {
        lock (_gate)
        {
            if (Read() is not { } saved || saved.Origin != origin) return null;
            return Convert.ToHexStringLower(HMACSHA256.HashData(saved.Hash, Encoding.UTF8.GetBytes($"inbound-phone\n{origin}\n{nonce}")));
        }
    }

    public void Remove()
    {
        lock (_gate)
        {
            _code = null;
            _saved = null;
            _read = true;
            store.Delete(SecretName);
        }

        Changed?.Invoke();
    }

    private Saved? Read()
    {
        // Nothing found is asked again: the phone's secret store also says "nothing" when it could not read just now.
        if (_read) return _saved;
        var parts = store.Read(SecretName)?.Split('\n');
        if (parts is not { Length: 4 } || parts[0].Length != 64 || !parts[0].All(char.IsAsciiHexDigit)
            || !long.TryParse(parts[2], NumberStyles.None, CultureInfo.InvariantCulture, out var at)) return null;
        _read = true;
        return _saved = new Saved(Convert.FromHexString(parts[0]), parts[1], parts[3], DateTimeOffset.FromUnixTimeSeconds(at));
    }

    private static byte[] Hash(string token) => SHA256.HashData(Encoding.UTF8.GetBytes(token));

    private static string CleanName(string? name)
    {
        var clean = new string((name ?? "").Where(c => !char.IsControl(c)).Take(60).ToArray()).Trim();
        return clean.Length == 0 ? "Browser" : clean;
    }
}
