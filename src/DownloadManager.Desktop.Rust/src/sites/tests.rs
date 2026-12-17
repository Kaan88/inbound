use super::*;
use mdshared_text::Bitmap;
use mdshared_ui::gfx::Gfx;

#[test]
fn keyboard_modality_does_not_focus_remote_cards_or_review_cancel() {
    let _keyboard = crate::feedback::Feedback::default().scope(true);
    let mut gfx = Gfx::new();
    let mut draw = |s: &mut Sites| {
        let mut bitmap = Bitmap::new(900, 600);
        let mut hits = Vec::new();
        s.draw(
            &mut Painter::new(&mut bitmap, &mut gfx, 1.),
            Rect::new(0., 0., 900., 600.),
            true,
            &mut |r, id| hits.push((r, id.to_owned())),
        );
        (bitmap, hits)
    };
    fn pixel(bitmap: &Bitmap, x: f32, y: f32) -> &[u8] {
        let i = (y.round() as usize * bitmap.width as usize + x.round() as usize) * 4;
        &bitmap.pixels[i..i + 4]
    }

    let mut kinds = listing();
    kinds.dialog = Dialog::Kinds;
    kinds.kinds = vec![json!({"kind":"sftp"}), json!({"kind":"ftp"})];
    let (image, hits) = draw(&mut kinds);
    let card = |id: &str| {
        hits.iter()
            .find(|(r, key)| key == id && r.h > 50.)
            .unwrap()
            .0
    };
    let first = card("sites.kind:0");
    let second = card("sites.kind:1");
    // Compare the straight top edges, away from the glyphs and rounded corners.
    assert_ne!(
        pixel(&image, first.cx(), first.y),
        pixel(&image, first.cx(), first.y + 3.)
    );
    assert_eq!(
        pixel(&image, first.cx(), first.y),
        pixel(&image, second.cx(), second.y)
    );

    let mut review = listing();
    review.action("sites.pick:0");
    review.action("sites.delete");
    let (image, hits) = draw(&mut review);
    let cancel = hits
        .iter()
        .find(|(r, id)| id == "sites.cancel" && r.w > 40.)
        .unwrap()
        .0;
    let background = pixel(&image, cancel.cx(), cancel.bottom() + 6.);
    for dy in 1..=4 {
        assert_eq!(
            pixel(&image, cancel.cx(), cancel.bottom() + dy as f32),
            background
        );
    }
}

#[test]
fn modal_hits_are_isolated_and_long_confirmation_is_paged() {
    let mut s = listing();
    let mut gfx = Gfx::new();
    let mut bitmap = Bitmap::new(900, 600);
    let mut p = Painter::new(&mut bitmap, &mut gfx, 1.0);
    let mut draw = |s: &mut Sites| {
        let mut hits = Vec::new();
        s.draw(&mut p, Rect::new(0., 0., 900., 600.), true, &mut |_, id| {
            hits.push(id.to_owned())
        });
        hits
    };
    assert!(draw(&mut s).iter().any(|id| id == "sites.pick:0"));
    s.action("sites.pick:0");
    s.action("sites.delete");
    s.reply(
        "sites.countResult",
        &json!({"ok":true,"files":1,"folders":0,"missing":0,"bytes":12}),
    );
    s.confirm.as_mut().unwrap().lines.push("A".repeat(1200));
    let hits = draw(&mut s);
    assert!(
        hits.iter()
            .all(|id| matches!(id.as_str(), "sites.forward" | "sites.cancel"))
    );
    assert!(hits.iter().any(|id| id == "sites.forward"));
    while s.page < s.last_page {
        s.action("sites.forward");
        draw(&mut s);
    }
    assert!(draw(&mut s).iter().any(|id| id == "sites.confirm"));
    s.action("sites.cancel");
    assert!(s.next_command().is_none());
}
fn hello() -> Value {
    json!({"hostKind":"windows","capabilities":["sites","folderPicker","sitesRemoteCopy","sitesSafeSingleDownload","sitesDeleteFiles","sitesReviewGuard"]})
}
fn server() -> Value {
    json!({"id":"a","revision":"11111111111111111111111111111111","name":"NAS","host":"nas.example","port":22,"kind":"sftp","capabilities":["hostKey","newFolder"],"lastFolder":"/pub"})
}
fn listing() -> Sites {
    let mut s = Sites::default();
    assert_eq!(
        s.open("remote:a", &hello(), &[server()]).unwrap().0,
        "sites.list"
    );
    s.reply("sites.listResult", &json!({"sites":[server()]}));
    let cmd = s.next_command().unwrap();
    assert_eq!(cmd.0, "sites.browse");
    assert_eq!(cmd.1["path"], "/pub");
    s.reply("sites.browseResult",&json!({"ok":true,"path":"/pub","listing":"revision","total":4,"items":[{"name":"a","isFolder":false},{"name":"b","isFolder":false},{"name":"z","isFolder":false}]}));
    assert_eq!(s.next_command().unwrap().0, "sites.transfer.list");
    s.reply("sites.transfer.listResult", &json!({"transfers":[]}));
    s
}

