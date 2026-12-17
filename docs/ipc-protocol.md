# IPC protocol

How clients talk to the background Host: the desktop UI, the CLI and the browser's native host. This
page gives the framing rules, the remote provider messages and the archive messages. The full list of message names is
`MessageTypes` in `src/DownloadManager.Contracts/Protocol.cs`, and the payloads are the classes in
`Dtos.cs` and `RemoteDtos.cs` next to it.

## Reviewed removals

Three additional guards are negotiated separately. A client relying on one
must refuse the operation if the Host does not advertise it.

- `remoteRemovalGuard`: linked `remote.deleteRemote` includes `jobId`,
  `confirmed:true`, `expectedItemKind`, `expectedItemId` and `dequeueOnly`.
  Only an empty expected ID with `dequeueOnly:true` permits dequeue. A
  changed job cannot authorize provider deletion or subsequent list cleanup.
- `torrentSourceGuard`: for a local Windows `torrent.inspect` with `fromJobId`,
  retain the returned `sourceToken` and `infoHash`. Send both as `sourceToken`
  and `expectedSourceHash` on `torrent.add` with the same `fromJobId`, including
  `onlyIfListed`. The Host checks the opened file's identity and complete bytes
  against the proof and adds from those bytes. Only `sourceRemoved:true`
  confirms cleanup; a successful add alone does not. Never retry an uncertain add.
- `sitesReviewGuard`: send `expectedRevision` from the reviewed site's
  `revision` on `sites.remove`, `sites.close`, `sites.trust`,
  `sites.trustSftpEndpoint`, `sites.preview`, `sites.count`, `sites.delete`
  and `sites.deleteFiles`. The last four also take the reviewed folder's
  `listing`. The Host checks unambiguous names and types; a file that became
  a directory cannot authorize recursive deletion. These checks do not lock
  the remote filesystem or freeze descendants of a reviewed directory.

With `removeSelectionGuard`, send `job.remove` with `jobIds` and an
`expectedJobs` array containing exactly one `{jobId,fileName,finalFilePath}`
per reviewed ID. `completedOnly:true` requires `deleteFile:false` and
rejects any non-completed job. Send one request (up to 4,096 guarded IDs,
still subject to the frame limit; ordinary batches permit 1,000).
The Host checks the selection under the settings gate, stops runners
without deleting payloads, rechecks before marking each removal and
suppresses package completion until the operation ends. Failure stops
the operation but does not roll back prior removals. Refresh before
another review; never automatically replay after a lost reply.

## Connection and framing

- A per-user named pipe, `\\.\pipe\DownloadManager-<hash>`. Only the current user and SYSTEM can open it. A client
  (`IpcClient`, so the window, the CLI and the native host) checks after connecting that the pipe is owned by this
  user (`PipeOwner`): another account that made a pipe of the same name first can't answer in the Host's place. It is
  `PipeOptions.CurrentUserOnly`'s check, which compares the owner with the token's default owner only, plus this
  user's own SID, so a client in an administrator terminal (default owner Administrators) still reaches its user's Host.
  The Host makes its pipes with the user itself as the owner, also when it runs elevated, so a client that isn't
  elevated still reaches it; the web bridge makes the same check. The Host also checks the owner of each pipe instance
  it is about to serve: an instance of a pipe that another account made first has that account's security, so the Host
  refuses to serve it, logs it, and tries again every 10 seconds.
- Each frame is a 4-byte little-endian length, then that many bytes of UTF-8 JSON. The limit is 8 MB per frame.
- Each message has `v` (protocol version), `type`, `id`, and on replies `replyTo` with the id of the request, plus `payload`.
- JSON uses camelCase names and leaves out null values. Unknown fields are ignored.
- On connect the Host sends `server.hello` and then `jobs.snapshot`. After that a client gets replies to its own requests and events meant for everyone.
- A second pipe, `\\.\pipe\DownloadManager-<hash>-hello`, with the same ACL, is for clients that want less (PERF.7).
  There the client speaks first: its first frame is `client.hello` with `{ "snapshot": bool, "events": bool, "role":
  string }`, both bools true when left out. `role` is left out (or `desktop`) by the user at this PC; `web` asks for
  the rights of a browser on another device (below). A role the Host doesn't offer closes the connection. The native
  host also sends `browser` (`chrome`, `edge` or `firefox`: the browser whose extension started it); the Host notes it
  only for a `desktop` session at this PC, and every other client leaves it out (UI.R41, below). The Host then sends `server.hello`, then `jobs.snapshot` only if `snapshot` is true, and the
  broadcasts only if `events` is true; replies always come. Any other first frame closes the connection, and one on
  another protocol version gets `server.hello` and `server.incompatible`. The CLI asks for neither (a command that
  needs the list sends `jobs.query`), and the native host asks for events only. The main pipe is unchanged. A Host
  older than this has no hello pipe, so a client that finds only the main pipe connects there and reads the snapshot
  as before. The desktop UI's windows stay on the main pipe.

The protocol version is **1**. It changes only for a change that existing clients can't ignore. New
abilities arrive as new message types and new optional fields, and clients ignore message types they
don't know. A request with a different version gets `server.incompatible` and the connection closes.

`server.hello` lists capabilities. `remote` means this Host has the provider messages below.

The meaning of every message lives in `HostCommandDispatcher` (`src/DownloadManager.Runtime/Ipc/`), which has no
transport of its own; the desktop Host's named pipe is one transport over it. The capability list is a set: look a
name up, don't read a position. The pipe Host sends `jobs`, `settings`, `handoff`, `tray`, `status` and, with the
provider, `remote`, in that order, and a new name is only ever appended; a Host without a tray leaves `tray` out, so
the names after it sit one place earlier there. After those come, when the session has them, `folders`, `updater`,
`programSettings` (it may set programs the Host runs), `folderPicker` (`host.pickFolder` opens a dialog),
`openUi`, `shutdown` and `completionActions` (a finished download or schedule may open the file, exit or shut the
machine down), `archives` (the `archive.*` messages are answered, and an extractor was there when the session
started: 7-Zip found; one installed later shows on the next connection, and at once in `archive.settings.get`'s
`tool`), and `uploads` (the server takes `POST /api/upload/torrent` and `/api/upload/container`, and the `remote.*`
commands read their references; the Docker server has it, and the Windows Host where its web bridge program is
installed, since the bridge serves both uploads into the Host's data folder), and `sites` (the `sites.*` messages are
answered for this session: the Host has Sites and the session is the desktop user at this PC or, since SITES.7, a web
session or the server's own; sent with the switch on or off), and `savingPauses` (MAC.6: the Host sees a costly
network, such as a phone hotspot or Low Data Mode, and Low Power Mode, so the setting `pauseOnCostlyNetworkOrLowPower`
does something; only the Mac Host lists it, and a client shows that setting only then). The list is per session: a `web` session on the desktop Host gets fewer. `server.hello` also carries
`hostKind`: `windows` for the desktop Host, `server` for the headless one. A Host on a machine that can't do something answers instead of
acting: `host.openUi` and `host.shutdown` reply `ok: false`, `host.pickFolder` replies with an `error`, and
`update.check`, `update.download`, `update.install` and `update.defer` reply `ok: false` with "Updates are not
available here." A Host whose clients may not set what it runs (a network server) refuses a `settings.update` that
changes `postDownloadCommand`, `updateManifestUrl`, `updatePublicKey` or
`allowSystemCompletionActions`, and a `job.update` that sets a completion program; sending those values back
unchanged is fine. The desktop Host can do all of these.

### Web sessions on the desktop Host (D8)

A session whose `client.hello` has `role: "web"` is a browser on another device, through the web bridge. It gets
what a client of the server gets, held to the app's folders, and nothing that acts on this PC beyond its downloads.
Every other session keeps the desktop rights above. `HostCommandDispatcher.CloseSessions("web")` ends them all.

- Refused: `host.openUi`, `host.pickFolder`, `host.shutdown` and `update.*` (the replies above), program settings
  and completion programs, a `job.update` that turns on `openFile`, a `systemAction` other than `none` or
  `forceSystemAction` ("... can only be set in the app on this PC."), `remote.account.setKey`/`clearKey`, and
  `remote.container.sendToJd` (handing a container to another download manager on this PC; `remote.container.preview`
  says `canSendToJd: false` to a web session).
- `folders.browse`/`create` work, limited to **the app's folders**: the download folder, every built-in and custom
  category folder, the torrent folder (T14), the favorites and the extraction folder, worked out again whenever the settings change. The
  same folders hold for `job.add` and a hand-off, `job.update` Move/Rename (`newFilePath`), `folders.space` (a folder
  outside them comes back unmeasured), `host.cleanOrphans`, the archive commands' `filePath` and `folder`, and the
  provider's `.torrent` and container paths and destinations. A refusal says "That folder is outside the app's folders."
- One of those folders is left out when it can't be used from another device: one on a network, mapped or removable
  drive (the text check below), and one that is, holds or is inside the user's AppData, Windows, Program Files or
  ProgramData (a favorite such as `C:\` or the user's own folder). A path in it is refused with "That folder can't
  be used from another device." and the reason.
- On Windows a path is checked as text first, and nothing on disk is touched for one that fails: only a drive letter,
  a colon and a slash, on a fixed local drive; no UNC, `\\?\`, `\\.\` or `\??\` path, no device name (`CON`, `NUL`,
  `COM1`...), no `:` after the drive (a stream), no part ending in a dot or a space, none of `<>"|?*`. A link
  whose target fails the same check (another computer, or a drive letter that isn't a fixed drive) is not followed.
- A download whose files are outside the app's folders is read-only for a web session: it may pause, resume, retry
  and remove it without its file, but `job.update`, `job.refreshUrl`, removing or cancelling with its file,
  `archive.extract` of it (by `jobIds` or `packageId`) and `archive.setPassword` for a package with such a
  download are refused with "This download's file is outside the app's folders, so it can't be changed from another
  device." The same goes for a provider job saved to a folder outside them (`remote.select`, `remote.retry`,
  `remote.startQueued`, `remote.archivePassword`).
- An archive set whose folder or output folder is outside the app's folders is not listed in `archive.list` for a
  web session (nor, on a server, one outside its folders), and `archive.retry`, `archive.cancel`, `archive.remove` and `archive.setPassword` by `setId` leave it
  alone ("These archives are outside the app's folders, so they can't be changed from another device.").
- `job.refreshUrl` is refused for a download set to open its file or run a program when it is done: those would then
  act on whatever the new address sends.
- What a web session adds or hands off (an add, an import, a hand-off) is marked `addedFromAnotherDevice: true` on
  the job, so the Host opens no progress or completion window for it on this PC's screen. Its `source` stays the one
  it named (an unknown name such as `web` is read as `api`), and a provider's file keeps `remote`. The mark is a
  property of its own rather than a source value, so a job file written now still loads in an older build. A local
  client can't set it. Resuming or refreshing a download added at this PC from a web session still opens its windows
  here (known, not changed).
- `settings.update` follows an allow-list (`WebSettingsRules`): queues, schedules, connections, speed, categories'
  names and file types. Every other field must be sent back as it is, or the save is refused with the names of
  the changed fields and nothing is saved; what the Host keeps itself (recent folders and addresses, packages, the
  last update check) is taken from the Host instead. A schedule's when-done fields (`openFileWhenDone`,
  `exitWhenDone`, `shutdownWhenDone`, `shutdownMode`, `forceShutdown`) and a category's folder stay as they are, and
  a schedule that has any of those actions can't be changed at all (its queue, times, days, on/off); it can be removed.
  A schedule's "open the file when done" never opens a file a web session added. A schedule's `siteTransfers` stays as
  this PC set it (false for a schedule the web session adds): web sessions have no say over site transfers.
  `archive.settings.set` may not change `folder`, nor turn on `deleteArchives` or `conflictPolicy: "overwrite"`:
  those apply to every archive the user downloads, wherever it is. Turning them off is allowed.
- What a web session is shown of the settings (`settings.get`, the snapshot, every `settingsResult`) leaves out the
  post-download command, the update source, the proxy's address and user (its mode stays), the site
  logins, the sound files and the recent addresses and folders. Sent back as shown, they are kept as they are; sent
  with another value, they are refused like any field it may not change.
- No local network: a download added, handed off or pointed at a new address by a web session never reaches
  loopback, private, link-local, carrier-grade NAT or `.local` addresses (`errorCode: "local_network"` on `job.add`
  and `handoff.request`), and an address's name is resolved and checked again when the connection is made. Any
  connection that isn't to the proxy the user set is checked so. Through the proxy, the site's name is resolved on
  this PC first and refused the same way; a name only the proxy can resolve goes ahead, as does one that resolves
  differently by the time the proxy asks. FTP is refused, as it is for every caller ("FTP addresses aren't supported."). A hand-off's `extensionId` is not checked and grants
  nothing, and request ids are kept apart from a local client's.
- A finished download a web session added gets the mark Windows gives files from the internet (`Zone.Identifier`,
  zone 3, with only the site's scheme and host), so SmartScreen and Office warn before it is opened. A drive without
  streams keeps it unmarked.
- Removing several downloads with their files skips one that is already gone, as it does for any other session.
- `jobs.snapshot`, `jobs.query` and `host.status` leave `stateDirectory` empty and list only leftovers inside the
  app's folders.

### The web UI's own settings: `webui.*` (desktop Host, D8)

Options, Web UI in the window sets the web UI up over the pipe. These commands are answered for a desktop session
(`role` left out or `desktop`) only. A `web` session, and the Host scope of a remote session, get
`host.actionResult` `{ok: false, message: "The web UI can only be set up in the app on this PC."}` and nothing
changes; a Host without the web UI (the headless server) says "The web UI is not available here." The settings live
in `<data>/webui.json` (written to a temporary file, flushed, then moved over it), never in `settings.json`, export
or import. A damaged file counts as off.

| Request | Payload | Reply |
| --- | --- | --- |
| `webui.get` | `{}` | `webui.status` |
| `webui.set` | `{enabled?, port?, alsoReachableAs?}`; a field left out stays | `webui.status` |
| `webui.setPassword` | `{password, keepPairedBrowsers?}` | `webui.status` |
| `webui.recheck` | `{}` | `webui.status` |
| `webui.openTicket` | `{}` | `webui.ticket` `{url?, error?}` |

`webui.status` (and the broadcast `webui.changed`) carry `WebUiStatusDto`:

- `enabled`, `port` (default 8080), `alsoReachableAs` (computer names a browser may use besides an IP address,
  `localhost` and this PC's own names, its DNS host name and its NetBIOS name, which the bridge adds itself: at most
  16, lower case, without `http://` or a port), `hasPassword`;
- `state`: `off`, `starting`, `running` or `failed`, and `error` (plain words, for Options and the tray) when a
  request was refused or the bridge could not run;
- `firewall`: `ready` when, for at least one network profile in force now, there is an enabled inbound allow rule
  named `ruleName` for `bridgePath`, TCP, covering the port, with remote addresses `LocalSubnet` only, covering that
  profile, and no enabled inbound block rule for that program covering the port and that profile; `missing`
  otherwise (a rule widened to other addresses, or one for Private while the network in force is Public, is not
  ready); or `unknown` (the rules could not be read; a process below medium integrity is refused the read);
- `localOnly`: the bridge listens on 127.0.0.1 (and ::1) only, which it does while `firewall` isn't `ready`;
  `addresses`: `http://<ip>:<port>/` for each of this PC's network addresses, empty while `localOnly` or not running;
- `bridgePath` (the program the firewall rule names) and `ruleName` ("Inbound Download Manager web UI").

Refusals come back as `webui.status` with `error` set and nothing changed: turning the box on without a password
("Set a password first. Other devices sign in with it."), a port outside 1024 to 65535, a name that isn't one, a
password the sign-in rules refuse. `webui.set` saves first and then starts, restarts (a changed port or names) or
stops the bridge. Turning it off also ends every web session and every browser's sign-in (`sessions.json` is removed
once the bridge has stopped), so a browser signs in again when it is turned on; paired apps stay paired, since their
tokens were made with the password that is still in force. `webui.setPassword` with the password already in force
changes nothing (no restart, nobody signed out or unpaired). Otherwise it stops the bridge, ends the web sessions,
writes the hash to `<data>/auth.json` (unpairing every paired desktop app, and every browser extension unless
`keepPairedBrowsers` is true, as on the web UI's own password change; removing `sessions.json`: every browser signs
in again), and starts the bridge again if the box is ticked. `webui.recheck` reads the firewall rules again and, when
the bridge is running on the wrong addresses (this PC only with the rule ready, or every address without it),
restarts it on the right ones; open pages reconnect, still signed in. It starts nothing that isn't running: a bridge
that is off, failed (a port in use, say) or waiting to restart after a crash is left as it is (the last reads the
rule when it starts). `webui.openTicket` checks that the bridge it started is the program listening on the port, and
answers `http://127.0.0.1:<port>/api/auth/ticket?t=<ticket>`: a one-time sign-in for a browser on this PC, valid
60 s. When another program listens there, or nothing does (the bridge ended between two checks), `error` says which.

