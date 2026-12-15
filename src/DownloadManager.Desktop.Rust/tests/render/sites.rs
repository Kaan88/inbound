use super::*;

#[path = "sites_local.rs"]
mod local;

const BACKUP: &str = "backup-2026.tar.zst";
const SIZE: i64 = 19_756_849_562;

fn remotes() -> Value {
    json!({"sites":[
        {"id":"oracle","revision":"11111111111111111111111111111111","name":"oracle","kind":"sftp","host":"oracle.example.invalid",
         "port":22,"user":"ubuntu","encrypted":true,"reach":"ok","lastFolder":"/backups",
         "localFolder":"/fixture/downloads","lastUsedAt":"2026-12-15T14:23:00Z",
         "capabilities":["newFolder","emptyFolders","hostKey"]},
        {"id":"minipc","revision":"22222222222222222222222222222222","name":"minipc","kind":"sftp","host":"minipc.example.invalid",
         "port":22,"encrypted":true,"reach":"ok","localFolder":"/fixture/pictures",
         "lastUsedAt":"2026-12-02T17:18:00Z"},
        {"id":"notes","revision":"33333333333333333333333333333333","name":"notes","kind":"webdav","url":"https://notes.example.invalid/dav",
         "host":"notes.example.invalid","port":443,"lastFolder":"/docs",
         "encrypted":true,"reach":"ok","localFolder":"/fixture/documents",
         "lastUsedAt":"2026-12-02T15:24:00Z"},
        {"id":"drive","revision":"44444444444444444444444444444444","name":"drive","kind":"drive","encrypted":true,"reach":"trouble",
         "capabilities":["signIn"],"lastUsedAt":"2026-12-07T15:24:00Z"}
    ]})
}

fn workspace() -> Desktop {
    let Update::Ready {
        mut hello,
        snapshot,
    } = ready(&main_jobs())
    else {
        unreachable!()
    };
    // A paired Host exposes folders.browse. Never invoke the Windows picker or read_dir.
    hello["hostKind"] = json!("server");
    hello["capabilities"] = json!([
        "sites",
        "folders",
        "sitesDeleteFiles",
        "sitesRemoteCopy",
        "sitesReviewGuard"
    ]);
    let mut ui = Desktop::default();
    ui.dark = true;
    ui.apply(Update::Ready { hello, snapshot });
    ui.broadcast("sites.listResult", remotes());
    ui
}

fn transfers() -> Value {
    json!({"transfers":[
        {"id":"daily","siteId":"oracle","siteName":"oracle","direction":"download",
         "remoteFolder":"/backups","localFolder":"/fixture/downloads","state":"running",
         "files":4,"filesDone":1,"filesRunning":1,"bytes":24500000000_i64,
         "bytesDone":7100000000_i64,"speed":13002342,"picked":[BACKUP],"pickedCount":1},
        {"id":"media","siteId":"oracle","siteName":"oracle","direction":"upload",
         "remoteFolder":"/media","localFolder":"/fixture/pictures","state":"running",
         "files":18,"filesDone":11,"filesRunning":2,"bytes":980000000,"bytesDone":610000000,
         "speed":3210000,"picked":["Photos"],"pickedCount":1},
        {"id":"night","siteId":"minipc","siteName":"minipc","direction":"download",
         "remoteFolder":"/pictures","localFolder":"/fixture/pictures","state":"paused",
         "files":12,"bytes":730000000,"waitsForSchedule":true},
        {"id":"release","siteId":"oracle","siteName":"oracle","direction":"upload",
         "remoteFolder":"/releases","localFolder":"/fixture/documents","state":"failed",
         "files":1,"filesFailed":1,"bytes":1153434,"picked":["release-notes.zip"],"pickedCount":1,
         "firstFailedPath":"release-notes.zip","problem":"hostKeyChanged",
         "firstFailedError":"The server's key is not the one you trusted."},
        {"id":"config","siteId":"oracle","siteName":"oracle","direction":"download",
         "remoteFolder":"/config","localFolder":"/fixture/downloads","state":"done",
         "files":1,"filesDone":1,"bytes":1229,"bytesDone":1229,"picked":["wireguard.conf"],"pickedCount":1},
        {"id":"docs","siteId":"notes","siteName":"notes","direction":"download",
         "remoteFolder":"/docs","localFolder":"/fixture/documents","state":"done",
         "files":3,"filesDone":2,"filesSkipped":1,"bytes":222298112,"bytesDone":222298112,
         "message":"1 skipped (already there)"}
    ]})
}