#[test]
fn download_completion_refreshes_the_displayed_folder_once_and_refresh_reads_both_panes() {
    let mut s = listing();
    let path = env!("CARGO_MANIFEST_DIR");
    s.two = true;
    s.prefill_local(&json!({"path":path}));
    let normalized = format!("{}/", path.replace('\\', "/").to_lowercase());
    let done = json!({"transfers":[{"id":"x","siteId":"a","direction":"download","state":"done","localFolder":normalized}]});
    s.reply("sites.transfer.changed", &done);
    assert!(s.local_rx.is_some());
    s.local_rx = None;
    s.prefill_local(&json!({"path":path}));
    s.reply("sites.transfer.changed", &done);
    assert!(s.local_rx.is_none());
    assert_eq!(s.action("sites.refresh").unwrap().0, "sites.browse");
    assert!(s.local_rx.is_some());
}

#[test]
fn upload_refreshes_only_the_affected_visible_folder_once() {
    let mut s = listing();
    let event = |state: &str| json!({"transfers":[{"id":"upload","siteId":"a","direction":"upload","state":state,"remoteFolder":"/pub"}]});
    s.reply("sites.transfer.changed", &event("running"));
    assert!(s.next_command().is_none());
    s.reply("sites.transfer.changed", &event("done"));
    let (kind, body) = s.next_command().unwrap();
    assert_eq!(kind, "sites.browse");
    assert_eq!(body["path"], "/pub");
    assert_eq!(body["refresh"], true);
    s.reply(
        "sites.browseResult",
        &json!({"ok":true,"path":"/pub","listing":"new","total":0,"items":[]}),
    );
    s.reply("sites.transfer.changed", &event("done"));
    assert!(s.next_command().is_none());
    for path in ["/elsewhere", "/pub"] {
        let mut s = listing();
        s.reply("sites.transfer.changed", &event("running"));
        s.remote.path = path.into();
        if path == "/pub" {
            s.remote.picked.insert(0);
        }
        s.reply("sites.transfer.changed", &event("done"));
        assert!(s.next_command().is_none());
    }
}

#[test]
fn webdav_review_keeps_the_url_port_once() {
    let label = endpoint(
        &json!({"name":"QA","kind":"webdav","url":"http://localhost:18772/","port":18772}),
    );
    assert_eq!(label.matches(":18772").count(), 1);
    assert!(label.contains("http://localhost:18772/"));
    assert!(endpoint(&server()).contains("nas.example:22"));
}

