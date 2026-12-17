namespace DownloadManager.Contracts;

// A null Enabled queries the current Host session. Writes require its observed revision.
public sealed record MeetingRequest(bool? Enabled = null, long? ExpectedRevision = null)
{
    public bool? Enabled { get; set; } = Enabled;
    public long? ExpectedRevision { get; set; } = ExpectedRevision;
}
public sealed record MeetingState(bool Ok, bool Enabled, long Revision, DateTimeOffset? UntilUtc)
{
    public bool Ok { get; set; } = Ok;
    public bool Enabled { get; set; } = Enabled;
    public long Revision { get; set; } = Revision;
    public DateTimeOffset? UntilUtc { get; set; } = UntilUtc;
}

public sealed class FailureDto
{
    public string Kind { get; set; } = "none";
    public string Message { get; set; } = string.Empty;
    public bool IsRetryable { get; set; }
    public bool IsResumable { get; set; }
    public DateTimeOffset OccurredAt { get; set; }
    public int? HttpStatus { get; set; }
}

public sealed class JobDto
{
    public bool IsQueued { get; set; } = true;
    public bool QueueProcessing { get; set; }
    /// <summary>The user paused it; starting its queue leaves it paused (U-WL-2).</summary>
    public bool PausedByUser { get; set; }
    public int QueueRetryCount { get; set; }
    public DateTimeOffset? QueueRetryAt { get; set; }

    public Guid Id { get; set; }
    public string Url { get; set; } = string.Empty;
    /// <summary>
    /// The real address held a secret, such as a provider's account key, and the Host keeps it to itself.
    /// <see cref="Url"/> is then a masked copy that can't download anything, and clients show its site alone.
    /// </summary>
    public bool AddressHidden { get; set; }
    public string? FinalUrl { get; set; }
    public string? PageUrl { get; set; }
    public string FileName { get; set; } = string.Empty;
    public string? CategoryId { get; set; }
    public bool CategoryIsAutomatic { get; set; } = true;
    public string DestinationDirectory { get; set; } = string.Empty;
    public string FinalFilePath { get; set; } = string.Empty;
    public string PartFilePath { get; set; } = string.Empty;
    public long? TotalBytes { get; set; }
    public long ReceivedBytes { get; set; }
    public double? Progress { get; set; }
    public string State { get; set; } = "queued";
    public DateTimeOffset CreatedAt { get; set; }
    public DateTimeOffset UpdatedAt { get; set; }
    public DateTimeOffset? StartedAt { get; set; }
    /// <summary>
    /// Review 5:T3: when the latest run started, in this Host's lifetime (<see cref="StartedAt"/> is the first start
    /// ever). Set again on each start, so a resumed or restored download counts from then. An older Host leaves it out.
    /// </summary>
    public DateTimeOffset? RunStartedAt { get; set; }
    public DateTimeOffset? CompletedAt { get; set; }
    /// <summary>A completed download whose file was deleted on purpose after a verified extraction. Not a failure, and there is no file to open.</summary>
    public bool FileRemovedAfterExtraction { get; set; }
    /// <summary>
    /// T10: this finished download is a .torrent file (its type or name said so and it reads as one), so it can be added
    /// as a torrent with <see cref="TorrentAddRequest.FromJobId"/> ("Open as Torrent"). An older Host leaves it false.
    /// Left out when false, and never sent to a browser extension (<see cref="NativeBridgePolicy"/>, roadmap rule 5).
    /// </summary>
    [System.Text.Json.Serialization.JsonIgnore(Condition = System.Text.Json.Serialization.JsonIgnoreCondition.WhenWritingDefault)]
    public bool TorrentFileReady { get; set; }
    /// <summary>Something to say about a job beside its state, in words for the user. Null when there is nothing.</summary>
    public string? StatusNote { get; set; }
    public string? ContentType { get; set; }
    public string? ETag { get; set; }
    public string? LastModified { get; set; }
    public int RequestedConnections { get; set; }
    public int ActiveConnections { get; set; }
    /// <summary>
    /// The host name (never the address) this running download is waiting on for a free connection while it
    /// has none. Null otherwise. Added in protocol 1 without a bump: older clients ignore it.
    /// </summary>
    public string? WaitingForHost { get; set; }
    /// <summary>
    /// True while downloads are held for a not-metered network and this running download keeps going because its server
    /// can't resume (or hasn't said), so stopping it would start it over. A phone warns and offers Stop. Additive: false from
    /// an older Host.
    /// </summary>
    public bool RunningOnMeteredWithoutResume { get; set; }
    public double? BytesPerSecond { get; set; }
    public long? SpeedLimitBytesPerSecond { get; set; }
    public bool? ResumeSupported { get; set; }
    public bool? ShowCompletionDialog { get; set; }
    public JobCompletionOptionsDto CompletionOptions { get; set; } = new();
    public bool CanChangeSpeedLimit { get; set; }
    public bool CanCancel { get; set; }
    public TimeSpan? EstimatedRemaining { get; set; }
    public string Source { get; set; } = "cli";
    /// <summary>D8: a browser on another device added it; it opens no window on the Host's screen.</summary>
    public bool AddedFromAnotherDevice { get; set; }
    /// <summary>EXT.R12: the browser that sent it shows its progress, so it opens no app window. Older clients ignore it.</summary>
    public bool QuietWindows { get; set; }
    public string? ClientRequestId { get; set; }
    public string? OwnerExtensionId { get; set; }
    public int QueueId { get; set; }
    public int Priority { get; set; }
    public string? Description { get; set; }
    public string? ExpectedSha256 { get; set; }
    /// <summary>The content type the browser hand-off gave (an HLS or DASH playlist's, say), so a saved list adds a
    /// stream again as a stream (review 1 N6), which then fails as one: stream downloading was cut in 0.7.2. Null when
    /// there was none; older Hosts leave it out.</summary>
    public string? HandoffContentType { get; set; }
    public string? QueueName { get; set; }
    public string StartMode { get; set; } = "startNow";
    public string ConflictPolicy { get; set; } = "rename";
    public bool CanPause { get; set; }
    public bool CanResume { get; set; }
    public bool IsTerminal { get; set; }
    public FailureDto? Failure { get; set; }
    /// <summary>True when a provider supplies this file; its Url is then a reference, not an address.</summary>
    public bool IsRemote { get; set; }
    public string? RemoteProvider { get; set; }
    /// <summary>Set on a torrent; its file list comes from <c>torrent.files</c>.</summary>
    public TorrentDto? Torrent { get; set; }
    /// <summary>The package whose Cancel stopped this file; null when it was cancelled on its own.</summary>
    public Guid? CancelledByPackageId { get; set; }
}

