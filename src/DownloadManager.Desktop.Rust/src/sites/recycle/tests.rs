use super::*;

fn show_site(sites: &mut Sites, id: &str, path: &Path) {
    sites.visible = true;
    sites.hello = json!({"hostKind":"windows","capabilities":["sites","folderPicker"]});
    sites.site = json!({"id":id,"revision":"1","kind":"sftp","host":"example.invalid"});
    sites.two = true;
    sites.local = Pane {
        path: path.to_str().unwrap().to_owned(),
        ready: true,
        items: vec![json!({"localId":"fixture","name":"fixture.txt"})],
        picked: [0].into_iter().collect(),
        ..Default::default()
    };
}

fn fixture_path() -> PathBuf {
    std::env::temp_dir().join(format!(
        "inbound-recycle-lifecycle-{}",
        uuid::Uuid::new_v4()
    ))
}

fn confirmed(sites: &mut Sites) -> mpsc::Sender<Check<()>> {
    let selection = sites.local_selection().expect("fixture can be reviewed");
    let (tx, rx) = mpsc::channel();
    sites.recycle.worker = Some(Worker::Confirmed {
        origin: Some(Origin {
            site: selection.site,
            parent: selection.parent,
        }),
        result: rx,
    });
    tx
}

#[test]
fn leaving_sites_keeps_confirmed_result_without_reopening_a_pane() {
    let mut sites = Sites::default();
    show_site(&mut sites, "original", &fixture_path());
    let result = confirmed(&mut sites);

    sites.leave_workspace();
    assert!(!sites.visible());
    assert!(sites.local_pending());
    assert!(!sites.poll_recycle());
    result.send(Ok(())).unwrap();
    assert!(sites.poll_recycle());
    assert_eq!(sites.take_recycle_notice(), Some("This PC updated."));
    assert_eq!(sites.take_recycle_notice(), None);
    assert!(sites.local_rx.is_none());
    assert!(!sites.local_pending());
}

#[test]
fn reopening_same_site_preserves_guard_and_refreshes_after_inflight_listing() {
    let mut sites = Sites::default();
    let path = fixture_path();
    show_site(&mut sites, "original", &path);
    let result = confirmed(&mut sites);
    let hello = sites.hello.clone();
    let site = sites.site.clone();

    assert!(sites.open("remote:original", &hello, &[site]).is_some());
    show_site(&mut sites, "original", &path);
    assert!(!sites.can_delete_local());

    let (listing, rx) = mpsc::channel();
    sites.local_rx = Some(rx);
    result.send(Ok(())).unwrap();
    assert!(!sites.poll_recycle());
    assert!(sites.recycle_pending());

    listing.send(Ok(std::mem::take(&mut sites.local))).unwrap();
    assert!(sites.poll_local());
    assert!(sites.recycle_pending());
    assert!(sites.poll_recycle());
    assert!(!sites.recycle_pending());
    assert!(sites.local_rx.is_some());
    assert!(!sites.can_delete_local());
    assert_eq!(sites.notice, "This PC updated.");
    assert_eq!(sites.take_recycle_notice(), None);
}

#[test]
fn unrelated_site_with_same_folder_keeps_its_pane_and_notice() {
    let mut sites = Sites::default();
    let path = fixture_path();
    show_site(&mut sites, "original", &path);
    let result = confirmed(&mut sites);
    sites.leave_workspace();
    show_site(&mut sites, "different", &path);
    sites.notice = "Other site's notice".into();
    assert!(!sites.can_delete_local());

    result.send(Err("The operation failed.")).unwrap();
    assert!(sites.poll_recycle());
    assert_eq!(sites.take_recycle_notice(), Some("The operation failed."));
    assert_eq!(sites.notice, "Other site's notice");
    assert!(sites.local_rx.is_none());
    assert!(sites.can_delete_local());
}

#[test]
fn disconnect_or_host_switch_detaches_even_an_identical_site() {
    let mut sites = Sites::default();
    let path = fixture_path();
    show_site(&mut sites, "original", &path);
    let result = confirmed(&mut sites);
    sites.leave_host();
    let mut sites = std::mem::take(&mut sites);
    show_site(&mut sites, "original", &path);
    assert!(!sites.can_delete_local());

    drop(result);
    assert!(sites.poll_recycle());
    assert_eq!(
        sites.take_recycle_notice(),
        Some("Local operation interrupted. Refresh This PC.")
    );
    assert!(sites.notice.is_empty());
    assert!(sites.local_rx.is_none());
    assert!(sites.can_delete_local());
}

