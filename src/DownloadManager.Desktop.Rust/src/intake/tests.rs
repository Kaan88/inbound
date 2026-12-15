use super::*;

const LISTED: &str = "294cc5ba-4733-4ed1-99af-12dc2567c1c4";
fn completed() -> Value {
    json!({"id":"231322ca-ae34-4042-b735-38fa9f1c226d","state":"completed",
        "torrentFileReady":true,"finalFilePath":"/downloads/private/final.torrent"})
}

#[test]
fn listed_copy_needs_separate_review_and_live_source_and_torrent() {
    for host in [hello(), managed()] {
        let mut s = Intake::default();
        let jobs = [completed(), json!({"id":LISTED,"torrent":{}})];
        let request = s.open_as_torrent(&jobs[0], &settings(), &host);
        if host["managed"] == true {
            assert!(request.is_none());
            assert_eq!(s.action("intake.confirm").unwrap().0, INSPECT);
        } else {
            assert_eq!(request.unwrap().0, INSPECT);
        }
        s.reply(
            INSPECT,
            &json!({"ok":true,"kind":"torrentFile","existingJobId":LISTED}),
        );
        assert!(s.action("intake.add").is_none());
        assert!(s.action("intake.remove-copy").is_none());
        assert!(s.action("intake.cleanup").is_none());
        assert!(s.review == Some(Review::Cleanup));
        assert!(s.action("intake.confirm").is_none());
        assert!(s.action("intake.next").is_none());
        assert!(s.action("intake.keep").is_none());
        assert!(s.review.is_none() && s.pending.is_none());
        s.action("intake.cleanup");
        let (kind, mut body) = s.action("intake.remove-copy").unwrap();
        assert_eq!(kind, ADD);
        assert_eq!(s.resolve_job_input(&jobs[..1], &kind, &mut body), Err(()));
        assert_eq!(s.resolve_job_input(&jobs[1..], &kind, &mut body), Err(()));
        let mut unsafe_body = body.clone();
        unsafe_body["onlyIfListed"] = json!(false);
        assert_eq!(s.resolve_job_input(&jobs, &kind, &mut unsafe_body), Err(()));
        assert_eq!(s.resolve_job_input(&jobs, &kind, &mut body), Ok(true));
        assert_eq!(
            body,
            json!({"fromJobId":jobs[0]["id"], "input":"",
            "startMode":"later","onlyIfListed":true})
        );
        assert!(s.action("intake.remove-copy").is_none());
        s.reply("torrent.addResult", &json!({"ok":true,"existing":true}));
        assert!(s.notice.contains("requested"));
        assert!(s.action("intake.next").is_none());
        s.action(&format!("intake.show.{LISTED}"));
        assert_eq!(s.take_show_job().as_deref(), Some(LISTED));
    }
}

#[test]
fn refused_or_uncertain_cleanup_never_falls_back_to_an_add_or_remove() {
    for result in [json!({"ok":false}), Value::Null, json!({"ok":true})] {
        let mut s = Intake::default();
        s.open_as_torrent(&completed(), &settings(), &hello());
        s.reply(
            INSPECT,
            &json!({"ok":true,"kind":"torrentFile","existingJobId":LISTED}),
        );
        s.action("intake.cleanup");
        s.action("intake.remove-copy").unwrap();
        s.reply(ADD, &result);
        assert!(!s.notice.contains("requested"));
        for action in [
            "intake.next",
            "intake.cleanup",
            "intake.remove-copy",
            "intake.add",
        ] {
            assert!(s.action(action).is_none());
        }
        assert!(s.pending.is_none());
    }
}