public sealed class FavoriteFolderDto
{
    public string Name { get; set; } = string.Empty;
    public string Path { get; set; } = string.Empty;
}

/// <summary>Asks the Host how much room there is at these folders, measured where the files would be written.</summary>
public sealed class FolderSpaceRequest
{
    public List<string> Paths { get; set; } = new();
}

public sealed class FolderSpaceDto
{
    public string Path { get; set; } = string.Empty;
    /// <summary>Null when it couldn't be measured, for example a drive that didn't answer in time.</summary>
    public long? FreeBytes { get; set; }
    public long? TotalBytes { get; set; }
    /// <summary>
    /// True when the Host runs in a container and this folder isn't on a mounted volume, so files written there are
    /// lost when the container is rebuilt.
    /// </summary>
    public bool InsideContainer { get; set; }
}

public sealed class FolderSpaceResult
{
    public bool Ok { get; set; }
    public List<FolderSpaceDto> Folders { get; set; } = new();
    public string? Error { get; set; }
}

public sealed class CategoryDefinitionDto
{
    public string Id { get; set; } = string.Empty;
    public string Name { get; set; } = string.Empty;
    public string? DestinationDirectory { get; set; }
    public List<string> Extensions { get; set; } = new();
}

public sealed class QueueDto
{
    /// <summary>Host-owned persistent identity; a reused integer queue ID has a different generation.</summary>
    public Guid? Generation { get; set; }
    /// <summary>Host-owned transient wait reason; never accepted as policy.</summary>
    public string? ConditionWaitReason { get; set; }
    /// <summary>The next configured time in this Host's time zone. Host-owned display data, subject to queue conditions.</summary>
    [System.Text.Json.Serialization.JsonIgnore(Condition = System.Text.Json.Serialization.JsonIgnoreCondition.WhenWritingNull)]
    public DateTimeOffset? NextTimedStartAt { get; set; }
    /// <summary>Queue-level conditions reported by the platform; old clients omit these and preserve the saved policy.</summary>
    public bool? RequireUnmeteredNetwork { get; set; }
    public bool? RequireCharging { get; set; }
    public bool? RequireBatterySaverOff { get; set; }
    /// <summary>Aggregate HTTP payload cap for this queue; zero explicitly clears it, null in an update preserves it.</summary>
    public long? SpeedLimitBytesPerSecond { get; set; }
    /// <summary>Queue summary notification; null in updates preserves the saved preference.</summary>
    public bool? NotifyWhenFinished { get; set; }

    public int? RetryLimit { get; set; }
    public List<Guid> JobOrder { get; set; } = new();
    public int Id { get; set; }
    public string Name { get; set; } = "Main";
    public int MaxConcurrentDownloads { get; set; } = 3;
    /// <summary>Host-owned for an existing queue: <c>settings.update</c> ignores it; use <c>queue.action</c> start/stop.</summary>
    public bool IsRunning { get; set; } = true;
    public int Order { get; set; }
    public bool QuotaEnabled { get; set; }
    public long QuotaBytes { get; set; } = 200L * 1024 * 1024;
    public int QuotaWindowHours { get; set; } = 5;
    /// <summary>Host-owned: <c>settings.update</c> ignores it for an existing queue. See <see cref="ResetQuota"/>.</summary>
    public DateTimeOffset? QuotaWindowStart { get; set; }
    /// <summary>Host-owned: <c>settings.update</c> ignores it for an existing queue. See <see cref="ResetQuota"/>.</summary>
    public long QuotaBytesUsed { get; set; }
    /// <summary>
    /// Request only: <c>settings.update</c> starts this queue's quota window afresh (now, nothing used). The only way a
    /// client changes the Host's quota use; snapshots always leave it false.
    /// </summary>
    public bool ResetQuota { get; set; }
}

public sealed class ConnectionProfileDto
{
    public string Pattern { get; set; } = "*";
    public int MaxConnections { get; set; } = 8;
}

public sealed class ScheduleDto
{
    public string? LastRunError { get; set; }
    public bool StartOnHostStartup { get; set; }
    public bool TimedStartEnabled { get; set; } = true;
    public int? RepeatEveryMinutes { get; set; }
    public DateTimeOffset? LastRunAt { get; set; }

    public Guid Id { get; set; }
    public string Name { get; set; } = "Daily";
    public int QueueId { get; set; }
    public bool Enabled { get; set; } = true;
    public string Kind { get; set; } = "daily";
    public DateOnly? StartDate { get; set; }
    public string Days { get; set; } = "Mon,Tue,Wed,Thu,Fri,Sat,Sun";
    public string StartTime { get; set; } = "09:00";
    public string? StopTime { get; set; }
    public DateOnly? LastStartDate { get; set; }
    public DateOnly? LastStopDate { get; set; }
    public bool OpenFileWhenDone { get; set; }
    public bool ExitWhenDone { get; set; }
    public bool ShutdownWhenDone { get; set; }
    public string ShutdownMode { get; set; } = "shutdown";
    public bool ForceShutdown { get; set; }
    /// <summary>
    /// SITES.4: the schedule's stop also pauses the running site transfers, and its start resumes the ones a schedule
    /// paused. Site transfers are in no queue, so a schedule touches them only when asked to.
    /// </summary>
    public bool SiteTransfers { get; set; }
}

public sealed class ProxyDto
{
    public string Mode { get; set; } = "none";
    public string? Address { get; set; }
    public string? Username { get; set; }
    public string? Password { get; set; }
    public bool HasPassword { get; set; }
    /// <summary>Remove the saved proxy password instead of keeping it when <see cref="Password"/> is empty.</summary>
    public bool ClearPassword { get; set; }
}

public sealed class SiteLoginDto
{
    public Guid Id { get; set; }
    public string Site { get; set; } = string.Empty;
    public string Username { get; set; } = string.Empty;

