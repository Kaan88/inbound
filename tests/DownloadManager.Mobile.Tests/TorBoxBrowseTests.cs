using DownloadManager.Contracts;
using DownloadManager.Mobile.TorBox;

namespace DownloadManager.Mobile.Tests;

/// <summary>My TorBox on the phone lists the whole account (t5), not only the jobs Inbound added.</summary>
public sealed class TorBoxBrowseTests
{
    private static RemoteItemDto Item(string id, string stage = "ready", string kind = "torrents", string? name = null, long size = 0, int files = 0,
        double progress = 0, string? error = null, int minute = 0) => new()
    {
        Provider = "torbox", Kind = kind, ItemId = id, Name = name ?? "item-" + id, Stage = stage, Size = size, FileCount = files, Progress = progress,
        Error = error, CreatedAt = new DateTimeOffset(2026, 12, 1, 12, minute, 0, TimeSpan.Zero),
    };

    private static RemoteJobDto Job(string state, string? itemId, string kind = "torrents", string? name = "job", string? stage = null, double progress = 0,
        int minute = 0) => new()
    {
        Id = Guid.NewGuid(), Provider = "torbox", Kind = kind, State = state, ItemId = itemId, Name = name, Stage = stage, Progress = progress,
        CreatedAt = new DateTimeOffset(2026, 12, 1, 12, minute, 0, TimeSpan.Zero), UpdatedAt = new DateTimeOffset(2026, 12, 1, 12, minute, 0, TimeSpan.Zero),
    };

    private static RemoteAccountDto Account(bool catalog = true, bool hasKey = true) => new()
    {
        Provider = "torbox", HasKey = hasKey, Capabilities = catalog ? ["account", "catalog", "torrents"] : ["account", "torrents"],
        ItemKinds = ["torrents", "webdl", "usenet"],
    };

    // ---- The rows: the mockup's six cards from the account ----

    [Fact]
    public void ItemsNoJobFollowsReadAsTheMockupsCards()
    {
        var rows = TorBoxRows.Merge([], [
            Item("1", "ready", "webdl", "conference-talk-1080p.mp4", 1_400_000_000, 1, minute: 4),
            Item("2", "ready", "torrents", "internet-archive-public-domain-audio", 8_800_000_000, 212, minute: 3),
            Item("3", "processing", "torrents", "Blender open movies", 41_700_000_000, 30, progress: 0.37, minute: 2),
            Item("4", "failed", "torrents", "old-mirror-snapshot", error: "no peers", minute: 1),
        ], "on this phone");

        Assert.Equal(["Blender open movies", "conference-talk-1080p.mp4", "internet-archive-public-domain-audio", "old-mirror-snapshot"], rows.Select(r => r.Name));
        Assert.Equal("Fetching · 37% · 30 files · 41.7 GB", rows[0].Line);
        Assert.Equal(0.37, rows[0].Progress);
        Assert.Equal(TorBoxRowAction.None, rows[0].Action);
        Assert.Equal("Ready · web download · 1.4 GB", rows[1].Line);
        Assert.Equal(TorBoxRowAction.Get, rows[1].Action);
        Assert.True(rows[1].GetsByItem);
        Assert.False(rows[1].HasJob);
        Assert.Equal("Ready · 212 files · 8.8 GB", rows[2].Line);
        Assert.Equal("Failed on TorBox · no peers", rows[3].Line);
        Assert.Equal(TorBoxRowAction.Delete, rows[3].Action);
        Assert.True(rows[3].CanDeleteFromTorBox);
        Assert.Equal("All 4", TorBoxRows.ChipLabel(rows, TorBoxChip.All));
        Assert.Equal("Ready 2", TorBoxRows.ChipLabel(rows, TorBoxChip.Ready));
        Assert.Equal("On TorBox 1", TorBoxRows.ChipLabel(rows, TorBoxChip.OnTorBox));
        Assert.Equal("Failed 1", TorBoxRows.ChipLabel(rows, TorBoxChip.Failed));
    }

