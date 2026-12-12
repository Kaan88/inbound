using Android.Content;
using Android.Graphics;
using Android.OS;
using Android.Text;
using Android.Text.Style;
using Android.Views;
using Android.Widget;
using DownloadManager.Contracts;
using DownloadManager.Mobile;
using DownloadManager.Mobile.TorBox;
using Google.Android.Material.Button;
using Google.Android.Material.Chip;
using Google.Android.Material.Dialog;
using Google.Android.Material.ProgressIndicator;

namespace Inbound.App.Screens;

/// <summary>
/// TorBox (t5): everything on the TorBox account as one list of cards with the chips All, Ready, On TorBox and Failed. The account's
/// items come from remote.item.get, every kind read to its end (<see cref="TorBoxCatalog"/>); the jobs here come from remote.list and
/// remote.changed pushes keep them, so a card a job follows stays live. Get opens the file choice and adds the files to Downloads; a
/// card opens its files; a long press offers Delete from TorBox. An account without a catalog shows only the jobs, as before.
/// </summary>
internal sealed class TorBoxScreen
{
    private readonly MainActivity _activity;
    private readonly DownloadsModel _host;
    private readonly TorBoxClient _client;
    private readonly TorBoxList _list = new();
    private readonly TorBoxCatalog _catalog = new();
    private readonly Handler _ui = new(Looper.MainLooper!);
    private readonly LinearLayout _cards;
    private readonly TextView _error, _empty, _hint;
    private readonly EditText _search;
    private readonly Dictionary<TorBoxChip, Chip> _chips = new();
    private readonly HashSet<string> _described = new(StringComparer.Ordinal);
    private TorBoxChip _chip = TorBoxChip.All;
    private Dictionary<string, (TorBoxRow Row, View Card)> _built = new(StringComparer.Ordinal);
    private List<string> _shown = [];
    private Java.Lang.IRunnable? _renderLater;
    private string? _jobError;
    private Android.App.Dialog? _dialog;
    private bool _loaded, _disposed, _visible = true, _dirty, _accountPending;

    public TorBoxScreen(MainActivity activity, DownloadsModel host, TorBoxClient client)
    {
        _activity = activity;
        _host = host;
        _client = client;
        Root = LayoutInflater.From(activity)!.Inflate(Resource.Layout.torbox_page, null, false)!;
        InsetsListener.Pad(Root.FindViewById<View>(Resource.Id.torbox_top)!, top: true, bottom: false);
        InsetsListener.Pad(Root.FindViewById<View>(Resource.Id.torbox_root)!, top: false, bottom: true);
        _cards = Root.FindViewById<LinearLayout>(Resource.Id.torbox_list)!;
        _error = Root.FindViewById<TextView>(Resource.Id.torbox_error)!;
        _empty = Root.FindViewById<TextView>(Resource.Id.torbox_empty)!;
        _search = Root.FindViewById<EditText>(Resource.Id.torbox_search_input)!;
        _hint = Root.FindViewById<TextView>(Resource.Id.torbox_hint)!;
        _hint.Text = TorBoxText.FootHint;
        Root.FindViewById<View>(Resource.Id.torbox_back)!.Click += (_, _) => _activity.CloseRowPage(Root);
        Root.FindViewById<View>(Resource.Id.torbox_search)!.Click += (_, _) => ToggleSearch();
        Root.FindViewById<View>(Resource.Id.torbox_more)!.Click += (_, e) => MoreMenu(Root.FindViewById<View>(Resource.Id.torbox_more)!);
        _search.TextChanged += (_, _) => Render();
        var group = Root.FindViewById<ViewGroup>(Resource.Id.torbox_chips)!;
        foreach (var chip in Enum.GetValues<TorBoxChip>())
        {
            var view = (Chip)LayoutInflater.From(activity)!.Inflate(Resource.Layout.chip_filter, group, false)!;
            var which = chip;
            view.Checked = chip == TorBoxChip.All;
            view.Click += (_, _) => { _chip = which; Render(); };
            group.AddView(view);
            _chips[chip] = view;
        }

        host.RemoteChanged += OnChanged;
        host.HostHelloChanged += Reload; // a reconnected PC (maybe another one, with another key): everything is asked again
        Load(account: true);
        Render();
    }

