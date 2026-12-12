using DownloadManager.Contracts;
using DownloadManager.Mobile;
using DownloadManager.Mobile.Torrents;

namespace DownloadManager.Mobile.Tests;

/// <summary>F07: a long-press copies the exact value behind a shortened Details line (mockup f-copy-values.html).</summary>
public sealed class CopyValuesTests
{
    private static readonly DateTimeOffset Now = new(2026, 12, 12, 15, 0, 0, TimeSpan.Zero);

    private static JobDto Job()
    {
        var j = Jobs.Make("downloading", "ubuntu-26.10-desktop-amd64.iso");
        j.Url = "https://releases.example.org/26.10/ubuntu-26.10-desktop-amd64.iso?token=abc";
        j.DestinationDirectory = "/storage/emulated/0/Download/Inbound/Disc images/";
        j.QueueId = 2;
        j.CreatedAt = new DateTimeOffset(2026, 12, 12, 11, 1, 37, TimeSpan.Zero);
        j.Source = "chrome";
        return j;
    }

    private static readonly SettingsDto Settings = new() { DownloadOnlyOnUnmeteredNetwork = true, Queues = [new QueueDto { Id = 2, Name = "Main" }] };

    private static CopyValue Copy(JobDto j, string label, bool remote = false, string? shared = "/storage/emulated/0/Download") =>
        CopyValues.Detail(DetailsInfo.Lines(j, Settings, Now, remote ? null : shared, remote).Single(l => l.Label == label), j);

    [Fact]
    public void Saved_to_copies_the_full_path_while_the_line_stays_short()
    {
        var j = Job();
        Assert.Equal("Downloads / Inbound / Disc images", DetailsInfo.Lines(j, Settings, Now, "/storage/emulated/0/Download").Single(l => l.Label == "Saved to").Value);
        Assert.Equal(new CopyValue("/storage/emulated/0/Download/Inbound/Disc images", "Full path copied"), Copy(j, "Saved to"));
    }

    [Fact]
    public void On_a_paired_pc_the_line_shows_and_copies_the_pcs_own_path()
    {
        var j = Job();
        j.DestinationDirectory = @"D:\Downloads\Disc images";
        Assert.Equal("D: / Downloads / Disc images", DetailsInfo.Lines(j, Settings, Now, null, remoteHost: true).Single(l => l.Label == "Saved to").Value);
        Assert.Equal(@"D:\Downloads\Disc images", Copy(j, "Saved to", remote: true).Text);
    }

    [Fact]
    public void From_copies_the_whole_address_unless_it_is_hidden()
    {
        var j = Job();
        Assert.Equal(new CopyValue(j.Url, "Address copied", Sensitive: true), Copy(j, "From"));
        j.AddressHidden = true;
        Assert.Equal(new CopyValue("releases.example.org", "Site copied"), Copy(j, "From"));
    }

    [Fact]
    public void Added_copies_the_local_time_to_the_second_and_the_browser()
    {
        var j = Job();
        var local = j.CreatedAt.ToLocalTime().ToString("yyyy-MM-dd HH:mm:ss", System.Globalization.CultureInfo.InvariantCulture);
        Assert.Equal(new CopyValue(local + ", from Chrome", "Time added copied"), Copy(j, "Added"));
        j.Source = null;
        Assert.Equal(local, Copy(j, "Added").Text);
    }

    [Fact]
    public void Queue_and_network_copy_what_the_line_says()
    {
        var j = Job();
        Assert.Equal(new CopyValue("Main", "Queue name copied"), Copy(j, "Queue"));
        Assert.Equal(new CopyValue("Unmetered network only", "Network copied"), Copy(j, "Network"));
    }

    [Fact]
    public void The_title_copies_the_whole_file_name() =>
        Assert.Equal(new CopyValue("ubuntu-26.10-desktop-amd64.iso", "File name copied"), CopyValues.Title("ubuntu-26.10-desktop-amd64.iso"));