#[test]
fn provider_removal_needs_specific_consent_and_never_replays() {
    for (reply, expected) in [
        (json!({"ok":true,"sourceRemoved":true}), "file removed"),
        (
            json!({"ok":true,"existing":true,"sourceRemoved":false}),
            "file kept",
        ),
        (json!({"ok":true}), "Check the original"),
        (json!({"ok":false}), "Check the original"),
        (Value::Null, "Unconfirmed"),
    ] {
        let mut s = Intake::default();
        let mut job = completed();
        job["finalFilePath"] = json!(r"C:\private\one.torrent");
        let jobs = std::slice::from_ref(&job);
        let (kind, mut body) = s
            .open_as_torrent(&job, &json!({"torrentRoute":"provider"}), &hello())
            .unwrap();
        assert_eq!(kind, CLASSIFY);
        assert_eq!(s.resolve_job_input(jobs, &kind, &mut body), Ok(true));
        assert_eq!(
            body,
            json!({"fromJobId":job["id"],"text":job["finalFilePath"],"withFiles":true})
        );
        s.reply(
            "remote.classifyResult",
            &json!({"ok":true,"kind":"torrentFile","sourceToken":"00aBcD"}),
        );
        assert!(s.action("intake.add-remove").is_none());
        assert!(s.action("intake.add").is_none());
        assert!(s.review == Some(Review::ProviderRemoval));
        for id in [
            "intake.next",
            "intake.add",
            "intake.confirm",
            "intake.remove-copy",
            "intake.keep",
        ] {
            assert!(s.action(id).is_none());
        }
        assert!(s.review.is_none() && s.pending.is_none());
        assert!(s.action("intake.add").is_none());
        let (kind, mut body) = s.action("intake.add-remove").unwrap();
        assert_eq!(kind, PROVIDER);
        assert_eq!(
            s.resolve_job_input(&[completed()], &kind, &mut body),
            Err(())
        );
        assert_eq!(s.resolve_job_input(jobs, &kind, &mut body), Ok(true));
        assert_eq!(body["fromJobId"], job["id"]);
        assert_eq!(body["input"], job["finalFilePath"]);
        assert_eq!(body["sourceToken"], "00aBcD");
        assert!(s.action("intake.add-remove").is_none());
        s.reply("remote.addResult", &reply);
        assert!(s.notice.contains(expected), "{}", s.notice);
        assert!(s.groups[0].source_token.is_none());
        for id in [
            "intake.next",
            "intake.add",
            "intake.add-remove",
            "intake.read",
        ] {
            assert!(s.action(id).is_none());
        }
    }
}

#[test]
fn reinspection_discards_provider_token_and_legacy_add_is_path_only() {
    let mut s = Intake::default();
    let job = completed();
    s.open_as_torrent(&job, &json!({"torrentRoute":"provider"}), &hello());
    s.reply(
        CLASSIFY,
        &json!({"ok":true,"kind":"torrentFile","sourceToken":"abcd"}),
    );
    assert_eq!(s.action("intake.route.0").unwrap().0, INSPECT);
    assert!(s.groups[0].source_token.is_none());
    s.reply(INSPECT, &Value::Null);
    assert_eq!(s.action("intake.route.0").unwrap().0, CLASSIFY);
    s.reply(
        CLASSIFY,
        &json!({"ok":true,"kind":"torrentFile","sourceToken":"abcd"}),
    );
    assert_eq!(s.action("intake.read").unwrap().0, CLASSIFY);
    assert!(s.groups[0].source_token.is_none());
    s.reply(
        CLASSIFY,
        &json!({"ok":true,"kind":"torrentFile","sourceToken":"not hex"}),
    );
    assert!(s.action("intake.add").is_none());
    assert_eq!(s.action("intake.read").unwrap().0, CLASSIFY);
    s.reply(CLASSIFY, &json!({"ok":true,"kind":"torrentFile"}));
    let (kind, mut body) = s.action("intake.add").unwrap();
    assert_eq!(
        s.resolve_job_input(std::slice::from_ref(&job), &kind, &mut body),
        Ok(true)
    );
    assert_eq!(body["input"], job["finalFilePath"]);
    assert!(body.get("sourceToken").is_none() && body.get("fromJobId").is_none());
}

#[test]
fn provider_success_keeps_the_source_even_for_existing_items() {
    for existing in [true, false] {
        let mut s = Intake::default();
        let settings = json!({"torrentRoute":"provider","torrentsEnabled":true});
        assert_eq!(
            s.open_as_torrent(&completed(), &settings, &hello())
                .unwrap()
                .0,
            CLASSIFY
        );
        s.reply(
            CLASSIFY,
            &json!({"ok":true,"kind":"torrentFile","existingJobId":LISTED}),
        );
        assert!(s.action("intake.cleanup").is_none());
        assert!(s.review.is_none());
        assert_eq!(s.action("intake.add").unwrap().0, PROVIDER);
        s.reply(PROVIDER, &json!({"ok":true,"existing":existing}));
        assert!(
            s.notice
                .contains("Original download and .torrent file kept")
        );
        assert!(s.action("intake.next").is_none());
        assert!(s.action("intake.remove-copy").is_none());
    }
}

