#![cfg(windows)]

use inbound_desktop::sites::Sites;
use mdshared_text::Bitmap;
use mdshared_ui::gfx::{Gfx, Painter, Rect};
use serde_json::{Value, json};

const WIDE: Rect = Rect::new(0., 0., 1280., 800.);
const MEDIUM: Rect = Rect::new(0., 0., 900., 800.);
const NARROW: Rect = Rect::new(0., 0., 640., 800.);
const ULTRA_SHORT: Rect = Rect::new(0., 0., 1280., 420.);
const COMPACT_SHORT: Rect = Rect::new(0., 0., 1280., 460.);
const MID_SHORT: Rect = Rect::new(0., 0., 1280., 520.);

fn draw_hits(sites: &mut Sites, bounds: Rect, dark: bool) -> Vec<(Rect, String)> {
    let mut bitmap = Bitmap::new(bounds.w.max(1.) as u32, bounds.h.max(1.) as u32);
    let mut gfx = Gfx::new();
    let mut painter = Painter::new(&mut bitmap, &mut gfx, 1.);
    let mut hits = Vec::new();
    sites.draw(&mut painter, bounds, dark, &mut |rect, id| {
        assert!(
            rect.w > 0. && rect.h > 0.,
            "rendered hit `{id}` had empty rect {rect:?} in {bounds:?}"
        );
        hits.push((rect, id.to_owned()));
    });
    hits
}

fn find_hit<'a>(hits: &'a [(Rect, String)], id: &str) -> Option<&'a (Rect, String)> {
    hits.iter().find(|(_, hit)| hit == id)
}

