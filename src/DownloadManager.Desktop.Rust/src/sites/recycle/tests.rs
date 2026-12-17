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
