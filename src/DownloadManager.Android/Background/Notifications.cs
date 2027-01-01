using Android.App;
using Android.Content;
using Android.Util;
using Android.Webkit;
using AndroidX.Core.Content;
using DownloadManager.Mobile;

namespace Inbound.App.Background;

/// <summary>The phone's notifications (mockup A7): the ongoing one, "N downloads paused", and one per finished file.</summary>
internal static class Notifications
{
    public const string OngoingChannel = "downloads";
    public const string FinishedChannel = "finished";
    public const string BrowserLinkChannel = "browser_link";
    public const int OngoingId = 1001;
    public const int PausedId = 1002;
    public const int WaitingId = 1003;
    public const int BootId = 1004;
    public const int GuardId = 1005;
    public const int FinishedSummaryId = 1006;
    public const int BrowserLinkId = 1007;
    public const string FinishedGroup = "app.inbound.android.FINISHED";

    /// <summary>Test build only: MainActivity's <c>--ez resume_all true</c> runs what the notifications' Resume does.</summary>
    public const string ExtraResumeAll = "resume_all";

    /// <summary>The FileProvider declared in the manifest.</summary>
    public static string FileProviderAuthority => Android.App.Application.Context.PackageName + ".fileprovider";

    public const string PauseAllAction = "app.inbound.android.PAUSE_ALL";
    public const string UseDataAction = "app.inbound.android.USE_DATA";
    public const string BrowserLinkOffAction = "app.inbound.android.BROWSER_LINK_OFF";
    public const string StopNoResumeAction = "app.inbound.android.STOP_NO_RESUME";

    private static bool _channels;

    private static NotificationManager Manager(Context c) => (NotificationManager)c.GetSystemService(Context.NotificationService)!;

    public static void EnsureChannels(Context c)
    {
        if (_channels) return;
        var nm = Manager(c);
        nm.CreateNotificationChannel(new NotificationChannel(OngoingChannel, "Downloads in progress", NotificationImportance.Low));
        nm.CreateNotificationChannel(new NotificationChannel(FinishedChannel, "Finished downloads", NotificationImportance.Default));
        nm.CreateNotificationChannel(new NotificationChannel(BrowserLinkChannel, "Ready for downloads from Edge", NotificationImportance.Low));
        _channels = true;
    }

    public static void Notify(Context c, int id, Notification n)
    {
        try { Manager(c).Notify(id, n); }
        catch (System.Exception ex) { Log.Warn(InboundApplication.Tag, "notify " + id + ": " + ex.Message); }
    }

    public static void Cancel(Context c, int id)
    {
        try { Manager(c).Cancel(id); }
        catch (System.Exception ex) { Log.Warn(InboundApplication.Tag, "cancel " + id + ": " + ex.Message); }
    }

    private static PendingIntent OpenApp(Context c, bool resume)
    {
        // Resume goes through ResumeActivity (not exported): it resumes what the notification is about and opens the app.
        var i = new Intent(c, resume ? typeof(ResumeActivity) : typeof(MainActivity));
        i.AddFlags(ActivityFlags.NewTask | ActivityFlags.SingleTop);
        return PendingIntent.GetActivity(c, resume ? 11 : 10, i, PendingIntentFlags.Immutable | PendingIntentFlags.UpdateCurrent)!;
    }

    // The system's download icon animates: only the ongoing notification (a transfer) uses it; the others get a still icon (owner, S24:
    // "icon also keeps animating in paused mode").
    private static readonly int StillIcon = Android.Resource.Drawable.IcMediaPause;

    private static Notification.Builder Builder(Context c, string channel, string title, string? body)
    {
        EnsureChannels(c);
        var b = new Notification.Builder(c, channel);
        // No icon of our own yet: the system's download icon.
        b.SetSmallIcon(Android.Resource.Drawable.StatSysDownload);
        b.SetContentTitle(title);
        if (body is not null) b.SetContentText(body);
        b.SetShowWhen(false);
        return b;
    }