fn has_hit(hits: &[(Rect, String)], id: &str) -> bool {
    find_hit(hits, id).is_some()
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

fn managed_hello() -> Value {
    json!({
        "managed": true,
        "serverName": "Studio",
        "hostKind": "linux",
        "capabilities": [
            "sites",
            "sitesReviewGuard",
            "sitesSafeSingleDownload",
            "sitesDeleteFiles",
            "sitesRemoteCopy",
            "folders"
        ]
    })
}

fn local_hello() -> Value {
    json!({
        "hostKind": "windows",
        "capabilities": [
            "sites",
            "sitesReviewGuard",
            "sitesSafeSingleDownload",
            "sitesDeleteFiles",
            "sitesRemoteCopy",
            "folderPicker",
            "folders"
        ]
    })
}

fn sftp_site(id: &str, name: &str, path: &str, local_folder: &str) -> Value {
    json!({
        "id": id,
        "name": name,
        "kind": "sftp",
        "host": format!("{id}.example.invalid"),
        "port": 22,
        "user": "ops",
        "encrypted": true,
        "revision": "11111111111111111111111111111111",
        "authorizationRevision": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "lastFolder": path,
        "localFolder": local_folder,
        "capabilities": ["newFolder", "hostKey"]
    })
}

fn open_two_pane_remote(
    hello: &Value,
    sites: &[Value],
    target_id: &str,
    path: &str,
    remote_items: Vec<Value>,
    remote_total: usize,
    local_items: Vec<Value>,
    local_total_truncated: bool,
) -> Sites {
    let mut s = Sites::default();
    let cmd = s
        .open(&format!("remote:{target_id}"), hello, sites)
        .unwrap();
    assert_eq!(cmd.0, "sites.list");
    s.reply("sites.listResult", &json!({"sites": sites}));
    let browse = s.next_command().unwrap();
    assert_eq!(browse.0, "sites.browse");
    s.reply(
        "sites.browseResult",
        &json!({
            "ok": true,
            "path": path,
            "listing": "rev-1",
            "total": remote_total,
            "items": remote_items
        }),
    );
    assert_eq!(s.next_command().unwrap().0, "sites.transfer.list");
    s.reply("sites.transfer.listResult", &json!({"transfers": []}));

    // Enable Two panes and load the left pane via Host folders.browse (no local disk probe).
    assert!(s.action("sites.two").is_none());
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
fn truncated_pc_listing_does_not_show_linked_folder_badges() {
    let paint = |hint: &str| {
        let mut s = open_two_pane_remote(
            &managed_hello(),
            &[sftp_site("nas", "Home NAS", "/pub", "/elsewhere")],
            "nas",
            "/pub",
            vec![json!({"name":"file.txt","here":hint,"size":10})],
            1,
            vec![],
            true,
        );
        let mut bitmap = Bitmap::new(WIDE.w as u32, WIDE.h as u32);
        let mut gfx = Gfx::new();
        let mut painter = Painter::new(&mut bitmap, &mut gfx, 1.);
        let mut seen = false;
        s.draw(&mut painter, WIDE, true, &mut |_, id| {
            seen |= id == "sites.pick:0"
        });
        assert!(seen);
        bitmap.pixels
    };
    assert!(paint("olderHere") == paint("same"));
}

#[test]
fn breadcrumbs_overflow_scroll_unicode_ancestors_and_current_segment_inert() {
    let deep = "/ş/ş/猫/archive/releases/2026/december/final";
    let site = sftp_site("nas", "Home NAS", deep, "/work");
    let mut s = open_two_pane_remote(
        &managed_hello(),
        std::slice::from_ref(&site),
        "nas",
        deep,
        vec![
            json!({"name": "build.tar.zst", "isFolder": false, "size": 4096, "modified": "2026-12-16T00:00:00Z"}),
        ],
        2,
        vec![],
        false,
    );

    // Narrow two-pane width forces breadcrumb overflow with scroll controls.
    let narrow_hits = draw_hits(&mut s, NARROW, true);
    assert!(has_hit(&narrow_hits, "sites.crumb:left"));
    assert!(
        !has_hit(&narrow_hits, "sites.crumb:8"),
        "current folder segment must not be emitted as a clickable breadcrumb"
    );
    // Selecting a row then sending the current folder crumb directly must be a no-op.
    assert!(click(&mut s, WIDE, "sites.pick:0").is_none());
    assert!(s.action("sites.crumb:8").is_none());
    // Selection still drives G34 delete without any stray browse.
    let count = click(&mut s, WIDE, "sites.delete").unwrap();
    assert_eq!(count.0, "sites.count");
    assert!(s.action("sites.cancel").is_none());

    // Scroll breadcrumbs left in narrow width until ancestor crumb:2 ("/ş/ş") is visible, then click it.
    let mut scrolled = false;
    for _ in 0..32 {
        let hits = draw_hits(&mut s, NARROW, true);
        if has_hit(&hits, "sites.crumb:2") {
            let browse = click(&mut s, NARROW, "sites.crumb:2").unwrap();
            assert_eq!(browse.0, "sites.browse");
            assert_eq!(browse.1["path"], "/ş/ş");
            scrolled = true;
            break;
        }
        assert!(click(&mut s, NARROW, "sites.crumb:left").is_none());
    }
    assert!(scrolled, "expected scroll-left to reveal ancestor crumb:2");

    // Load page 1 then page 2 at /ş/ş and confirm pagination keeps ancestor crumbs valid after redraw.
    s.reply(
        "sites.browseResult",
        &json!({
            "ok": true,
            "path": "/ş/ş",
            "listing": "rev-2",
            "total": 2,
            "items": [{"name": "a.bin", "isFolder": false, "size": 10}]
        }),
    );
    assert_eq!(s.next_command().unwrap().0, "sites.remember");
    s.reply("sites.result", &json!({"ok": true, "site": site}));
    let more = click(&mut s, WIDE, "sites.more").unwrap();
    assert_eq!(more.0, "sites.browse");
    assert_eq!(more.1["offset"], 1);
    s.reply(
        "sites.browseResult",
        &json!({
            "ok": true,
            "path": "/ş/ş",
            "offset": 1,
            "listing": "rev-2",
            "total": 2,
            "items": [{"name": "b.bin", "isFolder": false, "size": 20}]
        }),
    );
    let hits = draw_hits(&mut s, WIDE, false);
    assert!(has_hit(&hits, "sites.crumb:0"));
    assert!(has_hit(&hits, "sites.crumb:1"));
    assert!(!has_hit(&hits, "sites.crumb:2"));
    let root = click(&mut s, WIDE, "sites.crumb:0").unwrap();
    assert_eq!(root.0, "sites.browse");
    assert_eq!(root.1["path"], "/");
}

#[test]
fn trouble_band_stays_clipped_with_transfers_drawer_and_allows_escape_via_up_and_crumbs() {
    let site = sftp_site("nas", "Home NAS", "/pub", "/work");
    let mut s = open_two_pane_remote(
        &managed_hello(),
        std::slice::from_ref(&site),
        "nas",
        "/pub",
        vec![
            json!({"name": "broken", "isFolder": true}),
            json!({"name": "keep.txt", "isFolder": false, "size": 128}),
        ],
        2,
        vec![json!({"name": "local.txt", "isFolder": false, "size": 64})],
        false,
    );

    // Expand Transfers drawer (G35) while browsing two panes, then open broken subfolder.
    let list_transfers = click(&mut s, WIDE, "sites.transfers").unwrap();
    assert_eq!(list_transfers.0, "sites.transfer.list");
    s.reply(
        "sites.transfer.listResult",
        &json!({
            "transfers": [{
                "id": "t1",
                "siteId": "nas",
                "siteName": "Home NAS",
                "direction": "download",
                "remoteFolder": "/pub",
                "localFolder": "/work",
                "state": "running",
                "files": 1,
                "filesRunning": 1,
                "bytes": 1024,
                "bytesDone": 512,
                "speed": 64
            }]
        }),
    );

    let open_broken = click(&mut s, WIDE, "sites.dir:0").unwrap();
    assert_eq!(open_broken.0, "sites.browse");
    assert_eq!(open_broken.1["path"], "/pub/broken");
    // While loading, draw must succeed cleanly at both WIDE and ultra-short heights.
    let loading_hits = draw_hits(&mut s, ULTRA_SHORT, true);
    assert!(!has_hit(&loading_hits, "sites.pick:1"));
    assert!(!has_hit(&loading_hits, "sites.retryBrowse"));

    // Fail the subfolder browse with cantReach.
    s.reply(
        "sites.browseResult",
        &json!({"ok": false, "problem": "cantReach", "message": "Timed out connecting to host."}),
    );
    // Ultra-short height draws cleanly with no empty rects and no overflow onto Transfers drawer.
    let ultra_hits = draw_hits(&mut s, ULTRA_SHORT, true);
    assert!(has_hit(&ultra_hits, "sites.tab:running"));
    assert!(!has_hit(&ultra_hits, "sites.pick:1"));
    // Compact (single-row fallback) and mid-short (compact two-row) keep Retry/Fix clickable above drawer.
    for bounds in [COMPACT_SHORT, MID_SHORT, WIDE] {
        let hits = draw_hits(&mut s, bounds, true);
        let retry_rect = find_hit(&hits, "sites.retryBrowse")
            .unwrap_or_else(|| panic!("missing Retry now at {bounds:?}"))
            .0;
        let fix_rect = find_hit(&hits, "sites.fixBrowse")
            .unwrap_or_else(|| panic!("missing Edit remote at {bounds:?}"))
            .0;
        let tab_rect = find_hit(&hits, "sites.tab:running")
            .expect("missing expanded Transfers tab")
            .0;
        assert!(
            retry_rect.bottom() < tab_rect.y && fix_rect.bottom() < tab_rect.y,
            "trouble band overflowed onto Transfers drawer at {bounds:?}: retry={retry_rect:?}, fix={fix_rect:?}, tab={tab_rect:?}"
        );
        assert!(
            !has_hit(&hits, "sites.pick:1"),
            "old folder rows must not remain selectable on failed child browse"
        );
        // Ancestor breadcrumbs and Up remain actionable in trouble state so user is never trapped.
        assert!(has_hit(&hits, "sites.crumb:0"));
        assert!(has_hit(&hits, "sites.crumb:1"));
        assert!(!has_hit(&hits, "sites.crumb:2"));
        assert!(has_hit(&hits, "sites.up"));
        assert!(has_hit(&hits, "sites.path"));
    }

    // Retry now replays the exact failed child read.
    assert_eq!(
        click(&mut s, WIDE, "sites.retryBrowse").unwrap(),
        open_broken
    );
    s.reply(
        "sites.browseResult",
        &json!({"ok": false, "problem": "cantReach", "message": "Still unreachable."}),
    );

    // Clicking Up escapes the failed subfolder back to /pub.
    let up = click(&mut s, WIDE, "sites.up").unwrap();
    assert_eq!(up.0, "sites.browse");
    assert_eq!(up.1["path"], "/pub");
    s.reply(
        "sites.browseResult",
        &json!({
            "ok": true,
            "path": "/pub",
            "listing": "rev-3",
            "total": 2,
            "items": [
                {"name": "broken", "isFolder": true},
                {"name": "keep.txt", "isFolder": false, "size": 128}
            ]
        }),
    );
    let recovered = draw_hits(&mut s, WIDE, true);
    assert!(!has_hit(&recovered, "sites.retryBrowse"));
    assert!(has_hit(&recovered, "sites.pick:1"));

    // Repeat with ancestor breadcrumb escape after a failure on /pub/broken.
    assert_eq!(
        click(&mut s, WIDE, "sites.dir:0").unwrap().1["path"],
        "/pub/broken"
    );
    s.reply(
        "sites.browseResult",
        &json!({"ok": false, "problem": "permissionDenied", "message": "Access denied."}),
    );
    let crumb_escape = click(&mut s, MEDIUM, "sites.crumb:1").unwrap();
    assert_eq!(crumb_escape.0, "sites.browse");
    assert_eq!(crumb_escape.1["path"], "/pub");
}

#[test]
fn two_pane_filters_and_second_remote_gate_hidden_rows_and_g34_conflict_review() {
    let right = sftp_site("right", "Oracle", "/pub", r"C:\Downloads");
    let left = sftp_site("left", "MiniPC", "/mirror", "");
    let sites = [right.clone(), left.clone()];
    let mut s = open_two_pane_remote(
        &managed_hello(),
        &sites,
        "right",
        "/pub",
        vec![
            json!({"name": "same.txt", "isFolder": false, "size": 100, "modified": "2026-12-15T10:00:00Z", "here": "same"}),
            json!({"name": "newer.bin", "isFolder": false, "size": 200, "modified": "2026-12-15T12:00:00Z", "here": "olderHere"}),
            json!({"name": "only-remote.txt", "isFolder": false, "size": 300, "modified": "2026-12-15T10:00:00Z", "here": "notHere"}),
        ],
        3,
        vec![
            json!({"name": "same.txt", "isFolder": false, "size": 100, "modified": "2026-12-15T10:00:00Z"}),
            json!({"name": "newer.bin", "isFolder": false, "size": 150, "modified": "2026-12-15T08:00:00Z"}),
            json!({"name": "only-local.txt", "isFolder": false, "size": 50, "modified": "2026-12-15T10:00:00Z"}),
            json!({"name": "local-dir", "isFolder": true, "path": "/work/local-dir"}),
        ],
        false,
    );

    // Apply "Diff only" filter: same.txt and local-dir are hidden in the left pane.
    assert!(click(&mut s, WIDE, "sites.filter:diff").is_none());
    let diff_hits = draw_hits(&mut s, WIDE, true);
    // host_folder keeps folders first then files in Host order:
    // 0 = local-dir (folder), 1 = same.txt, 2 = newer.bin, 3 = only-local.txt.
    assert!(!has_hit(&diff_hits, "sites.lpick:0"));
    assert!(!has_hit(&diff_hits, "sites.ldir:0"));
    assert!(!has_hit(&diff_hits, "sites.lpick:1"));
    assert!(has_hit(&diff_hits, "sites.lpick:2"));
    assert!(has_hit(&diff_hits, "sites.lpick:3"));
    // Direct actions on hidden left-pane rows must be blocked so hidden files cannot enter G34 Upload.
    assert!(s.action("sites.lpick:1").is_none());
    assert!(s.action("sites.ldir:0").is_none());
    assert!(s.action("sites.upload").is_none() && !s.modal());

    // Selecting the visible differing file opens G34 upload conflict review for newer.bin only.
    assert!(click(&mut s, WIDE, "sites.lpick:2").is_none());
    assert!(click(&mut s, WIDE, "sites.upload").is_none());
    assert!(s.modal());
    let conflict_hits = draw_hits(&mut s, WIDE, true);
    assert!(has_hit(&conflict_hits, "sites.skip"));
    assert!(has_hit(&conflict_hits, "sites.replace"));
    assert!(has_hit(&conflict_hits, "sites.keepBoth"));
    assert!(click(&mut s, WIDE, "sites.cancel").is_none());
    assert!(!s.modal());

    // Pull newer opens G34 download conflict review for newer.bin without starting a transfer yet.
    assert!(click(&mut s, WIDE, "sites.pullNewer").is_none());
    assert!(s.modal());
    assert!(click(&mut s, WIDE, "sites.cancel").is_none());

    // Switch left pane to a second remote ("left") while right has localFolder set.
    assert!(click(&mut s, WIDE, "sites.second").is_none());
    assert!(s.modal());
    let left_list = click(&mut s, WIDE, "sites.left:left").unwrap();
    assert_eq!(left_list.0, "sites.list");
    s.reply("sites.listResult", &json!({"sites": sites}));
    let left_browse = s.next_command().unwrap();
    assert_eq!(left_browse.0, "sites.browse");
    assert_eq!(left_browse.1["id"], "left");

    // While the second remote is still loading, right pane must NOT expose PC "sort:here".
    let loading_second_hits = draw_hits(&mut s, WIDE, true);
    assert!(
        !has_hit(&loading_second_hits, "sites.sort:here"),
        "two-remote mode must never expose PC localFolder sort:here"
    );

    // Fail second remote browse: still must not fall back to PC sort:here.
    s.reply(
        "sites.browseResult",
        &json!({"ok": false, "problem": "cantReach", "message": "Left unreachable"}),
    );
    let failed_second_hits = draw_hits(&mut s, WIDE, true);
    assert!(!has_hit(&failed_second_hits, "sites.sort:here"));

    // Refresh and load the second remote.
    let retry_left = click(&mut s, WIDE, "sites.leftRefresh").unwrap();
    assert_eq!(retry_left.0, "sites.browse");
    assert_eq!(retry_left.1["id"], "left");
    s.reply(
        "sites.browseResult",
        &json!({
            "ok": true,
            "path": "/mirror",
            "listing": "left-1",
            "total": 2,
            "items": [
                {"name": "same.txt", "isFolder": false, "size": 100, "modified": "2026-12-15T10:00:00Z"},
                {"name": "left-only.txt", "isFolder": false, "size": 40, "modified": "2026-12-15T11:00:00Z"}
            ]
        }),
    );
    let two_remote_hits = draw_hits(&mut s, WIDE, true);
    assert!(!has_hit(&two_remote_hits, "sites.sort:here"));
    // Under Diff only, same.txt (index 1 after sort: left-only.txt=0, same.txt=1) is hidden.
    assert!(has_hit(&two_remote_hits, "sites.lpick:0"));
    assert!(!has_hit(&two_remote_hits, "sites.lpick:1"));
    assert!(s.action("sites.lpick:1").is_none());
    assert!(s.action("sites.toRight").is_none() && !s.modal());

    // Selecting visible left-only.txt enables toRight copy review.
    assert!(click(&mut s, WIDE, "sites.lpick:0").is_none());
    assert!(click(&mut s, WIDE, "sites.toRight").is_none());
    assert!(s.modal());
    let copy_cmd = click(&mut s, WIDE, "sites.continue").unwrap();
    assert_eq!(copy_cmd.0, "sites.transfer.start");
    assert_eq!(copy_cmd.1["direction"], "between");
    assert_eq!(copy_cmd.1["siteId"], "left");
    assert_eq!(copy_cmd.1["targetSiteId"], "right");
    assert_eq!(copy_cmd.1["names"][0]["name"], "left-only.txt");
}

#[test]
fn remote_only_here_column_and_background_here_coexist_with_g34_and_g35() {
    let site = sftp_site("nas", "Home NAS", "/pub", r"C:\Downloads");
    let mut s = Sites::default();
    assert_eq!(
        s.open("remote:nas", &local_hello(), std::slice::from_ref(&site))
            .unwrap()
            .0,
        "sites.list"
    );
    s.reply("sites.listResult", &json!({"sites": [site.clone()]}));
    assert_eq!(s.next_command().unwrap().0, "sites.browse");
    s.reply(
        "sites.browseResult",
        &json!({
            "ok": true,
            "path": "/pub",
            "listing": "rev-1",
            "total": 3,
            "items": [
                {"name": "photos", "isFolder": true, "here": "folderHere"},
                {"name": "a.zip", "isFolder": false, "size": 100, "here": "same"},
                {"name": "b.zip", "isFolder": false, "size": 200, "here": "notHere"}
            ]
        }),
    );
    assert_eq!(s.next_command().unwrap().0, "sites.transfer.list");
    s.reply(
        "sites.transfer.listResult",
        &json!({
            "transfers": [{
                "id": "done-1",
                "siteId": "nas",
                "siteName": "Home NAS",
                "direction": "download",
                "remoteFolder": "/pub",
                "localFolder": r"C:\Downloads",
                "state": "done",
                "files": 1,
                "filesDone": 1,
                "bytes": 100,
                "bytesDone": 100,
                "picked": ["a.zip"],
                "pickedCount": 1
            }]
        }),
    );

    // Remote-only mode with linked localFolder exposes "sort:here" and queues background sites.here.
    let remote_only_hits = draw_hits(&mut s, WIDE, true);
    assert!(has_hit(&remote_only_hits, "sites.sort:here"));
    let here_cmd = s.next_command().unwrap();
    assert_eq!(here_cmd.0, "sites.here");
    assert_eq!(here_cmd.1["names"], json!(["photos"]));

    // While sites.here is in flight (separate slot), foreground G34/G35 actions remain usable!
    assert!(click(&mut s, WIDE, "sites.sort:here").is_none());
    // Sorted by here asc: folder photos(0), notHere b.zip(2), same a.zip(1).
    let sorted_hits = draw_hits(&mut s, WIDE, true);
    let pick_b = find_hit(&sorted_hits, "sites.pick:2").unwrap().0;
    let pick_a = find_hit(&sorted_hits, "sites.pick:1").unwrap().0;
    assert!(
        pick_b.y < pick_a.y,
        "expected notHere (b.zip) above same (a.zip) when sorted by here ascending"
    );
    // Select b.zip and trigger G34 Delete count while sites.here is still in flight.
    assert!(click(&mut s, WIDE, "sites.pick:2").is_none());
    let count = click(&mut s, WIDE, "sites.delete").unwrap();
    assert_eq!(count.0, "sites.count");
    assert_eq!(count.1["items"][0]["name"], "b.zip");
    assert!(s.action("sites.cancel").is_none());

    // Background sites.here reply updates photos without clobbering selection or queuing mutations.
    s.here_reply(
        "sites.hereResult",
        &json!({"ok": true, "path": "/pub", "folders": [{"name": "photos", "here": "someOfIt"}]}),
    );
    assert!(s.next_command().is_none());

    // G35 Transfers drawer Show on remote works cleanly from Remote-only mode and clears stale trouble.
    let list_again = click(&mut s, WIDE, "sites.transfers").unwrap();
    assert_eq!(list_again.0, "sites.transfer.list");
    s.reply(
        "sites.transfer.listResult",
        &json!({
            "transfers": [{
                "id": "done-1",
                "siteId": "nas",
                "siteName": "Home NAS",
                "direction": "download",
                "remoteFolder": "/pub",
                "localFolder": r"C:\Downloads",
                "state": "done",
                "files": 1,
                "filesDone": 1,
                "bytes": 100,
                "bytesDone": 100,
                "picked": ["a.zip"],
                "pickedCount": 1
            }]
        }),
    );
    assert!(click(&mut s, MEDIUM, "sites.tab:done").is_none());
    let show_list = click(&mut s, MEDIUM, "sites.batch:show:done-1").unwrap();
    assert_eq!(show_list.0, "sites.list");
    s.reply("sites.listResult", &json!({"sites": [site]}));
    let show_browse = s.next_command().unwrap();
    assert_eq!(show_browse.0, "sites.browse");
    assert_eq!(show_browse.1["path"], "/pub");
    s.reply(
        "sites.browseResult",
        &json!({
            "ok": true,
            "path": "/pub",
            "listing": "rev-2",
            "total": 2,
            "items": [
                {"name": "a.zip", "isFolder": false, "size": 100, "here": "same"},
                {"name": "b.zip", "isFolder": false, "size": 200, "here": "notHere"}
            ]
        }),
    );
    // Show on remote collapses the transfers bar and selects a.zip so G34 Delete targets a.zip.
    assert_eq!(s.next_command().unwrap().0, "sites.transfer.list");
    s.reply("sites.transfer.listResult", &json!({"transfers": []}));
    let after_show_hits = draw_hits(&mut s, WIDE, true);
    assert!(!has_hit(&after_show_hits, "sites.tab:done"));
    let count_shown = click(&mut s, WIDE, "sites.delete").unwrap();
    assert_eq!(count_shown.0, "sites.count");
    assert_eq!(count_shown.1["items"][0]["name"], "a.zip");
}

fn draw_hits_scaled(
    sites: &mut Sites,
    bounds: Rect,
    scale: f32,
    dark: bool,
) -> Vec<(Rect, String)> {
    let mut bitmap = Bitmap::new(
        (bounds.w * scale).ceil().max(1.) as u32,
        (bounds.h * scale).ceil().max(1.) as u32,
    );
    let mut gfx = Gfx::new();
    let mut painter = Painter::new(&mut bitmap, &mut gfx, scale);
    let mut hits = Vec::new();
    sites.draw(&mut painter, bounds, dark, &mut |rect, id| {
        assert!(
            rect.w > 0. && rect.h > 0.,
            "rendered hit `{id}` had empty rect {rect:?} at scale {scale}"
        );
        hits.push((rect, id.to_owned()));
    });
    hits
}

#[test]
fn trouble_header_clearance_at_150_dpi_and_fix_flows_never_auto_trust() {
    let hello = local_hello();
    // 1. Local Windows host: "Already on this PC" two-line column header adds 4px header_extra.
    //    Verify the trouble band clears the column header completely in dark/light and 100%/150%.
    let sftp = sftp_site("nas", "Home NAS", "", r"C:\Downloads");
    let mut s = Sites::default();
    assert_eq!(
        s.open("remote:nas", &hello, std::slice::from_ref(&sftp))
            .unwrap()
            .0,
        "sites.list"
    );
    s.reply("sites.listResult", &json!({"sites": [sftp.clone()]}));
    let first_browse = s.next_command().unwrap();
    assert_eq!(first_browse.0, "sites.browse");
    assert_eq!(first_browse.1["path"], "");
    // Empty initial lastFolder loading band renders cleanly at 100% and 150%.
    for scale in [1.0, 1.5] {
        let hits = draw_hits_scaled(&mut s, WIDE, scale, false);
        assert!(!has_hit(&hits, "sites.retryBrowse"));
    }

    // Fail with hostKeyNotAccepted on SFTP: cancel probe, then verify trouble header clearance + Fix.
    s.reply(
        "sites.browseResult",
        &json!({"ok": false, "problem": "hostKeyNotAccepted", "message": "Host key not trusted."}),
    );
    // Drain the automatic sites.probe so the trouble band is visible.
    assert_eq!(s.next_command().unwrap().0, "sites.probe");
    s.reply(
        "sites.probeResult",
        &json!({"ok": false, "message": "cancelled"}),
    );
    for (scale, dark) in [(1.0, true), (1.5, false)] {
        let hits = draw_hits_scaled(&mut s, WIDE, scale, dark);
        let sort_name = find_hit(&hits, "sites.sort:name").unwrap().0;
        let retry = find_hit(&hits, "sites.retryBrowse").unwrap().0;
        let fix = find_hit(&hits, "sites.fixBrowse").unwrap().0;
        assert!(
            retry.y > sort_name.bottom() && fix.y > sort_name.bottom(),
            "trouble band overlapped two-line column header at scale {scale}: header={sort_name:?}, retry={retry:?}, fix={fix:?}"
        );
    }
    // Fix on hostKeyChanged re-runs browse (to re-open trust review), never auto-accepts.
    let fix_key = click(&mut s, WIDE, "sites.fixBrowse").unwrap();
    assert_eq!(fix_key.0, "sites.browse");
    s.reply(
        "sites.browseResult",
        &json!({"ok": false, "problem": "cantReach"}),
    );
    // Saved site cantReach -> Edit remote requests sites.kinds.
    let fix_edit = click(&mut s, WIDE, "sites.fixBrowse").unwrap();
    assert_eq!(fix_edit.0, "sites.kinds");
    s.reply("sites.kindsResult", &json!({"kinds": []}));

    // 2. Unsaved remote with passwordNeeded -> Fix opens password dialog.
    let mut unsaved = sftp_site("tmp", "Temp", "/pub", "");
    unsaved["unsaved"] = json!(true);
    let mut u = Sites::default();
    u.open("remote:tmp", &hello, std::slice::from_ref(&unsaved))
        .unwrap();
    u.reply("sites.listResult", &json!({"sites": [unsaved]}));
    assert_eq!(u.next_command().unwrap().0, "sites.browse");
    u.reply(
        "sites.browseResult",
        &json!({"ok": false, "problem": "passwordNeeded", "message": "Password needed."}),
    );
    assert!(u.modal());
    assert!(u.action("sites.cancel").is_none());
    assert!(!u.modal());
    assert!(click(&mut u, WIDE, "sites.fixBrowse").is_none());
    assert!(u.modal());

    // 3. Cloud remote with signInNeeded -> Fix opens OAuth sign-in prompt.
    let drive = json!({
        "id": "drive",
        "name": "Drive",
        "kind": "drive",
        "encrypted": true,
        "revision": "22222222222222222222222222222222",
        "lastFolder": "/shared",
        "capabilities": ["signIn"]
    });
    let mut d = Sites::default();
    d.open("remote:drive", &hello, std::slice::from_ref(&drive))
        .unwrap();
    d.reply("sites.listResult", &json!({"sites": [drive]}));
    assert_eq!(d.next_command().unwrap().0, "sites.browse");
    d.reply(
        "sites.browseResult",
        &json!({"ok": false, "problem": "signInNeeded", "message": "Sign in required."}),
    );
    assert!(d.modal());
    assert!(d.action("sites.cancel").is_none());
    assert!(!d.modal());
    assert!(click(&mut d, WIDE, "sites.fixBrowse").is_none());
    assert!(d.modal());
}