    public View Root { get; }

    public void Dispose()
    {
        _disposed = true;
        _host.RemoteChanged -= OnChanged;
        _host.HostHelloChanged -= Reload;
        if (_renderLater is not null) _ui.RemoveCallbacks(_renderLater);
        _dialog?.Dismiss();
    }

    /// <summary>The app went to the background (false) or came back (true): no cards are built while nothing is shown.</summary>
    public void SetVisible(bool visible)
    {
        if (_disposed || _visible == visible) return;
        _visible = visible;
        if (visible && _dirty) { Render(); Describe(); }
        else if (!visible && _renderLater is not null) { _ui.RemoveCallbacks(_renderLater); _renderLater = null; _dirty = true; }
    }

    private string Where => _activity.Capabilities.IsRemote ? "on " + _activity.HostName : "on this phone";

    private void Reload() => Load(account: true, reset: true);

    /// <summary>The jobs here, and with <paramref name="account"/> which kinds the account lists, read again from their first page.</summary>
    /// <param name="reset">Another Host may hold another key: what was read goes instead of staying on show.</param>
    private void Load(bool account, bool fresh = false, bool reset = false)
    {
        _jobError = null;
        if (reset)
        {
            // Nothing of the old Host's account stays on show (or can be acted on) while the new one is read: an open
            // files sheet or delete question for the old Host's item goes too, so its button can't act on the new one.
            _dialog?.Dismiss();
            _dialog = null;
            _catalog.Reset([]);
            _list.Load([]);
            _loaded = false;
            Render();
        }

        TorBoxUi.Run(_activity, () => _client.ListAsync(), result =>
        {
            if (_disposed) return;
            if (!result.Ok) { Fail(TorBoxText.Failure(result.Error)); return; }
            _loaded = true;
            _list.Load(result.Jobs);
            Render();
            Describe();
        }, Fail);
        if (account) ReadAccount(fresh, reset);
    }

    /// <summary>
    /// Which kinds the account lists (remote.account), then every page of each. The same kinds are read again in place, so the cards
    /// stay on show; other kinds (another key) start over.
    /// </summary>
    private void ReadAccount(bool fresh, bool reset)
    {
        _accountPending = true;
        TorBoxUi.Run(_activity, () => _client.AccountAsync(), result =>
        {
            if (_disposed) return;
            _accountPending = false;
            if (!result.Ok) { Fail(TorBoxText.Failure(result.Error, result.FailureKind)); return; }
            Browse(TorBoxCatalog.BrowsableKinds(result.Accounts.FirstOrDefault()), fresh, reset);
        }, words => { _accountPending = false; Fail(words); });
    }

    private void Browse(IReadOnlyList<string> kinds, bool fresh, bool reset)
    {
        if (!reset && kinds.SequenceEqual(_catalog.Kinds) && _catalog.Kinds.Count > 0) _catalog.Refresh(fresh);
        else _catalog.Reset(kinds);
        Render();
        ReadPages();
    }

    /// <summary>Asks for every page the catalog wants, one request per kind at a time, until each kind is read to its end.</summary>
    private void ReadPages()
    {
        while (!_disposed && _catalog.NextPage() is { } next)
        {
            var request = next;
            TorBoxUi.Run(_activity, () => _client.ItemPageAsync(request.Kind, request.Offset, request.Limit, request.Fresh), result =>
            {
                if (_disposed || !_catalog.Apply(request, result)) return;
                RenderSoon();
                ReadPages();
            }, words =>
            {
                if (!_disposed && _catalog.Fail(request, words)) RenderSoon();
            });
        }
    }

    /// <summary>
    /// Without a catalog the jobs carry no sizes or file counts: the account's first page of each kind is asked once per item seen, best
    /// effort. With one, the catalog's items already carry them.
    /// </summary>
    private void Describe()
    {
        if (_catalog.Kinds.Count > 0) return;
        foreach (var kind in _list.KindsToDescribe())
        {
            if (!_described.Add(kind + "/" + _list.Jobs.Count)) continue;
            TorBoxUi.Run(_activity, () => _client.ItemsAsync(kind), result =>
            {
                if (_disposed || !result.Ok) return;
                _list.SetItems(result.Items);
                Render();
            }, _ => { });
        }
    }

