use super::*;

#[test]
fn paged_torrent_export_only_advances_on_a_correlated_page() {
    let mut m = Maintenance {
        title: EXPORT,
        ..Default::default()
    };
    m.send("jobs.query", json!({}), "jobs.snapshot");
    m.take_request();
    m.reply(
        "jobs.snapshot",
        &json!({"jobs":[{"torrent":{"infoHash":"abc"},"url":"magnet:?xt=x"}]}),
    );
    assert_eq!(
        m.take_request(),
        Some(("torrent.listEntries".into(), json!({"after":null})))
    );
    let next = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee";
    m.reply("job.addResult", &json!({"accepted":true}));
    assert!(m.take_request().is_none());
    m.reply(
        "torrent.listEntriesResult",
        &json!({"ok":true,"entries":{(next):{"infoHash":"abc","fileIndexes":[1]}},"next":next}),
    );
    assert_eq!(
        m.take_request(),
        Some(("torrent.listEntries".into(), json!({"after":next})))
    );
    m.action(CLOSE);
    m.reply(
        "torrent.listEntriesResult",
        &json!({"ok":true,"entries":{}}),
    );
    assert!(!m.visible());
}

#[test]
fn import_torrent_chunks_preserve_selection_and_drop_only_oversized_data() {
    let entry =
        json!({"url":"magnet:?xt=x","torrent":{"data":"A".repeat(2*1024*1024),"fileIndexes":[4]}});
    let large =
        json!({"url":"magnet:?xt=y","torrent":{"data":"B".repeat(4*1024*1024),"fileIndexes":[5]}});
    let pages = list::chunks(vec![entry.clone(), entry, large]);
    assert_eq!(pages.len(), 2);
    assert!(pages[0][0]["torrent"]["data"].is_string());
    assert!(pages[1][1]["torrent"]["data"].is_null());
    assert_eq!(pages[1][1]["torrent"]["fileIndexes"], json!([5]));
}

const PART: &str = r"C:\Downloads\sample.zip.0123456789abcdef0123456789abcdef.part";

fn scan() -> Maintenance {
    let mut m = Maintenance::default();
    assert_eq!(
        m.open(
            "clean-orphans",
            &json!({"hostKind":"windows","capabilities":["orphanScanGuard"]}),
            &Value::Null,
            &[]
        ),
        Some(("host.status".into(), json!({})))
    );
    m
}
#[test]
fn only_local_and_no_cleanup_on_missing_invalid_or_empty_scan() {
    for hello in [
        json!({}),
        json!({"hostKind":"server"}),
        json!({"hostKind":"windows","managed":true}),
    ] {
        for id in ["clean-orphans", "import-list", "export-list"] {
            let mut m = Maintenance::default();
            assert!(m.open(id, &hello, &Value::Null, &[]).is_none());
            assert!(!m.visible());
        }
    }
    for b in [
        json!({}),
        json!({"orphanPartFiles":[]}),
        json!({"orphanPartFiles":[PART,"other.part"]}),
        json!({"orphanPartFiles":[PART,PART]}),
    ] {
        let mut m = scan();
        m.reply("host.statusResult", &b);
        assert!(m.view == View::Result);
        assert_eq!(
            m.message.starts_with("Nothing to clean up"),
            b["orphanPartFiles"] == json!([])
        );
        assert!(m.action(DELETE).is_none() && m.action(CONFIRM).is_none());
        assert!(m.take_request().is_none());
    }
}
#[test]
fn cleanup_requires_explicit_choice_confirmation_and_same_scan() {
    let b = json!({"orphanPartFiles":[PART]});
    for choice in [DELETE, QUARANTINE] {
        let mut m = scan();
        m.reply("host.statusResult", &b);
        assert!(m.action(CONFIRM).is_none());
        assert_eq!(m.focus, CLOSE);
        assert!(m.action(choice).is_none());
        assert_eq!(m.focus, CLOSE);
        assert_eq!(m.action(CONFIRM), Some(("host.status".into(), json!({}))));
        assert!(m.action(CONFIRM).is_none());
        m.reply("host.statusResult", &b);
        assert_eq!(
            m.take_request(),
            Some((
                "host.cleanOrphans".into(),
                json!({"delete":choice==DELETE,"expectedPaths":[PART]})
            ))
        );
        m.reply(
            "host.cleanOrphansResult",
            &json!({"ok":false,"processed":[],"failed":[PART]}),
        );
        assert!(m.message.contains(PART) && m.message.contains("1 could not"));
        assert!(m.action(CONFIRM).is_none());
    }
    let mut m = scan();
    m.reply("host.statusResult", &b);
    m.action(DELETE);
    m.action(CONFIRM);
    m.reply(
        "host.statusResult",
        &json!({"orphanPartFiles":[format!("{PART}.mux.mp4")]}),
    );
    assert!(m.message.contains("changed") && m.take_request().is_none());
    let mut m = scan();
    m.reply("host.statusResult", &b);
    m.action(QUARANTINE);
    m.action(CLOSE);
    assert!(!m.visible() && m.action(CONFIRM).is_none());
}
#[test]
fn list_round_trip_filters_hidden_jobs_secrets_and_preserves_handoff_and_torrents() {
    let jobs = [
        json!({"url":"https://example.invalid/file","cookie":"SECRET","headers":{"key":"SECRET"},"handoffContentType":"application/dash+xml","requestedConnections":6,"queueId":2,"startMode":"queue","description":"keep"}),
        json!({"url":"SECRET","isRemote":true}),
        json!({"url":"SECRET","addressHidden":true}),
        json!({"url":"  "}),
        json!({"id":"aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee","url":"magnet:?x","torrent":{"infoHash":"abc","name":"fallback"},"handoffContentType":"SECRET"}),
    ];
    let rows = list::export(
        &jobs,
        &json!({"aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee":{"infoHash":"abc","data":"AQ==","fileIndexes":[2],"extra":"SECRET"}}),
    )
    .unwrap();
    assert_eq!(rows.len(), 2);
    let encoded = serde_json::to_string(&rows).unwrap();
    assert!(!encoded.contains("SECRET"));
    assert_eq!(list::parse(encoded.as_bytes()).unwrap(), rows);
    let add = list::add(&rows[0]);
    assert_eq!(add["contentType"], "application/dash+xml");
    assert_eq!(add["connections"], 6);
    assert_eq!(add["source"], "import");
    assert_eq!(add["rememberDestination"], false);
    assert_eq!(rows[1]["torrent"]["fileIndexes"], json!([2]));
    assert!(list::export(&jobs, &json!({})).is_err());
}