#[test]
fn show_listed_is_bound_to_current_review_and_drops_private_inputs() {
    let mut s = Intake::default();
    let show = format!("intake.show.{LISTED}");
    let private = "magnet:?xt=a&tr=https://example.invalid/passkey";
    s.open("torrent-add", private, &settings(), &hello());
    s.reply(
        INSPECT,
        &json!({"ok":true,"kind":"magnet","existingJobId":LISTED,"name":private}),
    );
    assert_eq!(s.groups[0].name, "Magnet");
    assert!(s.action("intake.cleanup").is_none());
    assert!(s.review.is_none());
    assert_eq!(s.chosen(), 0);
    s.editors.source.set_text("magnet:?xt=b");
    assert!(s.action(&show).is_none());
    assert!(s.take_show_job().is_none());
    s.action("intake.read").unwrap();
    s.reply(
        INSPECT,
        &json!({"ok":true,"kind":"magnet","existingJobId":private}),
    );
    assert!(s.groups[0].listed.is_none());
    s.action(&show);
    assert!(s.take_show_job().is_none());
    s.action("intake.read").unwrap();
    s.reply(
        INSPECT,
        &json!({"ok":true,"kind":"magnet","existingJobId":LISTED}),
    );
    assert!(s.action(&show).is_none());
    assert!(!s.visible() && s.groups.is_empty() && s.editors.source.text().is_empty());
    assert_eq!(s.take_show_job().as_deref(), Some(LISTED));
    assert!(s.take_show_job().is_none());
}

#[test]
fn only_host_confirmed_downloads_can_open_as_torrent() {
    for (key, value) in [
        ("state", json!("running")),
        ("torrentFileReady", Value::Null),
        ("torrent", json!({})),
        ("fileRemovedAfterExtraction", json!(true)),
        ("isRemote", json!(true)),
        ("finalFilePath", json!(" ")),
        (
            "finalFilePath",
            json!("https://example.invalid/private.torrent"),
        ),
        ("id", json!("magnet:?xt=private")),
    ] {
        let mut job = completed();
        job[key] = value;
        let mut s = Intake::default();
        assert!(!opens_as_torrent(&job));
        assert!(s.open_as_torrent(&job, &settings(), &hello()).is_none());
        assert!(!s.visible());
    }
}

#[test]
fn open_as_torrent_revalidates_before_inspect_and_add() {
    let mut s = Intake::default();
    let job = completed();
    let jobs = std::slice::from_ref(&job);
    let (kind, mut body) = s.open_as_torrent(&job, &settings(), &hello()).unwrap();
    assert_eq!(kind, INSPECT);
    assert!(!body.to_string().contains("private"));
    assert_eq!(s.resolve_job_input(jobs, &kind, &mut body), Ok(true));
    assert_eq!(body["fromJobId"], job["id"]);
    assert_eq!(body["input"], "");
    s.reply(
        INSPECT,
        &json!({"ok":true,"kind":"torrentFile","files":[{"index":0,"path":"one"}]}),
    );
    let (kind, mut body) = s.action("intake.add").unwrap();
    assert_eq!(kind, ADD);
    let mut stale = body.clone();
    assert_eq!(s.resolve_job_input(&[], &kind, &mut body), Err(()));
    let mut changed = job.clone();
    changed["finalFilePath"] = json!("/downloads/replaced.torrent");
    assert_eq!(s.resolve_job_input(&[changed], &kind, &mut body), Err(()));
    assert_eq!(s.resolve_job_input(jobs, &kind, &mut body), Ok(true));
    assert_eq!(body["fromJobId"], job["id"]);
    assert!(!body.to_string().contains("private"));
    s.action("intake.cancel");
    assert_eq!(s.resolve_job_input(jobs, &kind, &mut stale), Err(()));
}

