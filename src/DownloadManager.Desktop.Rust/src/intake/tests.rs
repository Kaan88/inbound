use super::*;

const LISTED: &str = "294cc5ba-4733-4ed1-99af-12dc2567c1c4";
const INFO_HASH: &str = "847ade80641d57b5cd77da6640b90f14408aa7d8";
const LOCAL_TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const PROVIDER_TOKEN: &str = "FEDCBA9876543210FEDCBA9876543210FEDCBA9876543210FEDCBA9876543210";
fn inspected_source(listed: bool) -> Value {
    json!({"ok":true,"kind":"torrentFile","infoHash":INFO_HASH,"sourceToken":LOCAL_TOKEN,
        "existingJobId":listed.then_some(LISTED),"files":[{"index":0,"path":"one"}]})
}
fn completed() -> Value {
    json!({"id":"231322ca-ae34-4042-b735-38fa9f1c226d","state":"completed",
        "torrentFileReady":true,"finalFilePath":"/downloads/private/final.torrent"})
}

#[test]
fn account_survives_cancel_show_and_cancelled_picker() {
    let mut s = Intake::default();
    s.set_torrent_account(true);
    s.open("torrent-add", "magnet:?xt=one", &settings(), &hello());
    s.action("intake.cancel");
    s.open("container-import", "", &settings(), &hello());
    assert!(!s.visible());
    s.open("torrent-add", "magnet:?xt=two", &settings(), &hello());
    assert!(s.can_provider());
    s.reply(
        INSPECT,
        &json!({"ok":true,"kind":"magnet","existingJobId":LISTED}),
    );
    s.action(&format!("intake.show.{LISTED}"));
    assert_eq!(s.take_show_job().as_deref(), Some(LISTED));
    let request = s.open(
        "torrent-add",
        "magnet:?xt=three",
        &json!({"torrentRoute":"provider"}),
        &hello(),
    );
    assert_eq!(request.unwrap().0, CLASSIFY);
}

#[test]
fn key_replacement_retires_classifications_cached_ids_and_removal_consent() {
    let mut s = Intake::default();
    s.set_torrent_account(true);
    let options = json!({"torrentRoute":"provider"});
    s.open_as_torrent(&completed(), &options, &hello());
    s.track_request("old");
    s.account_replaced();
    assert!(s.can_provider() && !s.current_request("old"));
    assert!(s.action("intake.next").is_none());
    assert_eq!(s.action("intake.read").unwrap().0, CLASSIFY);
    s.reply(CLASSIFY,&json!({"ok":true,"kind":"torrentFile","sourceToken":PROVIDER_TOKEN,
        "cached":true,"files":[{"relativePath":"video","fileId":"old","selectable":true,"size":100}]}));
    s.action("intake.add");
    assert!(s.review == Some(Review::ProviderRemoval));
    s.account_replaced();
    assert!(s.groups[0].provider_token.is_none() && s.groups[0].rows.is_empty());
    assert!(s.groups[0].cache.is_empty());
    assert!(s.review.is_none());
    assert!(s.action("intake.add-remove").is_none());
    assert!(s.action("intake.add").is_none());
}

#[test]
fn key_replacement_revokes_managed_route_and_preview_without_auto_sending() {
    let mut s = Intake::default();
    s.set_torrent_account(true);
    s.open("torrent-add", "magnet:?xt=one", &settings(), &managed());
    s.action("intake.confirm").unwrap();
    s.reply(INSPECT, &json!({"ok":true,"kind":"magnet"}));
    s.action("intake.route.0");
    assert!(s.review == Some(Review::Route(0)));
    s.account_replaced();
    assert!(s.review.is_none());
    assert!(s.action("intake.confirm").is_none());
    assert!(s.groups[0].chosen() && !s.groups[0].provider);
    s.action("intake.cancel");
    s.open(
        "container-import",
        r"C:\test\one.dlc",
        &settings(),
        &hello(),
    );
    s.track_request("old-preview");
    s.account_replaced();
    assert!(!s.current_request("old-preview"));
    assert_eq!(s.action("intake.read").unwrap().0, PREVIEW);
    s.reply(PREVIEW,&json!({"ok":true,"previewId":"old","entries":[{"entryId":42,"canAdd":true,"kind":"magnet"}]}));
    assert_eq!(s.chosen(), 1);
    s.account_replaced();
    assert!(s.preview.is_none() && s.action("intake.add").is_none());
}

