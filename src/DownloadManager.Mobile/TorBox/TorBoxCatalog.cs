using DownloadManager.Contracts;

namespace DownloadManager.Mobile.TorBox;

/// <summary>
/// What is on the TorBox account, read a page at a time per kind (torrents, web downloads, usenet), as the desktop's and the web UI's
/// My TorBox read it. The phone's screen (t5) shows every kind in one list, so each kind is read to its end, up to
/// <see cref="MaxItemsPerKind"/>. Plain logic, no views and no requests: the screen asks for <see cref="NextPage"/> and hands back
/// the answer.
/// </summary>
public sealed class TorBoxCatalog
{
    /// <summary>The largest page the Host serves.</summary>
    public const int PageSize = 250;

    /// <summary>How many items of one kind are read at most: past this the screen says that TorBox lists more.</summary>
    public const int MaxItemsPerKind = 2000;

    private readonly Dictionary<string, Page> _pages = new(StringComparer.Ordinal);
    private int _epoch;

    /// <summary>The kinds the account can list, in the Host's order. Empty when the account has no catalog (nothing to browse).</summary>
    public IReadOnlyList<string> Kinds { get; private set; } = [];

    /// <summary>Bumped by every <see cref="Reset"/>: an answer to a request made before it is ignored.</summary>
    public int Epoch => _epoch;

    /// <summary>The kinds an account offers for browsing: those <c>remote.item.get</c> reads, when it has a catalog at all.</summary>
    public static IReadOnlyList<string> BrowsableKinds(RemoteAccountDto? account) =>
        account is { HasKey: true, KeyUnreadable: false } && account.Capabilities.Any(c => string.Equals(c, "catalog", StringComparison.OrdinalIgnoreCase))
            ? account.ItemKinds.Where(k => k is "torrents" or "webdl" or "usenet").Distinct(StringComparer.Ordinal).ToList()
            : [];

    /// <summary>Starts over with these kinds: everything read so far goes (another key can be another account).</summary>
    public void Reset(IReadOnlyList<string> kinds)
    {
        _epoch++;
        _pages.Clear();
        Kinds = kinds.ToList();
        foreach (var kind in Kinds) _pages[kind] = new Page();
    }

    /// <summary>Every item read so far, of every kind.</summary>
    public IEnumerable<RemoteItemDto> Items => _pages.Values.SelectMany(p => p.Items);

    /// <summary>Some kind's first page has come back (or failed), so the list can be drawn from the account.</summary>
    public bool AnyLoaded => _pages.Values.Any(p => p.Loaded);

    /// <summary>Every kind has been read to its end, or to the limit, or failed.</summary>
    public bool Done => _pages.Values.All(p => p.Loaded && !p.Restart && !p.Asking && (!p.HasMore || p.Failure is not null || p.Offset >= MaxItemsPerKind));

    /// <summary>A kind stopped at <see cref="MaxItemsPerKind"/> with more on the account (the Host only says its last page was full).</summary>
    public bool Capped => _pages.Values.Any(p => p.HasMore && p.Failure is null && p.Offset >= MaxItemsPerKind);

    /// <summary>The first failure of a kind, in TorBox's or the Host's words, or null.</summary>
    public string? Failure => _pages.Values.Select(p => p.Failure).FirstOrDefault(f => f is not null);

    /// <summary>The next page to ask for, or null when nothing is left to read. A kind whose request is out is skipped.</summary>
    public TorBoxPageRequest? NextPage(bool fresh = false)
    {
        foreach (var kind in Kinds)
        {
            var page = _pages[kind];
            if (page.Asking || page.Failure is not null) continue;
            if (!page.Loaded || page.Restart) return Ask(kind, page, 0, fresh);
            if (page.HasMore && page.Offset < MaxItemsPerKind) return Ask(kind, page, page.Offset, fresh);
        }

        return null;
    }

    private TorBoxPageRequest Ask(string kind, Page page, int offset, bool fresh)
    {
        page.Asking = true;
        return new TorBoxPageRequest(kind, offset, PageSize, fresh || page.Fresh, _epoch);
    }