`webui.changed` goes to desktop sessions that take events, never to a `web` session, whenever any of the above
changes, the bridge included (started, ready, stopped, failed).

### Sites: `sites.*` (SITES.2 to SITES.7, on main since 2026-11-15, not released)

Sites (remote-sites.md) has its own messages: the switch, saved sites, and SFTP host-key trust. The type names are
`SitesMessageTypes` and the payloads are `SiteDtos.cs` in `src/DownloadManager.Contracts/`. The Host side is
`SitesCommands` (`src/DownloadManager.Runtime/Sites/`) and `HostCommandDispatcher.Sites.cs`.

Who may send: the user at this PC (a `desktop` session) and, since SITES.7, a web session (a browser signed in with the
password: the admin, owner 2026-11-15) and the server's clients. A web session's folders on the computer Inbound runs
on are held to its own: a site's `localFolder` and a transfer's `localFolder` outside them get `host.actionResult`
`{ok: false, message}` with the folder words, and one inside is passed on resolved. On the server every caller is held
to the server's roots the same way (`HostCommandDispatcher.SitesRoots`). Neither may change Use my own rclone
(`ownRclonePath` set): that names a program to run, chosen only in the app on that computer. A Host built without Sites
says "Sites are not available here." in the same shape.

"This device" (SITES.7): `sites.device.readOpen {id, path}` and `sites.device.writeOpen {id, folder, name, size,
replace}` open a stream between a site and the device the web UI runs on, answered with `sites.device.stream {ok,
message?, problem?, streamId, name, size}` (`problem: exists` when the name is taken and `replace` is not set). Then
`sites.device.read {streamId}` answers `sites.device.chunk {ok, data (base64), done}` until `done`, and
`sites.device.write {streamId, data, last}` sends pieces of at most 1 MiB (`SiteDeviceLimits`); the answer to the
`last` one comes when the server has the whole file. More bytes than `size`, or fewer at `last`, end the stream and
stop the upload; rclone removes what it had written where the kind of site lets it, but a stopped upload that was
replacing a file may already have removed the old one. Any failed or aborted piece ends its stream.
`sites.device.close {streamId}` stops one (a piece in flight is cancelled first); one unused for two minutes, or a
piece rclone does not move for two minutes, is closed, and 8 at once is the most. Pausing a download in the browser for
longer than that ends it. The idle timer runs only while a stream is open. A scoped session (a web session, or any
caller on the server) can't resume or retry a transfer batch whose folder on this computer is outside its folders, start
one of its files again (`sites.transfer.startFile`) or set it waiting for a schedule (`sites.transfer.schedule` with
`wait: true`); it
can still see every site and batch, folders included (it is the admin). rclone reads the file over its own served address (`--rc-serve`, named in-memory remotes) and takes an upload
with `operations/uploadfile`, so nothing is written to a disk on the way. The browser uses the server's
`GET /api/sites/device?id=&path=` (the file as a download) and `POST /api/sites/device?id=&folder=&replace=1` (the body,
its name percent-encoded in `X-File-Name`, its `Content-Length` required; `409` when the name is taken), signed in or
with a paired desktop app's token; both go through the same backend as `/api/ipc`, so through the pipe in the Windows
app's bridge.

Managed Rust desktop: a site with `deviceReadListingGuard` accepts the reviewed `listing` in
`sites.device.readOpen`. The Host checks the remote revision and a unique, unchanged name, size
and modification time against a fresh listing. This is not a content checksum. When browse returns
`deviceCreateLimitBytes`, `sites.device.createOpen {id,folder,name,size,listing,replace:false}`
uses the same chunk/close protocol but requires conditional publication. Production supports the
default AWS S3 endpoint with rclone 1.76.0 and at most 1 MiB. The final PUT uses `If-None-Match: *`;
there is no fallback to `writeOpen`, whose existence check alone cannot prevent a competing write.

Local Windows desktop `remote.classify` can bind a completed torrent download with `fromJobId`
and its current path. The returned `sourceToken` binds file identity and bytes for this Host lifetime.
After explicit cleanup consent, `remote.add` carries both fields. A direct provider acknowledgment
is required for cleanup; `ok` alone means the job was saved or found. `sourceRemoved:true` means
the original row was removed and Windows accepted file deletion. False means retained; missing
on a guarded request means check both (cleanup may be partial). No automatic retry.

Off: when the switch is off, rclone never starts and nothing runs on a timer. Only `sites.get` and
`sites.setEnabled` are answered in full. The other requests get:

- `sites.list`: `sites.listResult` with an empty `sites` list;
- `sites.kinds`: `sites.kindsResult`, as when on;
- `sites.probe`: `sites.probeResult` `{ok: false, message: "Sites is off. Turn it on in Options › Sites."}`;
- `sites.browse`: `sites.browseResult` `{ok: false, problem: "off", message: ...}`, the same message;
- `sites.count`: `sites.countResult` and `sites.delete`: `sites.changeResult`, each `{ok: false, problem: "off", message: ...}`;
- `sites.save`, `sites.remove`, `sites.trust`, `sites.test`, `sites.star`, `sites.mkdir` and `sites.rename`: `sites.result` `{ok: false, problem: "off", message: "Sites is off. Turn it on in Options › Sites."}`;
- `sites.rclone.install` and `sites.rclone.check`: `sites.status` with that `error`, and nothing is downloaded.

Turning Sites off stops rclone. The saved sites and their sealed secrets stay on disk.

| Request | Payload | Reply |
| --- | --- | --- |
| `sites.get` | `{}` | `sites.status` |
| `sites.setEnabled` | `{enabled, ownRclonePath?, autoUpdateRclone?, maxTransfers?}` | `sites.status` |
| `sites.list` | `{}` | `sites.listResult` `{sites}` |
| `sites.kinds` | `{}` | `sites.kindsResult` `{kinds}` |
| `sites.save` | `SiteSaveRequest` (below) | `sites.result` |
| `sites.remove` | `{id}` | `sites.result` |
| `sites.probe` | `{host, port?}` | `sites.probeResult` |
| `sites.trust` | `{id, entries}` | `sites.result` |
| `sites.test` | `{id}` | `sites.result` |
| `sites.certificate` | `{id}` | `sites.certificateResult` |
| `sites.browse` | `{id, path?, offset?, limit?, refresh?}` | `sites.browseResult` |
| `sites.star` | `{id, path, starred?}` | `sites.result` |
| `sites.mkdir` | `{id, path, name}` | `sites.result` |
| `sites.rename` | `{id, path, name, newName}` | `sites.result` |
| `sites.count` | `{id, path, items}` | `sites.countResult` |
| `sites.delete` | `{id, path, items}` | `sites.changeResult` |
| `sites.rclone.install` | `{version?}` | `sites.status` |
| `sites.rclone.check` | `{}` | `sites.status` |

`sites.setEnabled`: `ownRclonePath` left out keeps the current path. An empty string goes back to the rclone Inbound
finds itself. `autoUpdateRclone` (true or false) sets "Update rclone automatically"; left out, it stays.
Any other value must be a full path, or the reply carries `error` and nothing changes. A change to the switch or to the
rclone path is saved first, then rclone stops if it must.

`sites.kindsResult` lists each kind as `{kind, title, defaultPort, authMethods, fields, choices, capabilities,
userLabel?, passwordLabel?, note?}` (SITES.6; the list is `SiteKindCatalog` in Contracts, and a save is checked against
it):

| Kind | Fields | Capabilities |
| --- | --- | --- |
| `sftp` (port 22) | `host`, `port`, `user`, `password`, `key` | `newFolder`, `emptyFolders`, `hostKey` |
| `ftp` (port 21) | `host`, `port`, `tls` (`explicit`, `implicit`, `none`), `user`, `password` | `newFolder`, `emptyFolders` |
| `webdav` | `url`, `vendor` (`other`, `nextcloud`, `owncloud`), `user`, `password` | `newFolder`, `emptyFolders` |
| `s3` | `provider` (`AWS`, `Cloudflare`, `Wasabi`, `Minio`, `Other`), `endpoint`, `region`, `user` (access key ID), `password` (secret access key) | none |
| `drive`, `onedrive`, `dropbox` | `signIn` (optional `clientId`, `clientSecret`) | `newFolder`, `emptyFolders`, `signIn` |
| `b2` | `user` (application key ID), `password` (application key) | none |

`choices` maps a field to its `[{value, title}]`; the values are rclone's own. A client shows only the listed fields and
hides a command whose capability is missing (New folder on S3). `hostKey` is the only kind that asks about the server's
key before first use (`sites.probe` reads an SSH key, and `sites.trust` refuses other kinds). TLS certificates are checked
against Windows' trusted roots and are never switched off. An upload to a kind without `emptyFolders` leaves empty
folders out.