    /// <summary>Plaintext is accepted on updates and never returned on reads.</summary>
    public string? Password { get; set; }

    public bool HasPassword { get; set; }
}

public sealed class SettingsDto
{
    /// <summary>
    /// The Host's settings revision this copy came with. Send it back unchanged in <c>settings.update</c>: a queue or
    /// schedule the Host added after it is kept even though the copy lacks it, and one removed after it is not brought
    /// back. Zero (an older client) removes whatever the copy lacks, as before. See docs\ipc-protocol.md.
    /// </summary>
    public long Revision { get; set; }
    public string DefaultDownloadDirectory { get; set; } = string.Empty;
    public int MaxConcurrentDownloads { get; set; } = 3;
    public int DefaultQueueId { get; set; }
    public List<QueueDto> Queues { get; set; } = new();
    public List<ScheduleDto> Schedules { get; set; } = new();
    public int DefaultConnections { get; set; } = 8;
    /// <summary>New downloads go to their category's folder (Options, Categories); off, they go to the download folder.</summary>
    public bool UseCategoryFolders { get; set; } = true;
    /// <summary>PERF.5: closing the main window ends its process instead of hiding it; the tray starts it again. On by default
    /// (owner, 2026-11-08); settings saved with a value keep it, and settings that never stored one get on.</summary>
    public bool CloseWindowCompletely { get; set; } = true;
    public int MaxConnectionsPerHost { get; set; } = 8;
    public List<ConnectionProfileDto> ConnectionProfiles { get; set; } = new();
    public long? GlobalSpeedLimitBytesPerSecond { get; set; }
    public ProxyDto Proxy { get; set; } = new();
    public List<SiteLoginDto> SiteLogins { get; set; } = new();
    public bool LaunchAtStartup { get; set; }
    public bool ClipboardMonitoring { get; set; }
    public bool BrowserIntegrationEnabled { get; set; } = true;
    public bool NotifyOnCompletion { get; set; } = true;
    public bool PlayCompletionSound { get; set; } = true;
    public Dictionary<string, string> EventSoundFiles { get; set; } = new(StringComparer.OrdinalIgnoreCase);
    public bool ShowCompletionDialog { get; set; } = true;
    public bool AutoResumeUnfinishedOnStartup { get; set; } = true;

    /// <summary>
    /// Only on a platform that can tell metered networks apart (<c>PlatformCapabilities.SupportsMeteredNetworkRule</c>, the
    /// phone): downloads wait, queued and not paused, while the network is metered. Others never report one, so it does nothing.
    /// </summary>
    public bool DownloadOnlyOnUnmeteredNetwork { get; set; }
    public bool AllowLocalNetwork { get; set; } = true;
    public bool PreventSleepWhileDownloading { get; set; } = true;
    /// <summary>MAC.6: pause downloads on a costly network (a phone hotspot, Low Data Mode) and in Low Power Mode, and resume them after. The Mac Host only.</summary>
    public bool PauseOnCostlyNetworkOrLowPower { get; set; }
    public bool TorrentsEnabled { get; set; }
    public string TorrentRoute { get; set; } = "ask";
    public bool TorrentChooseFiles { get; set; } = true;
    /// <summary>
    /// T14: torrents go to a folder for their category; off, straight to the torrent folder (or, with none, the download
    /// folder). Apart from <see cref="UseCategoryFolders"/>, which is for other downloads only. Every snapshot has it; null
    /// in a save (a client from before T14) keeps the Host's value.
    /// </summary>
    public bool? UseTorrentCategoryFolders { get; set; }
    /// <summary>
    /// T14: the torrent folder (a full path), which holds the torrents' category folders. Empty: torrents use the same
    /// folders as other downloads (what an install upgraded from before T14 has). Every snapshot has it; null in a save
    /// (a client from before T14) keeps the Host's value.
    /// </summary>
    public string? TorrentCategoryFoldersRoot { get; set; }
    public bool TorrentHandler { get; set; }
    public bool TorrentSeedAfterDownload { get; set; } = true;
    public double TorrentSeedRatio { get; set; } = 1.0;
    public double TorrentSeedHours { get; set; } = 48;
    public long TorrentUploadLimit { get; set; }
    /// <summary>T2: the port torrents listen on (<see cref="TorrentListenPorts"/>); 0 before one is chosen.</summary>
    public int TorrentListenPort { get; set; }
    /// <summary>T2: ask the router to forward that port (UPnP and NAT-PMP). Off by default.</summary>
    public bool TorrentUpnp { get; set; }
    /// <summary>T3: find peers through the DHT. Always off for a private torrent.</summary>
    public bool TorrentDht { get; set; } = true;
    /// <summary>T3: peer exchange (PEX). Always off for a private torrent. Applied at once, also to running torrents.</summary>
    public bool TorrentPex { get; set; } = true;
    /// <summary>T3: local peer discovery (LSD). Always off for a private torrent.</summary>
    public bool TorrentLsd { get; set; }
    /// <summary>ANDROID.9: torrents download only on a network the platform reports not metered (the phone's Wi-Fi only).
    /// An older Host leaves it out and reads as true, the default.</summary>
    public bool TorrentOnlyOnUnmeteredNetwork { get; set; } = true;
    /// <summary>ANDROID.9: finished torrents seed only on a not-metered network while charging (where the platform reports power).</summary>
    public bool TorrentSeedOnlyOnUnmeteredAndCharging { get; set; } = true;
    /// <summary>T3: <c>prefer</c> (encrypted when the peer can), <c>require</c> (encrypted only; peers that can't are left
    /// out) or <c>off</c> (plain only).</summary>
    public string TorrentEncryption { get; set; } = "prefer";
    /// <summary>T3: finished torrents seeding at once, 0 to 1000; 0 is all of them. The others wait their turn.</summary>
    public int TorrentSeedsAtOnce { get; set; }
    /// <summary>T3: connections per torrent, 0 or 2 to 2000; 0 is no limit of its own.</summary>
    public int TorrentConnectionsPerTorrent { get; set; }
    /// <summary>T3: connections of every torrent together, 0 or 10 to 20000; 0 is the torrent engine's own default.</summary>
    public int TorrentMaxConnections { get; set; }
    /// <summary>
    /// T3: peers, trackers and host names go through the proxy of Options › Proxy. Needs a proxy typed in there: HTTP
    /// or SOCKS5 (not the system's, not SOCKS4 or SOCKS4a). With HTTP, DHT, local peer discovery and uTP are off
    /// while it is on, since they would go around it. A Host whose torrent engine can't use a proxy starts no torrent then.
    /// </summary>
    public bool TorrentUseProxy { get; set; }
    /// <summary>
    /// Only passed through: stream downloading and this setting were cut in 0.7.2, and this Host never sets it nor reads
    /// it. A 0.7.1 server still has it and refuses a settings update that changes it, so a window managing such a
    /// server sends back the value that server gave. Remove when 0.7.1 servers no longer need managing.
    /// </summary>
    public string? FfmpegPath { get; set; }
    public string? PostDownloadCommand { get; set; }
    /// <summary>
    /// Set by the Host: why the saved <see cref="PostDownloadCommand"/> won't run (one saved before the .exe rule is kept
    /// by a save of other settings, and refused when it would run), for Options to say beside the box. Null when it can
    /// run or none is set, and from an older Host. A client's copy is ignored.
    /// </summary>
    public string? PostDownloadCommandProblem { get; set; }
    public string? UpdateManifestUrl { get; set; }
    public string? UpdatePublicKey { get; set; }
    public string UpdateChannel { get; set; } = "stable";
    public bool AutoCheckUpdates { get; set; }
    public int UpdateCheckIntervalHours { get; set; } = 24;
    public string? SkippedUpdateVersion { get; set; }
    public DateTimeOffset? LastUpdateCheck { get; set; }
    public bool AllowSystemCompletionActions { get; set; }
    public string Theme { get; set; } = "System";
    public string? LastDestinationDirectory { get; set; }
    /// <summary>Host-owned: folders recently downloaded to, newest first. A client's copy is ignored on save.</summary>
    public List<string> RecentDestinationDirectories { get; set; } = new();
    public List<FavoriteFolderDto> FavoriteFolders { get; set; } = new();
    public List<string> RecentUrls { get; set; } = new();
    public Dictionary<string, string> CategoryFolders { get; set; } = new(StringComparer.OrdinalIgnoreCase);
    public List<CategoryDefinitionDto> CustomCategories { get; set; } = new();
    /// <summary>Host-owned; use group.action to mutate.</summary>
    public List<DownloadGroupDto> DownloadGroups { get; set; } = new();
    /// <summary>Explicit deletion intent for unused custom categories; snapshots always leave this empty.</summary>
    public List<string> DeleteCategoryIds { get; set; } = new();
    public List<string> ExcludedFileExtensions { get; set; } = new();
    public List<string> ExcludedHosts { get; set; } = new();
    public List<string> InterceptedFileExtensions { get; set; } = new();
}