    /// <summary>Takes an answer in; false when it is stale (asked before a <see cref="Reset"/>) and was dropped.</summary>
    public bool Apply(TorBoxPageRequest request, RemoteItemResult result)
    {
        if (request.Epoch != _epoch || !_pages.TryGetValue(request.Kind, out var page)) return false;
        page.Asking = false;
        page.Loaded = true;
        page.Restart = false;
        if (!result.Ok)
        {
            page.Failure = TorBoxText.Failure(result.Error, result.FailureKind);
            return true;
        }

        page.Failure = null;
        if (request.Offset == 0) page.Seen.Clear();
        var added = 0;
        foreach (var item in result.Items)
        {
            if (page.Removed.Contains(item.ItemId)) continue; // deleted here while this page was on its way
            // The account can shift between pages: an item seen on an earlier page is not listed twice. A re-read replaces in place, so
            // what was read stays on show until the kind is read to its end.
            var at = page.Items.FindIndex(known => known.ItemId == item.ItemId);
            if (at >= 0) page.Items[at] = item; else page.Items.Add(item);
            if (page.Seen.Add(item.ItemId)) added++;
        }

        page.Offset = request.Offset + result.Items.Count;
        // A page that brings nothing new (a Host or provider that ignores the offset) ends the kind rather than asking forever.
        page.HasMore = result.HasMore && result.Items.Count > 0 && added > 0;
        if (!page.HasMore || page.Offset >= MaxItemsPerKind)
        {
            // Read to its end: what this read did not see has left the account.
            page.Items.RemoveAll(known => !page.Seen.Contains(known.ItemId));
            page.Fresh = false;
        }

        return true;
    }

    /// <summary>A request that never came back (the Host did not answer): the kind shows the words and is not asked again until a refresh.</summary>
    public bool Fail(TorBoxPageRequest request, string words)
    {
        if (request.Epoch != _epoch || !_pages.TryGetValue(request.Kind, out var page)) return false;
        page.Asking = false;
        page.Loaded = true;
        page.Restart = false;
        page.Failure = words;
        return true;
    }

    /// <summary>Reads every kind again from its first page; <paramref name="fresh"/> asks TorBox past its own cache.</summary>
    public void Refresh(bool fresh)
    {
        _epoch++;
        foreach (var page in _pages.Values)
        {
            page.Asking = false;
            page.Failure = null;
            page.Loaded = page.Items.Count > 0; // what was read stays on show until the new pages come
            page.HasMore = false;
            page.Offset = 0;
            page.Fresh = fresh; // kept for every page of this read, not only the first
            page.Restart = true;
            page.Removed.Clear();
        }
    }

    /// <summary>A newer read of one item (its files sheet asks for it) replaces the listed one; the files are not kept.</summary>
    public void Update(RemoteItemDto item)
    {
        if (!_pages.TryGetValue(item.Kind, out var page)) return;
        var at = page.Items.FindIndex(known => known.ItemId == item.ItemId);
        if (at < 0) return;
        var copy = Copy(item);
        copy.Files = null;
        page.Items[at] = copy;
    }

    /// <summary>The item left the account (deleted from TorBox).</summary>
    public bool Remove(string kind, string itemId)
    {
        if (!_pages.TryGetValue(kind, out var page)) return false;
        page.Removed.Add(itemId); // a page already on its way must not bring it back
        return page.Items.RemoveAll(i => i.ItemId == itemId) > 0;
    }

    public RemoteItemDto? Find(string kind, string itemId) =>
        _pages.TryGetValue(kind, out var page) ? page.Items.FirstOrDefault(i => i.ItemId == itemId) : null;

    private static RemoteItemDto Copy(RemoteItemDto item) => new()
    {
        Provider = item.Provider, Kind = item.Kind, ItemId = item.ItemId, Name = item.Name, Size = item.Size, Stage = item.Stage,
        RawState = item.RawState, Progress = item.Progress, SpeedBytesPerSecond = item.SpeedBytesPerSecond, EtaSeconds = item.EtaSeconds,
        Cached = item.Cached, Error = item.Error, CreatedAt = item.CreatedAt, UpdatedAt = item.UpdatedAt, ExpiresAt = item.ExpiresAt,
        FileCount = item.FileCount, Files = item.Files,
    };

    private sealed class Page
    {
        public List<RemoteItemDto> Items { get; } = [];
        public HashSet<string> Seen { get; } = new(StringComparer.Ordinal);
        public HashSet<string> Removed { get; } = new(StringComparer.Ordinal);
        public int Offset { get; set; }
        public bool HasMore { get; set; }
        public bool Loaded { get; set; }
        public bool Asking { get; set; }
        public bool Fresh { get; set; }
        public bool Restart { get; set; }
        public string? Failure { get; set; }
    }
}

/// <summary>One <c>remote.item.get</c> page to ask for, and the catalog's epoch when it was asked.</summary>
public sealed record TorBoxPageRequest(string Kind, int Offset, int Limit, bool Fresh, int Epoch);