    private void Fail(string words)
    {
        if (_disposed) return;
        _jobError = words;
        Render();
    }

    private void OnChanged(RemoteChangedDto change)
    {
        if (_disposed) return;
        if (change.Change == "account")
        {
            // A new or cleared key: what was read belongs to the old one.
            if (change.Account is { } account && string.Equals(account.Provider, TorBoxClient.ProviderId, StringComparison.OrdinalIgnoreCase))
            {
                var kinds = TorBoxCatalog.BrowsableKinds(account);
                if (!kinds.SequenceEqual(_catalog.Kinds) || _catalog.Kinds.Count > 0) { _catalog.Reset(kinds); RenderSoon(); ReadPages(); }
            }

            return;
        }

        if (!_list.Apply(change)) return;
        _loaded = true;
        RenderSoon();
    }

    /// <summary>A push can come several times a second while TorBox fetches: the cards are drawn at most four times a second.</summary>
    private void RenderSoon()
    {
        if (_disposed || _renderLater is not null) return;
        _renderLater = new Java.Lang.Runnable(() => { _renderLater = null; Render(); Describe(); });
        _ui.PostDelayed(_renderLater, 250);
    }

    private void ToggleSearch()
    {
        var opening = _search.Visibility != ViewStates.Visible;
        var keyboard = (Android.Views.InputMethods.InputMethodManager?)_activity.GetSystemService(Android.Content.Context.InputMethodService);
        if (opening)
        {
            _search.Visibility = ViewStates.Visible;
            if (_search.RequestFocus()) _search.Post(() => keyboard?.ShowSoftInput(_search, 0));
        }
        else
        {
            keyboard?.HideSoftInputFromWindow(_search.WindowToken, 0);
            _search.Text = "";
            _search.Visibility = ViewStates.Gone;
        }
    }

    private void MoreMenu(View anchor)
    {
        var menu = new PopupMenu(_activity, anchor);
        menu.Menu!.Add(0, 1, 0, "Refresh");
        menu.Menu!.Add(0, 2, 1, "Ask TorBox now");
        menu.MenuItemClick += (_, e) =>
        {
            if (e.Item!.ItemId == 1) Load(account: true);
            else TorBoxUi.Run(_activity, () => _client.CheckNowAsync(), r =>
            {
                if (!r.Ok) { Fail(TorBoxText.Failure(r.Error)); return; }
                Load(account: true, fresh: true); // past TorBox's cache, so the list shows what it just said
            }, Fail);
        };
        menu.Show();
    }

    private void Render()
    {
        if (_disposed) return;
        if (!_visible) { _dirty = true; return; }
        _dirty = false;
        var browsing = _catalog.Kinds.Count > 0;
        var all = browsing ? TorBoxRows.Merge(_list.Jobs, _catalog.Items, Where) : _list.Rows(Where);
        foreach (var (chip, view) in _chips) view.Text = TorBoxRows.ChipLabel(all, chip);
        var rows = TorBoxRows.Filter(all, _chip, _search.Text);

        // A card is built again only when what it shows changed: a push redraws the list often, and an account can hold many items.
        // When the same cards stand in the same order (a push, a progress tick), only the changed ones are swapped in place.
        var built = new Dictionary<string, (TorBoxRow Row, View Card)>(StringComparer.Ordinal);
        var keys = rows.Select(r => r.Key).ToList();
        var inPlace = keys.SequenceEqual(_shown, StringComparer.Ordinal) && _cards.ChildCount == keys.Count;
        if (!inPlace) _cards.RemoveAllViews();
        for (var i = 0; i < rows.Count; i++)
        {
            var row = rows[i];
            var same = _built.TryGetValue(row.Key, out var known) && known.Row == row;
            var card = same ? known.Card : Card(row);
            built.TryAdd(row.Key, (row, card));
            if (!inPlace) _cards.AddView(card);
            else if (!same) { _cards.RemoveViewAt(i); _cards.AddView(card, i); }
        }

        _built = built;
        _shown = keys;
        var error = _jobError ?? _catalog.Failure;
        _error.Text = error;
        _error.Visibility = error is null ? ViewStates.Gone : ViewStates.Visible;
        var reading = _accountPending || (browsing && !_catalog.Done);
        var nothing = all.Count == 0;
        // An empty account says so only once every kind is read; under an error the error says why the list is empty.
        _empty.Visibility = rows.Count == 0 && !(nothing && error is not null) && (_loaded || browsing || reading) ? ViewStates.Visible : ViewStates.Gone;
        _empty.Text = nothing && reading ? TorBoxText.ReadingAccount
            : !nothing ? TorBoxText.EmptyFilter
            : browsing ? TorBoxText.EmptyAccount : TorBoxText.EmptyJobs;
        _hint.Text = _catalog.Capped ? TorBoxText.FootHint + "\n\n" + TorBoxText.Capped : TorBoxText.FootHint;
    }