public sealed class HostStatusDto
{
    public string HostVersion { get; set; } = string.Empty;
    public int ProtocolVersion { get; set; }
    public DateTimeOffset StartedAt { get; set; }
    public bool TrayAvailable { get; set; }
    public bool NativeHostRegistered { get; set; }
    public int ActiveDownloads { get; set; }
    public int QueuedDownloads { get; set; }
    public int TotalJobs { get; set; }
    public string StateDirectory { get; set; } = string.Empty;
    public string BrowserIntegration { get; set; } = "unknown";
    public List<string> OrphanPartFiles { get; set; } = new();

    /// <summary>
    /// UI.R37: the newest version this Host's last update check found for its own build, while the Host runs. Null when it
    /// hasn't checked yet, its checks failed, it has no updater (portable build, Docker server), or it is older than this
    /// field. Changes arrive as <see cref="MessageTypes.UpdateLatest"/>.
    /// </summary>
    public string? LatestVersion { get; set; }

    /// <summary>
    /// UPD.D1: when the server update notice is hidden until ("Not now"/× hides it for a day), kept on the server per
    /// server, so the web UI and a paired desktop app agree. Null when it is not hidden. Only an admin session sees it; a
    /// paired browser extension never does (<see cref="NativeBridgePolicy"/>). A client that doesn't know it ignores it.
    /// </summary>
    public DateTimeOffset? UpdateNoticeHiddenUntil { get; set; }

    /// <summary>
    /// UPD.D1: the version "Skip this version" hid, kept on the server per server; the notice comes back for a newer one.
    /// Null when none is skipped. Admin sessions only, as <see cref="UpdateNoticeHiddenUntil"/>.
    /// </summary>
    public string? UpdateNoticeSkippedVersion { get; set; }

    /// <summary>
    /// UPD.D1: whether an update is waiting that an admin has not dismissed: this server's notice showing (not hidden nor
    /// skipped), or, on the desktop Host, this PC's own update waiting (not the version the user skipped). The single field
    /// a paired browser extension reads: it never sees the notice's dismiss details. Absent from a Host older than this field
    /// (it serialises as absent, which the extension reads as false).
    /// </summary>
    public bool UpdateWaiting { get; set; }

    /// <summary>
    /// UPD.D1 addendum: the newest Docker image version the desktop Host's own update check found from the signed
    /// <c>manifest-docker.json</c> (fetched at the same moment it reads its own manifest, no extra timer). Null on a Host
    /// that doesn't check it. Changes arrive as <see cref="MessageTypes.UpdateDockerLatest"/>.
    /// </summary>
    public string? DockerLatestVersion { get; set; }

    /// <summary>
    /// UI.R41: the browsers whose extension has reached this Host through the native host (<see cref="ExtensionBrowsers"/>),
    /// each with the last day it did. Empty when none has yet; null from a Host that can't know (the headless server,
    /// whose extensions pair over the network) or one older than this field.
    /// </summary>
    public Dictionary<string, DateTimeOffset>? ExtensionsSeen { get; set; }

    /// <summary>
    /// True while downloads are held for a not-metered network ("Waiting for Wi-Fi"). Changes arrive as
    /// <see cref="MessageTypes.NetworkWait"/>. False from a Host older than this field.
    /// </summary>
    public bool WaitingForMeteredNetwork { get; set; }
}