#[cfg(not(windows))]
#[test]
fn unix_local_trash_keeps_permanent_delete_hidden_and_cannot_dispatch_remote_work() {
    let mut s = listing();
    s.two = true;
    s.local.ready = true;
    s.local.path = "/tmp".into();
    s.local.items = vec![json!({"name":"a","localId":"fixture"})];
    s.local.picked.insert(0);
    s.remote.picked.insert(0);

    let mut gfx = Gfx::new();
    let mut bitmap = Bitmap::new(1200, 700);
    let mut hits = Vec::new();
    s.draw(
        &mut Painter::new(&mut bitmap, &mut gfx, 1.),
        Rect::new(0., 0., 1200., 700.),
        true,
        &mut |_, id| hits.push(id.to_owned()),
    );
    assert!(hits.iter().any(|id| id == "sites.delete"));
    for action in [
        "sites.localDelete",
        "sites.localPermanent",
        "sites.localDeleteReview",
    ] {
        assert!(!hits.iter().any(|id| id == action));
        assert!(s.action(action).is_none());
        assert!(!s.modal() && !s.local_pending() && s.queue.is_empty());
        s.push("sites.list", json!({}));
        assert!(s.action(action).is_none());
        assert_eq!(s.queue.pop_front().unwrap().0, "sites.list");
    }
    s.local.items[0]["localId"] = Value::Null;
    s.push("sites.list", json!({}));
    assert!(s.action("sites.localDelete").is_none());
    assert_eq!(s.queue.pop_front().unwrap().0, "sites.list");
    assert!(!s.local_pending());
    assert_eq!(s.action("sites.delete").unwrap().0, "sites.count");
}

#[cfg(windows)]
#[test]
fn returning_home_retires_local_delete_actions() {
    let mut s = listing();
    s.two = true;
    s.local.ready = true;
    s.local.items = vec![json!({"name":"test","localId":"fixture"})];
    s.local.picked.insert(0);
    assert!(s.can_delete_local());
    s.action("sites.cancel");
    assert!(s.id().is_empty());
    assert!(s.local.picked.is_empty());
    assert!(!s.can_delete_local());
}

#[test]
fn sidebar_never_browses_a_retargeted_id_or_reopens_from_a_late_list() {
    let mut replacement = server();
    replacement["host"] = json!("other.example");
    for changed in [true, false] {
        let mut s = Sites::default();
        assert_eq!(
            s.open("remote:a", &hello(), &[server()]).unwrap().0,
            "sites.list"
        );
        if changed {
            s.reply("sites.changed", &json!({"sites":[replacement]}));
            s.reply("sites.listResult", &json!({"sites":[server()]}));
        } else {
            s.reply("sites.listResult", &json!({"sites":[replacement]}));
        }
        assert_eq!(s.sites[0]["host"], "other.example");
        assert!(s.id().is_empty() && s.next_command().is_none());
    }
}
#[test]
fn unrelated_remote_update_keeps_endpoint_check_in_flight() {
    let mut s = Sites::default();
    s.open("remote:a", &hello(), &[server()]);
    let current = json!({"sites":[server(),{"id":"b","host":"other.example"}]});
    s.reply("sites.changed", &current);
    assert!(s.next_command().is_none());
    s.reply("sites.listResult", &current);
    let (kind, request) = s.next_command().unwrap();
    assert_eq!(kind, "sites.browse");
    assert_eq!(request["id"], "a");
}
#[test]
fn denies_unsupported_and_disabled_hosts() {
    let mut s = Sites::default();
    assert!(s.open("remote:a", &json!({}), &[server()]).is_none());
    assert!(s.action("sites.refresh").is_none());
    assert_eq!(s.open("sites-add", &hello(), &[]).unwrap().0, "sites.get");
    s.reply("sites.status", &json!({"enabled":false}));
    assert!(s.action("sites.add").is_none());
    assert_eq!(s.action("sites.enable").unwrap().0, "sites.setEnabled");
}
#[test]
fn count_then_confirm_uses_frozen_selection_and_listing() {
    let mut s = listing();
    s.action("sites.pick:1");
    let (op, count) = s.action("sites.delete").unwrap();
    assert_eq!(op, "sites.count");
    assert!(s.action("sites.confirm").is_none());
    s.reply(
        "sites.countResult",
        &json!({"ok":true,"files":1,"folders":0,"missing":0,"bytes":12}),
    );
    assert!(s.modal());
    assert!(
        s.action("sites.confirm").is_none(),
        "confirmation not yet drawn"
    );
    s.remote.picked.clear();
    s.remote.picked.insert(0);
    s.last_page = 0;
    let (op, delete) = s.action("sites.confirm").unwrap();
    assert_eq!(op, "sites.deleteFiles");
    assert_eq!(delete, count);
    assert_eq!(delete["items"][0]["name"], "b");
    assert_eq!(delete["listing"], "revision");
    assert_eq!(delete["expectedRevision"], server()["revision"]);
    assert!(s.action("sites.confirm").is_none());
}
#[test]
fn guarded_actions_require_capability_revision_and_remote_listing() {
    for missing in ["capability", "revision", "listing", "type"] {
        let mut s = listing();
        s.remote.picked.insert(0);
        match missing {
            "capability" => s.hello["capabilities"] = json!(["sites", "sitesDeleteFiles"]),
            "revision" => s.site["revision"] = json!("invalid"),
            "listing" => s.remote.listing.clear(),
            _ => s.remote.items[0]["isFolder"] = Value::Null,
        }
        assert!(s.action("sites.preview").is_none());
        assert!(s.action("sites.delete").is_none());
        assert!(!s.modal());
        if matches!(missing, "capability" | "revision") {
            s.site["kind"] = json!("webdav");
            s.site["encrypted"] = json!(true);
            s.site["trustedCertificates"] = json!([{"fingerprint":"old"}]);
            assert!(!s.can_forget_certificate());
            for unsaved in [true, false] {
                s.site["unsaved"] = json!(unsaved);
                s.action("sites.remove");
                s.last_page = 0;
                assert!(s.action("sites.confirm").is_none());
            }
        }
    }
}