    [Fact]
    public void AnItemAJobFollowsTakesTheJobsWordsAndTheItemsSize()
    {
        var onPhone = Job("localStarted", "5", name: "debian-13.2.0-amd64");
        var rows = TorBoxRows.Merge([onPhone], [Item("5", "ready", name: "debian-13.2.0-amd64", size: 3_900_000_000, files: 3)], "on this phone");

        var row = Assert.Single(rows);
        Assert.Equal("Ready · 3 files · 3.9 GB · on this phone", row.Line);
        Assert.Equal(TorBoxRowAction.OnPhone, row.Action);
        Assert.Equal(onPhone.Id, row.Id);
        Assert.NotNull(row.Item);
        Assert.False(row.GetsByItem);
        Assert.False(row.FilesByItem); // the job's own files, with what was chosen
    }

    [Fact]
    public void AnItemKeepsItsPlaceWhenAJobStartsFollowingIt()
    {
        var oldItem = Item("1", "ready", minute: 1);
        var newer = Item("2", "ready", minute: 5);
        Assert.Equal(["item-2", "item-1"], TorBoxRows.Merge([], [oldItem, newer], "on this phone").Select(r => r.Name));
        var job = Job("waiting", "1", stage: "ready", minute: 30); // Get was pressed on the old item just now
        var rows = TorBoxRows.Merge([job], [oldItem, newer], "on this phone");
        Assert.Equal(["item-2", "job"], rows.Select(r => r.Name));
    }

    [Fact]
    public void ABlockedJobOnAListedItemKeepsItsOwnFiles()
    {
        var blocked = Job("blocked", "4");
        var row = Assert.Single(TorBoxRows.Merge([blocked], [Item("4")], "on this phone"));
        Assert.Equal(("Blocked", blocked.Id), (row.Word, row.Id));
        Assert.True(row.HasJob);
        Assert.False(row.FilesByItem);
        Assert.True(row.CanDeleteFromTorBox);
    }

    [Fact]
    public void AJobWaitingForItsChoiceGetsByTheJobNotByAddingTheItemAgain()
    {
        var waiting = Job("awaitingSelection", "6");
        var row = Assert.Single(TorBoxRows.Merge([waiting], [Item("6")], "on this phone"));
        Assert.Equal(TorBoxRowAction.Get, row.Action);
        Assert.False(row.GetsByItem);
        Assert.False(row.FilesByItem);
        Assert.Equal(waiting.Id, row.Id);
    }

    [Fact]
    public void AFailedJobOnAReadyItemOffersGetAgainByTheItem()
    {
        var failed = Job("failed", "7");
        var row = Assert.Single(TorBoxRows.Merge([failed], [Item("7", "ready")], "on this phone"));
        Assert.Equal("Ready", row.Word);
        Assert.True(row.GetsByItem);
        Assert.True(row.FilesByItem);
        Assert.Equal(failed.Id, row.Id);
    }

    [Fact]
    public void ALiveJobWinsOverAFailedOneOnTheSameItemAndNeitherShowsTwice()
    {
        var failed = Job("failed", "8", minute: 9);
        var live = Job("waiting", "8", stage: "processing", progress: 0.5, minute: 1);
        var row = Assert.Single(TorBoxRows.Merge([failed, live], [Item("8", "processing")], "on this phone"));
        Assert.Equal(live.Id, row.Id);
        Assert.Equal("Fetching", row.Word);
    }

    [Fact]
    public void JobsTorBoxHasNoListedItemForStayOnTheList()
    {
        var sent = Job("waiting", null, name: "just sent");
        var other = new RemoteJobDto { Id = Guid.NewGuid(), Provider = "other", State = "waiting", Kind = "torrents" };
        var rows = TorBoxRows.Merge([sent, other], [Item("9")], "on this phone");
        Assert.Equal(2, rows.Count);
        Assert.Contains(rows, r => r.Id == sent.Id && r.Item is null && r.Word == "Waiting");
    }

    [Fact]
    public void AnUnnamedItemIsNamedByItsKindAndId()
    {
        var item = Item("42", kind: "usenet");
        item.Name = " ";
        var row = TorBoxRows.FromItem(item);
        Assert.Equal("Usenet item 42", row.Name);
        Assert.Equal("Ready · usenet", row.Line);
        Assert.False(row.IsTorrent);
        Assert.Equal("usenet/42", row.Key);
    }