fn browser() -> Desktop {
    browser_with_backup(17_287_243_366)
}

fn browser_with_backup(destination_bytes: i64) -> Desktop {
    listed_remote("oracle", destination_bytes)
}

fn listed_remote(remote: &str, destination_bytes: i64) -> Desktop {
    let mut ui = workspace();
    ui.command(&format!("nav:remote:{remote}"));
    ui.broadcast("sites.listResult", remotes());
    let notes = remote == "notes";
    let path = if notes { "/docs" } else { "/backups" };
    let folder = if notes { "documents" } else { "downloads" };
    let root = format!("/fixture/{folder}");
    ui.broadcast("sites.browseResult", json!({
        "ok":true,"path":path,"offset":0,"total":5,"listing":"fixture-listing",
        "freeBytes":68719476736_i64,"items":[
            {"name":"Photos","isFolder":true,"modified":"2026-12-03T06:22:00Z"},
            {"name":BACKUP,"isFolder":false,"size":SIZE,"modified":"2026-12-12T02:14:00Z","here":"olderHere"},
            {"name":"checksums.txt","size":970,"modified":"2026-12-12T02:17:00Z","here":"same"},
            {"name":"database.sql.gz","size":805306368,"modified":"2026-12-11T21:04:00Z","here":"notHere"},
            {"name":"logs.zip","size":61440,"modified":"2026-12-11T21:08:00Z","here":"different"}
        ]
    }));
    ui.broadcast("sites.transfer.listResult", transfers());
    ui.command("sites.two");
    ui.command("sites.local");
    ui.broadcast(
        "folders.browseResult",
        json!({
            "ok":true,"roots":[root],"folders":[{"name":folder,"path":root}]
        }),
    );
    ui.command("sites.ldir:0");
    ui.broadcast(
        "folders.browseResult",
        json!({
            "ok":true,"path":root,"roots":[root],
            "freeBytes":85899345920_i64,"totalBytes":274877906944_i64,
            "folders":[{"name":"Photos","path":format!("{root}/Photos")}],
            "files":[
                {"name":BACKUP,"path":format!("{root}/{BACKUP}"),
                 "size":destination_bytes,"modified":"2026-12-05T02:11:00Z"},
                {"name":"checksums.txt","path":format!("{root}/checksums.txt"),
                 "size":970,"modified":"2026-12-12T02:17:00Z"},
                {"name":"logo-pack.zip","path":format!("{root}/logo-pack.zip"),
                 "size":441344,"modified":"2026-12-08T07:11:00Z"}
            ]
        }),
    );
    ui.command("sites.pick:1");
    ui
}

#[test]
fn preview_ignores_a_late_reply_and_can_reopen_the_same_file() {
    let mut ui = browser();
    let mut canvas = Canvas::new(1.);
    canvas.draw(&mut ui);
    let pane = canvas.bitmap.pixels.clone();
    ui.command("sites.preview");
    canvas.draw(&mut ui);
    assert!(canvas.bitmap.pixels != pane);
    ui.command("sites.cancel");
    ui.broadcast(
        "sites.previewResult",
        json!({"ok":true,"name":BACKUP,"kind":"none","message":"old preview"}),
    );
    canvas.draw(&mut ui);
    assert!(canvas.bitmap.pixels == pane);
    ui.command("sites.preview");
    canvas.draw(&mut ui);
    let loading = canvas.bitmap.pixels.clone();
    ui.broadcast("sites.previewResult",json!({"ok":true,"name":BACKUP,"kind":"text","size":-1,"truncated":false,"mimeType":"text/plain","data":"aGVsbG8="}));
    canvas.draw(&mut ui);
    assert!(canvas.bitmap.pixels != loading && canvas.bitmap.pixels != pane);
    ui.command("sites.cancel");
    canvas.draw(&mut ui);
    assert!(canvas.bitmap.pixels == pane);
}