#[test]
fn left_preview_uses_only_the_reviewed_panes_revision_and_listing() {
    let mut s = listing();
    s.two = true;
    let left = json!({"id":"b","revision":"22222222222222222222222222222222"});
    s.sites.push(left.clone());
    s.second.site = left.clone();
    s.local = Pane {
        ready: true,
        listing: "left-list".into(),
        path: "/left".into(),
        items: vec![json!({"name":"file","isFolder":false})],
        picked: BTreeSet::from([0]),
        ..Default::default()
    };
    let (kind, req) = s.action("sites.leftPreview").unwrap();
    assert_eq!(kind, "sites.preview");
    assert_eq!(req["id"], "b");
    assert_eq!(req["expectedRevision"], left["revision"]);
    assert_eq!(req["listing"], "left-list");
    assert_eq!(req["path"], "/left/file");
}

#[test]
fn removal_discloses_cancellation_and_freezes_revision() {
    for unsaved in [true, false] {
        for changed in [true, false] {
            let mut s = listing();
            s.site["unsaved"] = json!(unsaved);
            s.action("sites.remove");
            assert!(
                s.confirm
                    .as_ref()
                    .unwrap()
                    .lines
                    .iter()
                    .any(|line| line.contains("cancels transfers"))
            );
            s.last_page = 0;
            if changed {
                s.site["revision"] = json!("22222222222222222222222222222222");
                assert!(s.action("sites.confirm").is_none());
            } else {
                let (kind, req) = s.action("sites.confirm").unwrap();
                assert_eq!(
                    kind,
                    if unsaved {
                        "sites.close"
                    } else {
                        "sites.remove"
                    }
                );
                assert_eq!(
                    req,
                    json!({"id":"a","expectedRevision":server()["revision"]})
                );
            }
        }
    }
}