    [Fact]
    public void AnItemWaitingOrStalledOnTorBoxSaysSo()
    {
        Assert.Equal("Waiting", TorBoxRows.FromItem(Item("1", "queued")).Word);
        Assert.Equal("Waiting", TorBoxRows.FromItem(Item("1", "metadataPending")).Word);
        Assert.Equal("Stalled", TorBoxRows.FromItem(Item("1", "stalled")).Word);
        var stalled = TorBoxRows.FromItem(Item("1", "stalled", progress: 0.4));
        Assert.Equal(("Stalled", "Stalled · 40%", (double?)null), (stalled.Word, stalled.Line, stalled.Progress)); // not "Fetching"
        Assert.Equal(TorBoxGroup.OnTorBox, TorBoxRows.FromItem(Item("1", "stalled")).Group);
        Assert.Equal(TorBoxGroup.Failed, TorBoxRows.FromItem(Item("1", "ready", error: "expired")).Group);
    }

    // ---- The catalog: every kind read to its end ----

    [Fact]
    public void OnlyAnAccountWithACatalogAndAUsableKeyIsBrowsed()
    {
        Assert.Equal(["torrents", "webdl", "usenet"], TorBoxCatalog.BrowsableKinds(Account()));
        Assert.Empty(TorBoxCatalog.BrowsableKinds(Account(catalog: false)));
        Assert.Empty(TorBoxCatalog.BrowsableKinds(Account(hasKey: false)));
        Assert.Empty(TorBoxCatalog.BrowsableKinds(null));
    }

    [Fact]
    public void EachKindIsReadPageByPageToItsEnd()
    {
        var catalog = new TorBoxCatalog();
        catalog.Reset(["torrents", "webdl"]);

        var first = catalog.NextPage()!;
        Assert.Equal(("torrents", 0, TorBoxCatalog.PageSize), (first.Kind, first.Offset, first.Limit));
        var second = catalog.NextPage()!; // the torrents' page is out, so the next kind is asked meanwhile
        Assert.Equal(("webdl", 0), (second.Kind, second.Offset));
        Assert.Null(catalog.NextPage());

        Assert.True(catalog.Apply(first, new RemoteItemResult { Ok = true, Items = [Item("1"), Item("2")], HasMore = true }));
        Assert.True(catalog.Apply(second, new RemoteItemResult { Ok = true, Items = [Item("3", kind: "webdl")] }));
        Assert.False(catalog.Done);
        var more = catalog.NextPage()!;
        Assert.Equal(("torrents", 2), (more.Kind, more.Offset));
        // The account shifted: item 2 comes again on the next page and is listed once.
        catalog.Apply(more, new RemoteItemResult { Ok = true, Items = [Item("2"), Item("4")], HasMore = false });
        Assert.True(catalog.Done);
        Assert.Null(catalog.NextPage());
        Assert.Equal(["1", "2", "4", "3"], catalog.Items.Select(i => i.ItemId));
    }

    [Fact]
    public void AnEmptyPageEndsAKindEvenIfTheHostSaidThereMayBeMore()
    {
        var catalog = new TorBoxCatalog();
        catalog.Reset(["torrents"]);
        var first = catalog.NextPage()!;
        catalog.Apply(first, new RemoteItemResult { Ok = true, Items = [], HasMore = true });
        Assert.True(catalog.Done);
        Assert.Null(catalog.NextPage());
    }

    [Fact]
    public void AKindStopsAtTheLimitAndSaysTorBoxListsMore()
    {
        var catalog = new TorBoxCatalog();
        catalog.Reset(["torrents"]);
        var n = 0;
        while (catalog.NextPage() is { } page)
        {
            var items = Enumerable.Range(0, page.Limit).Select(_ => Item((n++).ToString())).ToList();
            catalog.Apply(page, new RemoteItemResult { Ok = true, Items = items, HasMore = true });
        }

        Assert.Equal(TorBoxCatalog.MaxItemsPerKind, catalog.Items.Count());
        Assert.True(catalog.Done);
        Assert.True(catalog.Capped);
    }