`SiteDto` and `SiteSaveRequest` carry `tls`, `url`, `vendor`, `provider`, `endpoint` and `region` for the kinds that use
them; the Host refuses a field another kind uses, a key for any kind but SFTP, a change of kind, and an address with a
user name, query or fragment in it. A WebDAV or S3 site's `host` and `port` are filled in from its address. `SiteDto`
also carries `capabilities` and `encrypted` (false for plain FTP and an http:// address).

Server certificates (SITES.6b). A test or browse that fails because the server's certificate is not signed by an
authority this PC trusts (Go's "unknown authority") carries `problem: certificateNotTrusted`; a wrong name or an
out-of-date certificate does not, since trusting it would not help. `sites.certificate {id}` reads the certificate with a
TLS handshake of the Host's own (explicit FTPS sends `AUTH TLS` first) and nothing else: no user name or password is sent.
The reply is `{ok, message?, certificate?, trustedBySite}`, with `certificate` as `{subject, issuer, notBefore, notAfter,
fingerprint (SHA-256, AB:CD:…), names, selfSigned, trustedBySystem, cannotTrust?}`. `cannotTrust` says in words why
trusting would not help (no subject alternative name, which Go needs; the name does not match; out of date).
`sites.trust {id, certificateFingerprint}` reads the certificate again and refuses when it is not the one with that
fingerprint, or when `cannotTrust` is set; `{id, forgetCertificates: true}` forgets the site's. A site keeps at most 4
(the newest first). `SiteDto.trustedCertificates` lists them as `{fingerprint, subject, notAfter}`; a change of address,
port or FTP encryption forgets them. An https site's (WebDAV, S3) trusted certificates, with the system's root
certificates (Root and, on Windows, third-party roots), go in a file of that site's own in the `ca` folder of the Host's
rclone folder, given to rclone for that site's remote only (`override.ca_cert`, SITES.10): such a certificate never
vouches for another server. The file's name carries a hash of the certificates, so a change applies at the next call.
FTPS sites can't use that (rclone 1.76's FTP backend keeps the first TLS settings it saw for a server), so their
certificates, with the system's roots, go in `trusted-certificates.pem` in the rclone folder and rclone starts with
`--ca-cert` on it; that file is read only at start, so after a change the running rclone is stopped at once if idle, or
when its last transfer ends, and a trust reply then carries a `message` saying the certificate is used after the running
transfers. A site with none trusted adds nothing and rclone checks as it always did. rclone's own check is never
switched off. A root Windows would fetch only when first needed is not in the file, so while a certificate is trusted a
service whose root this PC has never fetched can fail as untrusted.

Browser sign-in (SITES.6c). Drive, OneDrive and Dropbox sites have `authMethod: "signIn"` and no password or key; a save
with one is refused, and so is a `clientId` on any other kind. `clientId` and `clientSecret` are the user's own app
registration (optional; rclone's shared one otherwise); a new `clientId` drops the stored secret and the sign-in.
`SiteDto` carries `signedIn`, `clientId`, `hasClientSecret` and `signingIn`. `sites.signIn {id}` starts
`rclone authorize <kind> [clientId clientSecret] --auth-no-open-browser` on the Host and answers `sites.signInResult
{ok, message?, url?, sessionId?, authorizeCommand?, site?}` once rclone prints its address (`http://127.0.0.1:53682/auth?state=…`):
the client opens `url` in a browser on the Host's PC. rclone listens on that one port, so one sign-in runs at a time
(another site's is refused) and gives up after 10 minutes. The site shows `signingIn` until rclone ends; a token it
printed is sealed into the site, and `sites.changed` follows. `sites.signInCancel {id, sessionId}` stops just that session;
omitting `sessionId` cancels by remote ID alone. Explicit sign-in changes `SiteDto.authorizationRevision`; automatic renewal
keeps it. Transfer starts accept `expectedAuthorizationRevision` and, for a copy, `expectedTargetAuthorizationRevision`
(empty means no revision). Stored batches check account revisions again when resolving the remote for each item.
`sites.signIn {id,
token}` is the paste flow, for a browser on another computer: `token` is what `rclone authorize` printed (the part
between `--->` and `<---End paste`, or the whole output), a JSON object with an `access_token`. The stored settings are
the token, plus `scope: drive` for Drive and the `drive_id` and `drive_type` OneDrive's Graph `/me/drive` names, read
with the new token at sign-in. Explicit sign-in clears scheduled sync. Sync plan/run/schedule also accept
`expectedAuthorizationRevision`. rclone gets a named in-memory remote (`site-<id>-<authorizationRevision>`
for revised accounts, `config/create`); when
it renews the token the Host notices at the next use and seals the new one, unless the site was signed in again
meanwhile. A site with no token, or one the provider refuses (`invalid_grant`), carries `problem: signInNeeded`. No
token, client secret or B2 key is logged or returned.

`sites.status` carries `SitesStatusDto`:

- `enabled`; `ownRclonePath` (null for the one Inbound finds itself);
- `rclone`: `off`, `starting`, `running`, `stopping`, `waiting`, `failed` or `missing`. `missing` means no rclone was
  found (not downloaded yet, or the chosen path is wrong). An rclone that was found but can't be used (too old for SFTP,
  not rclone, no answer to `rclone version`) is `failed`. Both carry `error` with the reason, and so does a `failed`
  after repeated crashes;
- `rcloneVersion` (once read; null before the first start or when missing) and `error` (plain words, or null);
- `rcloneSource`: where the rclone in use comes from, `own`, `environment` (`INBOUND_RCLONE`), `downloaded` or
  `shipped` (next to the program, as in the Docker image); null when none is found;
- `rcloneInstalled`: the version Inbound downloaded and uses (it may not have started yet), or null;
- `autoUpdateRclone` (true by default) and `rcloneInstalling` (true while a download or its checks run);
- `rcloneUpdate`: a newer rclone the last check found, `{version, state, waitUntil?, note}`, with `state` `ready`
  (installs by itself when automatic updates are on), `waiting` (out less than a week; `waitUntil` says when) or
  `needsAsk` (a new major version, installed only through `sites.rclone.install` with that version); null otherwise;
- `rcloneLastCheck` and `rcloneUpdateError` (the last check's time and what went wrong, or null).

rclone downloads (remote-sites.md, "Getting rclone" and "rclone updates"): `sites.rclone.install` with no `version`
installs the newest release that is a week old and of the tested major version; with none, it keeps a newer one already
installed (never a downgrade) or else installs the tested one (1.76.0);
with a `version` it installs that one (a `waiting` or `needsAsk` one too, since the user asked). Every install
checks that rclone's `SHA256SUMS` is identical on `downloads.rclone.org` and GitHub, its signature (rclone's release key,
built in), the zip's line in it, the binary's own version, and that it starts and answers. The reply comes when that
is done, with `error` when it was refused. It is refused for "Use my own rclone", which Inbound never downloads or
updates, and where Inbound can't download rclone. A new version is used from rclone's next start. If it fails to start
twice before it has worked once, the version before comes back and the new one is never offered again.
`sites.rclone.check` asks rclone's server now and only reports; with Sites on the Host also asks about once a day and,
with `autoUpdateRclone`, installs a `ready` update while rclone is idle. That replaces an rclone Inbound downloaded or
one shipped with the build (the Docker image); the first download on a desktop is always the user's. A `waiting`
update counts as `ready` once its `waitUntil` has passed. Neither runs with Sites off.

`sites.save` takes `SiteSaveRequest`: `id` (left out for a new site), `name`, `kind` (`sftp`), `host`, `port`
(22 when left out), `user`, `authMethod` (`password` or `key`), `password?`, `privateKey?`, `keyPassphrase?`,
`remoteFolder` and `localFolder?`. The host is trimmed. A key login needs a private key stored. The reply is
`sites.result`; on success its `site` is set. A refusal (an unknown site, a bad id, no secret protection on this
system, a site rule broken) comes back as `sites.result` with `ok: false` and `message`, and nothing is saved.
`privateKey` is PEM text (OpenSSH, PKCS#1, PKCS#8) or, from SITES.14, a PuTTY key file's text (`.ppk` format 2 or 3;
RSA, Ed25519, ECDSA). The Host turns a `.ppk` into OpenSSH text with no passphrase of its own, after checking the
file's MAC, and stores that sealed; `keyPassphrase` then only opens the `.ppk` and is not kept (`hasKeyPassphrase`
false). A format 3 key with a passphrase (Argon2) is refused with "Convert it with PuTTYgen › Conversions › Export
OpenSSH key"; so is DSA. A wrong passphrase is refused with "The key passphrase is wrong." `sites.testDraft` converts
the same way. A Host from before SITES.14 refuses any `.ppk` with its own words.

Secrets: they go in on save and never come back out. A `SiteDto` (in `sites.listResult`, `sites.result` and
`sites.changed`) has only `hasPassword`, `hasPrivateKey` and `hasKeyPassphrase`. In `SiteSaveRequest`, a secret field
that is null keeps the stored value, and an empty string removes it. A changed host or port forgets the accepted host
keys, so the new server is asked about again.

`SiteDto` also has `id`, `name`, `kind`, `host`, `port`, `user`, `authMethod`, `hostKeys` (each
`{type, fingerprint, entry}`), `remoteFolder`, `localFolder?` and `stars` (starred folders, absolute paths, in the order they were starred).

Host keys: `sites.probe` reads the server's host keys with the SSH key exchange only. It does not log in. The reply is
`sites.probeResult` `{ok, message?, keys}`, with every key the server offers and ed25519 first. Each key is
`{type, fingerprint, entry}`. The window shows them and asks the user to accept.

`sites.trust` takes `{id, entries}`, with `entries` the `entry` values the user accepted. It replaces the stored list.
It takes 1 to 16 entries (duplicates are dropped). Each entry is `type base64`, and the type must match the key blob's
own type, or the reply is `sites.result` `ok: false`. The fingerprints are `SHA256:...`.

`sites.test` connects through rclone and lists the start folder. The reply is `sites.result`. It fails in three ways
the window handles on their own screens, with `problem` set:

- `hostKeyNotAccepted`: no key is accepted yet. The window probes and asks first.
- `hostKeyChanged`: the server's key is not the accepted one, or the server no longer offers that kind of key. The
  reply carries `offeredFingerprint` (what the server offers now) and `acceptedFingerprints` (what was accepted). The
  window stops with a warning and does not continue unless the server's owner confirms the new key.
- `off`: Sites is off (see above).

On success, `message` says how many items the folder holds. A missing rclone or a failed connection carries `ok: false`
with `message` and no `problem`.

Browsing (SITES.3, read-only): `sites.browse` lists one folder. `path` is absolute on the server with `/` separators
(`/srv/pub`); left out or empty, it is the site's `remoteFolder` (or `/`). Empty segments and a trailing slash are
dropped; a `.` or `..` segment, a control character or more than 4096 characters is refused with `ok: false` and no
`problem`. A backslash is part of a name. The reply `SiteBrowseResultDto` is `{ok, message?, problem?,
offeredFingerprint?, acceptedFingerprints, path, items, total, offset}`: `path` normalised, `items` each `{name,
isFolder, size, modified?}` (`size` is -1 for folders and when the server does not say; `modified` is left out when the
server gives none), sorted folders first, then by name ignoring case. `limit` is 1 to 2000 (500 when left out or below
1). `offset` 0 or `refresh: true` reads the folder again, and the reply's `listing` names that listing. A later page
(`offset` above 0) sends that `listing` back and is served from it; when the Host no longer has it (unread for a
minute, another folder of the site listed since, the site saved, trusted or removed, or Sites turned off) the reply
is `ok: false` with `problem: "listingChanged"` and no items, and the client starts again at offset 0. Pages are
never sliced from a newer listing. The Host keeps one listing per site; a folder of more than 100,000 items is refused
with a message. Failures are as for `sites.test`, including `hostKeyNotAccepted` and `hostKeyChanged` with their
fingerprints. On a refusal `path` is the path as sent. A site's `remoteFolder` with a `.` or `..` segment is refused
on save. A listing can take long: send `sites.browse` on a connection of its own (as the window does), since the Host
runs one command per connection at a time and closing the connection is how a listing is cancelled.

`sites.star` takes `{id, path, starred}` (`starred` true when left out): the path is normalised as above and must not be
empty or `/`, or hold format or line-separator characters (such as a right-to-left override). Starring a starred folder keeps its place; unstarring removes it. A site has at most 100 stars. Editing a site
keeps its stars unless the host or port changes, which forgets them with the host keys.

Remote changes (SITES.5): `path` is the folder on the server, normalised as for `sites.browse`; `name`, `newName` and
each item's `name` are one name, never a path (`SiteNameRules`: not empty, no `/`, not `.` or `..`, no control
characters, not spaces only, at most 255 characters). `sites.mkdir` makes `name` in `path` and is refused when something of that
name is already there. `sites.rename` renames `name` to `newName` in the same folder (a file with rclone's
`operations/movefile`, a folder with one `sync/move` of the tree); it is refused when `name` is gone or `newName` is
already there (for a change of case only, another item of exactly the new name; such a rename goes through a name of its own, `.inbound-rename-…`, so a server that ignores case takes it too). `sites.count` takes `items` `[{name, isFolder}]` (1 to 1,000,
no name twice) and replies `SiteCountResultDto` `{ok, message?, problem?, files, folders, bytes, sizeUnknown,
missing}`: the files inside the chosen folders count too, `sizeUnknown` is true when some size was not given, and
`missing` counts names no longer there. `sites.delete` takes the same and deletes each item (a folder with all inside
it); the reply `SiteChangeResultDto` `{ok, message?, problem?, items}` has one `{name, ok, message?}` per item, so one
item that can't go does not stop the others, and a name already gone counts as deleted with a message. `sites.rename`
and `sites.delete` are refused as a whole, with nothing done, when a transfer that runs, is paused or can still go on
uses the item: the batch's server folder, a file it has still to move, or a folder holding either. Failures are as for
`sites.test`, including `hostKeyNotAccepted` and `hostKeyChanged`. Every change forgets the site's kept listing, so
the next `sites.browse` reads the server again.

"On this PC" (SITES.5): for a site with a `localFolder`, each `sites.browse` item carries `here`, how the item compares
with the same place under that folder. The site's `remoteFolder` matches `localFolder`; items outside it, and names
this PC can't hold, have no `here`. Values: `same` (same size, and not older here than on the server, with 2 seconds
of slack), `olderHere` (the copy here is older), `someOfIt` (smaller here, as a stopped download leaves it),
`different` (bigger here, or a folder on one side and a file on the other), `notHere`, and, for a folder, `folderHere`
(its contents are not compared). A server that gives no size is compared by time only. Name, size and time only,
never contents.

`sites.probe`, `sites.test`, `sites.browse`, `sites.rclone.install` and `sites.rclone.check` end when their client disconnects (an
install cut off that way leaves nothing behind).

`sites.changed` (the sessions `sites.*` is answered for) carries `SitesChangedDto` `{status, sites}`.
The Host sends it after the switch changes, the rclone path changes, rclone's state changes, a saved site is saved,
removed, trusted or starred, or an rclone download, check or rollback changes the status. `sites` is empty while Sites is off.

Transfers (SITES.4; the WinUI window's Transfers bar, `dm sites`): a batch is one user action that downloads files from a
site into a folder on this PC, or uploads the other way. The payloads are `SiteTransferDtos.cs`; the Host side is
`SiteTransfers` (`src/DownloadManager.Runtime/Sites/`).

| Request | Payload | Reply |
| --- | --- | --- |
| `sites.transfer.start` | `{siteId, direction, remoteFolder, localFolder?, names, conflict?}` | `sites.transfer.result` |
| `sites.transfer.pause` | `{id}` | `sites.transfer.result` |
| `sites.transfer.resume` | `{id}` | `sites.transfer.result` |
| `sites.transfer.cancel` | `{id}` | `sites.transfer.result` |
| `sites.transfer.retry` | `{id}` | `sites.transfer.result` |
| `sites.transfer.clear` | `{id?}` | `sites.transfer.result` |
| `sites.transfer.list` | `{}` | `sites.transfer.listResult` `{transfers}` |
| `sites.transfer.get` | `{id}` | `sites.transfer.result` with `items` |

`sites.transfer.start`: `direction` is `download` or `upload`. `remoteFolder` is the folder on the server (normalised
as for `sites.browse`) and `localFolder` a full path on this PC; left out, it is the site's `localFolder`. A folder
inside Inbound's data folder is refused. `names` are `{name, isFolder}` entries in the source folder (the server folder
for a download, the PC folder for an upload), one name each, never a path; a folder brings every file inside it,
listed when the batch starts. An empty folder is made at the target as an item of its own (`isFolder: true` in
`sites.transfer.get`; it counts among `files`), and links and junctions on this PC are not followed. A
name the server no longer has, or one not in the PC folder, refuses the whole start. At most 20,000 files.
`conflict` decides what a file does when its target is already there: `skip` (the default), `replace`, or
`keepBoth`, which writes `name (2).ext` (the first free number). A server file whose name this PC can't hold (on
Windows `\ : * ? " < > |`, a trailing dot or space, a device name such as `CON`), or one that differs from another
in the batch only by upper and lower case on Windows, fails on its own with a message saying so; it is never renamed.
A file that would land inside Inbound's data folder fails the same way. The reply carries the new batch in `transfer`. It is written to
`sites/transfers/{id}.json` in the Host's data folder before anything moves. Failures are as for `sites.test`,
including `hostKeyNotAccepted` and `hostKeyChanged`. Like `sites.browse`, a start lists folders on the server and
ends when its client disconnects.

Running: files move one rclone job each, at most "transfers at once" (`maxTransfers` in `sites.status`, 1 to 10,
default 3, set with `sites.setEnabled`; it does not count against "downloads at once") across every batch, oldest
batch first. A download is written as rclone's `name.<token>.partial` next to its target and renamed in place, so no
bytes go through a temporary folder. A failed file does not stop its batch: it is tried again after 2, 4, 8 and 16
seconds (five tries in all), then fails with a plain `error`. A file that is gone from its source fails at once. A
changed host key, or a server that no longer offers the kind of key that was accepted, stops the whole batch with `state: "failed"`, `problem: "hostKeyChanged"` and the warning in `message`; a refused
sign-in stops it at once with the plain reason in `message` (each further file would be refused too, and a server may
lock the account). When the server can't be reached, or rclone stopped, the batch waits before its next file (2 s,
doubling up to a minute) and its files keep their tries; the fifth such failure in a row stops it with the reason in
`message`. A stopped batch is `failed` with its unmoved files still `waiting`; nothing more goes to that server until
`resume` or `retry`.

`pause` stops the files in flight; rclone removes their partial files. `resume` starts them again from zero: no
transfer resumes inside a file. `cancel` stops a batch for good; files already moved stay. `retry` tries every failed
file again from scratch, and goes on with a stopped batch; a paused batch stays paused (its failed files run
at `resume`), and a canceled one is refused. `clear` removes one finished batch (`done`, `failed` or `canceled`) from the list, or every
finished batch when `id` is empty; the files moved are never touched. Turning Sites off pauses every running batch
with `message: "Paused when Sites was turned off."`; removing a site cancels its batches. With Sites off,
`sites.transfer.list` and `.get` are still answered, and the other transfer requests get `sites.transfer.result`
`{ok: false, problem: "off"}`.

After a Host restart a running batch goes on by itself. Which file was moving is not saved, so before any of its files
runs again, each folder that holds one of its unfinished files is looked at once, and rclone's partial files for those
files (`name.` plus eight hex digits plus `.partial`, on this PC for a download, on the server for an upload) are
removed; nothing else moves meanwhile. The same is done after rclone itself stopped mid-batch. The files that were
moving start again from zero. A batch's own changes of state (paused, canceled, stopped, done) are saved at once; a
file's progress and its own state at most every two seconds, so a killed Host may move a file that had just finished
once more. With Keep both, a name chosen because the first was taken is
saved before the copy starts, so a restart writes to that name; but a file that had just arrived under its own name
and was not yet saved as done is copied again as `name (2)`.

A running batch keeps the PC awake, as a download does, when Options › "Prevent sleep while downloading" is on. Site
transfers share the overall speed limit with downloads (see T2, speed). A schedule with `siteTransfers: true` pauses the
running batches at its stop (with `message: "Paused by a schedule."`, whether or not its queue was running) and at its
start resumes the batches a schedule paused; batches paused by hand or by turning Sites off stay paused.

`SiteTransferDto`: `{id, siteId, siteName, direction, remoteFolder, localFolder, conflict, state, problem?, message?,
files, folders, filesDone, filesSkipped, filesFailed, filesRunning, bytes, bytesDone, speed, createdAt, finishedAt?}`. `state` is
`running` (moving, or waiting for a free place, a file's retry or the server), `paused`, `done`, `failed` (a file
failed, or the batch was stopped) or `canceled`. `problem` is `hostKeyChanged` or absent. `files` counts every item, `folders` the empty folders among them,
`filesRunning` those moving now. `bytes` counts files of unknown size (an item `size` of -1) as 0, and `bytesDone` includes the files in flight and the
skipped ones. `speed` is bytes a second, as rclone measures it over its last few seconds. `sites.transfer.get` adds `items`, each `{path, target?, size, state,
tries, error?, isFolder}` with `state` `waiting`, `running`, `done`, `skipped`, `failed` or `stopped` (SITES.11, below).
`filesStopped` counts the stopped ones; a Host from before SITES.11 leaves it out.