    /// <summary>The ongoing notification: Pause all, and the body opens the app. Used as the foreground notification too.</summary>
    public static Notification Ongoing(Context c, OngoingText t)
    {
        var b = Builder(c, OngoingChannel, t.Title, t.Body);
        b.SetOngoing(true);
        b.SetOnlyAlertOnce(true);
        b.SetCategory(Notification.CategoryProgress);
        if (OperatingSystem.IsAndroidVersionAtLeast(31)) b.SetForegroundServiceBehavior((int)NotificationForegroundService.Immediate);
        b.SetProgress(t.Max, t.Progress, t.Indeterminate);
        b.SetContentIntent(OpenApp(c, false));
        var pauseIntent = new Intent(c, typeof(PauseAllReceiver));
        pauseIntent.SetAction(PauseAllAction);
        var pause = PendingIntent.GetBroadcast(c, 12, pauseIntent, PendingIntentFlags.Immutable | PendingIntentFlags.UpdateCurrent);
        b.AddAction(new Notification.Action.Builder(null, "Pause all", pause).Build());
        // Owner, 2026-11-17: "Open" beside Pause all (mockup A7); the body opens the app too.
        b.AddAction(new Notification.Action.Builder(null, "Open", OpenApp(c, false)).Build());
        if (t.Warning is not null)
        {
            // Downloads that can't resume are running on mobile data: say so (the line replaces the file line when collapsed) and offer Stop.
            b.SetContentText(t.Warning);
            b.SetStyle(new Notification.BigTextStyle().BigText(string.IsNullOrEmpty(t.Body) ? t.Warning : t.Body + "\n" + t.Warning));
            b.AddAction(new Notification.Action.Builder(null, "Stop", Broadcast(c, typeof(StopNoResumeReceiver), StopNoResumeAction, 14)).Build());
        }

        return b.Build()!;
    }

    /// <summary>While "Downloads from Edge" is on: says what it is for, and turns it off.</summary>
    public static Notification BrowserLink(Context c)
    {
        var b = Builder(c, BrowserLinkChannel, "Ready for downloads from Edge", "Inbound waits for links from its Edge extension");
        b.SetSmallIcon(Android.Resource.Drawable.StatSysDownloadDone); // still: nothing is transferring
        b.SetOngoing(true);
        b.SetOnlyAlertOnce(true);
        b.SetCategory(Notification.CategoryService);
        b.SetContentIntent(OpenApp(c, false));
        b.AddAction(new Notification.Action.Builder(null, "Turn off", Broadcast(c, typeof(BrowserLinkOffReceiver), BrowserLinkOffAction, 15)).Build());
        return b.Build()!;
    }

    private static PendingIntent Broadcast(Context c, Type receiver, string action, int requestCode)
    {
        var i = new Intent(c, receiver);
        i.SetAction(action);
        return PendingIntent.GetBroadcast(c, requestCode, i, PendingIntentFlags.Immutable | PendingIntentFlags.UpdateCurrent)!;
    }

    /// <summary>"Waiting for Wi-Fi" / "N downloads will resume", with Use data (a broadcast, so it works with the app not visible).</summary>
    public static Notification Waiting(Context c, int count)
    {
        var b = Builder(c, OngoingChannel, NotificationText.WaitingTitle, NotificationText.WaitingBody(count));
        b.SetSmallIcon(StillIcon);
        b.SetOnlyAlertOnce(true);
        b.SetCategory(Notification.CategoryStatus);
        b.SetContentIntent(OpenApp(c, false));
        b.AddAction(new Notification.Action.Builder(null, "Use data", Broadcast(c, typeof(UseDataReceiver), UseDataAction, 13)).Build());
        return b.Build()!;
    }

    /// <summary>
    /// API 31 to 33: Wi-Fi came back with the app not visible. A foreground service can't start from here, so the downloads stay held and
    /// the tap opens the app (which reports the network and starts the service).
    /// </summary>
    public static Notification WifiBack(Context c, int count)
    {
        var b = Builder(c, OngoingChannel, NotificationText.WifiBackTitle, NotificationText.WifiBackBody(count));
        b.SetSmallIcon(StillIcon);
        b.SetOnlyAlertOnce(true);
        b.SetCategory(Notification.CategoryStatus);
        b.SetContentIntent(OpenApp(c, false));
        return b.Build()!;
    }

    /// <summary>The plain notification a session starts with, before the Host has said what is running.</summary>
    public static Notification Resuming(Context c) =>
        Ongoing(c, new OngoingText(NotificationText.Resuming, null, NotificationText.BarMax, 0, true));

    /// <summary>"N downloads paused" with Resume, which resumes what Pause all paused (only those) and opens the app.</summary>
    public static Notification Paused(Context c, int count)
    {
        var b = Builder(c, OngoingChannel, NotificationText.Paused(count), null);
        b.SetSmallIcon(StillIcon);
        b.SetOnlyAlertOnce(true);
        b.SetAutoCancel(true);
        b.SetContentIntent(OpenApp(c, false));
        b.AddAction(new Notification.Action.Builder(null, "Resume", OpenApp(c, true)).Build());
        return b.Build()!;
    }

    /// <summary>API 31 to 33 after a reboot: "N downloads paused" / "Tap to resume". The tap opens the app (a direct activity intent), which starts the Host; its start resumes them.</summary>
    public static Notification BootNotice(Context c, int count)
    {
        var b = Builder(c, OngoingChannel, NotificationText.Paused(count), NotificationText.BootBody);
        b.SetSmallIcon(StillIcon);
        b.SetAutoCancel(true);
        b.SetContentIntent(OpenApp(c, false));
        return b.Build()!;
    }

