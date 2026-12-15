use super::*;
use std::{collections::HashMap, io, path::Path};

#[test]
fn pretty_json_limit_counts_escaping_and_multibyte_text() {
    let rows = [json!({"url":"https://example.invalid/ç","description":"\"\n"})];
    let bytes = serde_json::to_vec_pretty(&rows).unwrap();
    assert_eq!(files::LIMIT, 64 * 1024 * 1024);
    assert_eq!(files::encode_with_limit(&rows, bytes.len()).unwrap(), bytes);
    assert!(files::encode_with_limit(&rows, bytes.len() - 1).is_err());
}

// Simulate no-replace directory operations in memory. No filesystem calls.
#[test]
fn replacement_keeps_old_file_and_never_clobbers_a_competing_writer() {
    let temp = Path::new("temp");
    let path = Path::new("list.json");
    let backup = Path::new("previous.bak");
    for case in [
        "success",
        "changed",
        "occupied",
        "backup collision",
        "publish failure",
    ] {
        let mut names = HashMap::from([(temp.to_owned(), "new"), (path.to_owned(), "old")]);
        if case == "backup collision" {
            names.insert(backup.to_owned(), "unrelated");
        }
        let result = files::publish(
            temp,
            path,
            backup,
            |from, to| {
                if from == temp {
                    if case == "occupied" {
                        names.insert(path.to_owned(), "competing");
                    }
                    if case == "publish failure" {
                        return Err(io::Error::other("failed"));
                    }
                }
                if names.contains_key(to) {
                    return Err(io::ErrorKind::AlreadyExists.into());
                }
                let file = names.remove(from).unwrap();
                names.insert(to.to_owned(), file);
                Ok(())
            },
            |moved| {
                assert_eq!(moved, backup);
                if case == "changed" {
                    return Err(io::Error::other("identity mismatch"));
                }
                Ok(())
            },
        );
        assert_eq!(result.is_ok(), case == "success");
        match case {
            "success" => {
                assert_eq!(names[path], "new");
                assert_eq!(names[backup], "old");
            }
            "occupied" => {
                assert_eq!(names[path], "competing");
                assert_eq!(names[backup], "old");
                assert!(result.unwrap_err().to_string().contains("previous.bak"));
            }
            "backup collision" => {
                assert_eq!(names[path], "old");
                assert_eq!(names[backup], "unrelated");
            }
            _ => {
                assert_eq!(names[path], "old");
                assert!(!names.contains_key(backup));
            }
        }
    }
}

#[test]
fn already_active_provider_download_is_skipped_with_its_note() {
    let mut m = Maintenance {
        total: 2,
        pending: "remote.addResult",
        ..Default::default()
    };
    m.review
        .push_back(("https://example.invalid/other".into(), true));
    m.reply(
        "remote.addResult",
        &json!({"ok":true,"existing":true,"note":"Already active"}),
    );
    assert!(m.message.contains("Already active") && m.added == 0);
    assert_eq!(m.action(CONFIRM).unwrap().0, "remote.add");
    m.reply("remote.addResult", &json!({"ok":true}));
    assert!(m.message.contains("Added 1 of 2"));
    assert!(m.message.contains("skipped") && m.message.contains("Already active"));
}

const ID: &str = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee";
fn downloading_page() -> Maintenance {
    Maintenance {
        jobs: vec![json!({"id":ID,"url":"magnet:?xt=x","torrent":{"infoHash":"hash"}})],
        pages: json!({}),
        pending: "torrent.listEntriesResult",
        ..Default::default()
    }
}
#[test]
fn missing_mismatched_or_unsupported_torrent_entries_never_fall_back_to_magnet() {
    let mut m = downloading_page();
    m.jobs[0]["torrent"]["fileCount"] = json!(6);
    m.jobs[0]["torrent"]["wantedCount"] = json!(2);
    assert!(
        list::export(
            &m.jobs,
            &json!({(ID):{"infoHash":"hash","fileIndexes":null}})
        )
        .is_err()
    );
    assert!(list::export(&m.jobs, &json!({})).is_err());
    assert!(list::export(&m.jobs, &json!({(ID):{"infoHash":"different"}})).is_err());
    let rows = list::export(
        &m.jobs,
        &json!({(ID):{"infoHash":"hash","fileIndexes":[2,5]}}),
    )
    .unwrap();
    assert_eq!(rows[0]["torrent"]["fileIndexes"], json!([2, 5]));
    m.reply(
        "error",
        &json!({"message":"Unknown message type 'torrent.listEntries'."}),
    );
    assert!(m.view == View::Result && m.message.contains("No file"));
}
#[test]
fn invalid_or_repeated_cursor_cannot_finalize_a_partial_export() {
    for next in [
        json!(3),
        json!("bad"),
        json!("00000000-0000-0000-0000-000000000000"),
        json!(ID),
    ] {
        let mut m = downloading_page();
        m.reply(
            "torrent.listEntriesResult",
            &json!({"ok":true,"entries":{},"next":next}),
        );
        assert!(m.view == View::Result && m.message.contains("cursor"));
        assert!(m.take_request().is_none());
    }
    let mut m = downloading_page();
    m.reply(
        "torrent.listEntriesResult",
        &json!({"ok":true,"entries":{(ID):{"infoHash":"hash","fileIndexes":[2]}},"next":ID}),
    );
    assert_eq!(m.take_request().unwrap().1, json!({"after":ID}));
    m.reply(
        "torrent.listEntriesResult",
        &json!({"ok":true,"entries":{},"next":ID.to_uppercase()}),
    );
    assert!(m.view == View::Result && m.message.contains("cursor"));
    assert!(m.take_request().is_none());
}