#[cfg(windows)]
#[test]
fn replace_preserves_backup_and_refuses_an_intervening_new_file() {
    let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir(&dir).unwrap();
    let file = dir.join("list.json");
    let path = file.to_str().unwrap();
    let empty = files::stamp(path).unwrap();
    std::fs::write(&file, b"first").unwrap();
    assert!(files::write(path, empty, b"second").is_err());
    assert_eq!(std::fs::read(&file).unwrap(), b"first");
    let backup = files::write(path, files::stamp(path).unwrap(), b"second")
        .unwrap()
        .unwrap();
    assert_eq!(std::fs::read(&backup).unwrap(), b"first");
    assert_eq!(std::fs::read(&file).unwrap(), b"second");
    std::fs::remove_file(backup).unwrap();
    std::fs::remove_file(file).unwrap();
    std::fs::remove_dir(dir).unwrap();
}
#[test]
fn invalid_and_empty_inputs_never_dispatch() {
    for bytes in [
        "null",
        "{}",
        "[null]",
        r#"[{"url":23}]"#,
        r#"[{"queueId":"bad"}]"#,
    ] {
        assert!(list::parse(bytes.as_bytes()).is_err());
    }
    let mut m = Maintenance::default();
    m.preview(list::parse(br#"[{},{"url":" "}]"#).unwrap());
    assert!(m.message.contains("no downloads") && m.action(CONFIRM).is_none());
    for path in [
        r"relative.json",
        r"\\host\share\list.json",
        r"C:\a\..\file.json",
        r"C:\a:stream.json",
    ] {
        assert!(!files::local(path));
    }
}
#[test]
fn frozen_import_defaults_and_partial_summary() {
    let mut m = Maintenance::default();
    m.preview(list::parse(br#"[{"URL":"https://example.invalid/a","queueId":"9","ConflictPolicy":"overwrite","headers":{"bad":"secret"}},{"url":"MaGnEt:?xt=x"},{"url":"ftp://example.invalid/a"}]"#).unwrap());
    assert_eq!(m.focus, CLOSE);
    assert!(m.message.contains("overwrite") && m.take_request().is_none());
    let (kind, b) = m.action(CONFIRM).unwrap();
    assert_eq!(kind, "torrent.import");
    assert_eq!(b["entries"][0]["startMode"], "later");
    m.reply(
        "torrent.importResult",
        &json!({"ok":true,"skipped":1,"skipReason":"Already added"}),
    );
    let (kind, b) = m.take_request().unwrap();
    assert_eq!(kind, "job.add");
    assert_eq!(b["conflictPolicy"], "overwrite");
    assert_eq!(b["queueId"], 9);
    assert!(b.get("headers").is_none());
    m.reply("job.addResult", &json!({"accepted":true}));
    assert!(
        m.message.contains("Added 1 of 3")
            && m.message.contains("FTP")
            && m.message.contains("Already added")
    );
}
#[test]
fn provider_links_require_separate_review_and_are_never_silently_added() {
    let mut m = Maintenance {
        remote: true,
        ..Default::default()
    };
    m.preview(list::parse(br#"[{"url":"https://example.invalid/private?secret"},{"url":"https://example.invalid/private?secret"}]"#).unwrap());
    assert_eq!(m.take_request().unwrap().0, "remote.account.get");
    m.reply(
        "remote.account.result",
        &json!({"ok":true,"accounts":[{"hasKey":true}]}),
    );
    assert_eq!(m.action(CONFIRM).unwrap().0, "remote.classify");
    m.reply(
        "remote.classifyResult",
        &json!({"ok":true,"kind":"hosterLink"}),
    );
    assert!(m.take_request().is_none() && !m.message.contains("secret"));
    assert_eq!(m.focus, CLOSE);
    assert_eq!(m.action(CONFIRM).unwrap().0, "remote.add");
    m.reply("remote.addResult", &json!({"ok":true}));
    assert!(m.message.contains("Added 1 of 2"));
}

#[cfg(unix)]
#[test]
fn unix_list_paths_and_local_host_scope() {
    assert!(files::local("/home/me/My Lists/é.json"));
    for path in [
        "//server/list.json",
        "/a//list.json",
        "/./list.json",
        "/a/../list.json",
        "/a/\nlist.json",
        r"/a\list.json",
        "/a/",
    ] {
        assert!(!files::local(path));
    }
    let local = json!({"hostKind":"linux","capabilities":["orphanScanGuard"]});
    let mut m = Maintenance::default();
    assert!(m.open("clean-orphans", &local, &Value::Null, &[]).is_none());
    assert!(!m.visible());
    for id in ["export-list", "import-list"] {
        for hello in [
            json!({"hostKind":"linux","managed":true}),
            json!({"hostKind":"linux","serverUrl":"https://example.invalid"}),
        ] {
            m.open(id, &hello, &Value::Null, &[]);
            assert!(!m.visible());
        }
        m.open(id, &local, &Value::Null, &[]);
        assert!(m.view == View::Path);
        m.action(CLOSE);
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn unix_list_publish_is_private_and_checks_identity_and_contents() {
    use std::{
        fs,
        os::unix::fs::{DirBuilderExt, MetadataExt, symlink},
    };
    let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
    let dir = dir.canonicalize().unwrap();
    let file = dir.join("list.json");
    let path = file.to_str().unwrap();
    let link = dir.join("link.json");
    let alias = link.to_str().unwrap();
    symlink(&file, &link).unwrap();
    assert!(files::write(alias, None, b"wrong").is_err());
    assert!(files::write(path, None, b"one").unwrap().is_none());
    assert_eq!(fs::metadata(&file).unwrap().mode() & 0o077, 0);
    assert!(files::read(alias).is_err());
    assert!(files::stamp(alias).is_err());
    assert!(files::write(path, None, b"wrong").is_err());
    assert_eq!(files::read(path).unwrap(), b"one");

    let stamp = files::stamp(path).unwrap();
    fs::write(&file, b"two").unwrap();
    assert!(files::write(path, stamp, b"wrong").is_err());
    assert_eq!(files::read(path).unwrap(), b"two");
    let stamp = files::stamp(path).unwrap();
    let old = dir.join("moved.json");
    fs::rename(&file, &old).unwrap();
    files::write(path, None, b"two").unwrap();
    assert!(files::write(path, stamp, b"wrong").is_err());
    assert_eq!(files::read(path).unwrap(), b"two");
    let backup = files::write(path, files::stamp(path).unwrap(), b"three")
        .unwrap()
        .unwrap();
    assert_eq!(fs::read(&backup).unwrap(), b"two");
    assert_eq!(files::read(path).unwrap(), b"three");
    // Only the four fixtures in this test's newly created private directory.
    for fixture in [link, old, backup, file] {
        fs::remove_file(fixture).unwrap();
    }
    fs::remove_dir(dir).unwrap();
}