`sites.transfer.changed` (the same sessions as `sites.changed`) carries `{transfers}`, every batch. It is sent after
each change of state and about once a second while files move, never more than once every 400 ms. Nothing is sent, and
nothing runs, while no batch is running.

#### Remote files extras (SITES.13, 2026-11-17)

All additive: an older Host answers the new requests as unknown requests,
and the new fields are left out by an older Host and ignored by an older client. With Remote files off, `sites.preview`
gets `sites.previewResult`, `sites.sync.plan` gets `sites.sync.planResult`, `sites.sync.run` and
`sites.transfer.schedule` get `sites.transfer.result`, and `sites.remember`/`sites.sync.schedule` get `sites.result`,
each `{ok: false, problem: "off"}`.

| Request | Payload | Reply |
| --- | --- | --- |
| `sites.remember` | `{id, lastFolder?, sort?, sortDescending?}` | `sites.result` (`site` set), then `sites.changed` |
| `sites.preview` | `{id, path, maxBytes?}` | `sites.previewResult` `SitePreviewDto` |
| `sites.sync.plan` | `SiteSyncRequest` `{siteId, direction, remoteFolder, localFolder?}` | `sites.sync.planResult` `SiteSyncPlanDto` |
| `sites.sync.run` | `SiteSyncRequest` plus `waitForSchedule?` | `sites.transfer.result` |
| `sites.sync.schedule` | `{siteId, enabled, direction, remoteFolder, localFolder}` | `sites.result` (`site` set), then `sites.changed` |
| `sites.transfer.schedule` | `{id, wait}` | `sites.transfer.result` |

- **Remembered per remote** (`sites.remember`): `lastFolder` (absolute; `""` forgets it), `sort` (`name`, `size`,
  `modified` or `type`, `SiteSortKeys`) and `sortDescending`. A field left out is not changed. Stored in the remote's
  file and shown to every client in `SiteDto` as `lastFolder`, `sort`, `sortDescending`; a change sends `sites.changed`
  (nothing is written or sent when nothing changed). Pointing the remote at another server forgets `lastFolder`.
