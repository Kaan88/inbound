use super::*;

#[test]
fn routing_and_expiry_are_checked_before_dispatch() {
    assert_eq!(
        route("MAGNET:?xt=a\nC:\\test\\two.TORRENT"),
        Some("torrent-add")
    );
    assert_eq!(route(r#""D:\test\one.ccf""#), Some("container-import"));
    assert_eq!(route("https://example.invalid/file.torrent"), None);
    assert_eq!(route("magnet:?xt=a\nhttps://example.invalid"), None);
    assert_eq!(expiry("1970-01-01T03:00:00.000+03:00"), Some(0));
    let mut s = Intake::default();
    s.open(
        "container-import",
        r"D:\test\one.ccf",
        &settings(),
        &hello(),
    );
    s.reply(
        PREVIEW,
        &json!({"ok":true,"previewId":"test","expiresAt":"2000-01-01T00:00:00Z",
        "entries":[{"entryId":1,"kind":"magnet","canAdd":true}]}),
    );
    assert!(s.action("intake.add").is_none());
    assert_eq!(s.action("intake.read").unwrap().0, PREVIEW);
}

#[test]
fn disabled_engine_does_not_silently_choose_provider() {
    let mut s = Intake::default();
    assert!(
        s.open(
            "torrent-add",
            "magnet:?xt=a",
            &json!({"torrentsEnabled":false}),
            &hello()
        )
        .is_none()
    );
    assert!(s.action("intake.add").is_none());
    assert_eq!(s.action("intake.provider").unwrap().0, CLASSIFY);
}

fn hello() -> Value {
    json!({"hostKind":"windows","capabilities":["torrents","remote"]})
}
fn settings() -> Value {
    json!({"torrentsEnabled":true,"queues":[{"id":1,"name":"Main"},{"id":7,"name":"Night"}],"defaultQueueId":7})
}

fn managed() -> Value {
    json!({"managed":true,"hostKind":"windows","serverName":"Office server",
        "capabilities":["remote","torrents","uploads","folderPicker"]})
}

#[test]
fn managed_mixed_batch_waits_for_one_explicit_review_before_any_inspection() {
    let mut s = Intake::default();
    let magnet = "magnet:?xt=example&tr=example";
    let path = r"C:\test\one.torrent";
    let batch = format!("{magnet}\n{path}\n{magnet}");
    assert!(
        s.open("torrent-add", &batch, &settings(), &managed())
            .is_none()
    );
    assert_eq!(s.managed.as_deref(), Some("Office server"));
    assert!(s.review == Some(Review::Inspect));
    assert_eq!(s.review_inputs(Review::Inspect).len(), 2);
    assert!(!s.editors.source.text().contains("&tr="));
    for id in [
        "intake.next",
        "intake.route.0",
        "intake.provider",
        "intake.browse",
        "intake.add",
        "intake.read",
    ] {
        assert!(s.action(id).is_none());
        assert!(s.pending.is_none() && s.reads.is_empty());
    }
    let (kind, body) = s.action("intake.confirm").unwrap();
    assert_eq!(kind, INSPECT);
    assert!(body["input"] == magnet);
    assert!(s.action("intake.confirm").is_none());
    s.reply(INSPECT, &json!({"ok":true,"kind":"magnet"}));
    let (kind, body) = s.action("intake.next").unwrap();
    assert_eq!(kind, INSPECT);
    assert_eq!(body, json!({"input":path,"destination":null}));
    s.reply(
        INSPECT,
        &json!({"ok":true,"kind":"torrentFile","files":[{"index":0,"path":"one","size":1}]}),
    );
    assert!(s.action("intake.next").is_none());
    assert!(s.action("intake.browse").is_none());
    s.action("intake.group.0");
    let (kind, body) = s.action("intake.add").unwrap();
    assert_eq!(kind, ADD);
    assert_eq!(body["input"], path);
}

#[test]
fn managed_paste_requires_fresh_review_for_route_and_edited_inputs() {
    let mut s = Intake::default();
    assert!(s.open("torrent-add", "", &settings(), &managed()).is_none());
    s.editors.source.set_text("magnet:?xt=first&tr=private");
    assert!(s.action("intake.read").is_none());
    assert_eq!(s.action("intake.confirm").unwrap().0, INSPECT);
    s.reply(INSPECT, &json!({"ok":true,"kind":"magnet"}));
    assert!(s.action("intake.route.0").is_none());
    assert!(s.review == Some(Review::Route(0)));
    assert!(s.action("intake.next").is_none());
    assert_eq!(s.action("intake.confirm").unwrap().0, CLASSIFY);
    s.reply(CLASSIFY, &json!({"ok":true,"kind":"magnet"}));
    s.editors.source.set_text("magnet:?xt=second");
    assert!(s.action("intake.add").is_none());
    assert!(s.action("intake.read").is_none());
    s.action("intake.cancel");
    assert!(s.action("intake.confirm").is_none());
    assert!(s.action("intake.next").is_none());
    assert!(!s.visible() && s.groups.is_empty());
}

#[test]
fn managed_provider_only_and_default_provider_do_not_bypass_review() {
    for enabled in [false, true] {
        let mut s = Intake::default();
        let path = r"D:\test\one.torrent";
        let options =
            json!({"torrentsEnabled":enabled,"torrentRoute":if enabled{"provider"}else{"ask"}});
        assert!(s.open("torrent-add", path, &options, &managed()).is_none());
        if !enabled {
            assert!(s.action("intake.provider").is_none());
        }
        assert!(s.action("intake.next").is_none());
        assert_eq!(
            s.action("intake.confirm").unwrap(),
            (CLASSIFY.into(), json!({"text":path,"withFiles":true}))
        );
        s.reply(CLASSIFY, &json!({"ok":true,"kind":"torrentFile"}));
        let (kind, body) = s.action("intake.add").unwrap();
        assert_eq!(kind, PROVIDER);
        assert_eq!(body["input"], path);
    }
}

#[test]
fn managed_container_preview_reread_and_handoff_each_require_consent() {
    for ext in ["rsdf", "ccf", "dlc"] {
        let mut s = Intake::default();
        let path = format!(r"C:\test\links.{ext}");
        assert!(
            s.open("container-import", &path, &settings(), &managed())
                .is_none()
        );
        for pass in 0..2 {
            if pass == 1 {
                assert!(s.action("intake.read").is_none())
            }
            assert!(s.review == Some(Review::Preview));
            assert!(s.action("intake.next").is_none());
            assert!(s.action("intake.send").is_none());
            assert_eq!(
                s.action("intake.confirm").unwrap(),
                (PREVIEW.into(), json!({"path":path}))
            );
            s.reply(
                PREVIEW,
                &json!({"ok":false,"notSupported":true,"canSendToJd":ext!="rsdf"}),
            );
        }
        if ext != "rsdf" {
            assert!(s.action("intake.send").is_none());
            assert!(s.review == Some(Review::Send));
            assert_eq!(
                s.action("intake.confirm").unwrap(),
                (SEND.into(), json!({"path":path}))
            );
            s.reply(SEND, &Value::Null);
            assert!(s.action("intake.confirm").is_none());
        }
    }
}

#[test]
fn managed_uploads_fail_closed_for_unsupported_target_and_non_local_inputs() {
    let mut no_uploads = managed();
    no_uploads["capabilities"] = json!(["torrents", "remote"]);
    let mut unnamed = managed();
    unnamed["serverName"] = Value::Null;
    for (target, id, input) in [
        (
            no_uploads.clone(),
            "torrent-add",
            "magnet:?xt=one\nD:\\test\\one.torrent",
        ),
        (no_uploads, "container-import", r"D:\test\one.dlc"),
        (unnamed, "torrent-add", "magnet:?xt=one"),
        (managed(), "torrent-add", "file:///C:/test/one.torrent"),
        (managed(), "torrent-add", r"C:\test\..\one.torrent"),
        (managed(), "torrent-add", r"\\?\C:\test\one.torrent"),
        (managed(), "container-import", "upload:example"),
        (
            managed(),
            "container-import",
            "https://example.invalid/one.ccf",
        ),
    ] {
        let mut s = Intake::default();
        assert!(s.open(id, input, &settings(), &target).is_none());
        for action in [
            "intake.confirm",
            "intake.next",
            "intake.provider",
            "intake.route.0",
            "intake.browse",
            "intake.add",
        ] {
            assert!(s.action(action).is_none());
        }
        assert!(s.pending.is_none());
    }
}

#[test]
fn torrent_uses_host_indexes_and_priority_not_row_offsets() {
    let mut s = Intake::default();
    let (command, body) = s
        .open(
            "torrent-add",
            r"C:\test\sample.TORRENT",
            &settings(),
            &hello(),
        )
        .unwrap();
    assert_eq!(command, INSPECT);
    assert_eq!(body["input"], r"C:\test\sample.TORRENT");
    s.reply(
        "torrent.inspectResult",
        &json!({"ok":true,"kind":"torrentFile","files":[
        {"path":"disc/first","index":8,"size":20},{"path":"second","index":2,"size":1}]}),
    );
    s.action("intake.priority.0.0");
    s.action("intake.row.0.1");
    s.action("intake.mode");
    let (command, add) = s.action("intake.add").unwrap();
    assert_eq!(command, ADD);
    assert_eq!(add["files"], "chosen");
    assert_eq!(add["fileIndexes"], json!([8]));
    assert_eq!(add["priorities"], json!([{"index":8,"priority":"high"}]));
    assert_eq!(add["queueId"], 7);
    assert_eq!(add["startMode"], "later");
    assert!(s.action("intake.add").is_none());
}

#[test]
fn ambiguous_write_stops_multi_magnet_batch() {
    let mut s = Intake::default();
    s.open(
        "torrent-add",
        "magnet:?xt=one\nmagnet:?xt=two",
        &settings(),
        &hello(),
    )
    .unwrap();
    s.reply("remote.addResult", &json!({"ok":true}));
    assert!(s.action("intake.next").is_none());
    s.reply(INSPECT, &json!({"ok":true,"kind":"magnet"}));
    assert_eq!(
        s.action("intake.next").unwrap().1["input"],
        "magnet:?xt=two"
    );
    s.reply(INSPECT, &json!({"ok":true,"kind":"magnet"}));
    assert_eq!(s.action("intake.add").unwrap().1["files"], "askWhenReady");
    s.reply(ADD, &Value::Null);
    assert!(s.action("intake.next").is_none());
    assert!(s.action("intake.add").is_none());
    s.action("intake.cancel");
    assert!(!s.visible());
}

#[test]
fn provider_route_chooses_safe_cached_ids_only() {
    let mut s = Intake::default();
    s.open("torrent-add", "magnet:?xt=example", &settings(), &hello());
    s.reply(INSPECT, &json!({"ok":true,"kind":"magnet"}));
    assert_eq!(s.action("intake.route.0").unwrap().0, CLASSIFY);
    s.reply(
        "remote.classifyResult",
        &json!({"ok":true,"kind":"magnet","cached":true,"files":[
        {"fileId":"b","relativePath":"file","size":12,"selectable":true},
        {"fileId":"a","relativePath":"other","size":2,"selectable":true,"infected":true}]}),
    );
    s.action("intake.all");
    let (kind, add) = s.action("intake.add").unwrap();
    assert_eq!(kind, PROVIDER);
    assert_eq!(add["fileIds"], json!(["b"]));
    assert!(add["priorities"].is_null());
}

#[test]
fn container_preserves_packages_and_never_replays_partial_import() {
    let mut s = Intake::default();
    let (command, body) = s
        .open(
            "container-import",
            r"C:\test\links.DLC",
            &settings(),
            &hello(),
        )
        .unwrap();
    assert_eq!(command, PREVIEW);
    assert_eq!(body, json!({"path":r"C:\test\links.DLC"}));
    s.reply(
        "remote.container.previewResult",
        &json!({"ok":true,"previewId":"00000000-0000-0000-0000-000000000001",
        "packages":[{"index":3,"name":"Test","hasArchivePassword":true}],
        "entries":[
            {"entryId":12,"packageIndex":3,"canAdd":true,"kind":"magnet"},
            {"entryId":17,"packageIndex":3,"canAdd":true,"kind":"hosterLink","reason":"Warning"},
            {"entryId":5,"canAdd":true,"kind":"undetermined"},
            {"entryId":6,"canAdd":true,"kind":"futureKind"},
            {"entryId":7,"canAdd":false,"kind":"folderLink"}]}),
    );
    assert_eq!(s.chosen(), 1);
    s.action("intake.group.0");
    assert_eq!(s.chosen(), 2);
    s.action("intake.all");
    let (command, add) = s.action("intake.add").unwrap();
    assert_eq!(command, IMPORT);
    assert_eq!(add["entryIds"], json!([12, 17, 5]));
    assert!(add["path"].is_null());
    assert!(add["entries"].is_null());
    s.reply(
        "remote.container.addResult",
        &json!({"ok":true,"jobsLeftOut":true,"outcomes":[
        {"entryId":17,"ok":false},{"entryId":12,"ok":true}]}),
    );
    assert_eq!(s.groups[0].rows[1].detail, "Not added");
    assert_eq!(s.groups[1].rows[0].detail, "Check download list");
    assert!(s.action("intake.add").is_none());
    assert!(s.action("intake.read").is_none());
}

#[test]
fn jdownloader_handoff_requires_a_separate_action() {
    let mut s = Intake::default();
    s.open(
        "container-import",
        r"C:\test\links.ccf",
        &settings(),
        &hello(),
    );
    assert!(s.action("intake.send").is_none());
    s.reply(
        PREVIEW,
        &json!({"ok":false,"notSupported":true,"canSendToJd":true}),
    );
    assert!(s.action("intake.add").is_none());
    assert_eq!(s.action("intake.send").unwrap().0, SEND);
    s.reply(SEND, &Value::Null);
    assert!(s.action("intake.send").is_none());
}

#[test]
fn local_inputs_only_and_no_implicit_picker_in_tests() {
    for ext in ["rsdf", "DLC", "ccf"] {
        assert!(file(&format!(r"D:\example.{ext}"), true))
    }
    for input in [
        r"\\server\files\links.dlc",
        "https://example.invalid/a.dlc",
        "relative.ccf",
        r"C:\file:stream.dlc",
    ] {
        let mut s = Intake::default();
        assert!(
            s.open("container-import", input, &settings(), &hello())
                .is_none()
        );
    }
    let mut s = Intake::default();
    assert!(
        s.open("torrent-add", "magnet:?xt=example", &settings(), &json!({}))
            .is_none()
    );
}
