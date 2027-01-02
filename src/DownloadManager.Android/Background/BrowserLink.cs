using System.Net.Sockets;
using Android.App;
using Android.Content;
using Android.OS;
using Android.Util;
using Android.Widget;
using DownloadManager.Contracts;
using DownloadManager.Mobile;
using DownloadManager.Mobile.BrowserLink;
using Inbound.App.Hosts;

[assembly: UsesPermission("android.permission.FOREGROUND_SERVICE_SPECIAL_USE")]

namespace Inbound.App.Background;

/// <summary>
/// "Downloads from Edge" (Settings, Catching links): off until the person turns it on. While it is on, a foreground service
/// keeps the process and the loopback listener (<see cref="BrowserLinkServer"/>), and its notification says so. The listener
/// only ever adds downloads the paired extension sent.
/// </summary>
internal static class BrowserLink
{
    private const string OnKey = "edge_link_on";
    private static readonly object Gate = new();
    private static BrowserPairing? _pairing;
    private static BrowserLinkService? _service;
    private static OngoingText? _shown;
    private static bool _listening;
    private static bool _stopping;
    private static bool _startAgain;
    private static string? _error;

    /// <summary>The switch, the listener or its error changed. Any thread.</summary>
    public static event Action? Changed;

    public static BrowserPairing Pairing
    {
        get { lock (Gate) return _pairing ??= new BrowserPairing(new KeystoreSecretStore(Android.App.Application.Context)); }
    }

    public static bool On => Preferences.GetBoolean(OnKey, false);

    public static bool Listening { get { lock (Gate) return _listening; } }

    /// <summary>Why it is on but not listening, in words for the settings page.</summary>
    public static string? Error { get { lock (Gate) return _error; } }

    /// <summary>The service holds the process, so downloads may run with the app not visible.</summary>
    public static bool Running { get { lock (Gate) return _service is not null; } }

    private static ISharedPreferences Preferences =>
        Android.App.Application.Context.GetSharedPreferences("inbound", FileCreationMode.Private)!;

    public static void SetOn(bool on)
    {
        Preferences.Edit()!.PutBoolean(OnKey, on)!.Commit();
        lock (Gate) _error = null;
        if (on) StartIfOn();
        else
        {
            Pairing.CancelCode();
            // A service asked for but not started yet sees the switch and stops itself: stopping it from here before it called
            // StartForeground would crash the app.
            bool running;
            lock (Gate)
            {
                running = _service is not null;
                _stopping |= running;
                _startAgain = false;
            }

            if (running) Android.App.Application.Context.StopService(Intent);
        }

        Changed?.Invoke();
    }

    /// <summary>Called when the app is opened, and after a reboot: the two moments Android lets a service start.</summary>
    public static void StartIfOn()
    {
        if (!On) return;
        lock (Gate)
        {
            // Still ending: turned off and on again at once. It starts again when the old one is gone.
            if (_service is not null) { _startAgain = _stopping; return; }
        }

        try { Android.App.Application.Context.StartForegroundService(Intent); }
        catch (System.Exception ex)
        {
            Log.Warn(InboundApplication.Tag, "browser link: service refused: " + ex.GetType().Name);
            Report(false, "Android did not let it start. Turn it off and on again.");
        }
    }

    private static Intent Intent => new(Android.App.Application.Context, typeof(BrowserLinkService));

    internal static bool Attach(BrowserLinkService service)
    {
        lock (Gate)
        {
            if (_service is not null && !ReferenceEquals(_service, service)) return false;
            var first = _service is null;
            _service = service;
            return first;
        }
    }

    internal static void Detach(BrowserLinkService service)
    {
        bool again;
        lock (Gate)
        {
            if (!ReferenceEquals(_service, service)) return;
            _service = null;
            _listening = false;
            _shown = null;
            again = _startAgain;
            _startAgain = _stopping = false;
        }

        InboundBackground.Evaluate();
        Changed?.Invoke();
        if (again) StartIfOn();
    }

    /// <summary>The service ends itself: a start asked for meanwhile waits for <see cref="Detach"/>.</summary>
    internal static void Stopping()
    {
        lock (Gate) _stopping = _service is not null;
    }

    internal static void Report(bool listening, string? error)
    {
        lock (Gate) { _listening = listening; _error = error; }
        Changed?.Invoke();
    }

