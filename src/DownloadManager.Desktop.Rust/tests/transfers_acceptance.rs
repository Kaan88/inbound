#![cfg(windows)]

use inbound_desktop::sites::Sites;
use mdshared_text::Bitmap;
use mdshared_ui::gfx::{Gfx, Painter, Rect};
use serde_json::{Value, json};

const WIDE: Rect = Rect::new(0., 0., 1280., 800.);
const MEDIUM: Rect = Rect::new(0., 0., 900., 800.);
const NARROW: Rect = Rect::new(0., 0., 640., 800.);

fn draw_hits(sites: &mut Sites, bounds: Rect, dark: bool) -> Vec<(Rect, String)> {
    let mut bitmap = Bitmap::new(bounds.w.max(1.) as u32, bounds.h.max(1.) as u32);
    let mut gfx = Gfx::new();
    let mut painter = Painter::new(&mut bitmap, &mut gfx, 1.);
    let mut hits = Vec::new();
    sites.draw(&mut painter, bounds, dark, &mut |rect, id| {
        hits.push((rect, id.to_owned()));
    });
    hits
}

fn has_hit(hits: &[(Rect, String)], id: &str) -> bool {
    hits.iter().any(|(_, hit)| hit == id)
}

fn click(sites: &mut Sites, bounds: Rect, id: &str) -> Option<(String, Value)> {
    let hits = draw_hits(sites, bounds, true);
    assert!(
        has_hit(&hits, id),
        "expected rendered hit `{id}` in {:?}",
        hits.iter().map(|(_, h)| h.as_str()).collect::<Vec<_>>()
    );
    sites.action(id)
}

fn local_hello() -> Value {
    json!({
        "hostKind": "windows",
        "capabilities": [
            "sites",
            "sitesReviewGuard",
            "sitesSafeSingleDownload",
            "sitesRemoteCopy",
            "folderPicker",
            "folders"
        ]
    })
}

fn managed_hello() -> Value {
    json!({
        "managed": true,
        "serverName": "Studio",
        "hostKind": "linux",
        "capabilities": [
            "sites",
            "sitesReviewGuard",
            "sitesSafeSingleDownload",
            "sitesRemoteCopy",
            "folders"
        ]
    })
}

fn sftp_site(rev: &str) -> Value {
    json!({
        "id": "nas",
        "name": "Home NAS",
        "kind": "sftp",
        "host": "nas.example",
        "port": 22,
        "user": "ops",
        "revision": rev,
        "authorizationRevision": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "lastFolder": "/pub",
        "capabilities": ["newFolder"]
    })
}

fn open_remote_with_host_folder(
    hello: &Value,
    site: &Value,
    remote_items: Vec<Value>,
    remote_total: usize,
    local_items: Vec<Value>,
    local_total_truncated: bool,
) -> Sites {
    let mut s = Sites::default();
    let cmd = s
        .open(
            &format!("remote:{}", site["id"].as_str().unwrap()),
            hello,
            std::slice::from_ref(site),
        )
        .unwrap();
    assert_eq!(cmd.0, "sites.list");
    s.reply("sites.listResult", &json!({"sites": [site]}));
    assert_eq!(s.next_command().unwrap().0, "sites.browse");
    s.reply(
        "sites.browseResult",
        &json!({
            "ok": true,
            "path": "/pub",
            "listing": "rev-1",
            "total": remote_total,
            "items": remote_items
        }),
    );
    assert_eq!(s.next_command().unwrap().0, "sites.transfer.list");
    s.reply("sites.transfer.listResult", &json!({"transfers": []}));

    // Load the left pane via Host folders.browse (works on managed Hosts without touching local disk).
    assert_eq!(s.action("sites.local").unwrap().0, "folders.browse");
    s.reply(
        "folders.browseResult",
        &json!({
            "ok": true,
            "path": "/work",
            "parent": "/",
            "truncated": local_total_truncated,
            "folders": local_items.iter().filter(|v| v["isFolder"] == true).cloned().collect::<Vec<_>>(),
            "files": local_items.iter().filter(|v| v["isFolder"] != true).cloned().collect::<Vec<_>>()
        }),
    );
    s
}