    private View Card(TorBoxRow row)
    {
        var card = LayoutInflater.From(_activity)!.Inflate(Resource.Layout.torbox_row, _cards, false)!;
        var icon = card.FindViewById<ImageView>(Resource.Id.icon)!;
        icon.SetImageResource(row.IsTorrent ? Resource.Drawable.ic_add_source_torrent : Resource.Drawable.ic_file);
        icon.ImageTintList = Android.Content.Res.ColorStateList.ValueOf(new Color(_activity.GetColor(
            row.Tone == TorBoxTone.Failed ? Resource.Color.state_failed : Resource.Color.state_media)));
        card.FindViewById<TextView>(Resource.Id.name)!.Text = row.Name;
        var sub = card.FindViewById<TextView>(Resource.Id.subtitle)!;
        var word = _activity.GetColor(row.Tone switch
        {
            TorBoxTone.Done => Resource.Color.state_done, TorBoxTone.Waiting => Resource.Color.state_waiting,
            TorBoxTone.Failed => Resource.Color.state_failed, _ => Resource.Color.state_done,
        });
        var line = new SpannableString(row.Line);
        line.SetSpan(new ForegroundColorSpan(row.Tone == TorBoxTone.Active ? new Color(Motion.Attr(_activity, Resource.Attribute.colorPrimary)) : new Color(word)),
            0, row.Word.Length, SpanTypes.ExclusiveExclusive);
        if (row.Action == TorBoxRowAction.OnPhone)
        {
            var at = row.Line.LastIndexOf(" · ", StringComparison.Ordinal) + 3;
            line.SetSpan(new ForegroundColorSpan(new Color(_activity.GetColor(Resource.Color.state_done))), at, row.Line.Length, SpanTypes.ExclusiveExclusive);
        }

        sub.SetText(line, TextView.BufferType.Spannable);
        card.ContentDescription = row.Name + ". " + row.Line;

        var bar = card.FindViewById<LinearProgressIndicator>(Resource.Id.bar)!;
        bar.Visibility = row.Progress is null ? ViewStates.Gone : ViewStates.Visible;
        if (row.Progress is { } p)
        {
            bar.SetIndicatorColor(_activity.GetColor(Resource.Color.state_media));
            bar.Progress = (int)(p * 1000);
        }

        var get = card.FindViewById<MaterialButton>(Resource.Id.get)!;
        var action = card.FindViewById<ImageButton>(Resource.Id.action)!;
        get.Visibility = row.Action == TorBoxRowAction.Get ? ViewStates.Visible : ViewStates.Gone;
        get.ContentDescription = "Get files of " + row.Name;
        get.Click += (_, _) => OpenFiles(row, true);
        action.Visibility = row.Action is TorBoxRowAction.OnPhone or TorBoxRowAction.Delete ? ViewStates.Visible : ViewStates.Gone;
        if (row.Action == TorBoxRowAction.OnPhone)
        {
            action.SetImageResource(Resource.Drawable.ic_chevron_right);
            action.ContentDescription = "Show " + row.Name + " in Downloads";
            action.Click += (_, _) => { _activity.CloseRowPage(Root); _activity.ShowDownloadsTab(); };
        }
        else if (row.Action == TorBoxRowAction.Delete)
        {
            action.SetImageResource(Resource.Drawable.ic_remote_trash);
            action.ImageTintList = Android.Content.Res.ColorStateList.ValueOf(new Color(Motion.Attr(_activity, Resource.Attribute.colorOnSurface)));
            action.ContentDescription = "Delete " + row.Name;
            action.Click += (_, _) => ConfirmDelete(row);
        }

        card.Click += (_, _) => { if (row.Group != TorBoxGroup.Failed) OpenFiles(row, row.Action == TorBoxRowAction.Get); };
        card.LongClick += (_, e) => { ConfirmDelete(row, fromMenu: true); e.Handled = true; };
        return card;
    }