    [Fact]
    public void AFailedKindKeepsItsWordsAndIsNotAskedAgainUntilARefresh()
    {
        var catalog = new TorBoxCatalog();
        catalog.Reset(["torrents", "webdl"]);
        var torrents = catalog.NextPage()!;
        var webdl = catalog.NextPage()!;
        catalog.Apply(torrents, new RemoteItemResult { Ok = false, FailureKind = "rateLimited" });
        catalog.Fail(webdl, "The Host did not answer.");
        Assert.True(catalog.Done);
        Assert.Equal("TorBox is asking for fewer requests. Try again in a little while.", catalog.Failure);
        Assert.Null(catalog.NextPage());

        catalog.Refresh(fresh: true);
        Assert.Null(catalog.Failure);
        var again = catalog.NextPage()!;
        Assert.True(again.Fresh);
        Assert.Equal(0, again.Offset);
    }

    [Fact]
    public void ARefreshKeepsWhatWasReadOnShowUntilTheKindIsReadToItsEnd()
    {
        var catalog = new TorBoxCatalog();
        catalog.Reset(["torrents"]);
        var first = catalog.NextPage()!;
        catalog.Apply(first, new RemoteItemResult { Ok = true, Items = [Item("1"), Item("2")] });

        catalog.Refresh(fresh: true);
        Assert.Equal(2, catalog.Items.Count());
        Assert.False(catalog.Done);
        var again = catalog.NextPage()!;
        Assert.Equal(0, again.Offset);
        // An answer to the read before the refresh is dropped.
        Assert.False(catalog.Apply(first, new RemoteItemResult { Ok = true, Items = [Item("9")] }));
        catalog.Apply(again, new RemoteItemResult { Ok = true, Items = [Item("2")] });
        Assert.Equal(["2"], catalog.Items.Select(i => i.ItemId));
        Assert.True(catalog.Done);
    }

    [Fact]
    public void AnItemGoneFromTheAccountLeavesOnlyOnceTheRereadReachesTheEnd()
    {
        var catalog = new TorBoxCatalog();
        catalog.Reset(["torrents"]);
        catalog.Apply(catalog.NextPage()!, new RemoteItemResult { Ok = true, Items = [Item("1"), Item("2"), Item("3")] });

        catalog.Refresh(fresh: true);
        var first = catalog.NextPage()!;
        catalog.Apply(first, new RemoteItemResult { Ok = true, Items = [Item("1", "processing")], HasMore = true });
        Assert.Equal(["1", "2", "3"], catalog.Items.Select(i => i.ItemId)); // the list does not shrink mid-read
        Assert.Equal("processing", catalog.Find("torrents", "1")!.Stage);

        var second = catalog.NextPage()!;
        Assert.True(second.Fresh); // every page of the reread asks past TorBox's cache, not only the first
        catalog.Apply(second, new RemoteItemResult { Ok = true, Items = [Item("3")] });
        Assert.Equal(["1", "3"], catalog.Items.Select(i => i.ItemId));
        Assert.True(catalog.Done);
    }

    [Fact]
    public void APageThatBringsNothingNewEndsTheKind()
    {
        // A Host that ignored the offset would hand the same full page back forever.
        var catalog = new TorBoxCatalog();
        catalog.Reset(["torrents"]);
        catalog.Apply(catalog.NextPage()!, new RemoteItemResult { Ok = true, Items = [Item("1"), Item("2")], HasMore = true });
        var again = catalog.NextPage()!;
        catalog.Apply(again, new RemoteItemResult { Ok = true, Items = [Item("1"), Item("2")], HasMore = true });
        Assert.Null(catalog.NextPage());
        Assert.True(catalog.Done);
        Assert.False(catalog.Capped);
    }