#[test]
fn home_tracks_running_batches_and_address_cancellation() {
    let mut ui = workspace();
    let mut canvas = Canvas::new(1.);
    ui.command("nav:sites-home");
    ui.broadcast("sites.status", json!({"enabled":true,"rclone":"running"}));
    ui.broadcast("sites.listResult", remotes());
    ui.broadcast("sites.transfer.listResult", transfers());
    canvas.capture(&mut ui, "sites-home--managed");
    let home = canvas.bitmap.pixels.clone();
    ui.command("sites.address");
    canvas.draw(&mut ui);
    assert!(canvas.bitmap.pixels != home, "address editor did not open");
    ui.command("sites.cancel");
    canvas.draw(&mut ui);
    assert!(
        canvas.bitmap.pixels == home,
        "address cancellation changed home"
    );
    ui.broadcast("sites.transfer.changed", json!({"transfers":[]}));
    canvas.draw(&mut ui);
    assert!(canvas.bitmap.pixels != home, "stale running batch count");
}

fn kinds() -> Value {
    json!({"kinds":[
        {"kind":"sftp","title":"SFTP","defaultPort":22,"authMethods":["password","key"],
         "fields":["host","port","user","password","key"]},
        {"kind":"ftp","title":"FTP","defaultPort":21,"fields":["host","port","tls","user","password"]},
        {"kind":"webdav","title":"WebDAV","fields":["url","vendor","user","password"]},
        {"kind":"s3","title":"S3","fields":["provider","endpoint","region","user","password"]},
        {"kind":"drive","title":"Google Drive","fields":["signIn"]},
        {"kind":"onedrive","title":"OneDrive","fields":["signIn"]},
        {"kind":"dropbox","title":"Dropbox","fields":["signIn"]},
        {"kind":"b2","title":"Backblaze B2","fields":["user","password"]}
    ]})
}

#[test]
fn add_remote_kind_form_and_back() {
    let mut ui = workspace();
    let mut canvas = Canvas::new(1.);
    ui.command("sites-add");
    ui.broadcast("sites.status", json!({"enabled":true,"rclone":"running"}));
    canvas.draw(&mut ui);
    ui.broadcast("sites.kindsResult", kinds());
    canvas.capture_dialog(&mut ui, "sites-add--managed");
    let kinds = canvas.dialog_content();
    ui.command("sites.kind:0");
    canvas.draw(&mut ui);
    let password = canvas.dialog_content();
    assert!(password != kinds, "SFTP form did not open");
    // Name, server, user, authentication method (advanced port sorts last).
    ui.command("sites.choice:3");
    canvas.draw(&mut ui);
    assert!(
        canvas.dialog_content() != password,
        "key fields did not appear"
    );
    ui.command("sites.test");
    canvas.draw(&mut ui);
    let testing = canvas.dialog_content();
    ui.broadcast("sites.result", json!({"ok":true,"itemCount":6}));
    canvas.capture(&mut ui, "sites-add-form--managed");
    assert!(canvas.dialog_content() != testing, "Test reply ignored");
    ui.command("sites.back");
    canvas.draw(&mut ui);
    assert!(
        canvas.dialog_content() == kinds,
        "Back lost the kind catalog"
    );
}

#[test]
fn two_panes_and_transfer_updates() {
    let mut ui = browser();
    let mut canvas = Canvas::new(1.);
    canvas.capture(&mut ui, "sites-twopane--managed");
    let panes = canvas.dialog_content();
    ui.command("sites.one");
    canvas.draw(&mut ui);
    assert!(canvas.dialog_content() != panes, "one-pane toggle ignored");
    ui.command("sites.two");
    canvas.draw(&mut ui);
    assert!(
        canvas.dialog_content() == panes,
        "toggle lost listing or selection"
    );
    ui.command("sites.transfers");
    ui.broadcast("sites.transfer.listResult", transfers());
    canvas.capture(&mut ui, "sites-transfers--managed");
    let expanded = canvas.bitmap.pixels.clone();
    let mut progress = transfers();
    progress["transfers"][0]["filesDone"] = json!(2);
    progress["transfers"][0]["bytesDone"] = json!(15100000000_i64);
    ui.broadcast("sites.transfer.changed", progress);
    canvas.draw(&mut ui);
    assert!(
        canvas.bitmap.pixels != expanded,
        "expanded progress stayed stale"
    );
}