/// <summary>The payload of <see cref="MessageTypes.NetworkWait"/>.</summary>
public sealed class NetworkWaitDto
{
    /// <summary>As <see cref="HostStatusDto.WaitingForMeteredNetwork"/>.</summary>
    public bool Waiting { get; set; }
}

/// <summary>UI.R41: the payload of <see cref="MessageTypes.ExtensionsSeen"/>.</summary>
public sealed class ExtensionsSeenDto
{
    /// <summary>As <see cref="HostStatusDto.ExtensionsSeen"/>, never null here.</summary>
    public Dictionary<string, DateTimeOffset> Seen { get; set; } = new();
}

/// <summary>UI.R37: the payload of <see cref="MessageTypes.UpdateLatest"/>.</summary>
public sealed class UpdateLatestDto
{
    /// <summary>As <see cref="HostStatusDto.LatestVersion"/>.</summary>
    public string? LatestVersion { get; set; }
}

/// <summary>UPD.D1: the payload of <see cref="MessageTypes.UpdateNoticeState"/>.</summary>
public sealed class UpdateNoticeStateDto
{
    /// <summary>As <see cref="HostStatusDto.UpdateNoticeHiddenUntil"/>.</summary>
    public DateTimeOffset? HiddenUntil { get; set; }

    /// <summary>As <see cref="HostStatusDto.UpdateNoticeSkippedVersion"/>.</summary>
    public string? SkippedVersion { get; set; }
}

/// <summary>UPD.D1: the values of <see cref="UpdateDismissRequest.Action"/>.</summary>
public static class UpdateDismissActions
{
    /// <summary>Not now (and ×): hide the notice for a day.</summary>
    public const string NotNow = "notNow";

    /// <summary>Skip this version: hide until a newer version is out.</summary>
    public const string Skip = "skip";
}

/// <summary>UPD.D1: the request of <see cref="MessageTypes.UpdateDismiss"/>.</summary>
public sealed class UpdateDismissRequest
{
    /// <summary><see cref="UpdateDismissActions"/>.</summary>
    public string Action { get; set; } = string.Empty;

    /// <summary>
    /// The version the client showed the notice for (optional). Skip uses it when the server's own check has found none
    /// (turned off with <c>INBOUND_UPDATE_CHECK=false</c>, or not yet); a server that knows a version uses its own.
    /// </summary>
    public string? Version { get; set; }
}

/// <summary>UPD.D1: the answer of <see cref="MessageTypes.UpdateNotes"/>.</summary>
public sealed class ServerUpdateNotesResult
{
    /// <summary>The version the server's Docker check found; null when it hasn't found one.</summary>
    public string? AvailableVersion { get; set; }

    /// <summary>
    /// The available version's changelog lines from the signed Docker manifest, as <see cref="UpdateNotes.Read"/> sees them
    /// and only when their signature verified. Null when there are none. Each surface shows its own and the shared lines.
    /// </summary>
    public List<ChangelogItem>? Notes { get; set; }

    /// <summary>UPD.D1: the available version's release date (<c>yyyy-MM-dd</c>) from the embedded changelog; null when unknown.</summary>
    public string? ReleaseDate { get; set; }
}

public sealed class HostHelloDto
{
    public string HostVersion { get; set; } = string.Empty;
    public int ProtocolVersion { get; set; }
    public DateTimeOffset StartedAt { get; set; }
    public List<string> Capabilities { get; set; } = new();

    /// <summary>
    /// What kind of Host answers: <see cref="HostKinds.Windows"/> (the desktop Host) or <see cref="HostKinds.Server"/>
    /// (<c>DownloadManager.Server</c>). Null from a Host older than this field.
    /// </summary>
    public string? HostKind { get; set; }
}

/// <summary>The values of <see cref="HostHelloDto.HostKind"/>.</summary>
public static class HostKinds
{
    public const string Windows = "windows";
    public const string Server = "server";

    /// <summary>The Linux desktop Host (<c>DownloadManager.Host.Linux</c>): a desktop, with Linux paths.</summary>
    public const string Linux = "linux";
}

/// <summary>The values of <see cref="ClientHelloDto.Role"/>.</summary>
public static class ClientRoles
{
    /// <summary>The user at this PC: the desktop window, the CLI, the browser's native host. The default.</summary>
    public const string Desktop = "desktop";

    /// <summary>
    /// A browser on another device, through the web bridge (D8). It gets the rights a network client gets on the server,
    /// limited to the app's own folders, plus the rules that matter only on a desktop.
    /// </summary>
    public const string Web = "web";
}

/// <summary>
/// PERF.7: what a client on the hello pipe asks for. Both default to true, which is what the main pipe gives everyone.
/// A one-command client (the CLI) wants neither; the browser bridge wants events but no snapshot.
/// </summary>
public sealed class ClientHelloDto
{
    /// <summary>Send <c>jobs.snapshot</c> after <c>server.hello</c>. A client that asks <c>jobs.query</c> when it needs the list sets false.</summary>
    public bool Snapshot { get; set; } = true;

    /// <summary>Send this connection the broadcasts (<c>job.event</c>, <c>host.exiting</c> and the rest).</summary>
    public bool Events { get; set; } = true;

    /// <summary>
    /// The rights this connection asks for (<see cref="ClientRoles"/>). Null or <c>desktop</c> is the user at this PC,
    /// as before. <c>web</c> asks for fewer rights; a Host that doesn't offer that role closes the connection. A client
    /// can only ever ask for less than it would get without the field.
    /// </summary>
    public string? Role { get; set; }

    /// <summary>
    /// UI.R41: the browser whose extension this native host serves (<see cref="ExtensionBrowsers"/>), so the Host can
    /// tell the window which extensions have reached it. Null from every other client and from an older native host.
    /// </summary>
    public string? Browser { get; set; }
}

public sealed class IncompatibleDto
{
    public int MinVersion { get; set; }
    public int MaxVersion { get; set; }
    public string Message { get; set; } = string.Empty;
}

public sealed class SnapshotDto
{
    public UpdateProgressDto? UpdateProgress { get; set; }
    public List<JobDto> Jobs { get; set; } = new();
    public SettingsDto Settings { get; set; } = new();
    public HostStatusDto Status { get; set; } = new();
}