    /// <summary>
    /// The downloads the app's own session can't show, because it can't start one while hidden: this service's notification
    /// shows them instead. Null puts the plain words back.
    /// </summary>
    public static void ShowProgress(Context app, OngoingText? text)
    {
        lock (Gate)
        {
            if (_service is null || Equals(text, _shown)) return;
            _shown = text;
            Notifications.Notify(app, Notifications.BrowserLinkId, text is null ? Notifications.BrowserLink(app) : Notifications.Ongoing(app, text));
        }
    }
}

[Service(Name = "app.inbound.android.BrowserLinkService", Exported = false, ForegroundServiceType = Android.Content.PM.ForegroundService.TypeSpecialUse)]
internal sealed class BrowserLinkService : Service
{
    private readonly CancellationTokenSource _life = new();
    private BrowserLinkServer? _server;

    public override IBinder? OnBind(Intent? intent) => null;

    public override StartCommandResult OnStartCommand(Intent? intent, StartCommandFlags flags, int startId)
    {
        // At once, and with the manifest's type: the system gives a few seconds, even when this start is no longer wanted.
        StartForeground(Notifications.BrowserLinkId, Notifications.BrowserLink(this));
        if (!BrowserLink.On)
        {
            StopForeground(StopForegroundFlags.Remove);
            StopSelf(startId);
            return StartCommandResult.NotSticky;
        }

        if (BrowserLink.Attach(this))
        {
            InboundBackground.RefreshTransferPermission();
            _ = Task.Run(ListenAsync);
        }

        // Not sticky, like the keep-alive service: a killed service is not brought back unseen; opening the app starts it again.
        return StartCommandResult.NotSticky;
    }

    private async Task ListenAsync()
    {
        var app = ApplicationContext!;
        try
        {
            var host = await InboundApplication.GetHostAsync(app).ConfigureAwait(false);
            var server = new BrowserLinkServer(BrowserLink.Pairing, async (add, ct) =>
            {
                // The person started this download, in the browser.
                InboundBackground.UserStartedDownloads();
                var result = await host.Service.AddJobAsync(add, ct).ConfigureAwait(false);
                if (result is { Accepted: true, Duplicate: false, Job: { } job } && !InboundBackground.Visible) Say("Downloading " + job.FileName + " in Inbound");
                return result;
            }, line => Log.Info(InboundApplication.Tag, line));
            try { server.Start(); }
            catch (SocketException ex)
            {
                Log.Warn(InboundApplication.Tag, "browser link: cannot listen: " + ex.SocketErrorCode);
                await server.DisposeAsync().ConfigureAwait(false);
                Fail("Another app on this phone is using the address Inbound needs. Close it, then turn this off and on.");
                return;
            }

            lock (_life)
            {
                if (!_life.IsCancellationRequested) _server = server;
            }

            if (_server is null) { await server.DisposeAsync().ConfigureAwait(false); return; }
            Log.Info(InboundApplication.Tag, "browser link: listening");
            BrowserLink.Report(true, null);
        }
        catch (System.Exception ex)
        {
            Log.Error(InboundApplication.Tag, "browser link: " + ex.GetType().Name);
            Fail("Inbound could not start it. Turn it off and on again.");
        }
    }

    private void Fail(string words)
    {
        if (_life.IsCancellationRequested) return;
        BrowserLink.Stopping();
        BrowserLink.Report(false, words);
        StopSelf();
    }

    private void Say(string words) => new Handler(Looper.MainLooper!).Post(() =>
    {
        try { Toast.MakeText(ApplicationContext, words, ToastLength.Short)?.Show(); }
        catch (System.Exception ex) { Log.Warn(InboundApplication.Tag, "browser link: toast: " + ex.GetType().Name); }
    });

    public override void OnDestroy()
    {
        BrowserLinkServer? server;
        lock (_life)
        {
            _life.Cancel();
            server = _server;
            _server = null;
        }

        if (server is not null) _ = Task.Run(async () => await server.DisposeAsync().ConfigureAwait(false));
        BrowserLink.Detach(this);
        base.OnDestroy();
    }
}

/// <summary>"Turn off" in the listening notification.</summary>
[BroadcastReceiver(Name = "app.inbound.android.BrowserLinkOffReceiver", Exported = false)]
internal sealed class BrowserLinkOffReceiver : BroadcastReceiver
{
    public override void OnReceive(Context? context, Intent? intent) => BrowserLink.SetOn(false);
}