#[test]
fn transfer_history_tabs_ignore_off_tab_row_changes() {
    let mut ui = browser();
    let mut canvas = Canvas::new(1.);
    ui.command("sites.transfers");
    ui.broadcast("sites.transfer.listResult", transfers());
    canvas.draw(&mut ui);
    let active = canvas.bitmap.pixels.clone();

    ui.command("sites.tab:failed");
    canvas.capture(&mut ui, "sites-transfers--managed-failed");
    let failed = canvas.bitmap.pixels.clone();
    assert!(failed != active, "failed tab did not open");
    let mut changed = transfers();
    changed["transfers"][4]["bytes"] = json!(8192);
    changed["transfers"][4]["bytesDone"] = json!(8192);
    ui.broadcast("sites.transfer.changed", changed.clone());
    canvas.draw(&mut ui);
    assert!(
        canvas.bitmap.pixels == failed,
        "completed batch leaked into Failed"
    );
    changed["transfers"][3]["firstFailedError"] = json!("Permission denied.");
    ui.broadcast("sites.transfer.changed", changed.clone());
    canvas.draw(&mut ui);
    assert!(
        canvas.bitmap.pixels != failed,
        "failure reason stayed stale"
    );

    ui.broadcast("sites.transfer.changed", transfers());
    ui.command("sites.tab:done");
    canvas.capture(&mut ui, "sites-transfers--managed-done");
    let done = canvas.bitmap.pixels.clone();
    assert!(done != failed && done != active, "Done did not open");
    ui.broadcast("sites.transfer.changed", changed.clone());
    canvas.draw(&mut ui);
    assert!(canvas.bitmap.pixels != done, "completed size stayed stale");
    changed["transfers"][4] = transfers()["transfers"][4].clone();
    ui.broadcast("sites.transfer.changed", changed);
    canvas.draw(&mut ui);
    assert!(canvas.bitmap.pixels == done, "failure leaked into Done");
    ui.command("sites.tab:running");
    canvas.draw(&mut ui);
    assert!(
        canvas.bitmap.pixels == active,
        "running and waiting did not restore"
    );
}

#[test]
fn diff_and_newer_filter_both_listings_and_keep_original_row_ids() {
    let mut ui = browser();
    let mut canvas = Canvas::new(1.);
    canvas.draw(&mut ui);
    let all = canvas.dialog_content();
    ui.command("sites.filter:diff");
    canvas.capture_dialog(&mut ui, "sites-twopane--managed-diff");
    let diff = canvas.dialog_content();
    ui.command("sites.filter:newer");
    canvas.capture_dialog(&mut ui, "sites-twopane--managed-newer");
    let newer = canvas.dialog_content();
    assert!(newer != all, "Newer showed all rows");
    // The backup is now the first visible row in both panes, but its DTO index is still 1.
    for action in ["sites.pick:1", "sites.lpick:1"] {
        ui.command(action);
        canvas.draw(&mut ui);
        assert!(canvas.dialog_content() != newer, "{action} did not repaint");
        ui.command(action);
        canvas.draw(&mut ui);
        assert!(
            canvas.dialog_content() == newer,
            "{action} lost its original row"
        );
    }
    ui.command("sites.filter:diff");
    canvas.draw(&mut ui);
    assert!(
        canvas.dialog_content() == diff,
        "Diff lost the selected file"
    );
    ui.command("sites.filter:all");
    canvas.draw(&mut ui);
    assert!(
        canvas.dialog_content() == all,
        "All lost a row or selection"
    );
}

#[test]
fn conflicting_download_can_be_declined() {
    let mut ui = browser();
    let mut canvas = Canvas::new(1.);
    canvas.draw(&mut ui);
    let panes = canvas.dialog_content();
    ui.command("sites.download");
    canvas.draw(&mut ui);
    let skip = canvas.dialog_content();
    assert!(skip != panes, "download did not open conflict review");
    ui.command("sites.replace");
    canvas.capture_dialog(&mut ui, "sites-conflict--managed");
    ui.command("sites.cancel");
    canvas.draw(&mut ui);
    assert!(
        canvas.dialog_content() == panes,
        "cancel lost the selected backup"
    );
    // A generic transfer prompt also offers Replace. Require the destination
    // metadata inside the dialog to change when only the older copy changes.
    let mut different = browser_with_backup(1024);
    different.command("sites.download");
    canvas.draw(&mut different);
    assert!(
        canvas.dialog_content() != skip,
        "conflict review omitted the destination size"
    );
}