#[test]
fn recursive_delete_rechecks_reviewed_type_revision_and_listing_at_dispatch() {
    for changed in ["type", "revision", "listing", "none"] {
        let mut s = listing();
        s.remote.items[0]["isFolder"] = json!(true);
        s.remote.picked.insert(0);
        let (kind, count) = s.action("sites.delete").unwrap();
        assert_eq!(kind, "sites.count");
        assert_eq!(count["expectedRevision"], server()["revision"]);
        assert_eq!(count["listing"], "revision");
        assert_eq!(count["items"], json!([{"name":"a","isFolder":true}]));
        s.reply(
            "sites.countResult",
            &json!({"ok":true,"missing":0,"files":2,"folders":1,"bytes":12}),
        );
        s.last_page = 0;
        s.action("sites.contents");
        match changed {
            "type" => s.remote.items[0]["isFolder"] = json!(false),
            "revision" => s.site["revision"] = json!("22222222222222222222222222222222"),
            "listing" => s.remote.listing = "other".into(),
            _ => {}
        }
        let delete = s.action("sites.confirm");
        assert_eq!(
            delete,
            (changed == "none").then(|| ("sites.delete".into(), count))
        );
    }
}

#[test]
fn mutation_replies_only_open_the_matching_fresh_row() {
    for cmd in [
        "sites.save",
        "sites.keep",
        "sites.trust",
        "sites.trustSftpEndpoint",
        "sites.openOnce",
    ] {
        for race in ["before", "during", "none"] {
            let mut s = listing();
            let mut newer = server();
            newer["revision"] = json!("22222222222222222222222222222222");
            let fresh = json!({"sites":[newer]});
            s.push(
                cmd,
                json!({"id":"a","expectedRevision":server()["revision"]}),
            );
            assert_eq!(s.next_command().unwrap().0, cmd);
            if race == "before" {
                s.reply("sites.changed", &fresh);
            }
            s.reply("sites.result", &json!({"ok":true,"site":server()}));
            if race == "before" {
                assert_eq!(s.sites[0], newer);
            }
            assert_eq!(s.next_command().unwrap().0, "sites.list");
            if race == "during" {
                s.reply("sites.changed", &fresh);
            }
            let mut listed = server();
            listed["lastFolder"] = json!("/fresh");
            let list = if race == "before" {
                fresh
            } else {
                json!({"sites":[listed]})
            };
            s.reply("sites.listResult", &list);
            if race == "none" {
                let (kind, req) = s.next_command().unwrap();
                assert_eq!(kind, "sites.browse");
                assert_eq!(req["path"], "/fresh");
            } else {
                assert_eq!(s.sites[0], newer);
                assert!(s.id().is_empty() && s.next_command().is_none());
            }
        }
    }
}