#[test]
fn g34_upload_and_download_conflict_review_apply_to_rest_cancel_and_safe_download() {
    let hello = managed_hello();
    let site = sftp_site("11111111111111111111111111111111");

    // 1. Download with incomplete target listing: 1 visible conflict + 1 unlisted file.
    //    Verifies Cancel sends nothing, and Continue splits/merges policies properly.
    let mut s = open_remote_with_host_folder(
        &hello,
        &site,
        vec![
            json!({"name": "report.pdf", "size": 2048, "modified": "2026-12-15T12:00:00Z"}),
            json!({"name": "notes.txt", "size": 512, "modified": "2026-12-15T11:00:00Z"}),
        ],
        2,
        vec![json!({"name": "REPORT.PDF", "size": 1024, "modified": "2026-12-14T12:00:00Z"})],
        true,
    );
    assert!(s.action("sites.pick:0").is_none());
    assert!(s.action("sites.pick:1").is_none());
    assert!(click(&mut s, WIDE, "sites.download").is_none());
    assert!(s.modal());

    // Cancel must abort without queueing any transfer command.
    assert!(click(&mut s, WIDE, "sites.cancel").is_none());
    assert!(!s.modal());
    assert!(s.next_command().is_none());

    // Reopen download conflict dialog; choose Replace without "apply to rest" ->
    // unlisted file falls back to safe single download (skip), visible conflict uses replace.
    assert!(click(&mut s, WIDE, "sites.download").is_none());
    let hits = draw_hits(&mut s, WIDE, true);
    for id in [
        "sites.skip",
        "sites.replace",
        "sites.keepBoth",
        "sites.all",
        "sites.continue",
        "sites.wait",
    ] {
        assert!(has_hit(&hits, id), "missing conflict dialog control `{id}`");
    }
    assert!(click(&mut s, WIDE, "sites.replace").is_none());
    let first = click(&mut s, WIDE, "sites.continue").unwrap();
    assert_eq!(first.0, "sites.transfer.safeDownload");
    assert_eq!(first.1["conflict"], "skip");
    assert_eq!(first.1["names"][0]["name"], "notes.txt");
    s.reply("sites.transfer.result", &json!({"ok": true}));
    let second = s.next_command().unwrap();
    assert_eq!(second.0, "sites.transfer.start");
    assert_eq!(second.1["conflict"], "replace");
    assert_eq!(second.1["names"][0]["name"], "report.pdf");
    s.reply("sites.transfer.result", &json!({"ok": true}));
    assert_eq!(s.next_command().unwrap().0, "sites.transfer.list");
    s.reply("sites.transfer.listResult", &json!({"transfers": []}));

    // 2. Upload with complete destination listing: 2 visible conflicts (1 file, 1 folder) + 1 new file.
    //    Skip on individual file omits it, keepBoth on folder keeps it, new file goes in skip batch.
    let mut u = open_remote_with_host_folder(
        &hello,
        &site,
        vec![
            json!({"name": "a.txt", "size": 100}),
            json!({"name": "docs", "isFolder": true}),
        ],
        2,
        vec![
            json!({"name": "Docs", "isFolder": true}),
            json!({"name": "A.txt", "size": 200}),
            json!({"name": "fresh.bin", "size": 300}),
        ],
        false,
    );
    assert!(u.action("sites.two").is_none());
    assert!(u.action("sites.lpick:0").is_none());
    assert!(u.action("sites.lpick:1").is_none());
    assert!(u.action("sites.lpick:2").is_none());
    assert!(click(&mut u, WIDE, "sites.upload").is_none());
    assert!(u.modal());

    // Pair 0 is Docs (folder) -> keepBoth.
    assert!(click(&mut u, WIDE, "sites.keepBoth").is_none());
    assert!(click(&mut u, WIDE, "sites.continue").is_none());
    assert!(u.modal());

    // Pair 1 is A.txt (file) -> skip (default), toggle waitForSchedule.
    assert!(click(&mut u, WIDE, "sites.wait").is_none());
    let skip_batch = click(&mut u, WIDE, "sites.continue").unwrap();
    assert_eq!(skip_batch.0, "sites.transfer.start");
    assert_eq!(skip_batch.1["conflict"], "skip");
    assert_eq!(skip_batch.1["waitForSchedule"], true);
    // Individual skipped file A.txt is omitted; fresh.bin remains.
    assert_eq!(
        skip_batch.1["names"],
        json!([{"name": "fresh.bin", "isFolder": false}])
    );
    u.reply("sites.transfer.result", &json!({"ok": true}));

    let keep_batch = u.next_command().unwrap();
    assert_eq!(keep_batch.0, "sites.transfer.start");
    assert_eq!(keep_batch.1["conflict"], "keepBoth");
    assert_eq!(
        keep_batch.1["names"],
        json!([{"name": "Docs", "isFolder": true}])
    );
    u.reply("sites.transfer.result", &json!({"ok": true}));
}