#[test]
fn guarded_add_and_cleanup_require_local_windows_capability_and_both_proofs() {
    let mut nonlocal = managed();
    nonlocal["capabilities"] = json!(["torrents", "torrentSourceGuard"]);
    let legacy = json!({"hostKind":"windows","capabilities":["torrents"]});
    for listed in [false, true] {
        for (host, key, value) in [
            (nonlocal.clone(), "sourceToken", json!(LOCAL_TOKEN)),
            (legacy.clone(), "sourceToken", json!(LOCAL_TOKEN)),
            (hello(), "sourceToken", Value::Null),
            (hello(), "sourceToken", json!("a".repeat(63))),
            (hello(), "sourceToken", json!("z".repeat(64))),
            (hello(), "infoHash", Value::Null),
            (hello(), "infoHash", json!("bad")),
        ] {
            let mut s = Intake::default();
            let mut inspected = inspected_source(listed);
            inspected[key] = value;
            s.open_as_torrent(&completed(), &settings(), &host);
            if host["managed"] == true {
                s.action("intake.confirm").unwrap();
            }
            s.reply(INSPECT, &inspected);
            assert!(s.groups[0].local_proof.is_none());
            assert!(!s.groups[0].status.is_empty());
            assert!(s.action("intake.add").is_none());
            s.action("intake.cleanup");
            assert!(s.review.is_none());
            assert!(s.action("intake.remove-copy").is_none());
        }
    }
}

#[test]
fn guarded_local_add_claims_cleanup_only_on_positive_confirmation() {
    for removed in [Value::Null, json!(false), json!(true)] {
        let mut s = Intake::default();
        s.open_as_torrent(&completed(), &settings(), &hello());
        s.reply(INSPECT, &inspected_source(false));
        let (kind, mut body) = s.action("intake.add").unwrap();
        let mut injected = body.clone();
        injected["sourceToken"] = json!(PROVIDER_TOKEN);
        assert_eq!(
            s.resolve_job_input(&[completed()], &kind, &mut injected),
            Err(())
        );
        assert_eq!(
            s.resolve_job_input(&[completed()], &kind, &mut body),
            Ok(true)
        );
        s.reply(ADD, &json!({"ok":true,"sourceRemoved":removed}));
        assert_eq!(s.notice.contains("file removed"), removed == true);
        assert!(s.action("intake.add").is_none());
    }
}

#[test]
fn listed_copy_needs_separate_review_and_live_source_and_torrent() {
    let mut s = Intake::default();
    let jobs = [completed(), json!({"id":LISTED,"torrent":{}})];
    let request = s.open_as_torrent(&jobs[0], &settings(), &hello());
    assert_eq!(request.unwrap().0, INSPECT);
    s.reply(INSPECT, &inspected_source(true));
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
            "expectedSourceHash":INFO_HASH, "sourceToken":LOCAL_TOKEN,
            "startMode":"later","onlyIfListed":true})
    );
    assert!(s.action("intake.remove-copy").is_none());
    s.reply(
        "torrent.addResult",
        &json!({"ok":true,"existing":true,"sourceRemoved":true}),
    );
    assert!(s.notice.contains("file removed"));
    assert!(s.action("intake.next").is_none());
    s.action(&format!("intake.show.{LISTED}"));
    assert_eq!(s.take_show_job().as_deref(), Some(LISTED));
}