#[test]
fn delete_requires_a_complete_count_and_can_be_cancelled() {
    let mut ui = browser();
    let mut canvas = Canvas::new(1.);
    canvas.draw(&mut ui);
    let panes = canvas.dialog_content();
    ui.command("sites.delete");
    ui.broadcast(
        "sites.countResult",
        json!({"ok":true,"missing":1,"files":0,"folders":0,"bytes":0}),
    );
    canvas.draw(&mut ui);
    let missing = canvas.dialog_content();
    ui.command("sites.delete");
    ui.broadcast(
        "sites.countResult",
        json!({"ok":true,"missing":0,"files":1,"folders":0,"bytes":SIZE}),
    );
    canvas.capture_dialog(&mut ui, "confirm-remote-delete--managed");
    assert!(
        canvas.dialog_content() != panes,
        "no confirmation for the verified selection"
    );
    ui.command("sites.cancel");
    canvas.draw(&mut ui);
    assert!(
        canvas.dialog_content() == panes,
        "cancel changed the remote selection"
    );
    ui.command("sites.delete");
    ui.broadcast(
        "sites.countResult",
        json!({"ok":true,"missing":1,"files":0,"folders":0,"bytes":0}),
    );
    canvas.draw(&mut ui);
    assert!(
        canvas.dialog_content() == missing,
        "cancel did not allow a fresh count"
    );
}

// The HTML fingerprint placeholders have no matching public key. Use the same
// two algorithms with verifiable public fixture blobs for both trust dialogs.
fn ssh_probe() -> Value {
    json!({
        "ok":true,"keys":[
            {"type":"ssh-ed25519","entry":"ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAINDxRID8XFIjkgIjtqAl/qyZJTP/p3x/pT9RrPUFebO6",
             "fingerprint":"SHA256:C6bBiC9Vzr9QZtNlbgJ0d3eOboon8RfIQC6dAnnmnLw"},
            {"type":"ecdsa-sha2-nistp256","entry":"ecdsa-sha2-nistp256 AAAAE2VjZHNhLXNoYTItbmlzdHAyNTYAAAAIbmlzdHAyNTYAAABBBA8NeJxAOl6ZbeatMc7256PINAb0I+ZeOfU/DElum3jET+CNsuHq2YY3iW612TWcLCzti12Mdkl2JMe6eN8Y1L8=",
             "fingerprint":"SHA256:ri+Wm6QhE0X8yCuQpNiznpeiP4/X8fL6bBee67kIlyk"}
        ]
    })
}

#[test]
fn browse_failures_open_endpoint_specific_reviews() {
    let mut canvas = Canvas::new(1.);
    for (remote, problem, reply, body, scene) in [
        (
            "oracle",
            "hostKeyNotAccepted",
            "sites.probeResult",
            ssh_probe(),
            "sites-ssh-key--managed",
        ),
        (
            "notes",
            "certificateNotTrusted",
            "sites.certificateResult",
            json!({
                "ok":true,"trustedBySite":false,"certificate":{
                    "subject":"CN=notes.example.invalid","issuer":"CN=notes.example.invalid",
                    "selfSigned":true,"names":["notes.example.invalid"],"trustedBySystem":false,
                    "notBefore":"2026-03-02T00:00:00Z","notAfter":"2027-03-02T00:00:00Z",
                    "fingerprint":"3C:62:94:2F:32:B6:52:C2:77:86:68:40:92:FF:91:C3:50:6E:7B:64:26:ED:91:6B:CC:B2:8A:D3:2A:5C:80:FD"
                }
            }),
            "sites-tls--managed",
        ),
        (
            "drive",
            "signInNeeded",
            "",
            Value::Null,
            "sites-oauth-token",
        ),
    ] {
        let mut ui = if remote == "drive" {
            let mut ui = workspace();
            ui.command("nav:remote:drive");
            ui.broadcast("sites.listResult", remotes());
            ui
        } else {
            // A failed refresh keeps the last listing visible but disables file actions.
            let mut ui = listed_remote(remote, 17_287_243_366);
            ui.command("sites.refresh");
            ui
        };
        // Capture the baseline immediately before the reply that opens the dialog.
        // On a paired Host, signInNeeded itself opens the token instructions.
        if reply.is_empty() {
            canvas.draw(&mut ui);
        }
        ui.broadcast("sites.browseResult", json!({"ok":false,"problem":problem}));
        if !reply.is_empty() {
            canvas.draw(&mut ui);
            ui.broadcast(reply, body);
        }
        canvas.capture_dialog(&mut ui, scene);
        let review = canvas.dialog_content();
        if remote == "oracle" {
            ui.command("sites.trustKey:1");
            canvas.draw(&mut ui);
            assert!(
                canvas.dialog_content() != review,
                "second key was not selectable"
            );
            ui.command("sites.trustKey:1");
            canvas.draw(&mut ui);
            assert!(
                canvas.dialog_content() == review,
                "key selection was not reversible"
            );
        }
        ui.command("sites.cancel");
        canvas.draw(&mut ui);
        assert!(canvas.dialog_content() != review, "{scene} did not dismiss");
    }
}