#[test]
fn managed_row_is_not_a_local_upload_and_route_changes_need_consent() {
    let mut s = Intake::default();
    let mut job = completed();
    let path = r"C:\private\one.torrent";
    job["finalFilePath"] = json!(path);
    let mut server = managed();
    server["capabilities"] = json!(["torrents", "remote"]);
    assert!(s.open_as_torrent(&job, &settings(), &server).is_none());
    assert!(!s.editors.source.text().contains("private"));
    assert!(s.action("intake.next").is_none());
    let (kind, mut body) = s.action("intake.confirm").unwrap();
    assert_eq!(
        s.resolve_job_input(std::slice::from_ref(&job), &kind, &mut body),
        Ok(true)
    );
    assert_eq!(body["fromJobId"], job["id"]);
    s.reply(
        INSPECT,
        &json!({"ok":true,"kind":"torrentFile","existingJobId":LISTED}),
    );
    assert!(s.action("intake.route.0").is_none());
    assert!(s.action("intake.next").is_none());
    let (kind, mut body) = s.action("intake.confirm").unwrap();
    assert_eq!(kind, CLASSIFY);
    assert_eq!(
        s.resolve_job_input(std::slice::from_ref(&job), &kind, &mut body),
        Ok(true)
    );
    assert_eq!(body["text"], path);
    assert!(body.get("fromJobId").is_none());
    s.reply(
        CLASSIFY,
        &json!({"ok":true,"kind":"torrentFile","sourceToken":"abcd"}),
    );
    s.action(&format!("intake.show.{LISTED}"));
    assert!(s.take_show_job().is_none());
    let (kind, mut body) = s.action("intake.add").unwrap();
    assert_eq!(s.resolve_job_input(&[job], &kind, &mut body), Ok(true));
    assert_eq!(body["input"], path);
    assert!(body.get("fromJobId").is_none() && body.get("sourceToken").is_none());
    s.reply(PROVIDER, &json!({"ok":true}));
    assert!(s.notice.contains("file kept"));
    s.action("intake.cancel");
    assert!(s.open("torrent-add", path, &settings(), &server).is_none());
    assert!(s.action("intake.confirm").is_none());
    assert!(s.review_problem(Review::Inspect).is_some());
}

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

#[test]
fn disabled_local_only_keeps_private_draft_and_edits_across_options() {
    let mut s = Intake::default();
    let host = json!({"capabilities":["settings","settingsCompareAndSwap","torrents"]});
    let off = json!({"revision":0,"torrentsEnabled":false});
    let private = "magnet:?xt=a&tr=https://example.invalid/private";
    assert!(s.open("torrent-add", private, &off, &host).is_none());
    assert!(s.can_open_options());
    assert_eq!(s.editors.source.text(), "[Private magnet 1]");
    assert!(s.action("intake.provider").is_none());
    let edited = "[Private magnet 1]\nD:\\test\\two.torrent";
    s.editors.source.set_text(edited);
    s.editors.dest.field_mut().set_text("D:\\test");
    s.resume_options(&off, &host);
    assert!(s.can_open_options());
    assert_eq!(s.editors.source.text(), edited);
    s.resume_options(&settings(), &host);
    assert!(!s.can_open_options());
    assert_eq!(s.editors.source.text(), edited);
    assert!(s.action("intake.next").is_none());
    assert!(s.action("intake.add").is_none());
    let (kind, body) = s.action("intake.read").unwrap();
    assert_eq!(kind, INSPECT);
    assert_eq!(body["input"], private);
    assert_eq!(body["destination"], "D:\\test");
    assert_eq!(s.groups.len(), 2);
    assert_eq!(s.editors.source.text(), edited);
}

#[test]
fn disabled_managed_guidance_never_opens_local_options_or_skips_review() {
    let mut s = Intake::default();
    let mut server = managed();
    server["capabilities"] = json!(["torrents", "remote", "settings", "settingsCompareAndSwap"]);
    let off = json!({"revision":1,"torrentsEnabled":false});
    assert!(
        s.open("torrent-add", "magnet:?xt=a", &off, &server)
            .is_none()
    );
    assert!(s.disabled_reason().unwrap().contains("on this server"));
    assert!(!s.can_open_options());
    s.resume_options(&settings(), &hello());
    assert!(s.action("intake.read").is_none());
    assert!(s.action("intake.provider").is_none());
    assert!(s.action("intake.next").is_none());
    assert_eq!(s.action("intake.confirm").unwrap().0, CLASSIFY);
}

#[test]
fn unsupported_and_read_only_hosts_do_not_offer_options() {
    for (host, reason) in [
        (
            json!({"capabilities":["settings","settingsCompareAndSwap"]}),
            "does not support",
        ),
        (hello(), "read-only"),
    ] {
        let mut s = Intake::default();
        let off = json!({"revision":1,"torrentsEnabled":false});
        assert!(s.open("torrent-add", "", &off, &host).is_none());
        assert!(!s.can_open_options());
        assert!(s.disabled_reason().unwrap().contains(reason));
    }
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