#[test]
fn refuses_incomplete_counts_and_unverified_file_deletion() {
    let mut s = listing();
    s.action("sites.pick:1");
    for count in [
        json!({"ok":true,"files":1,"folders":0,"bytes":42}),
        json!({"ok":true,"missing":1,"files":0,"folders":0,"bytes":0}),
        json!({"ok":true,"missing":0,"files":2,"folders":0,"bytes":42}),
    ] {
        assert_eq!(s.action("sites.delete").unwrap().0, "sites.count");
        s.reply("sites.countResult", &count);
        assert!(!s.modal());
    }
    s.hello["capabilities"] = json!(["sites"]);
    assert!(s.action("sites.delete").is_none());
}
#[test]
fn changed_endpoint_invalidates_count_and_trust() {
    for action in ["delete", "browse"] {
        let mut s = listing();
        if action == "delete" {
            s.action("sites.pick:1");
            s.action("sites.delete");
        } else {
            confirm_changed_key_warning(&mut s, &offered_keys());
        }
        let mut next = server();
        next["host"] = json!("different.example");
        s.reply(
            "sites.changed",
            &json!({"sites":[next],"status":{"enabled":true}}),
        );
        if action == "delete" {
            s.reply("sites.countResult", &json!({"ok":true,"files":1}));
        } else {
            s.reply(
                "sites.probeResult",
                &json!({"ok":true,"keys":offered_keys()}),
            );
        }
        assert!(!s.modal());
        assert!(s.action("sites.confirm").is_none());
    }
}
fn offered_keys() -> Value {
    json!([
        {"type":"ssh-ed25519","entry":"ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAINDxRID8XFIjkgIjtqAl/qyZJTP/p3x/pT9RrPUFebO6",
        "fingerprint":"SHA256:C6bBiC9Vzr9QZtNlbgJ0d3eOboon8RfIQC6dAnnmnLw"},
        {"type":"ecdsa-sha2-nistp256","entry":"ecdsa-sha2-nistp256 AAAAE2VjZHNhLXNoYTItbmlzdHAyNTYAAAAIbmlzdHAyNTYAAABBBA8NeJxAOl6ZbeatMc7256PINAb0I+ZeOfU/DElum3jET+CNsuHq2YY3iW612TWcLCzti12Mdkl2JMe6eN8Y1L8=",
        "fingerprint":"SHA256:ri+Wm6QhE0X8yCuQpNiznpeiP4/X8fL6bBee67kIlyk"},
        {"type":"ssh-rsa","entry":"ssh-rsa ZGVm"}
    ])
}
fn review_hits(s: &mut Sites, height: u32) -> Vec<(Rect, String)> {
    let mut bitmap = Bitmap::new(900, height);
    let mut gfx = Gfx::new();
    let mut painter = Painter::new(&mut bitmap, &mut gfx, 1.);
    let mut hits = vec![];
    s.draw(
        &mut painter,
        Rect::new(0., 0., 900., height as f32),
        true,
        &mut |b, id| hits.push((b, id.into())),
    );
    hits
}
fn confirm_changed_key_warning(s: &mut Sites, keys: &Value) {
    s.action("sites.refresh");
    s.reply(
        "sites.browseResult",
        &json!({"ok":false,"problem":"hostKeyChanged",
            "offeredFingerprint":keys[0]["fingerprint"],
            "acceptedFingerprints":[keys[1]["fingerprint"]]}),
    );
    let warning = s.confirm.as_ref().unwrap();
    assert!(warning.title.contains("changed"));
    for i in 0..2 {
        let fp = keys[i]["fingerprint"].as_str().unwrap();
        assert!(warning.lines.iter().any(|line| line.contains(fp)));
    }
    assert!(s.next_command().is_none());
    assert!(
        s.action("sites.confirm").is_none(),
        "warning not painted yet"
    );
    assert_eq!(
        review_hits(s, 600)
            .iter()
            .filter(|(_, id)| id == "sites.confirm")
            .count(),
        1
    );
    let (kind, request) = s.action("sites.confirm").unwrap();
    assert_eq!(kind, "sites.probe");
    assert_eq!(request, json!({"host":"nas.example","port":22}));
}
#[test]
fn trust_is_endpoint_bound_and_never_sends_an_unshown_key() {
    let keys = offered_keys();
    let mut changed = listing();
    confirm_changed_key_warning(&mut changed, &keys);
    changed.reply("sites.probeResult", &json!({"ok":true,"keys":[keys[1]]}));
    assert!(!changed.modal());
    assert!(changed.notice.contains("did not show the same key"));
    assert!(changed.next_command().is_none());
    assert!(changed.action("sites.confirm").is_none());

    let mut s = listing();
    confirm_changed_key_warning(&mut s, &keys);
    s.reply("sites.probeResult", &json!({"ok":true,"keys":keys}));
    assert!(s.modal());
    assert!(s.notice.is_empty());
    assert!(!s.remote.ready && !s.remote.items.is_empty());
    assert_eq!(
        s.confirm.as_ref().unwrap().title,
        "Replace the trusted key?"
    );
    assert!(s.next_command().is_none());
    assert!(s.action("sites.confirm").is_none(), "not painted yet");
    let hits = review_hits(&mut s, 600);
    let button = |name: &str| hits.iter().find(|(_, id)| id == name).unwrap().0;
    assert!(button("sites.trustKey:0").y < button("sites.trustKey:1").y);
    assert!(!hits.iter().any(|(_, id)| id == "sites.trustKey:2"));
    let confirm = button("sites.confirm");
    assert!(
        hits.iter()
            .any(|(b, id)| id == "sites.cancel" && b.y == confirm.y && b.x > confirm.right())
    );
    s.action("sites.trustKey:0");
    assert!(
        !review_hits(&mut s, 600)
            .iter()
            .any(|(_, id)| id == "sites.confirm")
    );
    assert!(s.action("sites.confirm").is_none(), "no key selected");
    s.action("sites.trustKey:1");
    review_hits(&mut s, 600);
    let (k, b) = s.action("sites.confirm").unwrap();
    assert_eq!(k, "sites.trustSftpEndpoint");
    assert_eq!(
        b,
        json!({"id":"a","expectedHost":"nas.example","expectedPort":22,"entries":[keys[1]["entry"]],
            "expectedRevision":server()["revision"]})
    );
}
#[test]
fn trust_requires_matching_fingerprints_and_all_review_pages() {
    let mut s = listing();
    let keys = offered_keys();
    let mut corrupt = keys[0].clone();
    corrupt["fingerprint"] = keys[1]["fingerprint"].clone();
    s.review_keys(&[corrupt], false);
    assert!(!s.modal());
    s.review_keys(keys.as_array().unwrap(), false);
    review_hits(&mut s, 300);
    assert!(s.last_page > 0);
    assert!(s.action("sites.confirm").is_none());
    s.action("sites.forward");
    assert!(
        s.action("sites.confirm").is_none(),
        "page has not been drawn"
    );
    for _ in 0..=s.last_page {
        let hits = review_hits(&mut s, 300);
        if hits.iter().any(|(_, id)| id == "sites.trustKey:1") {
            s.action("sites.trustKey:1");
            review_hits(&mut s, 300);
        }
        if s.page == s.last_page {
            break;
        }
        s.action("sites.forward");
    }
    let (_, body) = s.action("sites.confirm").unwrap();
    assert_eq!(body["entries"], json!([keys[0]["entry"], keys[1]["entry"]]));
}
#[test]
fn draft_key_review_only_retests_the_presented_endpoint() {
    let keys = offered_keys();
    for changed in [false, true] {
        let mut s = listing();
        s.start_form(
            json!({"kind":"sftp","defaultPort":22,"fields":["host","port","user","password"]}),
        );
        s.set_field("host", "nas.example");
        s.action("sites.test");
        s.reply(
            "sites.result",
            &json!({"ok":false,"problem":"hostKeyNotAccepted","offeredKeys":keys}),
        );
        assert!(s.notice.is_empty());
        review_hits(&mut s, 600);
        if changed {
            s.set_field("host", "different.example");
            assert!(s.action("sites.confirm").is_none());
        } else {
            let (kind, body) = s.action("sites.confirm").unwrap();
            assert_eq!(kind, "sites.testDraft");
            assert_eq!(body["hostKeys"], json!([keys[0]["entry"]]));
        }
        assert!(s.dialog == Dialog::Form);
    }
}
#[test]
fn saved_trust_requires_guarded_host_and_current_revision() {
    for missing in ["capability", "revision"] {
        let mut s = listing();
        if missing == "capability" {
            s.hello["capabilities"] = json!(["sites"]);
        } else {
            s.site["revision"] = Value::Null;
        }
        s.review_keys(offered_keys().as_array().unwrap(), false);
        assert!(!s.modal() && s.next_command().is_none());
        s.site["kind"] = json!("webdav");
        s.site["encrypted"] = json!(true);
        s.review_certificate(&json!({"certificate":{"fingerprint":vec!["AB";32].join(":")}}));
        assert!(!s.modal() && s.next_command().is_none());
    }
}