- **Speed limit per remote**: `SiteSaveRequest.downLimit` and `upLimit` (KB/s of 1024 bytes, 0 for none, at most
  10,000,000; null keeps the saved value, so an older client's edit keeps them), shown in `SiteDto` as `downLimit` and
  `upLimit`. A remote with a limit moves one file at a time, at that limit (rclone's per-file `BwLimitFile` on that
  copy); its other files wait their turn. A download uses `downLimit`, an upload `upLimit`, a copy between remotes the
  lower of the source's `downLimit` and the target's `upLimit`. The overall limit (Options, shared with downloads) still
  applies on top.
- **Preview** (`sites.preview`): at most `maxBytes` (default and cap 2 MiB, `SitePreviewLimits.MaxBytes`) from the start
  of the file. `SitePreviewDto` `{ok, message?, problem?, name, kind, mimeType?, data?, size, truncated}`: `kind` is
  `image` (by its signature: PNG, JPEG, GIF, WebP, BMP; `mimeType` `image/…`), `text` (a known text extension or no NUL
  byte in the first 8 KiB; `mimeType` `text/plain`; SVG counts as text and is never drawn) or `none` (no `data`). An
  image larger than the cap has `truncated: true`, no `data` and a `message`. `data` is base64 on the wire. A web client
  uses it through `POST /api/ipc`, so the same sign-in and origin checks hold; no new endpoint.
- **Copy between remotes**: `sites.transfer.start` with `direction: "between"`, `targetSiteId` (any saved or unsaved
  remote, the same one included) and `targetFolder` (absolute); `localFolder` is not used. Names are in `remoteFolder`
  of the source remote, as for a download. Refused: an unknown target, a folder copied into itself, the same folder of
  the same remote, a target whose server key is not accepted yet. rclone copies server to server (through this
  computer). Conflicts, retries, pause, resume and the partial-file sweep (on the target) work as for an upload.
  `SiteTransferDto` adds `targetSiteId`, `targetSiteName` and `targetFolder` (null for the other directions) and
  `localFolder` is `""`. Removing either remote cancels the batch. A scoped session (web, server) has no folder to check
  for it.
- **One-way sync** (`sites.sync.plan`, `sites.sync.run`): `download` copies the server folder to the folder here,
  `upload` the folder here to the server folder; `localFolder` left out is the remote's linked folder (the matching
  folder under it, for a folder below the remote's start folder). Every file of both sides is compared, all the way
  down (at most 20,000 a side): one missing at the target is `new`; one newer at the source (by more than two seconds),
  or of another size when not older, is `changed`; one newer at the target is left alone and counted in `newerThere`;
  the rest are counted in `same`. Nothing is ever deleted. `SiteSyncPlanDto` `{ok, message?, problem?, direction,
  remoteFolder, localFolder, files: [{path, size, reason}], count, bytes, same, newerThere}` lists at most 2,000 files
  (`count` is all of them). `sites.sync.run` works the plan out again and starts one ordinary batch of those files with
  conflict `replace`; with nothing to copy it answers `{ok: true, message: "Nothing to copy: the folders match."}` and
  no `transfer`. A scoped session must name `localFolder`, which is held to its folders.
- **Scheduled transfers**: `sites.transfer.start` and `sites.sync.run` with `waitForSchedule: true` make the batch
  paused with `message: "Waits for a schedule to start it."` (`waitsForSchedule: true` in `SiteTransferDto`).
  `sites.transfer.schedule {id, wait: true}` does the same to a running or paused batch; `wait: false` leaves it paused
  for the user. `sites.sync.schedule` keeps one sync per remote (`SiteDto.scheduledSync`, a `SiteSyncRequest`;
  `enabled: false` forgets it; `localFolder` is required). At the start of a schedule with `siteTransfers: true`, the
  batches it paused and those waiting for a schedule go on, and each remote's scheduled sync runs as `sites.sync.run`
  would, unless a batch of that same sync is still unfinished. At its stop, running batches pause as before.
- **Test on save**: `sites.testDraft` (SITES.11 R4) already tries a form without saving it; no new request.

#### Open an address once, folder comparison and single files (SITES.11)

All additive: an older Host answers these as unknown Sites requests. With Remote files off, `sites.here` gets
`sites.hereResult`, `sites.transfer.stopFile` and `.startFile` get `sites.transfer.result`, and `sites.openOnce`,
`sites.close` and `sites.keep` get `sites.result`, each `{ok: false, problem: "off"}`.

| Request | Payload | Reply |
| --- | --- | --- |
| `sites.openOnce` | `{address, password?}` or `{id, password}` | `sites.result` (`site` set, `unsaved: true`), then `sites.changed` |
| `sites.close` | `{id}` | `sites.result`, then `sites.changed` |
| `sites.keep` | `{id, name?}` | `sites.result` (`site` set, `unsaved: false`), then `sites.changed` |
| `sites.here` | `{id, path, names}` | `sites.hereResult` `{ok, message?, problem?, path, folders: [{name, here?}]}` |
| `sites.transfer.stopFile` | `{id, path}` | `sites.transfer.result` |
| `sites.transfer.startFile` | `{id, path}` | `sites.transfer.result` |

- **Open an address once** (`sites.openOnce`): `address` is `sftp://`, `ftp://` (plain), `ftps://` (explicit TLS;
  port 990 means implicit TLS), `http://` or `https://` (WebDAV), each with an optional `user@`, port and folder
  (`SiteAddress`). A password in the address, a `?` or `#` part, control characters and more than 2,048 characters are
  refused with the reason in `message`. The address becomes an unsaved remote: held in the Host's memory only, gone
  when the Host stops, shown in `SiteDto` with `unsaved: true` and named after the server. An open unsaved remote of the
  same kind, server, port, user and TLS is answered again instead of opening a second one (and gets `password` if one
  is sent). At most 8 addresses are open at once (`SiteStore.MaxUnsaved`); a ninth is refused with "At most 8
  addresses can be open at once; close one first." `{id, password}` sets the password of an open unsaved remote ("That
  address is no longer open." when it is gone). Saved remotes are never reached this way. An unsaved SFTP remote with
  no password is never tried with this PC's SSH keys: `sites.browse`, `sites.test`, `sites.here` and the other requests
  that would sign in answer `problem: "passwordNeeded"` ("Type the password for this server."), and so does a server
  that refuses the sign-in of an unsaved remote; the client asks for the password and sends `sites.openOnce {id,
  password}`. An SFTP address starts with no accepted host key, so `hostKeyNotAccepted` comes first, as for a new
  saved remote.
- **Close** (`sites.close`): forgets an unsaved remote as `sites.remove` would, its unfinished batches canceled with
  "Canceled because the address was closed." A saved remote is refused ("Only an address opened once can be closed.");
  so is one saved by `sites.keep` while the close waited ("That remote was saved meanwhile; …"), whose batches then
  stay as they are.
- **Keep** (`sites.keep`, "Remember"): writes an unsaved remote as a saved one, under `name` (at most 200 characters;
  left out, it keeps the server's name), with its batches, accepted keys and password. Refused for a saved remote
  ("Only an address opened once can be remembered.") and for an SFTP one with no password yet ("Type the password for
  this server before remembering it.").
- **Folders here** (`sites.here`): for the folder `names` in the server folder `path` (absolute; at most 100,
  `SiteHereRequest.MaxNames`, more is refused), each folder that is also under the remote's linked folder here is read
  all the way down on the server and its files compared by name, size and time with the files here. Each entry of
  `folders` has `here`, a `SiteHereStates` value (`same`, `olderHere`, `someOfIt`, `notHere`, `different`), or null when
  it was not compared: no such folder here, more than 20,000 files or 2,000 folders inside it, a folder the server would not list, or the
  one-minute budget for the whole request ran out. A null keeps the value `sites.browse` gave (`folderHere`). Read only
  and on demand: a client asks once for the folders it shows after a page arrives, never on a timer. Failures are as
  for `sites.browse` (`hostKeyNotAccepted`, `passwordNeeded`, a server out of reach), and a server that can't be
  reached or refuses the sign-in marks the remote's `reach` as trouble.
- **Stop one file** (`sites.transfer.stopFile`): `path` is the item's `path` in `sites.transfer.get`. A moving file is
  cut (rclone removes its partial file, as for a pause) and waited for; a waiting one is set aside. Either way the item
  becomes `stopped`, uses no try and is not started again by Resume or Retry; the batch goes on with the others, and
  one whose files were all stopped ends `done` with none copied. A `done`, `skipped` or `failed` file, or a file of a
  canceled batch, is left as it is (`ok: true`). An unknown batch or path gets `ok: false` with the reason.
- **Start one file** (`sites.transfer.startFile`): a `stopped` or `failed` item goes back in line with its tries reset.
  A `done` or `failed` batch runs again for it; a paused one stays paused and runs it at Resume. A canceled batch is
  refused ("A canceled transfer can't be started again; start it anew."). Any other item is left as it is (`ok: true`).

### The server's transports (D1b)

`DownloadManager.Server`, the headless Host for Linux and Docker, serves the same envelopes over HTTP:

- `GET /api/ws` is a WebSocket. Each text message carries exactly one envelope, as JSON, with no length prefix (the
  WebSocket frames it). Binary messages and messages over 8 MB close the connection. On connect the server sends
  `server.hello` and `jobs.snapshot`, then replies and events, exactly as on the pipe, and the one-command-at-a-time
  rule below holds per WebSocket. `GET /api/ws?hello=1` works like the hello pipe instead (PERF.7): the client speaks
  first, and its first message must be `client.hello` with `{ "snapshot": bool, "events": bool }` (both true when
  left out), within 5 seconds. The server then sends `server.hello`, `jobs.snapshot` only if `snapshot` is true, and
  broadcasts only if `events` is true. Another first message closes the socket (policy violation); a first message
  on another protocol version gets `server.hello` and `server.incompatible`, then the socket closes. Without the
  flag nothing changes, so the web UI needs no change.
- `POST /api/ipc` takes one envelope as the request body and answers with the one reply envelope. There is no hello,
  no snapshot and no events. A request with another version gets `server.incompatible` back. It is for short-lived
  clients that needn't hold a connection.
- `GET /health` answers `{"status":"ok","version":...}` and is the only path a health check needs.
- A request to `/api/` that carries an `Origin` header (every browser request does) must come from the server's own
  origin. Every request to `/api/`, with an `Origin` or without (a page's same-origin `GET` carries none), must name
  the server in its `Host` by an IP address, `localhost` or a name in `DOWNLOADMANAGER_HOSTS`. Anything else gets
  403. There are two exceptions. A paired extension's `POST /api/ipc`, `POST /api/pair` and `DELETE /api/pair/self`
  (below). And an app that isn't a browser, such as the desktop app managing a server by name
  (`http://homeserver:8080`), may use any name when its request carries no `Origin` and either a valid token on a
  token path (`GET /api/ws`, `POST /api/ipc`, `DELETE /api/pair/self`) or is `POST /api/pair`. A page that points
  its own name at the server (DNS rebinding) gains nothing from this: a browser always sends `Origin` on a POST, a
  DELETE and a WebSocket upgrade, its own page's too, and a page has no valid token. A request with an `Origin`, a
  token or not, meets both rules.
- Sign-in (D2) is on by default; see the next section.

The server's hello leaves out `tray` and adds `folders`. Its Host can't open a window, show a folder dialog, exit on
request, update itself or run programs a client names, so those commands answer as described above.

### The web bridge on Windows (D8)

With the web UI ticked, the desktop Host starts `DownloadManager.Server.exe --bridge` (next to the Host, or in its
`web` folder) with no window, and gives it its options as one JSON line on standard input (`WebBridgeStartDto`: the
Host's data folder, its hello pipe, the port, `localOnly`, the extra names, and a random 32-byte ticket key for this
run). Nothing is on the command line. The bridge writes `ready` to standard output once it listens; closing its
standard input stops it, so it never outlives the Host. All three streams are UTF-8 at both ends, whatever the
console's code page (the data folder's path holds the Windows user's name). Its exit code says why it ended:
0 stopped (its standard input closed), 1 crashed (also when its web front ended without being asked), 2 refused (bad
options, no password), 3 the port is in use, 4 Windows doesn't allow the port; the last line of standard error is
the reason, in plain words. The Host restarts a crashed bridge after 1, 2, 4... seconds (at most
60), and gives up with a tray notice after 5 crashes that each ran less than 2 minutes; a refused or busy port is
not retried.

It serves the same web UI, `/api/ws`, `/api/ipc`, `/api/upload/torrent`, `/api/upload/container` and sign-in as the
server, and differs so:

- No engine and no state of its own: each WebSocket and each `/api/ipc` call is one connection to the Host's hello
  pipe (this Windows user's only, both ends checked), with `client.hello` `role: "web"` whatever the browser sent
  (`?hello=1` keeps its `snapshot` and `events`). Envelopes pass through unchanged, one per WebSocket message and
  one per pipe frame. The Host ending the connection (the web UI turned off, the password changed, an exit) closes
  the socket with 1001. At most 32 browser connections hold a pipe at once. A Host that can't be reached, or that
  sends something that isn't a frame, is 503 `"The app on this PC isn't answering. Try again in a moment."`; an
  `/api/ipc` call it doesn't answer within 5 minutes is 504 with the same `{ok: false, error}` form.
- Sign-in is always on, from `auth.json` and `sessions.json` in the Host's data folder. There is no
  `/api/auth/setup` and no setup code, and the bridge refuses to start without a stored password. Changing the
  password, pairing codes and paired apps work as on the server, behind sign-in. A paired extension keeps the
  extension's commands only; a paired desktop app (`remoteClient`) has a signed-in browser's rights.
- The session cookie is named by the port, `inbound_session_<port>`, since ports are no cookie boundary: a browser
  signed in to this PC's bridge and to another server on the same address keeps both. After a port change a
  browser signs in again.
- Names: besides IP addresses and `localhost`, the names set in Options (`alsoReachableAs`) and this PC's own DNS
  host name and NetBIOS name. A refused name says to add it under Web UI in the app's Options.
- `GET /api/auth/ticket?t=...` signs in a browser on this PC with the window's ticket ("Open in browser"): the
  ticket is a nonce, an expiry and an HMAC-SHA256 with the run's key; it works once, for 60 s, from a loopback
  address with no forwarding header (`X-Forwarded-For`, `Forwarded`, `X-Original-For`), else 403. A good one sets the
  session cookie and redirects to `/`; a wrong, used or expired one redirects to `/signin/`. Wrong tickets are not
  counted as wrong sign-ins: a ticket can't be guessed, and counting them would let any web page make this PC's
  browsers wait (an image pointing at the address needs no Origin, and it comes from loopback like the owner's own
  browser). The ticket travels in the query, so it can sit in the browser's history for its 60 s; it is single use,
  and the bridge logs no request URLs.
- Uploads go to `<data>/uploads` (the Host's data folder), which the Host reads through the same `upload:<id>`
  reference for `remote.classify`, `remote.add` and `remote.container.preview`.
- It listens with exclusive address use, on 127.0.0.1 and ::1 while the firewall rule is missing, and on every
  address once it is there. Its log is `<data>/logs/web-bridge-<date>.log`.
- `GET /api/auth/status` says `hostKind: "windows"`.

### Sign-in and paired apps (D2, D9)

With sign-in on (the default), every path except `/health`, `/favicon.svg`, `/theme.js`, `/signin/...` and the calls
below needs a session cookie or, on the token paths only, a paired app's token (see "A paired token" below). Without one, `/api/...` answers
401 with `{"ok":false,"error":...,"signIn":"/signin/"}`, a page `GET` is sent to `/signin/` (302), and the WebSocket
upgrade is refused with 401. A failure always answers `{"ok":false,"error":"...","retryAfterSeconds":n?}`; a wait after
wrong tries is 429 with `Retry-After`.

| Call | Session? | Body / answer |
| --- | --- | --- |
| `GET /api/auth/status` | no | `signInRequired`, `signedIn`, `setupNeeded`, `setupCodeNeeded`, `passwordFromEnvironment`, `sessionEndsAt`, `hostKind` (`server` for this server; the Windows app's web bridge says `windows`), and `version` only for a signed-in browser. `hostKind` is shown to anyone because the sign-in page and a desktop app that hasn't paired yet need it; it tells a stranger whether this is a server or a Windows PC, not which version runs there. |
| `POST /api/auth/setup` | no | `{password, setupCode?}`: the first password (8 to 1,024 characters). A browser that isn't on the server's own machine (or comes through a proxy) also gives the setup code the server wrote to its log. Signs this browser in. 409 once a password exists. |
| `POST /api/auth/signin` | no | `{password}`; sets the cookie. |
| `POST /api/auth/signout` | no | ends this browser's session and closes its WebSockets. |
| `POST /api/auth/password` | yes | `{current, password, keepPairedBrowsers?}`; every other session ends, every paired desktop app (`remoteClient`, made with the old password) is unpaired, and so is every browser extension unless `keepPairedBrowsers` is true; their WebSockets and running `/api/ipc` requests end. Answers `{ok, unpaired}`. 409 when the password comes from the environment. |
| `POST` / `DELETE /api/auth/pairing/code` | yes | makes (or cancels) the one pairing code: `{code, expiresAt}`, 8 characters from `A-Z` and `2-9` without look-alikes, ten minutes, once. |
| `GET /api/auth/tokens`, `DELETE /api/auth/tokens/{id}` | yes | the paired apps (`id`, `name`, `createdAt`, `lastUsedAt`, `role`: `extension` or `remoteClient`), and revoking one, which also closes its WebSockets and ends its running `/api/ipc` requests (401). An open WebSocket counts as use on the sessions' 10-minute beat, so a desktop app that stays connected keeps a current `lastUsedAt` and isn't the first pushed out when a 51st app pairs. |
| `POST /api/pair` | no | `{code, name}` from the extension; answers `{ok, token, id, name, role, serverName}` once, `role` always `extension`. `name` is the browser's name as sent; `serverName` is the server's own name for the extension to show (EXT.R9): `DOWNLOADMANAGER_NAME`, else the machine's name, left out when there is none or the machine's name is a Docker container id (12 or 64 hex digits). Only the pairing answer gives it, so a renamed server shows its new name after pairing again (the user's own name in the extension's Settings covers the rest). A code never makes another role, whatever `role` the body names. 1,000 wrong codes (from all addresses together) end the code. A desktop app sends `{password, name, role: "remoteClient"}` instead, with no `Origin` header, and gets a `remoteClient` token; with an `Origin` (a page or an extension) it is 403. The password is checked as on `POST /api/auth/signin`, with the same waits: a wrong one counts as a wrong sign-in from that address (401), and while the address waits it is 429. 400 with sign-in off (there is no password then) and for a role the server doesn't know; 409 before a password is set. |
| `DELETE /api/pair/self` | token | the app's own Unpair, with `Authorization: Bearer ibt_...` and no body: removes the record of that token, and only that one (an id in the query or body is ignored), closes its WebSockets, and answers 204 with no body. 401 without a token, with an unknown or removed one, or with only a session cookie; 500 when `auth.json` can't be written (nothing removed then). |
| `POST /api/upload/torrent` | yes, or a `remoteClient` token | the raw `.torrent` (16 MB at most); answers `{ok, upload}`, a reference (`upload:` and 32 hex digits, not the file's path) that the server's own `remote.classify` and `remote.add` accept as their text or input. |
| `POST /api/upload/container` | yes, or a `remoteClient` token | the raw `.rsdf`, `.ccf` or `.dlc` file (16 MB at most), its file name in the `X-File-Name` header, percent-encoded (`encodeURIComponent`), so it stays out of the address and the access logs; its kind is the name's extension (400 for any other). Answers `{ok, upload}` as above, which `remote.container.preview` accepts as its `path`, with the file's `fileName` to name its packages. Too large is 413, with or without `Content-Length`; an empty body is 400. Torrents and containers are kept 1 day, at most 200 of each kind; a reference whose file has gone gets "The uploaded file is no longer there. Upload it again." |

- **Password:** PBKDF2-SHA256, 600,000 iterations, 16-byte salt, kept in `<data>/auth.json` (mode 600 off Windows) with
  the token hashes. `DOWNLOADMANAGER_PASSWORD` or `DOWNLOADMANAGER_PASSWORD_FILE` sets it instead (hashed at start;
  the web UI can't change it then).
- **Session:** a 256-bit random id in the `inbound_session` cookie (`HttpOnly`, `SameSite=Strict`, `Path=/`,
  `Secure` over HTTPS); the server keeps only its SHA-256. Sessions survive a restart: `<data>/sessions.json` (mode
  600 off Windows, written to a temporary file, flushed and moved over the old one) holds each session's hash, start
  and last use, never the id. A sign-in, sign-out or password change is written at once; an expired session is
  refused at once and leaves the file at its next write or the next start. Last-use times are written at most every
  10 minutes per session and on a clean stop, so a busy browser doesn't keep writing the disk; an open WebSocket
  counts as use on the same 10-minute beat even when the page sends nothing, so after a kill a session may end up to
  10 minutes early. A password change saves the new password and signs the other browsers out as one step for the
  file, and a sign-in whose check began under the old password is refused. The file notes a stamp of the password (a
  SHA-256 of its salt and hash): if the password changed while the server was down, every saved session is dropped.
  A damaged file is deleted. A write that fails deletes the file, or empties it when it can't be deleted, so the
  next start restores nobody; only a data folder that refuses all three keeps the old file, and the log then says to
  delete it by hand. Off Windows the folder is flushed after each replace, so a power loss can't bring back the file
  from before a sign-out (best effort, not run on Linux in this project's tests). With sign-in off
  (`DOWNLOADMANAGER_AUTH=off`) sessions aren't kept and the file is removed at start, so turning sign-in on again
  restores nobody. A session ends after 24
  hours without use (an open WebSocket counts as use) and 7 days after sign-in at most, across restarts, and its
  WebSockets close then. `X-Forwarded-Proto` and `X-Forwarded-For` are believed only from the proxies `DOWNLOADMANAGER_TRUST_PROXY`
  lists (addresses or networks; `1` is refused at start).
- **Wrong tries** make that client address wait 1, 2, 4 ... seconds, up to 5 minutes, before the next try counts. A
  try counts as wrong from the moment it starts until it turns out right, so parallel tries can't pass the wait
  together. An IPv6 client counts by its /64 network. The setup, sign-in and pairing bodies are read up to 16 KB,
  chunked or not.
- **Setup code:** asked of every browser except one on the server's own machine connecting directly: a connection
  from a listed proxy, or with `X-Forwarded-For` / `Forwarded`, always needs it.
- **Origin:** every state change and the WebSocket upgrade must carry the server's own origin (above).
- **A paired token** (`Authorization: Bearer ibt_...`) has a role, kept with its hash in `auth.json`. A record
  without one is the extension's, so files from before roles read as they did, and a role this version doesn't know
  opens nothing.
  - `extension` (from a code) is for `POST /api/ipc` (and for unpairing itself), and only for what the extension
    role allows (`NativeBridgePolicy`, `BridgeRole.ServerExtension`): the extension's own commands plus
    `folders.browse`. Anything else answers 403 with `host.actionResult`. Replies pass the same filter, so a snapshot
    comes without settings. `GET /api/ws` and the two uploads with it are refused (403).
  - `remoteClient` (from the password, for a desktop app managing the server) has a signed-in browser's rights on
    `GET /api/ws` (with or without `?hello=1`), `POST /api/ipc` and the two uploads (`POST /api/upload/torrent` and
    `/api/upload/container`, so the window sends its `.torrent` and container files), and can unpair itself. It is not a session: the
    other calls in the table still want the cookie. Its WebSockets close, and its running `POST /api/ipc` requests
    end with 401, when it is revoked, unpaired, or removed by a password change (always, whatever
    `keepPairedBrowsers` says).
  - On `GET /api/ws` and the two uploads only `Authorization: Bearer ibt_...` is read as a token, so a browser behind
    a proxy that sends its own header (`Basic` for the proxy's password, or a `Bearer` token of the proxy's own) keeps using its cookie
    there.
  - Turning sign-in off and on again keeps the paired tokens, though the sessions are dropped: a desktop app's token
    was made with the password that is still in force, so its holder could pair again anyway. A password change, on
    the page or in the environment, removes them.

  Only the token's SHA-256 is stored. Requests from our Chrome extension ids
  (`chrome-extension://`, the store and the unpacked id) and from any `moz-extension://` origin (Firefox gives each
  install a random id) pass the origin check for `POST /api/ipc` and `DELETE /api/pair/self` with a bearer token,
  which the sign-in gate then checks, and for `POST /api/pair`, where the one-time code is the credential. They get
  CORS headers for those three calls, without credentials; preflights answer 204 (`Access-Control-Allow-Methods`
  is `DELETE` for `/api/pair/self`, `POST` for the other two).
- `DOWNLOADMANAGER_AUTH=off` turns sign-in off. Then the D1b rule holds again: the server refuses to listen beyond
  loopback unless `DOWNLOADMANAGER_ALLOW_UNAUTHENTICATED=1` is set too.

### Folder browsing: `folders.*`

Only a session whose hello lists `folders` gets these answered; the desktop Host's own sessions don't (they have a
folder dialog) and get `error` "Folder browsing is not available here." A web session there does. Both requests reply with `folders.browseResult`
(`FolderBrowseResult` in `FolderBrowseDtos.cs`).

- `folders.browse` `{ path, files? }`: the folders inside `path`, sorted by name, hidden folders (the
  Hidden or System attribute on Windows, a leading dot on Linux) and unreadable ones left out, at most 2,000 (then
  `truncated: true`, and the 2,000 are the first by name, not the first the disk returned). A hidden folder is left
  out of the list, not out of reach: its path typed in opens it. An empty or missing `path` lists the allowed roots. The
  reply carries `path` (with links resolved), `parent` (null at a root), `roots`, `folders` (`name`, `path`),
  `files`, `freeBytes` and `totalBytes` of the mount that holds the folder. Files are listed only with
  `files: "archives"`, for an extraction's chooser: the files whose names extraction can start from, by name only
  (`ArchiveNames.IsChooserName`): any `.rar`, a `.7z`, `.zip` or `.tar`, a compressed tar (`.tar.gz`, `.tgz`,
  `.tar.bz2`, `.tbz2`, `.tbz`, `.tar.xz`, `.txz`, `.tar.zst`, `.tzst`) and the first piece of a split 7z, zip, RAR or
  tar set (`name.7z.001`); not a lone `.gz` or `.xz`, any other `.001`, or a set's later pieces. Each has `name`,
  `path` and `size` (a link's target's size), under the same rules as the folders (hidden ones left out, a link only
  when it leads inside the roots, at most 2,000). `files: "all"` (SITES.14, for the web's "Files on the server" pane)
  lists every file under the same rules, each also with `modified` (last write, UTC; null when unreadable). Any other
  `files` value is refused (a Host from before SITES.14 refuses `all` as well, so a client falls back to folders only).
- `folders.create` `{ parent, name }`: makes the folder `name` inside `parent` and answers with the listing of the
  new folder. A name with a slash, a leading or trailing space or a trailing dot, `.`, `..`, a colon, a control
  character, more than 255 bytes, a character or device name Windows can't keep (`<>"|?*`, `CON`) or the app's own
  working-folder names is refused, as is a name already taken. These are the rules an extracted file's name meets,
  so a folder made here can also be shared to Windows.
- The roots are `DOWNLOADMANAGER_ROOTS` (`/downloads` by default; several separated by `:` or `;`). Every path is
  resolved component by component, following links, before it is checked, so a link inside a root that points out
  of it is refused, and so is `..` used to climb out. A link inside a root that stays inside is listed and works.
  A refusal is `ok: false` with an `error`, never a listing.
- The same roots hold on such a server for every path a client gives: `job.add` (`destinationDirectory`, or the
  folder settings it falls back on) answers `invalid_destination`; `job.update` Move/Rename, `settings.update` with a
  changed folder outside them, `remote.container.preview`/`sendToJd`, a `.torrent` path in `remote.add`/`classify`,
  `archive.extract` and `archive.setPassword` with a `filePath`, and `archive.settings.set` with a `folder` answer
  `ok: false` with an error. The desktop Host has no roots for its own sessions; a web session there has the app's
  folders (above).

### Saving settings: `settings.update`, `revision` and `settings.changed`

Every client saves the whole settings object, so a copy taken a while ago could undo what happened since. The Host
keeps three things out of a client's hands, and tells every client when the settings change:

- **Run state and quota use are the Host's.** For a queue that exists, `settings.update` ignores `isRunning`,
  `quotaWindowStart` and `quotaBytesUsed`. A queue is started and stopped with `queue.action` `start`/`stop`; a new
  queue (one the Host doesn't have) starts as `isRunning` says, with no quota used. To start a queue's quota window
  afresh (now, nothing used), send that queue with `resetQuota: true` (request only; snapshots leave it false). The
  CLI's `queue quota` does this. Quota use is saved every 5 seconds while a quota queue downloads, and at exit.
- **`revision`.** Every copy of the settings (`settings.get`, the snapshot, every `settings.result`,
  `settings.changed`) carries the Host's `revision`, a number that grows when a queue or schedule is added or removed.
  Send it back unchanged in `settings.update`. A queue or schedule missing from the request is then removed only if
  the copy had it: one added after that revision is kept; one removed after it is not brought back by a copy that
  still lists it; and a queue number the Host gave a newer queue since keeps the Host's queue. A request with no
  `revision` (0: an older client, a settings file made by hand) removes whatever it lacks, as before. The number is
  in memory only and starts from the clock at each Host start, so a copy from before a restart counts as having seen
  every queue and schedule there was then. Edits to a queue or schedule the copy has still apply as sent: read the
  latest settings (or follow `settings.changed`) before saving. Chosen over an explicit "remove these ids" list
  because clients that remove a schedule by leaving it out keep working; categories already use the explicit form
  (`deleteCategoryIds`). A restore from a backup is a replace, not an edit: send it with `revision` 0. The CLI's
  `settings export` writes 0 and `settings import` sends 0 whatever the file says.
- **`settings.changed`** (Host push, payload: the whole `SettingsDto`) goes to every session that takes events after
  any change of the settings: a save from any client, a queue started or stopped, a quota reached, a schedule run,
  a folder remembered by an add. A web session gets them as it is shown them. A burst shares one message (about
  100 ms). It is additive: a client that doesn't know it ignores it, and the native host doesn't pass it to the
  browser extension. A client should replace its copy with it, so its next save starts from the current settings.

### The latest version (UI.R37)

- The status in `jobs.snapshot` (and `host.status`) carries `latestVersion`: the newest version this Host's last
  successful update check found on its own channel, while it runs. It is absent (null) before a check, when every
  check failed, on a Host with no updater (a portable build, the Docker server) and from an older Host. A client
  shows the version alone then, never "latest".
- **`update.latest`** (Host push, payload `{ "latestVersion": "0.7.1" }`) goes to every session that takes events, a
  web one too, when a check finds a different newest version. No new check is made for it: it comes from the Host's
  usual update checks (automatic or Check for updates). It is additive: a client that doesn't know it ignores it.
- The desktop window holds another server to that server's own `latestVersion`; when it has none, to this PC's,
  because every Inbound build (Setup, the AppImage, the Docker image) is made from the same version tag.
- **Not metered only (Android, ANDROID.3).** `settings.downloadOnlyOnUnmeteredNetwork` (default false) holds downloads
  while the platform reports a metered network: nothing starts, and running ones go back to `queued` with their data
  (not paused by the user), so they go on by themselves on a network that isn't metered. Only a platform with
  `PlatformCapabilities.SupportsMeteredNetworkRule` (the phone) reports networks, so elsewhere the setting does nothing
  and a frontend doesn't show it; the hello's capabilities name the platforms that do, as **`meteredNetworkRule`** (appended
  last, only when `SupportsMeteredNetworkRule`). `status.waitingForMeteredNetwork` is true while the rule holds, and **`network.wait`**
  (Host push, payload `{ "waiting": true }`) is sent to every session that takes events when that changes. Both are
  additive; an older Host sends neither. "Use data" on the phone lifts the rule until the network is next reported not
  metered (only while the rule holds; changing the setting ends a lift). A running download whose server can't resume
  (or hasn't said) is not stopped: `job.runningOnMeteredWithoutResume` is true on it while the rule holds, so a frontend
  can warn that stopping it starts over (additive; false from an older Host).

### Browser extensions seen (UI.R41)

- The native host names its browser in `client.hello` (`browser`, above). The desktop Host (Windows and Linux) keeps the
  last day each browser's extension reached it in `extensions-seen.json` in its state folder, written at most once per
  browser per day.
- The status in `jobs.snapshot` (and `host.status`) carries `extensionsSeen`: browser name to the last time it was
  noted, `{}` when none has connected yet. It is absent (null) on the headless server, whose extensions pair over the
  network and are listed as paired apps (`GET /api/auth/tokens`, role `extension`) instead, and from an older Host. A
  client shows no per-browser status then.
- **`extensions.seen`** (Host push, payload `{ "seen": { "chrome": "2026-11-12T09:30:00+00:00" } }`, the whole list)
  goes to the sessions at this PC that take events when a browser's extension reaches the Host for the first time, or
  for the first time that day (UTC, from 0.7.3), so an open window can drop its "get the extension" hint at once and
  show the day in lists it has open. A web session never gets it. It is additive: a client that doesn't know it
  ignores it.
- From 0.7.3 (UI.B31) the list may also hold `chromium`: Chrome or Edge, which the Host found in its own native-host
  logs from before the native host named its browser (`Caller=chromium` with no `Browser=` line). The Host reads the
  logs of the last 30 days once per state folder (bounded in size) and then keeps `logsRead` in the file, which is never
  sent. A client shows `chromium` on the Chrome and Edge rows as "Used before" unless that browser has its own entry. It
  may also hold `unknown`: a client at this PC that said hello as a native host older than 0.7.2 did (no snapshot,
  events, no browser) and sent `host.ping` or `handoff.request`. No row shows it. Both count as an extension in use for
  the one-time hint. A client that knows only the three browser names ignores both.

### Downloads as every client sees them

- A download whose address is hidden (`addressHidden`, a direct provider link) or that is a provider's file carries
  `pageUrl` as its site alone (`https://host[:port]/`, no user name, path or query) and no `finalUrl`. The Host does
  this, so every client (the window, the web UI, the CLI) gets the same; the desktop window, which showed such a
  page in full when it wasn't on a provider's host, now shows its site too. `url` is sent as stored: a link with a key
  in it is stored masked, and every client shows a hidden one as its site by `addressHidden`. `statusNote` has any
  address taken out as well, as a safeguard: today it holds at most a host name.
- `speed.history` `{}` answers `speed.historyResult`: the total download speed of the last hour, one figure a second
  (`start`, `intervalSeconds`, `bytesPerSecond`, oldest first, the last the second under way), the desktop's speed
  graph's own. Every session gets it, web sessions and the server's clients too, so a graph opened later starts full.
  A Host from before it answers with an error.
- `changelog.get` `{}` answers `changelog.result` (UPD.N1): the Host's release notes, `{ versions: [{ version, date,
  sections: [{ title, items: [{ text, tags }] }] }] }`, newest first, from `changelog.json` built into Contracts. Every
  session gets it, web sessions too; it holds nothing of the machine's. The text is plain (never markup), and `tags` say
  where a line applies (`all`, `windows`, `webui`, `server`, `docker`, `linux`, `extension`, plus `torrents` and
  `torbox`, a provider's id: any other tag names a provider); `ChangelogFilter` has the rules. A Host from before 0.7.2 answers with an error.
- `update.checkResult` with `status: "updateAvailable"` may carry `notes`, `[{ text, tags }]`: the new version's lines
  from its manifest, which are not signed. The Host keeps at most 40 lines of at most 400 characters, with known tags
  only; clients show them as plain text. Absent when the manifest had none.
- `jobs.query` answers with the snapshot (`jobs.snapshot`). Its payload is optional: `{ "limit": n }` with n above
  zero lists only the n newest downloads (by `createdAt`, newest first; downloads created at the same moment keep the
  list's order). Without a payload, or with no positive `limit`, every download is listed in the list's own order.
  The extension asks for 20, so a long list cannot make an answer the browser refuses. A Host from before the limit
  ignores it and lists everything.

## One command at a time per connection

The Host handles a connection's commands strictly in order, and each waits for the one before it.
Events keep flowing, but the next command doesn't start until the current one has been answered.

**So a call that waits on the network holds up everything else sent on that connection.** A frontend
should send these on a separate connection of their own and keep its main one for quick commands:

- `remote.account.get` with `refresh`, and `remote.account.validate`
- `remote.classify` and `remote.add` (the provider's hoster list may have to be fetched)
- `remote.item.get`
- `remote.files`
- `remote.deleteRemote` and `remote.startQueued`
- `remote.container.preview` and `remote.container.add` (the hoster list again)
- `remote.container.sendToJd`, which waits for a person to answer another program's question, for up to five minutes
- `job.refreshUrl` with an address that differs from the job's (the hoster list again). With the job's own address it answers at once

If a client closes its connection during one of these, the call is cancelled. The rest of the
`remote.*` messages only touch local state, and answer without waiting on the network.

## Remote provider messages

A remote provider is an account service that fetches content on the user's behalf and offers it for
download. The Host owns the account key and all provider state.

Three rules hold for every reply and event below:

- **No secrets go out.** No field holds an API key, a direct link, a magnet, a hoster link or a link
  password. Clients get names, a display host, stages, the provider's own state word, progress and
  failures. Text that came from a provider or an input is scrubbed of addresses and keys first.
- **The key is write-only.** `hasKey` and `keyUnreadable` are all a client can ever learn about it.
- **Remote stages aren't local progress.** `progress` on a remote job is the provider's own. Bytes
  reaching this computer are ordinary jobs, with `remote://` references in `job.event` and
  `jobs.snapshot`. Pausing or removing those never touches the provider.

Every reply has `ok` and, when it is false, `error` in words for the user. `failureKind` where present is
one of `authentication`, `accountLimit`, `accountBusy`, `linkPasswordRequired`, `rateLimited`,
`notFound`, `rejected`, `serviceError`, `network`, `badResponse`, `notCached`, `alreadyExists`. A
request whose reply would pass the frame limit gets `ok: false` instead, and the connection stays up.

`provider` is a provider id such as `torbox`. It may be left out while only one provider is
registered. Kinds are `torrents`, `webdl` and `usenet`.

### Requests

| Type | Payload | Reply |
|---|---|---|
| `remote.account.get` | `provider?`, `refresh?` | `remote.account.result` |
| `remote.account.setKey` | `provider?`, `key` | `remote.account.result` |
| `remote.account.clearKey` | `provider?` | `remote.account.result` |
| `remote.account.validate` | `provider?` | `remote.account.result` |
| `remote.classify` | `text`, `withFiles?` | `remote.classifyResult` |
| `remote.add` | see below | `remote.addResult` |
| `remote.list` | none | `remote.listResult` |
| `remote.item.get` | `provider?`, `kind`, `itemId?`, `offset?`, `limit?`, `includeFiles?`, `fresh?` | `remote.item.result` |
| `remote.files` | `jobId` | `remote.filesResult` |
| `remote.select` | `jobId`, `all?`, `fileIds?` | `remote.actionResult` |
| `remote.retry` | `jobId`, `linkPassword?`, `approveUncached?` | `remote.actionResult` |
| `remote.checkNow` | `jobId?`, `provider?` | `remote.actionResult` |
| `remote.remove` | `jobId` | `remote.actionResult` |
| `remote.deleteRemote` | `jobId`, `confirmed` | `remote.actionResult` |
| `remote.startQueued` | `jobId` | `remote.actionResult` |
| `remote.archivePassword` | `jobId`, `password` | `remote.actionResult` |
| `remote.container.preview` | `path` | `remote.container.previewResult` |
| `remote.container.add` | `previewId`, `entryIds`, `destination?`, `queueId?`, `startMode?`, `approveUncached?`, `keepAsOnePackage?` | `remote.container.addResult` |
| `remote.container.sendToJd` | `path` | `remote.container.sendResult` |

**`remote.account.*`** replies carry `accounts`: `provider`, `providerName`, `capabilities`, `itemKinds`,
`hasKey`, `keyUnreadable`, `plan`, `premium`, `premiumUntil`, `cooldownUntil` and `checkedAt`. Without
`refresh`, `get` gives the last answer known since the key changed, with no network call. A key
the provider refuses stays saved and `validate` reports it. `keyUnreadable` means a key is saved and
can't be decrypted on this Windows account, so it has to be entered again.

**`remote.classify`** says what a pasted string or a local `.torrent` path is: `kind` is `folderLink`,
`magnet`, `torrentFile`, `hosterLink`, `providerDirectLink`, `ordinaryLink`, `undetermined` or
`unsupported`, with a `reason` for the last two. `undetermined` means an account could take the link
and there is no list of supported sites to tell whether it does, so it must not be treated as
ordinary: offer a retry, or an explicit choice to request it directly. Show `note` when there is one:
it can say a stale list couldn't be refreshed, or that a site couldn't be checked. An `ordinaryLink` with
`checkIncomplete` true is the second of those: a listed site couldn't be checked against it, so it may be
one the provider handles. A stale list leaves the flag false. Don't request such a link directly without
saying so. A `hosterLink` also
carries what the provider last said about that site, each null when it sets no limit:
`hosterDailyLinksLeft`, `hosterDailyBytesLeft` and `hosterLargestFile`. Clients that don't know a
value of `kind` should treat it as they would `unsupported`.

With `withFiles` true, a `magnet` or `torrentFile` also says which files it holds, so they can be chosen
before it is added. A `.torrent` file is read for its own list: `files` has each file's `relativePath`
(inside the torrent's own folder) and `size`, and `fileId` only numbers them, so choose these with
`filePaths`. A magnet is checked against the provider's cache, which is the only call this makes:
`cached` says whether it is, and a cached one's `files` are the provider's, chosen by `fileIds`. `cached`
is null when the check couldn't be made, and `files` is null when the files aren't known, or there are more
than 5,000 of them. The entries are those of `remote.files`.

`job.add` never classifies. It stays an explicit direct request, because a browser handoff is made of
those. A frontend with a hoster link has to route it through `remote.add`. `dm add`, `dm add-batch` and
`dm import` classify each address first: a hoster or folder link is refused with a note to add it in the window
or the web UI (the CLI has no provider commands), and in a batch or an import it counts as failed. An
`undetermined` one is refused too unless `--direct` is given. `checkIncomplete` only
prints the note, because it can go on for hours and a script shouldn't stop for it.

**`queue.action` `moveNext`** (Windows desktop `queueMoveNext` capability)
compares `queueId`, `expectedQueueGeneration` and the complete existing
`jobOrder` under the scheduler lock. `nextJobId` must still be a queued
member that has not started. Omitting `restoreIndex` moves it to the front
of that order. To undo, send the promoted order and the original zero-based
index (`-1` if previously implicit). The download must still be first.
Both operations return `settings.result`. Priority, queue policy and
deferred starts still apply; neither operation starts a stopped queue.

**`queue.action` `start`** starts what waits in that queue: queued downloads, "later" ones (`startMode: later`, which a
running queue holds until it is started), and ones its own stop, quota, a move or an exit paused. A download the user
paused (`job.pause`, or Stop All) keeps `pausedByUser: true` until it runs again and stays paused; so does a job saved paused
before `pausedByUser` existed, since which pause it was is not known. A failed one is
tried again only when the queue would have retried it itself: it ran from the queue (`queueProcessing`), it didn't
fail its check, and the queue's `retryLimit` is unset or not yet used up (that retry counts). A retry already waiting
(`queueRetryAt` set) was counted when it was set, so a start runs it at once without counting it again. A `stop`
gives back a retry the queue was waiting to make. A client offers Start for a stopped queue and for a running one that holds
"later" or queue-paused downloads.

**`job.refreshUrl`** points a download at a new address. One that isn't finished goes back to the queue and starts
(`job.event` `refreshed`). A finished one keeps its file and its state, and only the address it would be downloaded
from again changes (`updated`); nothing is downloaded, though a new address is still checked as below (which may
ask the provider), so a provider's link can't become the address a redownload uses. It does classify, because it isn't a request to add anything: it takes `jobId`, `url` and
the optional `explicitDirect`. While a usable key exists, a changed http or https address that is a
`hosterLink` or `folderLink` gets `ok: false` with words pointing to Add Links, with or without the flag.
So does an `unsupported` one. An `undetermined` one, or one that couldn't be classified at all, gets
`ok: false` unless `explicitDirect` is true, which a client sends only when the user chose a direct
request for it. The same goes for an `ordinaryLink` with `checkIncomplete`. The job's current address is always accepted and an `ftp` address never is (FTP was cut in 0.7.2), and with no usable
key nothing is classified. `dm refresh <id> <url> --direct` sets the flag.

**Browser context on `job.refreshUrl` (additive):** Hosts append `browserRefresh` to the `server.hello` capability list after the existing capabilities. A client may send optional `browserContext` with `headers`, `userAgent`, `referrer` and `pageUrl` only when that capability is advertised. An older Host needs the plain URL-only request; do not silently send browser context to it. The context allows at most one header, `Cookie`, only when `pageUrl` and the replacement URL share scheme, host and port. Cookie is limited to 32,768 characters, user agent to 4,096, and page/referrer addresses to 8,192; control characters are refused. Addresses must be HTTP(S) without userinfo, and fragments are removed; an HTTPS referrer is dropped on an HTTP target. Browser headers use the Host’s existing protected request persistence. Omitted context preserves legacy behavior. Existing caller-scope and refresh validation still apply; `job.action.result` is the acknowledgment.

The clipboard monitor classifies too, while a usable key exists. An ordinary or provider direct link
is added directly. An `ordinaryLink` with `checkIncomplete` is added with `startMode: later` and no request
to its server, not even for its name, and the tray says so. A hoster or folder link becomes a job with
`state: intended`, `approvalNeeded` and `heldForApproval` set, and the tray says so without the address.
Anything else isn't added, and the tray says to use Add Links. `heldForApproval` means nothing has been sent
or asked about it, not even whether it is cached, and a job holding it stays where it is across a restart, a
changed key and `remote.checkNow`, which refuses it. `remote.retry` with `approveUncached` releases it, as does
a `remote.add` of the same input from someone asking for it, which then needs its own `approveUncached` as
usual. That `remote.add` is answered with the same job and `existing` true, and its options replace the
clipboard's defaults: `destination`, `queueId`, `startMode`, `selection`, `fileIds` and `linkPassword`. With no usable key the
monitor adds every link directly, as it always has.

**`remote.add`** takes either `input` (an ordinary public file URL as described below, a folder link, magnet, hoster link or a full path to a local
`.torrent` file) or `provider`, `itemKind` and `itemId` (an item from `remote.item.get`). Other fields:
`destination` (full path), `queueId`, `startMode` (`startNow`, `queue`, `later`), `selection` (`ask`,
`all`, `chosen`), `fileIds`, `filePaths`, `approveUncached`, `linkPassword`, `archivePassword`. The input is stored encrypted and is
never returned. With no `selection`, `fileIds` or `filePaths` mean `chosen`. Otherwise a hoster link takes
`all` and starts by itself when ready, and a folder link asks. A magnet or `.torrent` file is
`selectionMode: askIfCached` until its cache is checked: it then asks if it was cached and takes `all` if
it wasn't, and one found on the account already counts as cached when it is done there. `ask` makes it wait
for a choice either way. `filePaths` is a list of `path` and `size`, as `remote.classify` with `withFiles`
gave a `.torrent` file's files, and can't come with `fileIds`. The Host matches them to the provider's files
once it lists them: the first folder of each path is left out, because the provider names that folder its
own way, and the rest of the path and the size must agree exactly. When any chosen file, by id or by path,
isn't in the provider's list, nothing is started and the job waits in `awaitingSelection` with
`failureMessage` saying how many are missing, until a new `remote.select`. The files that were found are in
`selectedFileIds`. A job that already has local downloads goes on with what was found instead.
The reply has `job`, `inputKind`, `note` when options given were not used, and
`existing` when an active job already covers
this input. By default an ordinary link gets `ok: false`: those go through `job.add`. Adding only saves the
intent, and the Host does the work afterwards, so watch `remote.changed`.

When the Host advertises `remoteOrdinaryWeb`, a client may set the optional
`webProvider` (the exact provider ID from `remote.classify`, currently `torbox`) on `remote.add` only after the user explicitly reviews the
ordinary public file URL in `input` and chooses to send it to TorBox. This requires
`approveUncached=true` and `expectedWebAccount` copied from the ordinary link's
`remote.classify` reply (`webAccountRevision`). Without a recognized provider ID and revision the override
is unavailable. The Host checks the account again when it submits the saved
intent; changing keys requires a fresh review. Both `linkPassword` and
`archivePassword` are forbidden.
If TorBox fails, there is no fallback to a direct download.

**Jobs** (`remote.addResult`, `remote.listResult`, `remote.actionResult`, `remote.changed`) have `id`,
`provider`, `providerName`, `kind`, `state`, `status` (words to show), `stage`, `rawState`, `progress`,
`speedBytesPerSecond`, `etaSeconds`, `itemId`, `name`, `displayHost`, `cached`, `approvalNeeded`,
`heldForApproval`, `approvedUncached`, `hasLinkPassword`, `hasArchivePassword`, `failureKind`, `failureMessage`, `nextCheckAt`, `destination`,
`queueId`, `startMode`, `selectionMode`, `selectedFileIds`, `packageId`, `notes`, `createdAt` and `updatedAt`.

| `state` | Meaning |
|---|---|
| `intended` | Saved, nothing sent. `approvalNeeded` means it waits for the user's go-ahead |
| `submitting` | Being sent |
| `submissionUnknown` | The answer was lost. The provider's list decides, and nothing is sent twice |
| `waiting` | The provider is working on it |
| `awaitingSelection` | Ready, with more than one file to choose from, or with chosen files missing (`failureMessage` says so). `remote.files` lists the files, `remote.select` chooses |
| `localStarted` | Local downloads exist |
| `blocked` | The account is busy for now. Retries by itself |
| `failed` | Waits for the user: `remote.retry` |

`stage` is `unknown`, `queued`, `metadataPending`, `processing`, `stalled`, `ready` or `failed`. An
unknown provider state stays visible in `rawState` and never counts as ready.

**`remote.item.get`** reads the account's own list for a browser: a page by `kind`, `offset` and `limit`
(1 to 250, 50 otherwise), or one item with its files by `itemId`. It changes nothing. `hasMore` means
the page was full.

**`remote.files`** gives each file's `fileId`, `relativePath`, `size`, `infected`, `selectable` and
`note`. `pending` means the provider doesn't know the files yet, and none are made up. A path that
isn't safe has a null `relativePath` and can't be selected.

**`remote.retry`** also approves a job waiting with `approvalNeeded` when `approveUncached` is true.
`linkPassword` is the source site's password for the link, which is not an archive password. Retrying
a known item looks at it again. Only an item confirmed gone from the account is ever submitted again.

**`remote.checkNow`** looks at a job, or at everything, without waiting for its timer. A rate-limit wait
the provider asked for still holds.

**`remote.remove`** takes the job off this app's list and leaves the provider's item and any local
downloads as they are. **`remote.deleteRemote`** deletes the item from the provider for good, and is
refused unless `confirmed` is true. For a job still waiting in the provider's queue, with no item yet, it takes
the job's entry out of that queue instead and then takes the job off the list.

**`remote.startQueued`** (added 2026-11-08, TB.S1; an added message, so no protocol bump) starts a job's entry
waiting in the provider's queue, found by the job's hash in a fresh read of the queue. It is refused for any job
not waiting there, and the account is looked at again at once so the new item is picked up.

**`remote.archivePassword`** sets the password for a job's archives, before or after its downloads exist.
It is not `linkPassword`: that is the source site's password for a link and goes to the provider, while this
goes to the archive side and never leaves the computer. It is kept encrypted on the job until there is a
package, and then handed to `archive.*`'s record for that package. A password can't hold a line break. An
empty one clears it on both sides. Only `hasArchivePassword` ever comes back, and it stays true after the
hand-over, because the password is still there. If a run has already started without it, the set runs again
by itself.

### Containers

A container is a local `.rsdf`, `.ccf` or `.dlc` file. Reading one takes two steps, because a decrypted link
is a secret and a client never gets to see it.

**`remote.container.preview`** reads the file by its full path, or by the reference of one a browser uploaded
(`upload:...`, from the server's or the web bridge's `POST /api/upload/container`; `fileName` then gives the name the
packages are called by). A reference can only name a file in the upload folder, so it is read even though that folder
is outside the caller's folders, while that folder's path typed in is refused like any outside one. A path has to start with a drive. Network and
device paths are refused before anything looks at them, because even asking whether such a file exists
sends this Windows account's credentials to the host it names. Files are limited to 16 MB and 5000 links. The
reply has:

- `linkLimitExceeded`: true if the reader stopped at the link limit with more input remaining.
  A missing field on an older Host means the limit status is unknown. Check `problems` for other warnings.

- `ok`, `error`. A damaged file gets `ok: false` and a reason in words.
- `format` (`rsdf`, `ccf`, `dlc` or `unknown`), `formatVersion`.
- `notSupported` with `canSendToJd`, see below.
- `previewId` and `expiresAt`. The Host holds the links in memory only, against this id, for 15 minutes, with at
  most 8 previews at a time. Both are absent when nothing in the file can be added.
- `accountProblem`, such as no API key being set. Each entry also says so in its `reason`.
- `packages`: `index`, `name`, `comment`, `hasArchivePassword` and `entryCount`.
- `entries`: `entryId`, `packageIndex`, `displayHost`, `displayName`, `size`, `kind`, `reason` and `canAdd`.
  No entry holds its link, and names and comments have addresses, keys and the package's passwords taken out.
- `problems`: what was wrong with parts of the file, or is worth saying about it as a whole.

`kind` is `folderLink`, `magnet`, `hosterLink`, `undetermined` or `unsupported`, and a client should treat a
value it doesn't know as `unsupported`. Each `unsupported` entry has a `reason`. An ordinary link is
`unsupported` here, with a reason that says the provider won't take it and that it can be added as a normal
download; nothing from a container is ever requested directly. A link naming a file on this computer is
refused, and so is a direct link holding an account key.

**`remote.container.add`** adds the chosen entries one at a time, each through the same path as `remote.add`.
When the preview offers `canCombinePackages`, `keepAsOnePackage:true` gives new jobs
one shared list group while retaining original destination subfolders. Otherwise
the original groups are preserved. Combining is refused across groups with
archive passwords. The first submission fixes grouping for that preview.
So the cache check, the approval of uncached items, the spacing between creations and the dedupe all apply,
and adding only saves the intent. `outcomes` has one line per entry: `entryId`, `ok`, `error`, `note`,
`existing`, `inputKind`, `jobId` and `job`. The reply's `ok` means at least one was added. An expired or unknown
`previewId` gets `ok: false` and no outcomes. When so many entries were added that their full jobs wouldn't fit
one frame, the reply has `jobsLeftOut: true` and every `job` is null. `ok`, each outcome and `jobId` still hold,
the entries are saved, and `remote.list` has the jobs.

The links of one container package share a local package, in a folder named after it under the destination.
Links in no package share one too, and go in the destination itself. An item holding one file puts it straight
in that folder, so the parts of a split archive that came through separate links meet in one place and are
claimed as one set. An item with several files keeps its own folders. `status` on these jobs describes the
whole local package.

**Archive passwords from a container.** A CCF can state a password for a package's archives, and that value goes
to the archive side for that package as an offer: it never replaces one the package already has, so what the
user has said stands. A package can name several, in which case the first is used and `problems` says so. It is
never sent to the provider, and it is never used as a link password.

**DLC.** A DLC can't be opened here, because unlocking one depends on an online service this app has no
permission to use. `remote.container.preview` gives `ok: false` with `notSupported` and the reason in `error`.

**`remote.container.sendToJd`** is the separate, optional route for a `.dlc` or `.ccf`. It only happens when a
client asks. It hands the file to a JDownloader running on this computer, on `127.0.0.1:9666`. JDownloader asks
its user to confirm, and the links stay in JDownloader: they do not come back. The reply has `ok`, `status`
(`sent`, `notRunning`, `rejected`, `timedOut`, `invalidInput` or `failed`), `jdAnswered` and `message`.
`jdAnswered` is true only when JDownloader itself said yes or no. Nothing else in this app depends on JDownloader.
This route has only been tried against a stand-in so far, not a real JDownloader.

### Event

`remote.changed` goes to every connected client after the change is saved. Its `change` says which:

- `job`, with `job` holding the whole job
- `removed`, with `jobId`
- `account`, with `account`

A client that connects later reads `remote.list` and `remote.account.get`. These aren't part of
`jobs.snapshot`.

## Torrents: `torrent.*`

Offered when the hello lists `torrents` (the Host has the torrent worker and `DOWNLOADMANAGER_TORRENTS` is not `off`).
Web sessions may send them like any other command, held to the app's folders; no browser bridge (the extension's native
host or a paired server) carries any `torrent.*` message either way (`NativeBridgePolicy`). Every request names its job
by `jobId` except `torrent.inspect` and `torrent.add`.

- T1 (`docs/plans/torrent-t1-design.md`, section 5): `torrent.inspect` → `torrent.inspectResult`, `torrent.add` →
  `torrent.addResult`, `torrent.setFiles` → `torrent.actionResult`, `torrent.files` → `torrent.filesResult`.
- T2, seeding: `torrent.seed` `{jobId, on}` → `torrent.actionResult` `{ok, error}`. `on` puts a completed torrent back on
  the torrent engine to share it until the seeding limits (Options: `torrentSeedRatio`, `torrentSeedHours`, the first one
  reached; 0 is no limit for that one, never both) or a stop; `on: false` stops it. A torrent whose download finishes
  seeds by itself when `torrentSeedAfterDownload` is on (the default). Stop All, a queue's stop (by hand or by its
  schedule, also when the queue itself was already stopped), its download quota (downloaded bytes only; uploads don't
  count) and turning torrents off stop seeding too; a torrent that finishes just as it is stopped, or in a queue whose
  quota is used up, does not start seeding. A queue's start, by hand or by its schedule, never starts seeding again.
  A seeding job stays `completed` and takes no download slot; `job.torrent` carries `seeding`, `seedingSince`,
  `uploaded` (bytes, the torrent's life), `ratio` (uploaded over the downloaded size) and `uploadRate`. When extraction
  deletes a seeding torrent's archive, its seeding stops first.
- T2, speed: `globalSpeedLimitBytesPerSecond` is one budget for HTTP downloads, torrent downloads, torrent uploads
  and site transfers (SITES.4, through rclone's `core/bwlimit`) together. While the torrent engine or a site transfer
  runs, the Host splits it again on each torrent progress report and each second of a site transfer's progress (at most
  once a second; no timer of its own): a kind that used most of its share gets more, one that used less keeps what it
  used plus a quarter, and each keeps at least a twentieth even while idle. Site transfers take part only while a batch
  runs; otherwise rclone is held to a twentieth, so a batch that starts can't overshoot before the split it causes. With
  neither running, HTTP downloads have the whole limit. `torrentUploadLimit` (bytes/s, 0 = none) caps torrent uploads within that and only ever lowers them;
  without an overall limit it is the only cap.
- T2, details: `torrent.peers`, `torrent.trackers` and `torrent.pieces`, each `{jobId}`, answer `torrent.peersResult`,
  `torrent.trackersResult` and `torrent.piecesResult` with `ok`, `error` and `running`. `running` is false when the
  torrent is not on the torrent engine now (stopped, or finished and not seeding), or the engine is older than these
  commands; the lists are then empty.
  - `peers`: `address`, `port`, `client`, `flags` (any of `seed`, `incoming`, `outgoing`, `encrypted`, `utp`,
    `interested`, `peerInterested`, `choked`, `chokedByPeer`, `snubbed`), `downloadRate`, `uploadRate`, `downloaded`,
    `uploaded`, `progress` (0 to 1). At most 500.
  - `trackers`: `url`, `tier`, `status` (`notContacted`, `updating`, `working`, `error`), `message`, `seeds`, `peers`
    (-1 when the tracker did not say).
  - `pieces`: `count`, `pieceLength`, `have`, and `ranges` (`[first, last]` pairs, inclusive) or, for a scattered
    torrent, `bitmap` (base64, one bit per piece, piece 0 in the highest bit of the first byte).
- T3, file priorities: `torrent.files` rows carry `priority` (`skip`, `low`, `normal`, `high`; `wanted` is false exactly
  for `skip`). `torrent.setFiles` takes `priorities` (`[{index, priority}]`): with `fileIndexes` empty only the listed
  files change; with `fileIndexes` the choice is made first and the priorities applied on top. A running torrent gets
  them at once. `torrent.add` takes `priorities` too, for a torrent whose file list is known (a .torrent file; a magnet
  is refused). Jobs saved before T3 read as `normal` (wanted) or `skip`. An older Host leaves `priority` out (read it as
  `normal` for a wanted file) and ignores `priorities`.
- T3, a torrent's own options: `torrent.options` `{jobId}` and `torrent.setOptions` (`TorrentOptionsDto`) answer
  `torrent.optionsResult` `{ok, error, options, running}`. `options`: `downloadLimit`, `uploadLimit` (bytes/s; null or
  0 = none; at most 2,147,483,647), `seedGoal` (`global`: Options' limits; `ratio` with `seedGoalValue` 0.01 to 100;
  `hours` with `seedGoalValue` 0.1 to 8760; `never`: it does not seed once done, and `torrent.seed` on is refused),
  `sequential` (download pieces in order). In `torrent.setOptions` a null field is left as it is. The limits apply
  within the overall budget and the session's limits, which still split as in T2. Kept on the job; `job.torrent`
  carries `downloadLimit`, `uploadLimit`, `seedGoal`, `seedGoalValue`, `sequential`. `torrent.add` takes `options`
  for the start. `job.update` with `speedLimitBytesPerSecond` on a torrent is refused: "A torrent has its own download
  and upload limits. Set them in its Options tab."
- T3, `torrent.recheck` `{jobId}` → `torrent.actionResult`: checks the files on disk again. A torrent on the engine
  (downloading, paused or seeding) is checked at once and `job.torrent.checking` is true while it is. An unfinished
  torrent not on the engine is checked when it next starts (`job.torrent.recheckPending`, cleared once the engine says
  the check is queued; an older engine leaves it set). A seeding torrent is checked without downloading anything into
  its files; if pieces are damaged or missing, seeding stops with "Seeding stopped: the file check found damaged or
  missing pieces". Refused, in words: no file list yet, nothing of it on disk, or while its files get their names.
- T2, repair: `torrent.recheck` on a finished torrent that is not on the engine (not seeding, or its seeding held by
  the phone's rules) repairs it: the torrent goes back on the engine, every piece is checked and the damaged or missing
  ones are downloaded again into the finished files. The job stays `completed` (no completion action runs again) and
  takes no download slot. While it runs, `job.torrent.repairing` is true, `job.torrent.checking` is true during the
  check, `job.torrent.repairDownloadRate` is the repair's download rate in bytes/s (0 otherwise), and the job's
  `statusNote` reads "Repairing: checking the files", "Repairing: downloading damaged pieces (N%)" or "Repairing:
  finishing". It seeds afterwards when it was seeding before, or when its seeding had stopped over the damage; a
  repair that fails leaves a `statusNote` starting "Repair stopped:". `torrent.seed` off stops a repair (and it does
  not seed afterwards); `torrent.seed` on during a repair answers ok and seeds once the repair is done. A second
  `torrent.recheck` is refused with "The torrent is being repaired."; with torrents allowed on Wi-Fi only and no Wi-Fi,
  with "Torrents download only on Wi-Fi, so the repair waits for Wi-Fi. Try again then." Removal, Stop All, a queue's
  stop and turning torrents off stop a repair too. The fields are additive: an older client ignores them and shows the
  job as completed; an older Host refuses the recheck of a finished torrent that isn't seeding ("A finished torrent's files are checked while it seeds. Start seeding it, then check it.").
- T3, `torrent.announce` `{jobId}` → `torrent.actionResult`: asks the trackers (and the DHT when on) for peers now.
  Refused for a torrent that isn't running (paused, queued, finished and neither seeding nor being repaired). `torrent.trackers` rows carry
  `nextAnnounce` (seconds; -1 when none is due).
- T3, `torrent.details` `{jobId}` → `torrent.detailsResult`: always `source` (`magnet` or `file`), `infoHash`,
  `addedAt`, `destinationDirectory`, `options`; while `running`, also `infoHashV2`, `private`, `pieceCount`,
  `pieceLength`, `wasted`, `hashFailures`, `connections`, `connectionsLimit`, `distributedCopies` (-1 when not known,
  as for a seed), `nextAnnounce` (seconds; 0 = due now, -1 while paused), `pex`, `dhtNodes` (-1 with DHT off; the sum
  over the DHT's IPv4 and IPv6 nodes). `torrent.networkResult` carries `dhtNodes` while the engine runs.
- T3, an older torrent program (one that answers `unknown command`): `announce`, `details` and the
  `sequential` option answer "The torrent program in this installation is too old for that. Update the app."
- T3, free space: `torrent.inspect` takes `destination` (null: the category folder) and answers `destination`,
  `freeBytes` and `spaceProblem` (words, when the wanted files don't fit). `torrent.add` is refused with the same words.
  A magnet's size is not known when it is added, so it is not checked then.
- T3, `torrent.watch` `{on, leaseSeconds}` → `torrent.actionResult`: the client shows torrents now (a list with a
  torrent in view, or a torrent's details). Progress comes every second while any client watches or the overall speed
  limit is split, else every 5 seconds. A watch lasts `leaseSeconds` (default 60, 10 to 300) unless sent again, and
  ends with `on: false` or when the client disconnects. A timer runs only while a watch is open.
- T3, settings (`settings.get`/`settings.update`): `torrentDht` (default true), `torrentPex` (true), `torrentLsd`
  (false), `torrentEncryption` (`prefer`, `require`, `off`), `torrentSeedsAtOnce` (0 to 1000; 0 = all),
  `torrentConnectionsPerTorrent` (0 or 2 to 2000), `torrentMaxConnections` (0 or 10 to 20000; 0 = the torrent
  program's default), `torrentUseProxy` (false). With `torrentUseProxy` the proxy of Options › Proxy carries peers,
  trackers and host names: it must be typed in there as HTTP or SOCKS5 (`proxy.mode` `manual`), with its saved
  user name and password; the system proxy, SOCKS4 and SOCKS4a are refused in words (with SOCKS4 the torrent engine
  would look tracker names up on this PC). An HTTP proxy carries no UDP, so
  DHT, local peers and uTP stay off while it is used. Web sessions may change `torrentSeedsAtOnce`,
  `torrentConnectionsPerTorrent` and `torrentMaxConnections`; the other five are pipe-only (`WebSettingsRules`).
- T14, torrent folders (`settings.get`/`settings.update`), apart from other downloads' `useCategoryFolders` and
  `categoryFolders`: `useTorrentCategoryFolders` (bool) and `torrentCategoryFoldersRoot` (a full path, or empty for
  the same folders as other downloads). Every snapshot carries both; a save that leaves either out (null, a client from
  before T14) keeps the Host's value. Where a torrent goes with no folder given (`torrent.inspect`, `torrent.add`, and
  a provider's torrent added without a destination): with a torrent folder, `<torrent folder>\<category>` (Video,
  Music...; a torrent with no category goes to the torrent folder itself) while `useTorrentCategoryFolders` is on, else
  the torrent folder itself; with none, the same folders as other downloads: the category's folder of other downloads
  while both `useTorrentCategoryFolders` and `useCategoryFolders` are on, else the folder other downloads go to (the
  last or default folder). With a torrent folder, `useCategoryFolders` never applies to torrents. A provider's torrent
  with no torrent folder goes to the download folder, as before T14. A new install gets `<download folder>\Torrents`, which moves with the
  download folder while it is still there; settings from before T14 get no torrent folder, and the torrent switch takes
  the value `useCategoryFolders` had, so nothing moves on an upgrade. Web sessions may change
  `useTorrentCategoryFolders`; `torrentCategoryFoldersRoot` is pipe-only, and the torrent folder is one of the app's folders.

## Archive extraction: `archive.*`

The browser bridge does not carry any of these, in either direction (`NativeBridgePolicy`). A reply has
`replyTo` set to the request's `id`. No reply or event carries a password; `hasPassword` is the only
thing a client can learn about one. None of these requests waits for an extraction, so they are safe on
a client's main connection.

| Request | Payload | Reply |
|---|---|---|
| `archive.settings.get` | none | `archive.settings.result` |
| `archive.settings.set` | `ArchiveSettingsUpdate`: only what is set changes | `archive.settings.result` |
| `archive.list` | none | `archive.listResult` |
| `archive.extract` | `ArchiveExtractRequest` | `archive.extractResult` |
| `archive.setPassword` | `ArchiveSetPasswordRequest` | `archive.actionResult` |
| `archive.retry` | `{ setId }` | `archive.actionResult` |
| `archive.cancel` | `{ setId }` | `archive.actionResult` |
| `archive.remove` | `{ setId }`: the record only, never a file | `archive.actionResult` |

**`archive.settings.result`**: `{ ok, error?, settings, tool }`.

- `settings`: `autoExtract`, `destination` (`nextToArchive`, `subfolder` or `folder`),
  `folder`, `preserveFolders`, `conflictPolicy` (`rename`, `overwrite` or `skip`), `deleteArchives`.
- `tool`: `found`, `path` (the bundled 7-Zip an extraction would run), `message`. An older client's
  `unrarPath` or `clearUnrarPath` is ignored.

**`archive.extract`** takes `filePath` (absolute, a volume of the set), `jobIds`, or `packageId`, and an
optional `password`. With `packageId` the password is kept for the package, otherwise for each set. Its
result is `{ ok, error?, sets, ignored }`, where `ignored` lists what was asked for and left alone, each
with a `reason`, such as a file that is not a RAR archive or a set that has already been extracted.

**`archive.setPassword`** takes one of `setId`, `packageId` or `filePath`, plus `password`. An empty
password clears what is on record. `filePath` need not exist yet, which is how a set gets a password
before it downloads. A set that was stopped waiting for a password runs again as soon as it gets one.

**`archive.retry`** runs a stopped or finished set again. The conflict policy decides what a second run
does to the output of the first.

### Set state

`ArchiveSetDto` carries a set's whole state each time. `state` is one of:

| State | Meaning |
|---|---|
| `downloading` | A volume is still coming, and nobody has asked for extraction |
| `downloaded` | The files are here, and nobody has asked for extraction |
| `waiting` | Asked for; see `downloadingVolumes`, `failedVolumes` and `missingVolumes` for what it waits for |
| `extracting` | Running. `phase` is `probing`, `extracting`, `verifying` or `finalizing`; `percent` comes from the tool |
| `completed` | Every check passed and the files are in `destination`. `volumes` is what the tool really read; `note` names any file with a matching name that it didn't, which was neither extracted nor deleted |
| `failed` | `failureKind` says why, and the archives are kept |

Deleting archives is opt-in, and only what the tool read can go, only once the output is flushed to the disk. Once
a download's file has gone this way its job stays `completed`, with `fileRemovedAfterExtraction: true` and a
`statusNote` that says so in words. There is no file to open for such a job.

`failureKind` is one of `passwordRequired`, `wrongPassword`, `missingVolume`, `corrupted`,
`unsupportedVersion`, `toolUnavailable`, `diskSpace`, `permission`, `unsafePath`, `cancelled` or
`unknown`. `needsPassword` is set for the first two. `stateText` says all of this in plain words, ready
to show.

### Event

**`archive.changed`**: `{ set }` with the set's whole state, or `{ removedId }` when it left the list. Sent
to every connected client, and throttled during a run.

## The browser extension

The native host passes only `handoff.request`, `host.ping`, `host.openUi`, `host.pickFolder`,
`jobs.query`, `settings.downloadFolders`, the popup's job actions (`job.pause/resume/retry/cancel/remove`) and its
row menu's commands (`job.reveal`, `job.update`, `job.redownload`) and its double-click (`job.open`) from the extension, and refuses anything else with
`host.actionResult`. Each job message names exactly one download; the menu's commands carry nothing else, and
`job.update` from the extension carries only `newFileName`. Nothing named `remote.*` or `archive.*` crosses in either
direction, and neither does `groups.changed`. A snapshot reaches the extension without its settings. See
`NativeBridgePolicy` in Contracts. A paired server takes the same, without `job.reveal` and `job.open`, and with `folders.browse`.

Chrome, Edge and Firefox refuse a native message over 1 MB and close the port, which would fail every request
waiting on it. The native host never sends such a frame: a reply that is too large is replaced by `handoff.error`
`{ errorCode: "message_too_large", error }` answering the same request (`replyTo`), so that request fails with the
reason and the port stays open; an event that is too large is dropped and logged (`NativeBridgePolicy.FitForBrowser`).

### One download's file: `job.reveal`, `job.update` `newFileName`, `job.redownload` (EXT.R11)

- **`job.reveal`** `{ jobId }` shows that download's file in the file manager of the Host's machine (Explorer with the
  file selected; on Linux the file manager's ShowItems or `xdg-open` on the folder). When the file is gone its folder
  is opened, and when that is gone too the answer is `host.actionResult` `ok: false` "The file and its folder are
  gone." Only the job's own path is used; no client names a path. Only where the platform can
  (`PlatformCapabilities.SupportsReveal`: the Windows desktop Host, and the Linux desktop Host when it runs with
  `DISPLAY` or `WAYLAND_DISPLAY`); a server and every web session get `ok: false`. The disk is checked off the
  dispatcher's thread with a 10-second limit ("The download's folder didn't answer in time."). On Linux, when no file
  manager answers ShowItems (gdbus fails), the folder is opened with `xdg-open`; Linux has not been tried on a real
  desktop. No hello capability names it: the extension does not see the hello through the native host, so it reads
  an older app's refusal ("The browser extension cannot send this message.", "Unknown message type …") as "Update
  Inbound to use this."
- **`job.open`** `{ jobId }` (EXT.R13) opens a completed download's file with its program on the Host's machine (a
  multi-file torrent's folder in the file manager; `xdg-open` on Linux, not tried on a real desktop), a program
  included (owner, 2026-11-13: "Open programs too"); Windows asks first for a file with the mark of the web, which
  the app writes on non-torrent downloads. Refused for an unfinished download ("This download hasn't
  finished."), a file that is gone ("The file isn't there any more."), and where `SupportsReveal` is false or for a
  web session. Opening may wait on Windows' security warning, so the answer comes when the program failed to start or
  after 3 seconds, whichever is first; a later failure is logged. The native host passes the foreground on for it.
- **`job.update`** with **`newFileName`** renames a completed download's file in its own folder. The name must be a
  bare file name (no `\ / : * ? " < > |`, not `.` or `..`, no trailing dot, not a device name such as `CON` or
  `nul.txt`); the file must be there; another file of that name is never replaced ("The target file already
  exists."). A name that differs only in case (`report.pdf` to `Report.pdf`) renames the file too, on Windows as
  well. Not together with `newFilePath`. Answered with `job.actionResult` holding the job. A Host older than this
  field ignores it and answers `ok: true` with the job unchanged, so the extension counts a rename as done only when
  the returned job's `fileName` is the new name. A web session hears only "outside the app's folders" for a download
  outside them, before the name is checked.
- **`job.redownload`** `{ jobId }` adds that download again, as the desktop's Redownload does: the same address,
  folder, name and category, `conflictPolicy: rename` (so it is saved under a new name when the file is there) and
  `rememberDestination: false`. Refused while the download runs or waits ("Stop the current download before
  redownloading."), for a provider's file (`remote://`) and for an address whose key is hidden. Answered with
  `job.actionResult` holding the new download. A web session may redownload only a download inside its folders.
  Unlike the desktop's Redownload, it does not offer to add a hoster link through the user's provider (TorBox): it
  always downloads directly, which the desktop also allows ("Download directly").