    [Fact]
    public void AnItemDeletedHereIsNotBroughtBackByAPageAlreadyOnItsWay()
    {
        var catalog = new TorBoxCatalog();
        catalog.Reset(["torrents"]);
        catalog.Apply(catalog.NextPage()!, new RemoteItemResult { Ok = true, Items = [Item("1"), Item("2")] });
        catalog.Refresh(fresh: false);
        var late = catalog.NextPage()!;
        catalog.Remove("torrents", "1");
        catalog.Apply(late, new RemoteItemResult { Ok = true, Items = [Item("1"), Item("2")] });
        Assert.Equal(["2"], catalog.Items.Select(i => i.ItemId));
    }

    [Fact]
    public void AnAnswerFromBeforeAResetIsDropped()
    {
        var catalog = new TorBoxCatalog();
        catalog.Reset(["torrents"]);
        var old = catalog.NextPage()!;
        catalog.Reset(["torrents"]); // another key
        Assert.False(catalog.Apply(old, new RemoteItemResult { Ok = true, Items = [Item("1")] }));
        Assert.Empty(catalog.Items);
        Assert.False(catalog.Fail(old, "x"));
    }

    [Fact]
    public void UpdateAndRemoveChangeOneItem()
    {
        var catalog = new TorBoxCatalog();
        catalog.Reset(["torrents"]);
        var page = catalog.NextPage()!;
        catalog.Apply(page, new RemoteItemResult { Ok = true, Items = [Item("1", "processing"), Item("2")] });

        var newer = Item("1", "ready", files: 3);
        newer.Files = [new RemoteFileDto { FileId = "a", RelativePath = "a", Selectable = true }];
        catalog.Update(newer);
        Assert.Equal("ready", catalog.Find("torrents", "1")!.Stage);
        Assert.Null(catalog.Find("torrents", "1")!.Files);
        Assert.Single(newer.Files); // the answer itself is untouched

        Assert.True(catalog.Remove("torrents", "1"));
        Assert.False(catalog.Remove("torrents", "1"));
        Assert.Equal(["2"], catalog.Items.Select(i => i.ItemId));
    }

    // ---- The requests ----

    [Fact]
    public async Task TheClientAsksForPagesItemsAddsAndDeletesOfTheAccount()
    {
        var host = new FakeHostConnection
        {
            Reply = r => r.Type switch
            {
                MessageTypes.RemoteItemGet => IpcMessage.Create(MessageTypes.RemoteItemResult, new RemoteItemResult { Ok = true }, r.Id),
                MessageTypes.RemoteAdd => IpcMessage.Create(MessageTypes.RemoteAddResult, new RemoteAddResultDto { Ok = true }, r.Id),
                _ => IpcMessage.Create(MessageTypes.RemoteActionResult, new RemoteActionResultDto { Ok = true }, r.Id),
            },
        };
        var client = new TorBoxClient(host);

        await client.ItemPageAsync("webdl", 250, 250, fresh: true);
        var page = host.Sent[0].GetPayload<RemoteItemRequest>();
        Assert.Equal(("torbox", "webdl", 250, 250, true, (string?)null), (page.Provider, page.Kind, page.Offset, page.Limit, page.Fresh, page.ItemId));

        await client.ItemAsync("torrents", "77");
        var one = host.Sent[1].GetPayload<RemoteItemRequest>();
        Assert.Equal(("torbox", "torrents", "77"), (one.Provider, one.Kind, one.ItemId));

        await client.AddItemAsync("torrents", "77", ["1", "3"], all: false);
        var add = host.Sent[2].GetPayload<RemoteAddRequestDto>();
        Assert.Equal(MessageTypes.RemoteAdd, host.Sent[2].Type);
        Assert.Equal(("torbox", "torrents", "77", "chosen", "startNow"), (add.Provider, add.ItemKind, add.ItemId, add.Selection, add.StartMode));
        Assert.Equal(["1", "3"], add.FileIds);
        Assert.Null(add.Input);
        Assert.Null(add.Destination); // the Host's default folder
        Assert.False(add.ApproveUncached);

        await client.AddItemAsync("webdl", "5", [], all: true);
        var all = host.Sent[3].GetPayload<RemoteAddRequestDto>();
        Assert.Equal("all", all.Selection);
        Assert.Null(all.FileIds);

        await client.DeleteItemAsync("torrents", "77");
        var delete = host.Sent[4].GetPayload<RemoteDeleteRequest>();
        Assert.Equal(MessageTypes.RemoteDeleteRemote, host.Sent[4].Type);
        Assert.Equal(("torbox", "torrents", "77", true, Guid.Empty), (delete.Provider, delete.Kind, delete.ItemId, delete.Confirmed, delete.JobId));

        await Assert.ThrowsAsync<ArgumentException>(() => client.AddItemAsync("torrents", "77", [], all: false));
        Assert.Equal(5, host.Sent.Count);
    }