#[test]
fn refused_or_uncertain_cleanup_never_falls_back_to_an_add_or_remove() {
    for result in [
        json!({"ok":false}),
        Value::Null,
        json!({"ok":true,"existing":true}),
        json!({"ok":true,"existing":true,"sourceRemoved":false}),
    ] {
        let mut s = Intake::default();
        s.open_as_torrent(&completed(), &settings(), &hello());
        s.reply(INSPECT, &inspected_source(true));
        s.action("intake.cleanup");
        s.action("intake.remove-copy").unwrap();
        s.reply(ADD, &result);
        assert!(!s.notice.contains("file removed"));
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
        s.set_torrent_account(true);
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
            &json!({"ok":true,"kind":"torrentFile","sourceToken":PROVIDER_TOKEN}),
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
        assert_eq!(body["sourceToken"], PROVIDER_TOKEN);
        assert!(body.get("expectedSourceHash").is_none());
        assert!(s.action("intake.add-remove").is_none());
        s.reply("remote.addResult", &reply);
        assert!(s.notice.contains(expected), "{}", s.notice);
        assert!(s.groups[0].provider_token.is_none());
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
    s.set_torrent_account(true);
    let job = completed();
    s.open_as_torrent(&job, &json!({"torrentRoute":"provider"}), &hello());
    s.reply(
        CLASSIFY,
        &json!({"ok":true,"kind":"torrentFile","sourceToken":PROVIDER_TOKEN}),
    );
    assert_eq!(s.action("intake.route.0").unwrap().0, INSPECT);
    assert!(s.groups[0].provider_token.is_none());
    s.reply(INSPECT, &Value::Null);
    assert_eq!(s.action("intake.route.0").unwrap().0, CLASSIFY);
    s.reply(
        CLASSIFY,
        &json!({"ok":true,"kind":"torrentFile","sourceToken":PROVIDER_TOKEN}),
    );
    assert_eq!(s.action("intake.read").unwrap().0, CLASSIFY);
    assert!(s.groups[0].provider_token.is_none());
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
        s.set_torrent_account(true);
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
    s.reply(INSPECT, &inspected_source(false));
    let (kind, mut body) = s.action("intake.add").unwrap();
    assert_eq!(kind, ADD);
    let mut stale = body.clone();
    assert_eq!(s.resolve_job_input(&[], &kind, &mut body), Err(()));
    let mut changed = job.clone();
    changed["finalFilePath"] = json!("/downloads/replaced.torrent");
    assert_eq!(s.resolve_job_input(&[changed], &kind, &mut body), Err(()));
    assert_eq!(s.resolve_job_input(jobs, &kind, &mut body), Ok(true));
    assert_eq!(body["fromJobId"], job["id"]);
    assert_eq!(body["sourceToken"], LOCAL_TOKEN);
    assert_eq!(body["expectedSourceHash"], INFO_HASH);
    assert!(!body.to_string().contains("private"));
    s.action("intake.cancel");
    assert_eq!(s.resolve_job_input(jobs, &kind, &mut stale), Err(()));
}

#[test]
fn managed_row_is_not_a_local_upload_and_route_changes_need_consent() {
    let mut s = Intake::default();
    s.set_torrent_account(true);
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
    s.set_torrent_account(true);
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
    s.set_torrent_account(true);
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
    json!({"hostKind":"windows","capabilities":["torrents","remote","torrentSourceGuard"]})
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
    s.set_torrent_account(true);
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
        s.set_torrent_account(true);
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
fn account_notice_does_not_hide_the_container_limit_and_reread_clears_it() {
    let mut s = Intake::default();
    let mut body = json!({"ok":true,"linkLimitExceeded":true,"accountProblem":"No account",
        "entries":[{"entryId":1,"displayName":"one.zip"}]});
    s.preview(&body);
    assert!(s.link_limit_exceeded && s.notice.contains("Options"));
    body["linkLimitExceeded"] = json!(false);
    s.preview(&body);
    assert!(!s.link_limit_exceeded);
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
fn torrent_selection_toggles_restore_each_file_priority() {
    let mut s = Intake::default();
    s.open(
        "torrent-add",
        r"C:\test\sample.torrent",
        &settings(),
        &hello(),
    );
    s.reply(
        INSPECT,
        &json!({"ok":true,"kind":"torrentFile","files":[
        {"path":"first","index":8},{"path":"second","index":2},{"path":"third","index":4}]}),
    );
    s.action("intake.priority.0.0");
    s.action("intake.priority.0.1");
    s.action("intake.priority.0.1");
    for (off, on) in [
        ("intake.none", "intake.all"),
        ("intake.group.0", "intake.group.0"),
    ] {
        s.action(off);
        assert_eq!(s.chosen(), 0);
        assert!(s.groups[0].rows.iter().all(|r| r.effective_priority() == 0));
        s.action(on);
    }
    s.action("intake.row.0.0");
    s.action("intake.row.0.0");
    let (_, add) = s.action("intake.add").unwrap();
    assert_eq!(add["files"], "all");
    assert_eq!(
        add["priorities"],
        json!([
        {"index":8,"priority":"high"},{"index":2,"priority":"low"}])
    );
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
    s.set_torrent_account(true);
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
fn container_selection_keeps_identically_named_packages_and_loose_links_independent() {
    let mut s = Intake::default();
    s.open(
        "container-import",
        r"C:\test\links.dlc",
        &settings(),
        &hello(),
    );
    let preview = "50000000-0000-4000-8000-000000000001";
    s.reply(
        "remote.container.previewResult",
        &json!({"ok":true,"previewId":preview,"canSendToJd":true,
        "packages":[{"index":2,"name":"Mirror"},{"index":8,"name":"Mirror"}],
        "entries":[
            {"entryId":4,"packageIndex":8,"kind":"hosterLink","canAdd":true},
            {"entryId":5,"packageIndex":2,"kind":"magnet","canAdd":true},
            {"entryId":6,"kind":"folderLink","canAdd":true},
            {"entryId":7,"packageIndex":8,"kind":"undetermined","canAdd":true},
            {"entryId":8,"kind":"unsupported","canAdd":false}
        ]}),
    );
    assert!(!s.send);
    assert_eq!(s.groups.len(), 3);
    assert_eq!(s.chosen(), 3);
    {
        use mdshared_ui::a11y::{Tree, accesskit::Role, id};
        let mut tree = Tree::new(id("root"));
        let hits = ["intake.group.0", "intake.row.0.0", "intake.cancel"]
            .map(|k| (mdshared_ui::gfx::Rect::new(0., 0., 90., 30.), k.to_string()));
        tree.begin();
        let focus = crate::access::build(
            &mut tree,
            1.,
            &hits,
            &[],
            &crate::list::List::default(),
            "",
            crate::access::View {
                intake: Some(&s),
                ..Default::default()
            },
        );
        let dialog = tree.get_mut(id("container.dialog")).unwrap();
        assert!(dialog.is_modal());
        assert_eq!(dialog.label(), Some("Import Link Container"));
        for (key, title) in [
            ("intake.group.0", "Group 1: Mirror"),
            ("intake.row.0.0", "Group 1, link 1"),
        ] {
            let node = tree.get_mut(id(key)).unwrap();
            assert_eq!(node.role(), Role::CheckBox);
            assert_eq!(node.label(), Some(title));
        }
        tree.end(focus);
    }
    s.action("intake.group.0");
    s.action("intake.group.1");
    s.action("intake.mode");
    // The Host retains each entry's placement. Only the preview and selected
    // entry IDs identify the groups, even when their display names collide.
    let (command, body) = s.action("intake.add").unwrap();
    assert_eq!(command, IMPORT);
    assert_eq!(
        body,
        json!({
            "previewId":preview, "entryIds":[4,7,6], "approveUncached":true,
            "destination":null, "queueId":7, "startMode":"later"
        })
    );
}

#[test]
fn container_grouping_is_bound_to_the_preview_and_survives_retry() {
    for combine in [true, false] {
        let mut s = Intake::default();
        s.open(
            "container-import",
            r"C:\test\links.dlc",
            &settings(),
            &hello(),
        );
        let mut preview = json!({"ok":true,"previewId":"first","canCombinePackages":true,
            "packages":[{"index":0,"name":"One"},{"index":1,"name":"Two"}],
            "entries":[{"entryId":3,"packageIndex":0,"kind":"magnet","canAdd":true},
                       {"entryId":8,"packageIndex":1,"kind":"magnet","canAdd":true}]});
        s.reply(PREVIEW, &preview);
        if !combine {
            s.action("intake.package");
        }
        let first = s.action("intake.add").unwrap();
        assert_eq!(first.0, IMPORT);
        assert_eq!(first.1["entryIds"], json!([3, 8]));
        assert_eq!(first.1["keepAsOnePackage"], combine);
        s.action("intake.package");
        assert_eq!(s.separate_packages, !combine);
        s.reply(
            IMPORT,
            &json!({"ok":false,"outcomes":[
            {"entryId":3,"ok":false},{"entryId":8,"ok":false}]}),
        );
        s.action("intake.package");
        assert_eq!(s.action("intake.add").unwrap(), first);
        s.reply(IMPORT, &json!({"ok":false,"outcomes":[]}));
        assert_eq!(s.action("intake.read").unwrap().0, PREVIEW);
        preview["previewId"] = json!("second");
        s.reply(PREVIEW, &preview);
        assert_eq!(
            s.action("intake.add").unwrap().1["keepAsOnePackage"],
            combine
        );
        s.reply(
            IMPORT,
            &json!({"ok":false,"outcomes":[
            {"entryId":3,"ok":true},{"entryId":8,"ok":false}]}),
        );
        s.action("intake.package");
        assert_eq!(s.separate_packages, !combine);
        assert!(s.action("intake.add").is_none());
    }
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
        "canCombinePackages":false,"packages":[{"index":3,"name":"Test","hasArchivePassword":true}],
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
    s.action("intake.package");
    assert!(!s.separate_packages);
    let (command, add) = s.action("intake.add").unwrap();
    assert_eq!(command, IMPORT);
    assert!(add.get("keepAsOnePackage").is_none());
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
fn remote_capability_alone_never_releases_a_torrent_to_a_provider() {
    let mut s = Intake::default();
    let options = json!({"torrentsEnabled":false,"torrentRoute":"provider"});
    assert!(
        s.open("torrent-add", "magnet:?xt=one", &options, &hello())
            .is_none()
    );
    assert!(s.action("intake.provider").is_none());
    s.set_torrent_account(true);
    assert!(s.action("intake.next").is_none());
    assert_eq!(s.action("intake.provider").unwrap().0, CLASSIFY);
    s.track_request("old-account");
    s.set_torrent_account(false);
    assert!(!s.current_request("old-account"));
    s.reply(CLASSIFY, &json!({"ok":true,"kind":"magnet"}));
    assert!(s.action("intake.add").is_none());
    assert!(s.action("intake.next").is_none());
}

#[test]
fn replacement_inspection_retires_same_kind_reply_and_old_batch() {
    let mut s = Intake::default();
    s.open(
        "torrent-add",
        "magnet:?xt=one\nmagnet:?xt=two",
        &settings(),
        &hello(),
    );
    s.track_request("first");
    s.editors.source.set_text("magnet:?xt=three");
    let (kind, body) = s.action("intake.read").unwrap();
    assert_eq!(kind, INSPECT);
    assert_eq!(body["input"], "magnet:?xt=three");
    s.track_request("second");
    assert!(!s.current_request("first"));
    assert!(s.current_request("second"));
    s.reply(INSPECT, &json!({"ok":true,"kind":"magnet","name":"new"}));
    assert!(!s.current_request("second"));
    assert!(s.action("intake.next").is_none());
    assert_eq!(
        s.action("intake.add").unwrap().1["input"],
        "magnet:?xt=three"
    );
}

#[test]
fn destination_measurement_coalesces_edits_and_sums_selected_bytes_per_folder() {
    let mut s = Intake::default();
    s.open(
        "torrent-add",
        "C:\\one.torrent\nC:\\two.torrent\nC:\\three.torrent",
        &settings(),
        &hello(),
    );
    for path in ["A", "B", "A"] {
        s.reply(
            INSPECT,
            &json!({"ok":true,"kind":"torrentFile","destination":path,"freeBytes":100,
            "files":[{"index":3,"path":"file","size":60}]}),
        );
        s.action("intake.next");
    }
    assert!(s.space_summary().unwrap().1.contains("Not enough"));
    s.action("intake.priority.0.0");
    s.editors.dest.field_mut().set_text("D:\\old");
    s.destination_changed();
    assert_eq!(
        s.action("intake.next").unwrap(),
        (SPACE.into(), json!({"paths":["D:\\old"]}))
    );
    s.editors.dest.field_mut().set_text("D:\\new");
    s.destination_changed();
    assert!(s.action("intake.next").is_none());
    s.reply(
        SPACE,
        &json!({"ok":true,"folders":[{"path":"D:\\old","freeBytes":12}]}),
    );
    assert!(s.groups.iter().all(|g| g.free.is_none()));
    assert_eq!(
        s.action("intake.next").unwrap().1,
        json!({"paths":["D:\\new"]})
    );
    s.reply(
        SPACE,
        &json!({"ok":true,"folders":[{"path":"D:\\new","freeBytes":175}]}),
    );
    assert!(s.space_summary().unwrap().1.contains("Not enough"));
    s.action("intake.group.2");
    assert!(!s.space_summary().unwrap().1.contains("Not enough"));
    s.editors.dest.field_mut().set_text("");
    s.destination_changed();
    assert_eq!(
        s.action("intake.next").unwrap().1,
        json!({"paths":["A","B"]})
    );
    s.reply(
        SPACE,
        &json!({"ok":true,"folders":[{"path":"B","freeBytes":40},{"path":"A","freeBytes":200}]}),
    );
    assert_eq!(s.groups[0].free, Some(200));
    assert_eq!(s.groups[0].rows[0].priority, 2);
    assert!(s.space_summary().unwrap().0.ends_with('B'));
}

#[test]
fn a_transport_error_is_not_a_refused_add() {
    for (kind, retry) in [("error", false), ("torrent.addResult", true)] {
        let mut s = Intake::default();
        s.open("torrent-add", "magnet:?xt=one", &settings(), &hello());
        s.reply(INSPECT, &json!({"ok":true,"kind":"magnet"}));
        let first = s.action("intake.add").unwrap();
        s.reply(kind, &json!({"ok":false}));
        assert!(s.action("intake.next").is_none());
        assert_eq!(s.action("intake.add"), retry.then_some(first));
    }
}

#[test]
fn space_requests_respect_host_limit_and_do_not_block_add() {
    let mut s = Intake::default();
    let input = (0..65)
        .map(|i| format!("magnet:?xt={i}"))
        .collect::<Vec<_>>()
        .join("\n");
    s.open("torrent-add", &input, &settings(), &hello());
    for i in 0..65 {
        s.reply(
            INSPECT,
            &json!({"ok":true,"kind":"magnet","destination":format!("D:\\folder{i}")}),
        );
        s.action("intake.next");
    }
    s.destination_changed();
    let (_, first) = s.action("intake.next").unwrap();
    assert_eq!(items(&first["paths"]).len(), 64);
    s.reply(SPACE, &json!({"ok":true,"folders":[]}));
    assert_eq!(
        s.action("intake.next").unwrap().1,
        json!({"paths":["D:\\folder64"]})
    );
    s.track_request("last-space");
    assert_eq!(s.action("intake.add").unwrap().0, ADD);
    s.track_request("first-add");
    assert!(!s.current_request("last-space"));
    assert!(s.current_request("first-add"));
    s.reply("error", &json!({"ok":false}));
    assert!(s.action("intake.next").is_none());
}

#[test]
fn only_explicit_rejection_unlocks_container_retry() {
    for (kind, result, retry) in [
        (
            IMPORT,
            json!({"ok":false,"outcomes":[{"entryId":7,"ok":false}]}),
            true,
        ),
        (
            IMPORT,
            json!({"ok":false,"outcomes":[{"entryId":8,"ok":false}]}),
            false,
        ),
        ("error", json!({"ok":false}), false),
        (IMPORT, Value::Null, false),
    ] {
        let mut s = Intake::default();
        s.open(
            "container-import",
            r"C:\test\one.dlc",
            &settings(),
            &hello(),
        );
        s.reply(
            PREVIEW,
            &json!({"ok":true,"previewId":"preview",
            "entries":[{"entryId":7,"kind":"magnet","canAdd":true}]}),
        );
        let first = s.action("intake.add").unwrap();
        s.reply(kind, &result);
        assert!(s.action("intake.next").is_none());
        assert_eq!(s.action("intake.add"), retry.then_some(first));
    }
}

#[test]
fn stopped_or_uncertain_handoff_stays_visible_without_replay() {
    for status in [
        "stop",
        "failed",
        "timedOut",
        "rejected",
        "notRunning",
        "invalidInput",
        "sent",
    ] {
        let mut s = Intake::default();
        s.open(
            "container-import",
            r"C:\test\one.ccf",
            &settings(),
            &hello(),
        );
        s.reply(PREVIEW, &json!({"ok":false,"canSendToJd":true}));
        let sent = s.action("intake.send").unwrap();
        s.track_request("handoff");
        if status == "stop" {
            s.action("intake.stop");
            assert!(!s.current_request("handoff"));
            s.reply(SEND, &json!({"ok":false,"status":"rejected"}));
            assert!(s.notice.contains("Stopped waiting"));
        } else {
            s.reply(SEND, &json!({"ok":status=="sent","status":status}));
        }
        assert!(s.visible());
        assert!(s.action("intake.next").is_none());
        let retry = matches!(status, "rejected" | "notRunning");
        assert_eq!(s.action("intake.send"), retry.then_some(sent));
        assert!(s.action("intake.read").is_none());
    }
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

#[cfg(unix)]
#[test]
fn unix_inputs_require_absolute_unambiguous_paths_and_managed_consent() {
    for path in [
        "/dev/test.torrent",
        "/proc/self/fd/1.torrent",
        "/sys/a.torrent",
        "//host/a.torrent",
        "/a//b.torrent",
        "/a/../b.torrent",
        "/./a.torrent",
        "/a\\b.torrent",
        "/a:b.torrent",
        "/a\u{202e}.torrent",
    ] {
        assert_eq!(route(path), None, "{path}");
    }
    for (path, page, command, field) in [
        (
            "/home/user/My File.TORRENT",
            "torrent-add",
            INSPECT,
            "input",
        ),
        ("/tmp/links.dlc", "container-import", PREVIEW, "path"),
    ] {
        assert_eq!(route(path), Some(page));
        let mut s = Intake::default();
        assert!(s.open(page, path, &settings(), &managed()).is_none());
        assert!(s.pending.is_none());
        let (kind, mut body) = s.action("intake.confirm").unwrap();
        assert_eq!(kind, command);
        assert_eq!(body[field], path);
        assert_eq!(s.resolve_job_input(&[], &kind, &mut body), Ok(false));
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn local_unix_source_rejects_links_and_special_files() {
    use std::{
        fs,
        os::unix::{fs::symlink, net::UnixListener},
    };
    let root = if cfg!(target_os = "macos") {
        std::path::PathBuf::from("/private/tmp")
    } else {
        std::env::temp_dir()
    };
    let dir = root.join(Uuid::new_v4().to_string());
    fs::create_dir(&dir).unwrap();
    let path = dir.join("one.torrent");
    fs::write(&path, b"fixture").unwrap();
    let valid = |p: &std::path::Path| local_source(p.to_str().unwrap());
    assert!(valid(&path));
    let link = dir.join("link.torrent");
    symlink(&path, &link).unwrap();
    assert!(!valid(&link));
    symlink(&dir, dir.join("alias")).unwrap();
    assert!(!valid(&dir.join("alias/one.torrent")));
    let socket = dir.join("socket.torrent");
    let _listener = UnixListener::bind(&socket).unwrap();
    assert!(!valid(&socket));
    fs::hard_link(&path, dir.join("hard.torrent")).unwrap();
    assert!(!valid(&path));
    fs::remove_dir_all(dir).unwrap();
}