    private void OpenFiles(TorBoxRow row, bool choose)
    {
        if (_disposed) return;
        _dialog?.Dismiss();
        _dialog = TorBoxFilesSheet.Show(_activity, _client, row, choose,
            () => _activity.ShowAdded("Added to Downloads from TorBox", _host.DefaultDownloadDirectory, newRow: false),
            item => { if (_disposed) return; _catalog.Update(item); RenderSoon(); });
    }

    private void ConfirmDelete(TorBoxRow row, bool fromMenu = false)
    {
        if (_disposed) return;
        // Remove from list takes the job here off; a listed item then stays on the list as the account's, without the job.
        var listOnly = row.HasJob;
        if (!row.CanDeleteFromTorBox && !listOnly) return;
        var builder = new MaterialAlertDialogBuilder(_activity)
            .SetTitle(fromMenu ? row.Name : (row.CanDeleteFromTorBox ? "Delete " : "Remove ") + row.Name + "?")!
            .SetNegativeButton("Cancel", (IDialogInterfaceOnClickListener?)null)!;
        var message = row.CanDeleteFromTorBox ? TorBoxText.DeleteForGood : "";
        if (listOnly)
            message = (message + (message.Length > 0 ? "\n\n" : "") + (row.Item is null ? TorBoxText.RemoveFromListOnly : TorBoxText.StopFollowing)).Trim();
        builder.SetMessage(message);
        if (row.Item is { } item)
            // By the item: the Host deletes it on TorBox and takes off any job here that follows it.
            builder.SetPositiveButton("Delete from TorBox", (_, _) => Run(() => _client.DeleteItemAsync(item.Kind, item.ItemId), row));
        else if (row.HasItem)
            builder.SetPositiveButton("Delete from TorBox", (_, _) => Run(() => _client.DeleteFromTorBoxAsync(row.Id), row));
        if (listOnly)
            builder.SetNeutralButton("Remove from list", (_, _) => Run(() => _client.RemoveAsync(row.Id), row, listOnly: true));
        _dialog = builder.Show();
    }

    private void Run(Func<Task<RemoteActionResultDto>> work, TorBoxRow row, bool listOnly = false) =>
        TorBoxUi.Run(_activity, work, result =>
        {
            if (_disposed) return;
            if (!result.Ok) { Fail(TorBoxText.Failure(result.Error)); return; }
            // An earlier action's failure no longer stands once this one went through.
            _jobError = null;
            // The Host also pushes the change; this makes the card go even if that push is late.
            if (row.HasJob) _list.Apply(new RemoteChangedDto { Change = "removed", JobId = row.Id });
            if (!listOnly && row.Item is { } item)
            {
                _catalog.Remove(item.Kind, item.ItemId);
                // Every job here on that item goes with it on the Host; they go here too rather than flash up as cards of their own.
                foreach (var gone in _list.Jobs.Where(j => j.Kind == item.Kind && j.ItemId == item.ItemId).Select(j => j.Id).ToList())
                    _list.Apply(new RemoteChangedDto { Change = "removed", JobId = gone });
            }
            Render();
            _activity.ShowMessage(listOnly ? "Removed from the list" : "Deleted from TorBox");
        }, Fail);
}