    // ---- The files sheet's words ----

    [Fact]
    public void AnItemsFilesReadAsTheSheetShowsThem()
    {
        var withFiles = Item("1");
        withFiles.Files = [new RemoteFileDto { FileId = "a", RelativePath = "x/a.iso", Size = 5, Selectable = true }];
        var read = TorBoxItemFiles.FromItem(new RemoteItemResult { Ok = true, Items = [withFiles] });
        Assert.True(read.HasFiles);
        Assert.Same(withFiles, read.Item);

        Assert.Equal(TorBoxItemFiles.NoFiles, TorBoxItemFiles.FromItem(new RemoteItemResult { Ok = true, Items = [Item("1")] }).Words);
        Assert.Equal(TorBoxItemFiles.NotListedYet, TorBoxItemFiles.FromItem(new RemoteItemResult { Ok = true, Items = [Item("1", "metadataPending")] }).Words);
        Assert.Equal("TorBox has no such item.", TorBoxItemFiles.FromItem(new RemoteItemResult { Ok = true }).Words);
        Assert.Equal("TorBox refused the API key. Check it, then save it again.",
            TorBoxItemFiles.FromItem(new RemoteItemResult { FailureKind = "authentication" }).Words);
        Assert.Equal(TorBoxItemFiles.NotListedYet, TorBoxItemFiles.FromJob(new RemoteFilesResultDto { Ok = true, Pending = true }).Words);
    }

    [Fact]
    public void AnAddIsDoneOnlyWhenAJobStarted()
    {
        Assert.True(TorBoxItemFiles.FromAdd(new RemoteAddResultDto { Ok = true, Job = Job("waiting", "1") }).Done);
        var covered = TorBoxItemFiles.FromAdd(new RemoteAddResultDto { Ok = true, Existing = true, Note = "Already downloading.", Job = Job("waiting", "1") });
        Assert.Equal((false, "Already downloading."), (covered.Done, covered.Words));
        var failedJob = Job("failed", "1");
        failedJob.FailureKind = "accountBusy";
        Assert.Equal("TorBox says your account is at its limit for now.", TorBoxItemFiles.FromAdd(new RemoteAddResultDto { Ok = true, Job = failedJob }).Words);
        Assert.Equal("no", TorBoxItemFiles.FromAdd(new RemoteAddResultDto { Error = "no" }).Words);
        Assert.False(TorBoxItemFiles.FromAdd(new RemoteAddResultDto { Ok = true }).Done);
        var existing = TorBoxItemFiles.FromAdd(new RemoteAddResultDto { Ok = true, Existing = true, Job = Job("waiting", "1") });
        Assert.Equal((false, TorBoxItemFiles.AlreadyAdded), (existing.Done, existing.Words));
    }

    [Fact]
    public void EveryChoosableFileTickedIsAll()
    {
        var tree = new TorBoxFileTree([
            new RemoteFileDto { FileId = "1", RelativePath = "a", Selectable = true },
            new RemoteFileDto { FileId = "2", RelativePath = "b", Selectable = true },
            new RemoteFileDto { FileId = "3", RelativePath = null, Selectable = false },
        ]);
        Assert.True(TorBoxItemFiles.AllChosen(tree));
        tree.Toggle(tree.Roots[0]);
        Assert.False(TorBoxItemFiles.AllChosen(tree));
        tree.Toggle(tree.Roots[1]);
        Assert.False(TorBoxItemFiles.AllChosen(tree)); // nothing ticked is not all
    }
}