#[test]
fn g35_per_row_actions_tabs_and_expanded_file_paging_through_rendered_hits() {
    let hello = local_hello();
    let site = sftp_site("11111111111111111111111111111111");
    let transfers = vec![
        json!({
            "id": "run1",
            "siteId": "nas",
            "siteName": "Home NAS",
            "direction": "download",
            "localFolder": "C:\\Inbox",
            "remoteFolder": "/pub",
            "state": "running",
            "files": 1005,
            "filesRunning": 1,
            "filesDone": 10,
            "bytes": 10000,
            "bytesDone": 2000,
            "speed": 1024
        }),
        json!({
            "id": "pause1",
            "siteId": "nas",
            "siteName": "Home NAS",
            "direction": "upload",
            "localFolder": "C:\\Inbox",
            "remoteFolder": "/pub",
            "state": "paused",
            "waitsForSchedule": true,
            "files": 1
        }),
        json!({
            "id": "fail1",
            "siteId": "nas",
            "siteName": "Home NAS",
            "direction": "download",
            "localFolder": "C:\\Inbox",
            "remoteFolder": "/pub",
            "state": "failed",
            "files": 2,
            "filesFailed": 2,
            "problem": ""
        }),
        json!({
            "id": "done1",
            "siteId": "nas",
            "siteName": "Home NAS",
            "direction": "download",
            "localFolder": "C:\\Inbox",
            "remoteFolder": "/pub",
            "state": "done",
            "files": 1,
            "filesDone": 1,
            "pickedCount": 1,
            "picked": ["movie.mkv"]
        }),
    ];

    let mut s = Sites::default();
    assert_eq!(
        s.open("sites-transfers", &hello, std::slice::from_ref(&site))
            .unwrap()
            .0,
        "sites.get"
    );
    s.reply("sites.getResult", &json!({"enabled": true}));
    assert_eq!(s.next_command().unwrap().0, "sites.list");
    s.reply("sites.listResult", &json!({"sites": [site]}));
    assert_eq!(s.next_command().unwrap().0, "sites.transfer.list");
    s.reply(
        "sites.transfer.listResult",
        &json!({"transfers": transfers}),
    );

    // Verify rendering in wide, medium, and narrow layouts and both themes.
    let wide_hits = draw_hits(&mut s, WIDE, true);
    assert!(has_hit(&wide_hits, "sites.transfers"));
    assert!(has_hit(&wide_hits, "sites.tab:running"));
    assert!(has_hit(&wide_hits, "sites.tab:failed"));
    assert!(has_hit(&wide_hits, "sites.tab:done"));
    assert!(has_hit(&wide_hits, "sites.batch:get:run1"));
    assert!(has_hit(&wide_hits, "sites.batch:get:pause1"));

    for (bounds, dark) in [(MEDIUM, false), (NARROW, true)] {
        let hits = draw_hits(&mut s, bounds, dark);
        assert!(has_hit(&hits, "sites.transfers"));
        assert!(has_hit(&hits, "sites.tab:running"));
        assert!(has_hit(&hits, "sites.tab:failed"));
        assert!(has_hit(&hits, "sites.tab:done"));
        assert!(has_hit(&hits, "sites.batch:pause:run1"));
        assert!(has_hit(&hits, "sites.batch:cancel:run1"));
        assert!(has_hit(&hits, "sites.batch:schedule:run1"));
        assert!(has_hit(&hits, "sites.batch:resume:pause1"));
        assert!(has_hit(&hits, "sites.batch:schedule:pause1"));
    }

    // Per-row Pause and Schedule unlink.
    let pause = click(&mut s, MEDIUM, "sites.batch:pause:run1").unwrap();
    assert_eq!(
        pause,
        ("sites.transfer.pause".into(), json!({"id": "run1"}))
    );
    s.reply("sites.transfer.result", &json!({"ok": true}));
    assert_eq!(s.next_command().unwrap().0, "sites.transfer.list");
    s.reply(
        "sites.transfer.listResult",
        &json!({"transfers": transfers}),
    );

    let unlink = click(&mut s, MEDIUM, "sites.batch:schedule:pause1").unwrap();
    assert_eq!(
        unlink,
        (
            "sites.transfer.schedule".into(),
            json!({"id": "pause1", "wait": false})
        )
    );
    s.reply("sites.transfer.result", &json!({"ok": true}));
    assert_eq!(s.next_command().unwrap().0, "sites.transfer.list");
    s.reply(
        "sites.transfer.listResult",
        &json!({"transfers": transfers}),
    );

    // Per-row Cancel requires confirmation modal.
    assert!(click(&mut s, MEDIUM, "sites.batch:cancel:run1").is_none());
    assert!(s.modal());
    let cancel = click(&mut s, MEDIUM, "sites.confirm").unwrap();
    assert_eq!(
        cancel,
        ("sites.transfer.cancel".into(), json!({"id": "run1"}))
    );
    s.reply("sites.transfer.result", &json!({"ok": true}));
    assert_eq!(s.next_command().unwrap().0, "sites.transfer.list");
    s.reply(
        "sites.transfer.listResult",
        &json!({"transfers": transfers}),
    );

    // Expand batch detail with 1005 items: folder + running file + failed file + done files.
    let expand = click(&mut s, MEDIUM, "sites.batch:get:run1").unwrap();
    assert_eq!(expand, ("sites.transfer.get".into(), json!({"id": "run1"})));
    let mut items = vec![
        json!({"path": "sub", "isFolder": true, "state": "running", "size": 0}),
        json!({"path": "sub/a.bin", "isFolder": false, "state": "running", "size": 100}),
        json!({"path": "sub/b.bin", "isFolder": false, "state": "failed", "size": 200}),
    ];
    for i in 3..1005 {
        items.push(json!({"path": format!("sub/f{i}.bin"), "isFolder": false, "state": "done", "size": 10}));
    }
    s.reply(
        "sites.transfer.result",
        &json!({"ok": true, "transfer": transfers[0], "items": items}),
    );

    let hits = draw_hits(&mut s, MEDIUM, true);
    assert!(!has_hit(&hits, "sites.file:stopFile:0"));
    assert!(has_hit(&hits, "sites.file:stopFile:1"));
    assert!(has_hit(&hits, "sites.file:startFile:2"));

    let stop_file = click(&mut s, MEDIUM, "sites.file:stopFile:1").unwrap();
    assert_eq!(
        stop_file,
        (
            "sites.transfer.stopFile".into(),
            json!({"id": "run1", "path": "sub/a.bin"})
        )
    );
    s.reply("sites.transfer.result", &json!({"ok": true}));
    assert_eq!(s.next_command().unwrap().0, "sites.transfer.list");
    s.reply(
        "sites.transfer.listResult",
        &json!({"transfers": transfers}),
    );
    assert_eq!(s.next_command().unwrap().0, "sites.transfer.get");
    s.reply(
        "sites.transfer.result",
        &json!({"ok": true, "transfer": transfers[0], "items": items}),
    );

    // File paging: show more advances 500 -> 1000 -> 1005 without IPC.
    assert!(s.action("sites.batch:more:run1").is_none());
    assert!(s.action("sites.batch:more:run1").is_none());
    assert!(s.next_command().is_none());
    // Collapse detail.
    assert!(click(&mut s, MEDIUM, "sites.batch:get:run1").is_none());
    assert!(!has_hit(
        &draw_hits(&mut s, MEDIUM, true),
        "sites.file:stopFile:1"
    ));

    // Failed tab: empty problem must not offer Resume; Retry switches back to Running tab.
    assert!(click(&mut s, MEDIUM, "sites.tab:failed").is_none());
    let failed_hits = draw_hits(&mut s, MEDIUM, true);
    assert!(has_hit(&failed_hits, "sites.batch:retry:fail1"));
    assert!(has_hit(&failed_hits, "sites.batch:clear:fail1"));
    assert!(!has_hit(&failed_hits, "sites.batch:resume:fail1"));
    let retry = click(&mut s, MEDIUM, "sites.batch:retry:fail1").unwrap();
    assert_eq!(
        retry,
        ("sites.transfer.retry".into(), json!({"id": "fail1"}))
    );
    s.reply("sites.transfer.result", &json!({"ok": true}));
    assert_eq!(s.next_command().unwrap().0, "sites.transfer.list");
    s.reply(
        "sites.transfer.listResult",
        &json!({"transfers": transfers}),
    );
    // Running tab is active again.
    assert!(has_hit(
        &draw_hits(&mut s, MEDIUM, true),
        "sites.batch:pause:run1"
    ));

    // Done tab: Remove requires confirmation; Open and Open folder are offered on local Windows host.
    assert!(click(&mut s, MEDIUM, "sites.tab:done").is_none());
    let done_hits = draw_hits(&mut s, MEDIUM, true);
    assert!(has_hit(&done_hits, "sites.batch:open:done1"));
    assert!(has_hit(&done_hits, "sites.batch:reveal:done1"));
    assert!(has_hit(&done_hits, "sites.batch:clear:done1"));

    // Open single-picked download fetches Keep both renamed target before showing review dialog.
    let get_open = click(&mut s, MEDIUM, "sites.batch:open:done1").unwrap();
    assert_eq!(
        get_open,
        ("sites.transfer.get".into(), json!({"id": "done1"}))
    );
    s.reply(
        "sites.transfer.result",
        &json!({
            "ok": true,
            "transfer": transfers[3],
            "items": [{"path": "movie.mkv", "target": "movie (1).mkv", "state": "done"}]
        }),
    );
    assert!(s.modal());
    assert!(click(&mut s, MEDIUM, "sites.cancel").is_none());
    assert!(!s.modal());

    // Collapse drawer from sites-home: header stays rendered and discoverable away from any remote.
    assert!(click(&mut s, MEDIUM, "sites.transfers").is_none());
    let collapsed_hits = draw_hits(&mut s, MEDIUM, true);
    assert!(has_hit(&collapsed_hits, "sites.transfers"));
    assert!(!has_hit(&collapsed_hits, "sites.tab:running"));
    assert_eq!(
        click(&mut s, MEDIUM, "sites.transfers").unwrap().0,
        "sites.transfer.list"
    );
}