#[test]
fn local_oauth_waits_for_the_browser_and_cancels_on_dismiss() {
    use inbound_desktop::sites::Sites;
    const ADDRESS: &str = "http://127.0.0.1:53682/auth?state=Qf3k9LxB2mZ7vTnYpR4sWg";
    const SESSION: &str = "0123456789abcdef0123456789abcdef";
    let mut sites = Sites::default();
    let hello = json!({"hostKind":"windows","capabilities":["sites"]});
    let list = remotes();
    let request = sites.open("remote:drive", &hello, list["sites"].as_array().unwrap());
    assert_eq!(request.unwrap().0, "sites.list");
    sites.reply("sites.listResult", &list);
    assert_eq!(sites.next_command().unwrap().0, "sites.browse");
    sites.reply(
        "sites.browseResult",
        &json!({"ok":false,"problem":"signInNeeded"}),
    );
    assert_eq!(
        sites.action("sites.oauthBrowser"),
        Some(("sites.signIn".into(), json!({"id":"drive"})))
    );
    let mut canvas = Canvas::new(1.);
    // Alternative B keeps the oracle two-pane shell behind the drive prompt.
    // Paint only the drive modal on canvas: its separate browser pane is outside
    // the viewport, while draw_workspace applies the scrim to the full shell.
    let mut shell = local::panes(false);
    let mut draw = |sites: &mut Sites, canvas: &mut Canvas| {
        canvas.draw(&mut shell);
        let mut actions = Vec::new();
        sites.draw_workspace(
            &mut Painter::new(&mut canvas.bitmap, &mut canvas.gfx, canvas.scale),
            Rect::new(BOUNDS.right(), BOUNDS.y, BOUNDS.w, BOUNDS.h),
            Rect::new(BOUNDS.x, BOUNDS.y + 46., BOUNDS.w, BOUNDS.h - 74.),
            true,
            &mut |_, id| actions.push(id.to_owned()),
        );
        actions
    };
    draw(&mut sites, &mut canvas);
    let starting = canvas.dialog_content();
    sites.set_oauth_launcher(|address| {
        assert_eq!(address, ADDRESS);
        true
    });
    sites.reply(
        "sites.signInResult",
        &json!({"ok":true,"url":ADDRESS,"sessionId":SESSION}),
    );
    let actions = draw(&mut sites, &mut canvas);
    assert!(
        canvas.dialog_content() != starting,
        "browser wait did not appear"
    );
    assert!(actions.iter().any(|id| id == "sites.oauthPaste"));
    assert!(actions.iter().any(|id| id == "sites.cancel"));
    assert!(!actions.iter().any(|id| id == "sites.oauthBrowser"));
    canvas.save("sites-oauth");
    assert_eq!(
        sites.action("sites.cancel"),
        Some((
            "sites.signInCancel".into(),
            json!({"id":"drive","sessionId":SESSION})
        ))
    );
    assert!(!sites.modal());
    assert!(sites.oauth_deadline().is_none());
}