#[test]
fn changed_endpoint_after_review_cannot_be_trusted() {
    for tls in [false, true] {
        let mut s = listing();
        if tls {
            s.site = json!({"kind":"webdav","encrypted":true,"id":"a","url":"https://nas.example/dav","host":"nas.example","port":443,"revision":server()["revision"]});
            s.review_certificate(&json!({"certificate":{"fingerprint":vec!["AB";32].join(":")}}));
        } else {
            s.review_keys(offered_keys().as_array().unwrap(), false);
        }
        assert!(
            review_hits(&mut s, 600)
                .iter()
                .any(|(_, id)| id == "sites.confirm")
        );
        s.site["port"] = json!(1234);
        assert!(s.action("sites.confirm").is_none());
        assert!(!s.modal() && s.notice.contains("changed"));
    }
}
#[test]
fn refuses_untrustable_tls_even_with_a_fingerprint() {
    let mut s = listing();
    s.site = json!({"kind":"webdav","encrypted":true,"id":"a","url":"https://nas.example/dav","host":"nas.example","port":443,"revision":server()["revision"]});
    let fp = vec!["AB"; 32].join(":");
    s.review_certificate(&json!({"certificate":{"fingerprint":fp,"cannotTrust":"Wrong name"}}));
    assert!(!s.modal());
    assert_eq!(s.notice, "Wrong name");
    s.review_certificate(&json!({"certificate":{"fingerprint":fp}}));
    assert!(s.modal());
    s.action("sites.cancel");
    assert!(s.action("sites.confirm").is_none());
    s.review_certificate(&json!({"certificate":{"fingerprint":fp}}));
    assert!(s.action("sites.confirm").is_none());
    review_hits(&mut s, 600);
    let (op, body) = s.action("sites.confirm").unwrap();
    assert_eq!(op, "sites.trust");
    assert_eq!(
        body,
        json!({"id":"a","certificateFingerprint":fp,"expectedRevision":server()["revision"]})
    );
}
#[test]
fn mixed_conflicts_never_apply_replace_to_unseen_files() {
    let mut s = listing();
    s.local = Pane {
        path: "C:\\Downloads".into(),
        items: vec![json!({"name":"a"}), json!({"name":"b"})],
        ready: true,
        ..Pane::default()
    };
    s.remote.picked.extend([0, 1, 2]);
    s.action("sites.download");
    s.last_page = 0;
    s.action("sites.replace");
    assert!(s.action("sites.continue").is_none());
    s.last_page = 0;
    s.action("sites.skip");
    let (cmd, b) = s.action("sites.continue").unwrap();
    assert_eq!(cmd, "sites.transfer.safeDownload");
    assert_eq!(b["names"], json!([{"name":"z","isFolder":false}]));
    s.reply("sites.transfer.result", &json!({"ok":true}));
    let (_, b) = s.next_command().unwrap();
    assert_eq!(b["conflict"], "replace");
    assert_eq!(b["names"], json!([{"name":"a","isFolder":false}]));
}
#[test]
fn expired_page_restarts_at_zero_and_clears_selection() {
    let mut s = listing();
    s.action("sites.pick:1");
    let (_, b) = s.action("sites.more").unwrap();
    assert_eq!(b["offset"], 3);
    assert_eq!(b["listing"], "revision");
    s.reply(
        "sites.browseResult",
        &json!({"ok":false,"problem":"listingChanged"}),
    );
    let (_, b) = s.next_command().unwrap();
    assert!(b["listing"].is_null());
    assert_eq!(b["refresh"], true);
    s.reply(
        "sites.browseResult",
        &json!({"ok":true,"items":[],"path":"/pub"}),
    );
    assert!(s.remote.picked.is_empty())
}
#[test]
fn draft_never_saves_or_retains_secrets_in_pending_request() {
    let mut s = listing();
    s.start_form(
        json!({"kind":"sftp","defaultPort":22,"fields":["host","port","user","password","key"]}),
    );
    s.set_field("host", "nas.example");
    s.set_field("password", "synthetic");
    let (kind, body) = s.action("sites.test").unwrap();
    assert_eq!(kind, "sites.testDraft");
    assert_eq!(body["site"]["ownSignInOnly"], true);
    assert_eq!(body["site"]["password"], "synthetic");
    assert!(s.pending.as_ref().unwrap().1.is_null());
    s.action("sites.cancel");
    assert!(s.fields.is_empty());
    s.reply("sites.result", &json!({"ok":true}));
    assert!(s.next_command().is_none());
}