    /// <summary>The crash-loop guard: downloads stay paused until the user resumes. "Resume" (and the tap) resume what the guard paused.</summary>
    public static Notification PausedAfterErrors(Context c)
    {
        var b = Builder(c, OngoingChannel, NotificationText.PausedAfterErrors, null);
        b.SetSmallIcon(Android.Resource.Drawable.StatNotifyError);
        b.SetOnlyAlertOnce(true);
        b.SetAutoCancel(true);
        b.SetContentIntent(OpenApp(c, true));
        b.AddAction(new Notification.Action.Builder(null, "Resume", OpenApp(c, true)).Build());
        return b.Build()!;
    }

    public static void PostQueueFinished(Context c, DownloadManager.Runtime.QueueFinishedEventArgs queue)
    {
        var body = $"{queue.Completed} completed" + (queue.Failed > 0 ? $" · {queue.Failed} failed" : "") +
            (queue.Cancelled > 0 ? $" · {queue.Cancelled} cancelled" : "");
        var b = Builder(c, FinishedChannel, queue.Name + " finished", body);
        b.SetSmallIcon(Android.Resource.Drawable.StatSysDownloadDone);
        b.SetAutoCancel(true); b.SetCategory(Notification.CategoryStatus); b.SetContentIntent(OpenApp(c, false));
        // A separate Android notification tag avoids collisions with per-file notification IDs.
        try { Manager(c).Notify("queue-finished", queue.QueueId, b.Build()!); }
        catch (System.Exception ex) { Log.Warn(InboundApplication.Tag, "queue notification: " + ex.GetType().Name); }
    }

    /// <summary>One notification per finished file; a tap opens the file through the FileProvider.</summary>
    public static void PostFinished(Context c, FinishedJob job)
    {
        var b = Builder(c, FinishedChannel, string.IsNullOrEmpty(job.FileName) ? "Download" : job.FileName, NotificationText.FinishedBody(job));
        b.SetSmallIcon(Android.Resource.Drawable.StatSysDownloadDone);
        b.SetAutoCancel(true);
        b.SetCategory(Notification.CategoryStatus);
        var id = 20000 + (job.Id.GetHashCode() & 0x0FFFFFFF);
        b.SetGroup(FinishedGroup);
        var open = OpenFile(c, job, id);
        if (open is not null)
        {
            b.SetContentIntent(open);
            // Phone host only (this is the only place a finished notice is made): the file is on this phone. "Open" does what the tap does.
            b.AddAction(new Notification.Action.Builder(null, "Open", open).Build());
        }

        Notify(c, id, b.Build()!);
        PostFinishedSummary(c);
    }

    /// <summary>One summary over the finished notices ("3 downloads finished"); with a single notice the system shows that one alone.</summary>
    private static void PostFinishedSummary(Context c)
    {
        try
        {
            var count = Manager(c).GetActiveNotifications()!.Count(n => n.Notification?.Group == FinishedGroup && n.Id != FinishedSummaryId);
            if (count == 0) return;
            var b = Builder(c, FinishedChannel, NotificationText.FinishedSummary(count), null);
            b.SetSmallIcon(Android.Resource.Drawable.StatSysDownloadDone);
            b.SetGroup(FinishedGroup);
            b.SetGroupSummary(true);
            b.SetGroupAlertBehavior(NotificationGroupAlertBehavior.Children);
            b.SetAutoCancel(true);
            b.SetContentIntent(OpenApp(c, false));
            Notify(c, FinishedSummaryId, b.Build()!);
        }
        catch (System.Exception ex)
        {
            Log.Warn(InboundApplication.Tag, "finished summary: " + ex.Message);
        }
    }

    private static PendingIntent? OpenFile(Context c, FinishedJob job, int requestCode)
    {
        try
        {
            if (string.IsNullOrEmpty(job.FinalPath)) return null;
            var uri = FileProvider.GetUriForFile(c, FileProviderAuthority, new Java.IO.File(job.FinalPath));
            var ext = System.IO.Path.GetExtension(job.FinalPath).TrimStart('.');
            var mime = MimeTypeMap.Singleton?.GetMimeTypeFromExtension(ext.ToLowerInvariant()) ?? "*/*";
            var view = new Intent(Intent.ActionView);
            view.SetDataAndType(uri, mime);
            view.AddFlags(ActivityFlags.GrantReadUriPermission | ActivityFlags.NewTask);
            return PendingIntent.GetActivity(c, requestCode, view, PendingIntentFlags.Immutable | PendingIntentFlags.UpdateCurrent);
        }
        catch (System.Exception ex)
        {
            // A file outside the folders the provider serves (a folder the user chose): the notification still shows, without a tap target.
            Log.Warn(InboundApplication.Tag, "no open action for " + job.FileName + ": " + ex.Message);
            return null;
        }
    }
}