/// <summary>
/// Audit 3 M3: <c>jobs.query</c>'s optional payload. With <see cref="Limit"/> the answer lists only that many jobs,
/// newest first, so a long list stays under the browsers' 1 MB native-message limit. Without it, all jobs.
/// </summary>
public sealed class JobsQueryRequest
{
    public int? Limit { get; set; }
}

/// <summary>
/// UI.R24: total download speed, one figure per <see cref="IntervalSeconds"/> from <see cref="Start"/>, oldest first,
/// in bytes per second. It starts no earlier than the Host did; the last figure is the second under way.
/// </summary>
/// <summary>F-12: <c>speed.history</c> for one download. Without it (or from a Host that predates it) the answer is the total.</summary>
public sealed class SpeedHistoryRequest
{
    public Guid? JobId { get; set; }
}

public sealed class SpeedHistoryDto
{
    /// <summary>The download these figures are for; null for the total. A client that asked for one download and gets
    /// null back is talking to an older Host, which only has the total.</summary>
    public Guid? JobId { get; set; }

    public DateTimeOffset Start { get; set; }
    public int IntervalSeconds { get; set; } = 1;
    public List<long> BytesPerSecond { get; set; } = new();

    /// <summary>
    /// T8: what the torrents sent, one figure for each of <see cref="BytesPerSecond"/>'s seconds (same start and
    /// interval). Null for one download's figures, from a Host before T8, and while no torrent has sent anything since the
    /// Host started; a client then starts the upload line empty.
    /// </summary>
    public List<long>? UploadBytesPerSecond { get; set; }
}

public sealed class FolderPickRequest
{
    public string? InitialPath { get; set; }
}

public sealed class FolderPickResult
{
    public bool Ok { get; set; }
    public bool Cancelled { get; set; }
    public string? Path { get; set; }
    public string? Error { get; set; }
}

public sealed class FileMetadataRequest
{
    public string Url { get; set; } = string.Empty;
    public Dictionary<string, string> Headers { get; set; } = new(StringComparer.OrdinalIgnoreCase);
    public string? UserAgent { get; set; }
    public string? Referrer { get; set; }
}

public sealed class FileMetadataResult
{
    public bool? AdvertisesByteRanges { get; set; }
    public bool Ok { get; set; }
    public string? FileName { get; set; }
    public long? TotalBytes { get; set; }
    public string? ContentType { get; set; }
    public string? FinalUrl { get; set; }
    public string? Error { get; set; }

    /// <summary>
    /// The Host would refuse to add this address for this caller (<see cref="Error"/> says why), so a dialog can stop
    /// before Start rather than after it (U-WR-2). False when only the preview failed.
    /// </summary>
    public bool AddRefused { get; set; }
}

public sealed class AddJobRequest
{
    public string Url { get; set; } = string.Empty;
    public string? FinalUrl { get; set; }
    public string? DestinationDirectory { get; set; }
    public string? FileName { get; set; }
    public string? CategoryId { get; set; }
    public string StartMode { get; set; } = "startNow";
    public string Source { get; set; } = "cli";
    public string? ClientRequestId { get; set; }
    public string? OwnerExtensionId { get; set; }
    public Dictionary<string, string> Headers { get; set; } = new(StringComparer.OrdinalIgnoreCase);
    public string? Referrer { get; set; }
    public string? UserAgent { get; set; }
    public string? PageUrl { get; set; }
    public int? Connections { get; set; }
    public long? SpeedLimitBytesPerSecond { get; set; }
    public string? Description { get; set; }
    /// <summary>The MIME type a browser hand-off saw. Decides whether the download is an HLS playlist or a DASH manifest
    /// (which fails at its start: stream downloading was cut in 0.7.2) or a .torrent file; the description does not.</summary>
    public string? ContentType { get; set; }
    public string ConflictPolicy { get; set; } = "rename";
    public string? ExpectedSha256 { get; set; }
    public bool? AutoResumeAfterRestart { get; set; }
    public bool? RememberDestination { get; set; }
    /// <summary>An explicitly chosen queue must still exist; older clients retain the default fallback.</summary>
    public bool RequireQueue { get; set; }
    public Guid? ExpectedQueueGeneration { get; set; }
    public int QueueId { get; set; }
    /// <summary>Jobs added with the same key are shown as one package (for example one pasted batch).</summary>
    public string? PackageKey { get; set; }
    public string? PackageName { get; set; }
    /// <summary>A <see cref="JobPriorities"/> value; null is normal.</summary>
    public int? Priority { get; set; }
    /// <summary>EXT.R12: open no app window for this download (<see cref="HandoffRequest.QuietWindows"/>).</summary>
    public bool? QuietWindows { get; set; }
}

public sealed class AddJobResponse
{
    public bool Accepted { get; set; }
    public bool Duplicate { get; set; }
    public JobDto? Job { get; set; }
    public string? Error { get; set; }
    public string? ErrorCode { get; set; }
}

public sealed class JobActionRequest
{
    public const string StopUnfinishedCapability = "stopUnfinished";
    public Guid JobId { get; set; }
    public bool DeleteFile { get; set; }
    public bool OnlyIfUnfinished { get; set; }
    /// <summary>Remove only: several downloads in one request (a package). <see cref="JobId"/> is ignored when set.</summary>
    public List<Guid>? JobIds { get; set; }
    /// <summary>With removeSelectionGuard, require the entire reviewed selection to match.</summary>
    public List<ReviewedRemoval>? ExpectedJobs { get; set; }
    public bool CompletedOnly { get; set; }
}

public sealed record ReviewedRemoval(Guid JobId, string FinalFilePath, string FileName);

/// <summary>
/// A rectangle in physical screen pixels. Issue #68: <c>job.drag</c> may carry the popup row as <c>bounds</c> and, from a
/// click, an <c>anchor</c> <see cref="ScreenPoint"/> (the pointer within the row); the Host reads both leniently.
/// </summary>
public sealed record ScreenBounds(int X, int Y, int Width, int Height);

/// <summary>A point in physical screen pixels.</summary>
public sealed record ScreenPoint(int X, int Y);

public sealed class JobActionResponse
{
    public bool Ok { get; set; }
    public JobDto? Job { get; set; }
    public string? Error { get; set; }
    /// <summary>A <see cref="JobActionErrorCodes"/> value when a client acts on the kind of refusal; null otherwise.</summary>
    public string? ErrorCode { get; set; }
}