#[test]
fn leaving_retires_unconfirmed_reviews() {
    let mut sites = Sites::default();
    show_site(&mut sites, "original", &fixture_path());
    let (result, rx) = mpsc::channel();
    sites.recycle.worker = Some(Worker::Review(rx));
    sites.leave_workspace();
    assert!(result.send(Err("A retired review completed.")).is_err());
    assert!(!sites.local_pending());
    assert!(!sites.poll_recycle());

    show_site(&mut sites, "original", &fixture_path());
    sites.recycle.review = Some(Plan {
        mode: Mode::Recycle,
        selection: sites.local_selection().unwrap(),
        tree: vec![],
    });
    sites.ask("Review", vec![], "Recycle", REVIEW, Value::Null);
    sites.leave_host();
    assert!(!sites.modal());
    assert!(sites.confirm.is_none());
    assert!(sites.recycle.review.is_none());
    assert!(sites.action("sites.confirm").is_none());
    assert!(!sites.local_pending());
}

#[test]
fn a_transfer_starting_during_review_invalidates_the_local_selection() {
    let mut sites = Sites::default();
    let path = fixture_path();
    show_site(&mut sites, "original", &path);
    let selection = sites.local_selection().unwrap();
    for state in ["running", "paused", "failed"] {
        for folder in [
            path.clone(),
            path.join("FIXTURE.TXT").join("child"),
            path.parent().unwrap().to_owned(),
        ] {
            sites.transfers = vec![
                json!({"state":state, "localFolder":folder,"picked":["fixture.txt"], "filesFailed":1}),
            ];
            assert!(sites.local_selection().is_none(), "{state}");
        }
    }
    sites.transfers = vec![json!({"state":"running","localFolder":path.join("fixture.txt-other")})];
    assert!(sites.local_selection().as_ref() == Some(&selection));
    sites.transfers = vec![json!({"state":"done","filesStopped":1,"localFolder":path})];
    assert!(sites.local_selection().is_none());
    sites.transfers = vec![json!({"state":"done","localFolder":path})];
    assert!(sites.local_selection().as_ref() == Some(&selection));
}

#[test]
fn confirmation_waits_for_transfer_list_and_fails_closed() {
    for body in [
        json!({"transfers":[]}),
        json!({"localRemovalReady":true}),
        json!({"localRemovalReady":true,"transfers":[{}]}),
        json!({"ok":false,"localRemovalReady":true,"transfers":[]}),
        json!({"localRemovalReady":true,"transfers":[{"state":"running","direction":"download","localFolder":std::env::temp_dir()}]}),
    ] {
        let mut sites = Sites::default();
        show_site(&mut sites, "original", &fixture_path());
        sites.recycle.review = Some(Plan {
            mode: Mode::Recycle,
            selection: sites.local_selection().unwrap(),
            tree: vec![],
        });
        sites.ask("Review", vec![], "Recycle", REVIEW, Value::Null);
        sites.last_page = 0;
        assert_eq!(
            sites.action("sites.confirm"),
            Some(("sites.transfer.list".into(), json!({})))
        );
        assert!(sites.recycle.worker.is_none());
        sites.reply("sites.transfer.listResult", &body);
        assert!(sites.recycle.worker.is_none());
        assert!(sites.recycle.checking.is_none());
        assert!(!sites.notice.is_empty());
    }
}

#[test]
fn cancel_during_transfer_check_retires_permission_before_late_reply() {
    let mut s = Sites::default();
    show_site(&mut s, "original", &fixture_path());
    s.recycle.review = Some(Plan {
        mode: Mode::Recycle,
        selection: s.local_selection().unwrap(),
        tree: vec![],
    });
    s.ask("Review", vec![], "Recycle", REVIEW, Value::Null);
    s.last_page = 0;
    assert_eq!(s.action("sites.confirm").unwrap().0, "sites.transfer.list");
    s.action("sites.cancel");
    s.reply(
        "sites.transfer.listResult",
        &json!({"localRemovalReady":true,"transfers":[]}),
    );
    assert!(s.recycle.worker.is_none());
    assert!(s.recycle.checking.is_none());
}

#[test]
fn reservation_is_exclusive_and_follows_the_worker() {
    let pipe = format!(
        r"\\.\pipe\DownloadManager-{:016x}",
        uuid::Uuid::new_v4().as_u128() as u64
    );
    let reserve = || crate::activation::events::reserve_local_removal(&pipe);
    let guard = reserve().unwrap();
    let (tx, rx) = mpsc::channel();
    let done = start(move || {
        let _guard = guard;
        rx.recv().unwrap();
    });
    assert!(reserve().is_err());
    tx.send(()).unwrap();
    done.recv().unwrap();
    assert!(reserve().is_ok());
}