    [Theory]
    [InlineData("/", "/")]
    [InlineData(@"D:\", @"D:\")]
    [InlineData(@"D:\Downloads\", @"D:\Downloads")]
    [InlineData("/srv/media//", "/srv/media")]
    [InlineData("//", "/")]
    [InlineData("D:/", "D:/")]
    [InlineData("D:", "D:")]
    [InlineData(@"\\nas\share\", @"\\nas\share")]
    public void A_folder_loses_its_trailing_separator_but_a_root_keeps_it(string path, string copied) =>
        Assert.Equal(copied, CopyValues.Folder(path, "x").Text);

    [Theory]
    [InlineData("")]
    [InlineData("   ")]
    public void An_empty_folder_and_line_copies_nothing(string path) =>
        Assert.True(CopyValues.Folder(path, "").IsEmpty);

    [Fact]
    public void Only_the_address_is_marked_sensitive()
    {
        var j = Job();
        Assert.True(Copy(j, "From").Sensitive);
        Assert.False(Copy(j, "Saved to").Sensitive);
        j.AddressHidden = true;
        Assert.False(Copy(j, "From").Sensitive);
    }

    [Fact]
    public void An_empty_address_copies_the_site_as_shown()
    {
        var j = Job();
        j.Url = "";
        Assert.Equal("Site copied", CopyValues.Detail(new InfoLine("From", "releases.example.org"), j).Copied);
    }

    [Fact]
    public void The_exact_time_is_in_the_given_zone_to_the_second()
    {
        var istanbul = TimeZoneInfo.CreateCustomTimeZone("UTC+3", TimeSpan.FromHours(3), "UTC+3", "UTC+3");
        Assert.Equal("2026-12-12 14:01:37", CopyValues.Exact(new DateTimeOffset(2026, 12, 12, 11, 1, 37, TimeSpan.Zero), istanbul));
    }

    [Theory]
    [InlineData(@"D:\Downloads\Disc images", "D: / Downloads / Disc images")]
    [InlineData("/srv/media/", "/ srv / media")]
    [InlineData(@"\\nas\share", @"\\nas / share")]
    [InlineData("", "")]
    public void A_paired_hosts_folder_is_shown_part_by_part_with_its_root(string path, string shown) =>
        Assert.Equal(shown, DetailsInfo.PathParts(path));

    [Fact]
    public void Without_a_folder_from_the_host_the_line_is_copied_as_shown() =>
        Assert.Equal(new CopyValue("Disc images", "Folder copied"), CopyValues.Folder(null, "Disc images"));

    [Theory]
    [InlineData(30, true)]
    [InlineData(32, true)]
    [InlineData(33, false)]
    [InlineData(35, false)]
    public void Only_android_12_and_older_get_the_apps_message(int sdk, bool app) => Assert.Equal(app, CopyValues.AppConfirms(sdk));

    [Fact]
    public void Torrent_overview_copies_the_full_folder_and_the_exact_time_and_figures_as_shown()
    {
        var job = Job();
        job.Torrent = new TorrentDto { Source = "file" };
        var details = new TorrentDetailsResult { Ok = true, AddedAt = new DateTimeOffset(2026, 12, 12, 11, 1, 37, TimeSpan.Zero), DestinationDirectory = @"D:\Downloads\Torrents" };
        var lines = TorrentText.Overview(job, details, null, null, new SettingsDto { TorrentListenPort = 51413 }, @"D:\Downloads\Torrents", Now).ToDictionary(l => l.Label);
        var local = details.AddedAt.ToLocalTime().ToString("yyyy-MM-dd HH:mm:ss", System.Globalization.CultureInfo.InvariantCulture);

        Assert.Equal(new CopyValue(@"D:\Downloads\Torrents", "Full path copied"), CopyValues.Torrent(lines["Saved to"], job, details));
        Assert.Equal(new CopyValue(local + ", torrent file", "Time added copied"), CopyValues.Torrent(lines["Added"], job, details));
        Assert.Equal(new CopyValue(lines["Network"].Value, "Network copied"), CopyValues.Torrent(lines["Network"], job, details));
        Assert.Equal(lines["Ratio"].Value, CopyValues.Torrent(lines["Ratio"], job, details).Text);

        // A Host that sent no details, or an empty folder in them: the job's own folder and time; a magnet by default.
        Assert.Equal("/storage/emulated/0/Download/Inbound/Disc images", CopyValues.Torrent(new TorrentLine("Saved to", "x"), job, new TorrentDetailsResult { Ok = true }).Text);
        job.Torrent = new TorrentDto();
        Assert.EndsWith(", magnet", CopyValues.Torrent(new TorrentLine("Added", "x"), job, details).Text);
        Assert.Equal("/storage/emulated/0/Download/Inbound/Disc images", CopyValues.Torrent(new TorrentLine("Saved to", "x"), job, null).Text);
        Assert.StartsWith(job.CreatedAt.ToLocalTime().ToString("yyyy-MM-dd HH:mm:ss", System.Globalization.CultureInfo.InvariantCulture),
            CopyValues.Torrent(new TorrentLine("Added", "x"), job, new TorrentDetailsResult { Ok = true }).Text);
    }
}
