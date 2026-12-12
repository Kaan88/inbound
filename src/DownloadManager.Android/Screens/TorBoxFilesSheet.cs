using Android.Views;
using Android.Widget;
using DownloadManager.Contracts;
using DownloadManager.Mobile.TorBox;
using Google.Android.Material.BottomSheet;
using Google.Android.Material.Button;

namespace Inbound.App.Screens;

/// <summary>
/// The files of one TorBox card. A job's come from remote.files and Add to Downloads hands the choice to that job (remote.select); an
/// item of the account that no job here follows (or only a failed one) reads its files with remote.item.get and Add to Downloads adds
/// the item (remote.add) into the default download folder. Without <c>choose</c> it is a read-only list. A dialog, not a fragment, like
/// the folder sheet: turning the phone closes it.
/// </summary>
internal static class TorBoxFilesSheet
{
    /// <param name="itemRead">The fresher read of the item, for the list to show (its size and stage can have moved on).</param>
    public static BottomSheetDialog Show(MainActivity activity, TorBoxClient client, TorBoxRow row, bool choose, Action added, Action<RemoteItemDto>? itemRead = null)
    {
        var byItem = row.FilesByItem;
        var dp = (int d) => Motion.Dp(activity, d);
        var dialog = new BottomSheetDialog(activity);
        var root = new LinearLayout(activity) { Orientation = Orientation.Vertical };
        root.SetPadding(dp(16), dp(8), dp(16), dp(16));

        var title = new TextView(activity) { Text = row.Name };
        title.SetTextAppearance(Resource.Style.TextAppearance_Material3_HeadlineSmall);
        title.SetTextColor(new Android.Graphics.Color(Motion.Attr(activity, Resource.Attribute.colorOnSurface)));
        title.SetPadding(dp(8), 0, dp(8), dp(8));
        title.AccessibilityHeading = true;
        root.AddView(title);

        var summary = new TextView(activity) { Text = "Reading the file list…", AccessibilityLiveRegion = AccessibilityLiveRegion.Polite };
        summary.SetTextAppearance(Resource.Style.TextAppearance_Material3_BodyMedium);
        summary.SetTextColor(new Android.Graphics.Color(Motion.Attr(activity, Resource.Attribute.colorOnSurfaceVariant)));
        summary.SetPadding(dp(8), 0, dp(8), dp(8));
        root.AddView(summary);

        var scroll = new ScrollView(activity);
        var list = new LinearLayout(activity) { Orientation = Orientation.Vertical };
        scroll.AddView(list);
        root.AddView(scroll, new LinearLayout.LayoutParams(-1, dp(360)));

        var error = new TextView(activity) { Visibility = ViewStates.Gone, AccessibilityLiveRegion = AccessibilityLiveRegion.Polite };
        error.SetTextColor(new Android.Graphics.Color(Motion.Attr(activity, Resource.Attribute.colorError)));
        error.SetPadding(dp(8), dp(8), dp(8), 0);
        root.AddView(error);

        var buttons = new LinearLayout(activity) { Orientation = Orientation.Horizontal };
        buttons.SetGravity(GravityFlags.CenterVertical);
        var cancel = new MaterialButton(activity, null, Resource.Attribute.materialButtonOutlinedStyle) { Text = choose ? "Cancel" : "Close", CornerRadius = dp(28) };
        cancel.SetMinimumWidth(dp(96));
        buttons.AddView(cancel, new LinearLayout.LayoutParams(-2, dp(56)));
        var add = new MaterialButton(activity) { Text = "Add to Downloads", Enabled = false, CornerRadius = dp(28), Visibility = choose ? ViewStates.Visible : ViewStates.Gone };
        add.SetIconResource(Resource.Drawable.ic_remote_download);
        add.IconGravity = MaterialButton.IconGravityTextStart;
        buttons.AddView(add, new LinearLayout.LayoutParams(0, dp(56), 1) { MarginStart = dp(12) });
        root.AddView(buttons, new LinearLayout.LayoutParams(-1, -2) { TopMargin = dp(12) });
        dialog.SetContentView(root);

        TorBoxFileTree? tree = null;
        var busy = false;
        void Changed()
        {
            if (tree is null) return;
            summary.Text = choose ? tree.Summary : $"{tree.TotalCount} {(tree.TotalCount == 1 ? "file" : "files")} · {DownloadManager.Mobile.Fmt.Bytes(tree.TotalBytes)}";
            add.Enabled = !busy && tree.SelectedCount > 0;
        }

        cancel.Click += (_, _) => dialog.Dismiss();
        add.Click += (_, _) =>
        {
            if (tree is null || busy || tree.SelectedCount == 0) return;
            busy = true; add.Enabled = false; add.Text = "Adding…"; error.Visibility = ViewStates.Gone;
            var ids = tree.SelectedFileIds;
            var all = TorBoxItemFiles.AllChosen(tree);
            var item = row.Item;
            TorBoxUi.Run(activity, async () => byItem && item is not null
                ? TorBoxItemFiles.FromAdd(await client.AddItemAsync(item.Kind, item.ItemId, ids, all).ConfigureAwait(false))
                : TorBoxItemFiles.FromSelect(await client.SelectAsync(row.Id, ids, false).ConfigureAwait(false)), outcome =>
            {
                busy = false; add.Text = "Add to Downloads";
                if (outcome.Done) { dialog.Dismiss(); added(); return; }
                Changed();
                error.Text = outcome.Words; error.Visibility = ViewStates.Visible;
            }, words => { busy = false; add.Text = "Add to Downloads"; Changed(); error.Text = words; error.Visibility = ViewStates.Visible; });
        };

        TorBoxUi.Run(activity, async () => byItem && row.Item is { } item
            ? TorBoxItemFiles.FromItem(await client.ItemAsync(item.Kind, item.ItemId).ConfigureAwait(false))
            : TorBoxItemFiles.FromJob(await client.FilesAsync(row.Id).ConfigureAwait(false)), read =>
        {
            if (read.Item is { } fresher) itemRead?.Invoke(fresher);
            if (!read.HasFiles)
            {
                summary.Text = read.Words;
                return;
            }

            tree = new TorBoxFileTree(read.Files);
            TorBoxTreeView.Render(activity, list, tree, !choose, Changed);
            Changed();
        }, words => summary.Text = words);

        dialog.Show();
        // Opened at full height so a long list has room.
        dialog.Behavior.State = BottomSheetBehavior.StateExpanded;
        return dialog;
    }
}