/// <summary>What kind of refusal a <see cref="JobActionResponse"/> is, for a client that acts on it rather than on its words.</summary>
public static class JobActionErrorCodes
{
    /// <summary>The folder is outside the folders the caller may use (a server's roots, or the app's for another device).</summary>
    public const string OutsideRoots = "outside_roots";
}

public sealed class CleanOrphansRequest
{
    /// <summary>With orphanScanGuard: refuse a changed scan. Never a source of deletion candidates.</summary>
    public List<string>? ExpectedPaths { get; set; }
    /// <summary>When true orphans are deleted; otherwise moved to a per-folder quarantine.</summary>
    public bool Delete { get; set; }
}

public sealed class CleanOrphansResponse
{
    public bool Ok { get; set; }
    public List<string> Processed { get; set; } = new();
    public List<string> Failed { get; set; } = new();
    public string? Error { get; set; }
}

public sealed class QueueActionRequest
{
    /// <summary>Optional identity precondition, checked under the mutation gate. Requires queueIdentity.</summary>
    public Guid? ExpectedQueueGeneration { get; set; }
    /// <summary>Queue-level conditions reported by the platform; old clients omit these and preserve the saved policy.</summary>
    public bool? RequireUnmeteredNetwork { get; set; }
    public bool? RequireCharging { get; set; }
    public bool? RequireBatterySaverOff { get; set; }
    /// <summary>Aggregate HTTP payload cap for this queue; zero explicitly clears it, null in an update preserves it.</summary>
    public long? SpeedLimitBytesPerSecond { get; set; }
    /// <summary>Queue summary notification; null in updates preserves the saved preference.</summary>
    public bool? NotifyWhenFinished { get; set; }

    /// <summary>With delete, remove this queue’s schedules rather than moving them. Requires queueDeleteSchedules.</summary>
    public bool RemoveSchedules { get; set; }
    public int? MoveContentsToQueueId { get; set; }
    public Guid? ExpectedDestinationQueueGeneration { get; set; }
    public List<Guid>? JobOrder { get; set; }
    /// <summary>For moveNext, JobOrder is the expected persisted order. Undo restores
    /// the original index, or -1 if the job had no explicit position.</summary>
    public Guid? NextJobId { get; set; }
    public int? RestoreIndex { get; set; }
    public int QueueId { get; set; }
    public string Action { get; set; } = "start";
    public int MaxConcurrentDownloads { get; set; }
    public string? Name { get; set; }
    public bool? QuotaEnabled { get; set; }
    public long? QuotaBytes { get; set; }
    public int? QuotaWindowHours { get; set; }
}

public sealed class JobQueueRequest
{
    public const string UnqueuedPreconditionCapability = "queueUnqueuedPrecondition";

    /// <summary>Reject if another client queued the download. Requires queueUnqueuedPrecondition.</summary>
    public bool ExpectedUnqueued { get; set; }

    /// <summary>Optional source membership precondition. Requires queueConditionalMove.</summary>
    public int? ExpectedQueueId { get; set; }
    public Guid? ExpectedSourceQueueGeneration { get; set; }
    public Guid? ExpectedDestinationQueueGeneration { get; set; }
    public bool Detach { get; set; }
    public Guid JobId { get; set; }
    public int QueueId { get; set; }
}

/// <summary>Transient browser context for the exact replacement URL. Persisted by the Host's existing protected job store.</summary>
public sealed class BrowserRequestContext
{
    public Dictionary<string, string> Headers { get; set; } = new(StringComparer.OrdinalIgnoreCase);
    public string? UserAgent { get; set; }
    public string? Referrer { get; set; }
    public string? PageUrl { get; set; }
    public override string ToString() => "Browser request context (details hidden)";
}

public sealed class JobRefreshUrlRequest
{
    /// <summary>Optional, requires hello capability browserRefresh. Null preserves legacy refresh behavior.</summary>
    public BrowserRequestContext? BrowserContext { get; set; }
    public Guid JobId { get; set; }
    public string Url { get; set; } = string.Empty;
    /// <summary>The user chose a direct request for an address nobody could classify. It doesn't excuse a known hoster link or folder link.</summary>
    public bool ExplicitDirect { get; set; }
}

public sealed class JobUpdateRequest
{
    public JobCompletionOptionsDto? CompletionOptions { get; set; }
    /// <summary>Null leaves unchanged; empty selects automatic classification.</summary>
    public string? CategoryId { get; set; }

    public Guid JobId { get; set; }
    public string? Description { get; set; }
    /// <summary>Null leaves unchanged; zero disables the cap; positive values set it.</summary>
    public long? SpeedLimitBytesPerSecond { get; set; }
    public bool? ShowCompletionDialog { get; set; }

    /// <summary>New absolute path for a completed download (Move/Rename).</summary>
    public string? NewFilePath { get; set; }
    /// <summary>With moveSourceGuard, refuse a move if another client already changed the source.</summary>
    public string? ExpectedSourcePath { get; set; }

    /// <summary>
    /// EXT.R11: a new name for a completed download's file, in the same folder. A bare file name: no folder, no
    /// separator, not a device name. Never replaces another file. Not together with <see cref="NewFilePath"/>.
    /// </summary>
    public string? NewFileName { get; set; }

    /// <summary>Null leaves unchanged; otherwise a <see cref="JobPriorities"/> value.</summary>
    public int? Priority { get; set; }
}

public sealed class SegmentDto
{
    public long Start { get; set; }
    public long End { get; set; }
    public long Completed { get; set; }
    public bool IsComplete { get; set; }
    public double Fraction { get; set; }
}

public sealed class JobEventDto
{
    public JobDto Job { get; set; } = new();
    public string EventType { get; set; } = "updated";
}

public sealed class SettingsUpdateRequest
{
    /// <summary>Optional compare-and-swap guard; a stale edit is rejected before any settings change.</summary>
    public long? ExpectedRevision { get; set; }
    public SettingsDto Settings { get; set; } = new();
}

public sealed class SettingsResult
{
    public bool Ok { get; set; }
    public SettingsDto Settings { get; set; } = new();
    public string? Error { get; set; }
}