#[test]
fn g35_bulk_retry_clear_done_show_on_remote_and_fix_return_flows() {
    let hello = local_hello();
    let sftp = sftp_site("11111111111111111111111111111111");
    let drive = json!({
        "id": "drive",
        "name": "Drive",
        "kind": "drive",
        "revision": "11111111111111111111111111111111",
        "authorizationRevision": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "capabilities": ["signIn"],
        "signedIn": false,
        "signingIn": false
    });
    let transfers = vec![
        json!({
            "id": "f_key",
            "siteId": "nas",
            "siteName": "Home NAS",
            "direction": "download",
            "localFolder": "C:\\Inbox",
            "remoteFolder": "/docs",
            "state": "failed",
            "problem": "hostKeyNotAccepted",
            "files": 1,
            "filesFailed": 1,
            "pickedCount": 1,
            "picked": ["guide.pdf"]
        }),
        json!({
            "id": "f_oauth",
            "siteId": "drive",
            "siteName": "Drive",
            "direction": "download",
            "localFolder": "C:\\Inbox",
            "remoteFolder": "/shared",
            "state": "failed",
            "problem": "signInNeeded",
            "files": 1,
            "filesFailed": 1
        }),
        json!({
            "id": "done1",
            "siteId": "nas",
            "siteName": "Home NAS",
            "direction": "download",
            "localFolder": "C:\\Inbox",
            "remoteFolder": "/docs",
            "state": "done",
            "files": 1,
            "filesDone": 1,
            "pickedCount": 1,
            "picked": ["guide.pdf"]
        }),
        json!({
            "id": "canc1",
            "siteId": "nas",
            "siteName": "Home NAS",
            "direction": "download",
            "localFolder": "C:\\Inbox",
            "remoteFolder": "/docs",
            "state": "canceled",
            "files": 1
        }),
    ];

    let mut s = Sites::default();
    assert_eq!(
        s.open("sites-transfers", &hello, &[sftp.clone(), drive.clone()])
            .unwrap()
            .0,
        "sites.get"
    );
    s.reply("sites.getResult", &json!({"enabled": true}));
    assert_eq!(s.next_command().unwrap().0, "sites.list");
    s.reply(
        "sites.listResult",
        &json!({"sites": [sftp.clone(), drive.clone()]}),
    );
    assert_eq!(s.next_command().unwrap().0, "sites.transfer.list");
    s.reply(
        "sites.transfer.listResult",
        &json!({"transfers": transfers}),
    );

    // Bulk Retry all: confirms, refreshes list, retries eligible failed batches.
    assert!(click(&mut s, WIDE, "sites.tab:failed").is_none());
    assert!(click(&mut s, WIDE, "sites.bulk:retry").is_none());
    assert!(s.modal());
    assert_eq!(
        click(&mut s, WIDE, "sites.confirm").unwrap().0,
        "sites.transfer.list"
    );
    s.reply(
        "sites.transfer.listResult",
        &json!({"transfers": transfers}),
    );
    assert_eq!(
        s.next_command(),
        Some(("sites.transfer.retry".into(), json!({"id": "f_key"})))
    );
    s.reply("sites.transfer.result", &json!({"ok": true}));
    assert_eq!(s.next_command().unwrap().0, "sites.transfer.list");
    s.reply(
        "sites.transfer.listResult",
        &json!({"transfers": transfers}),
    );
    assert_eq!(
        s.next_command(),
        Some(("sites.transfer.retry".into(), json!({"id": "f_oauth"})))
    );
    s.reply("sites.transfer.result", &json!({"ok": true}));
    assert_eq!(s.next_command().unwrap().0, "sites.transfer.list");
    s.reply(
        "sites.transfer.listResult",
        &json!({"transfers": transfers}),
    );

    // Bulk Clear done: clears done1 and canc1 only, never failed batches.
    assert!(click(&mut s, WIDE, "sites.tab:done").is_none());
    assert!(click(&mut s, WIDE, "sites.bulk:clear").is_none());
    assert_eq!(
        click(&mut s, WIDE, "sites.confirm").unwrap().0,
        "sites.transfer.list"
    );
    s.reply(
        "sites.transfer.listResult",
        &json!({"transfers": transfers}),
    );
    assert_eq!(
        s.next_command(),
        Some(("sites.transfer.clear".into(), json!({"id": "done1"})))
    );
    s.reply("sites.transfer.result", &json!({"ok": true}));
    assert_eq!(s.next_command().unwrap().0, "sites.transfer.list");
    s.reply(
        "sites.transfer.listResult",
        &json!({"transfers": transfers}),
    );
    assert_eq!(
        s.next_command(),
        Some(("sites.transfer.clear".into(), json!({"id": "canc1"})))
    );
    s.reply("sites.transfer.result", &json!({"ok": true}));
    assert_eq!(s.next_command().unwrap().0, "sites.transfer.list");
    s.reply(
        "sites.transfer.listResult",
        &json!({"transfers": transfers}),
    );
    assert!(s.next_command().is_none());

    // Show on remote: validates endpoint, browses target folder, and collapses drawer.
    assert_eq!(
        click(&mut s, MEDIUM, "sites.batch:show:done1").unwrap().0,
        "sites.list"
    );
    s.reply(
        "sites.listResult",
        &json!({"sites": [sftp.clone(), drive.clone()]}),
    );
    let browse = s.next_command().unwrap();
    assert_eq!(browse.0, "sites.browse");
    assert_eq!(browse.1["path"], "/docs");
    assert_eq!(browse.1["refresh"], true);
    s.reply(
        "sites.browseResult",
        &json!({
            "ok": true,
            "path": "/docs",
            "listing": "l1",
            "total": 1,
            "items": [{"name": "guide.pdf", "size": 42}]
        }),
    );
    // Drain trailing sites.remember / sites.transfer.list.
    while let Some((cmd, _)) = s.next_command() {
        match cmd.as_str() {
            "sites.transfer.list" => s.reply(
                "sites.transfer.listResult",
                &json!({"transfers": transfers}),
            ),
            "sites.remember" => s.reply("sites.result", &json!({"ok": true, "site": sftp})),
            other => panic!("unexpected command {other}"),
        }
    }
    // Drawer collapsed after Show on remote landed.
    assert!(!has_hit(
        &draw_hits(&mut s, WIDE, true),
        "sites.tab:running"
    ));

    // A new authorization cannot resume a transfer pinned to the old one.
    assert_eq!(
        click(&mut s, WIDE, "sites.transfers").unwrap().0,
        "sites.transfer.list"
    );
    s.reply(
        "sites.transfer.listResult",
        &json!({"transfers": transfers}),
    );
    assert!(click(&mut s, WIDE, "sites.tab:failed").is_none());
    assert_eq!(
        click(&mut s, WIDE, "sites.batch:fix:f_oauth").unwrap().0,
        "sites.list"
    );
    s.reply(
        "sites.listResult",
        &json!({"sites": [sftp.clone(), drive.clone()]}),
    );
    let oauth_browse = s.next_command().unwrap();
    assert_eq!(oauth_browse.0, "sites.browse");
    assert_eq!(oauth_browse.1["id"], "drive");
    assert_eq!(oauth_browse.1["path"], "/shared");
    s.reply(
        "sites.browseResult",
        &json!({"ok": false, "problem": "signInNeeded"}),
    );
    assert!(s.modal());
    let start_oauth = click(&mut s, WIDE, "sites.oauthBrowser").unwrap();
    assert_eq!(start_oauth.0, "sites.signIn");
    s.set_oauth_launcher(|_| true);
    s.reply(
        "sites.signInResult",
        &json!({
            "ok": true,
            "url": "http://127.0.0.1:53682/auth?state=test-state-123",
            "sessionId": "0123456789abcdef0123456789abcdef"
        }),
    );
    let mut signed_drive = drive.clone();
    signed_drive["revision"] = json!("22222222222222222222222222222222");
    signed_drive["authorizationRevision"] = json!("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb");
    signed_drive["signedIn"] = json!(true);
    signed_drive["signingIn"] = json!(false);
    s.reply(
        "sites.changed",
        &json!({"sites": [sftp.clone(), signed_drive.clone()]}),
    );
    let oauth_test = s.next_command().unwrap();
    assert_eq!(oauth_test.0, "sites.test");
    s.reply("sites.result", &json!({"ok": true}));
    let oauth_re_browse = s.next_command().unwrap();
    assert_eq!(oauth_re_browse.0, "sites.browse");
    s.reply(
        "sites.browseResult",
        &json!({"ok": true, "path": "/shared", "listing": "o1", "total": 0, "items": []}),
    );
    while let Some((cmd, _)) = s.next_command() {
        match cmd.as_str() {
            "sites.transfer.list" => s.reply(
                "sites.transfer.listResult",
                &json!({"transfers": transfers}),
            ),
            "sites.remember" => s.reply("sites.result", &json!({"ok": true, "site": signed_drive})),
            other => panic!("unexpected command {other}"),
        }
    }
    assert!(!s.modal());
    assert!(s.next_command().is_none());

    // Failed tab -> Fix on hostKeyNotAccepted SFTP batch -> trust offered key -> confirm Retry.
    assert!(click(&mut s, WIDE, "sites.tab:failed").is_none());
    assert_eq!(
        click(&mut s, WIDE, "sites.batch:fix:f_key").unwrap().0,
        "sites.list"
    );
    s.reply(
        "sites.listResult",
        &json!({"sites": [sftp.clone(), signed_drive.clone()]}),
    );
    assert_eq!(s.next_command().unwrap().0, "sites.browse");
    let key = json!({
        "type": "ssh-ed25519",
        "fingerprint": "SHA256:C6bBiC9Vzr9QZtNlbgJ0d3eOboon8RfIQC6dAnnmnLw",
        "entry": "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAINDxRID8XFIjkgIjtqAl/qyZJTP/p3x/pT9RrPUFebO6"
    });
    s.reply(
        "sites.browseResult",
        &json!({"ok": false, "problem": "hostKeyNotAccepted"}),
    );
    let probe = s.next_command().unwrap();
    assert_eq!(probe.0, "sites.probe");
    s.reply("sites.probeResult", &json!({"ok": true, "keys": [key]}));
    assert!(s.modal());
    let trust = click(&mut s, WIDE, "sites.confirm").unwrap();
    assert_eq!(trust.0, "sites.trustSftpEndpoint");
    let mut trusted_sftp = sftp.clone();
    trusted_sftp["revision"] = json!("22222222222222222222222222222222");
    trusted_sftp["hostKeys"] = json!([key["entry"]]);
    s.reply("sites.result", &json!({"ok": true, "site": trusted_sftp}));
    assert_eq!(s.next_command().unwrap().0, "sites.list");
    s.reply(
        "sites.listResult",
        &json!({"sites": [trusted_sftp.clone(), drive.clone()]}),
    );
    let re_browse = s.next_command().unwrap();
    assert_eq!(re_browse.0, "sites.browse");
    assert_eq!(re_browse.1["path"], "/docs");
    s.reply(
        "sites.browseResult",
        &json!({"ok": true, "path": "/docs", "listing": "l2", "total": 0, "items": []}),
    );
    // Drain background transfer.list / remember queued during reopen before confirming Retry.
    while let Some((cmd, _)) = s.next_command() {
        match cmd.as_str() {
            "sites.transfer.list" => s.reply(
                "sites.transfer.listResult",
                &json!({"transfers": transfers}),
            ),
            "sites.remember" => s.reply("sites.result", &json!({"ok": true, "site": trusted_sftp})),
            other => panic!("unexpected command {other}"),
        }
    }
    // Fix completed -> drawer reopens and asks "Remote available. Retry transfer?".
    assert!(s.modal());
    let retry_after_fix = click(&mut s, WIDE, "sites.confirm").unwrap();
    assert_eq!(
        retry_after_fix,
        ("sites.transfer.retry".into(), json!({"id": "f_key"}))
    );
}