/// <summary>
/// The folders a download can start in, for a client that may not see the settings (the browser
/// extension): the default folder and the favorites, and nothing else.
/// </summary>
public sealed class DownloadFoldersResult
{
    public bool Ok { get; set; }
    public string DefaultFolder { get; set; } = string.Empty;
    public List<FavoriteFolderDto> Favorites { get; set; } = new();

    /// <summary>
    /// EXT.R10: which of the request's <see cref="DownloadFoldersRequest.Candidates"/> are folders that exist, as they
    /// were given. Null when none were asked about, or this Host does not answer that (a server, a web session).
    /// </summary>
    public List<string>? ExistingCandidates { get; set; }
}

/// <summary>
/// <c>settings.downloadFolders</c>'s optional payload. EXT.R10: the extension asks whether a few folders it would start
/// its folder form on still exist (the last used one, a custom one), so a folder that is gone falls back to the
/// default. Older Hosts ignore it and the extension then starts on the default.
/// </summary>
public sealed class DownloadFoldersRequest
{
    /// <summary>At most <see cref="MaxCandidates"/> are looked at; the rest are ignored.</summary>
    public const int MaxCandidates = 4;

    public List<string>? Candidates { get; set; }
}

public sealed class HostActionRequest
{
    public string Action { get; set; } = string.Empty;

    /// <summary>
    /// EXT.R12, <c>host.openUi</c> only: open the main window at this download, selected and briefly highlighted. Added
    /// without a protocol bump: an older Host ignores it and opens the main window as before.
    /// </summary>
    public Guid? JobId { get; set; }
}

public sealed class HostActionResult
{
    [System.Text.Json.Serialization.JsonIgnore(Condition = System.Text.Json.Serialization.JsonIgnoreCondition.WhenWritingNull)]
    public bool? FileDrag { get; set; }
    public bool Ok { get; set; }
    public string? Message { get; set; }
}

public sealed class HandoffRequest
{
    public string RequestId { get; set; } = string.Empty;
    public string ExtensionId { get; set; } = string.Empty;
    public string Url { get; set; } = string.Empty;
    public string? FinalUrl { get; set; }
    public string? PageUrl { get; set; }
    public string? Referrer { get; set; }
    public string? UserAgent { get; set; }
    public string? SuggestedFileName { get; set; }
    public string? MimeType { get; set; }
    public long? TotalBytes { get; set; }
    public string StartMode { get; set; } = "startNow";
    public bool IsAutoIntercept { get; set; }
    public Dictionary<string, string> Headers { get; set; } = new(StringComparer.OrdinalIgnoreCase);
    public string? DestinationDirectory { get; set; }
    public string? PackageKey { get; set; }
    public string? PackageName { get; set; }

    /// <summary>
    /// EXT.R12: the browser shows this download's progress itself, so the app opens no window for it (no progress window
    /// as it starts, no completion window) and the browser keeps the focus. Added without a protocol bump: an older Host
    /// ignores it.
    /// </summary>
    public bool? QuietWindows { get; set; }
}

public sealed class HandoffAck
{
    public bool Accepted { get; set; }
    public bool Duplicate { get; set; }
    public Guid JobId { get; set; }
    public JobDto? Job { get; set; }
    public string? Error { get; set; }
    public string? ErrorCode { get; set; }

    /// <summary>Accepted, with something the user should know: the folder asked for was not used. Added without a protocol bump.</summary>
    public string? Note { get; set; }
}

public sealed class DownloadGroupDto
{
    public Guid Id { get; set; }
    public string Name { get; set; } = string.Empty;
    public string? Key { get; set; }
    public List<Guid> JobIds { get; set; } = new();
}

public sealed class GroupActionRequest
{
    /// <summary>When supplied, act only on exactly this reviewed package membership (groupMembershipGuard).</summary>
    public List<Guid>? ExpectedJobIds { get; set; }
    public Guid GroupId { get; set; }
    public string Action { get; set; } = string.Empty;
    public string? Name { get; set; }
    public List<Guid>? JobIds { get; set; }
    /// <summary>Action "queue": the queue every file moves to.</summary>
    public int? QueueId { get; set; }
    /// <summary>Action "priority": a <see cref="JobPriorities"/> value.</summary>
    public int? Priority { get; set; }
}

public sealed class GroupActionResult
{
    public bool Ok { get; set; }
    public Guid GroupId { get; set; }
    public string? Error { get; set; }
    public Dictionary<Guid, string> FailedJobs { get; set; } = new();
    public List<DownloadGroupDto> Groups { get; set; } = new();
    /// <summary>Files the action changed.</summary>
    public int Changed { get; set; }
    /// <summary>Resume only: cancelled files it left alone, see <see cref="PackageRules.ResumeTargets"/>.</summary>
    public int LeftCancelled { get; set; }
}

public sealed class JobCompletionOptionsDto
{
    public string? ProgramPath { get; set; }
    public bool OpenFile { get; set; }
    public string SystemAction { get; set; } = "none";
    public bool ForceSystemAction { get; set; }
}

public sealed class ConnectionTelemetryDto
{
    public Guid Id { get; set; }
    public string Host { get; set; } = string.Empty;
    public string State { get; set; } = string.Empty;
    public long? RangeStart { get; set; }
    public long? RangeEnd { get; set; }
    public long ReceivedBytes { get; set; }
    public double BytesPerSecond { get; set; }
    public int? StatusCode { get; set; }
    public string? HttpVersion { get; set; }
    public DateTimeOffset StartedAt { get; set; }
}

public sealed class DownloadStatisticsDto
{
    public DateTimeOffset CapturedAt { get; set; }
    public DateTimeOffset? FirstRecordedAt { get; set; }
    public long RecordedBytes { get; set; }
    public long CompletedBytes { get; set; }
    public long CompletedTodayBytes { get; set; }
    public int CompletedCount { get; set; }
    public int CompletedTodayCount { get; set; }
    public int FailedCount { get; set; }
    public int CancelledCount { get; set; }
    public int RetainedCount { get; set; }
    public int ArchivedCount { get; set; }
    public int ActiveCount { get; set; }
    public int QueuedCount { get; set; }
    public int PausedCount { get; set; }
    public double BytesPerSecond { get; set; }
}
