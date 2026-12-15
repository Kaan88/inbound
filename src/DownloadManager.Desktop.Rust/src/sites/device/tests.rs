#![cfg(windows)]

use super::*;
use std::{fs, path::PathBuf};

const SITE: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const LISTING: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const STREAM: &str = "cccccccccccccccccccccccccccccccc";

struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("inbound-device-{}", Uuid::new_v4()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    // Substitute only the native picker. Exercise the real review, action and reply paths.
    fn review(&self, upload: bool) -> Sites {
        let mut s = Sites::default();
        let hello = json!({"managed":true,"serverName":"Lab","capabilities":["sites"]});
        let site = json!({
            "id":SITE,"name":"Archive","kind":"s3","endpoint":"storage.example",
            "lastFolder":"/bucket","deviceReadListingGuard":true
        });
        let list = s.open(
            &format!("remote:{SITE}"),
            &hello,
            std::slice::from_ref(&site),
        );
        assert_eq!(list.unwrap().0, "sites.list");
        s.reply("sites.listResult", &json!({"sites":[site]}));
        assert_eq!(s.next_command().unwrap().0, "sites.browse");
        s.reply(
            "sites.browseResult",
            &json!({
                "ok":true,"path":"/bucket","listing":LISTING,"deviceCreateLimitBytes":1024,
                "total":1,"items":[{"name":"get.bin","size":3,"isFolder":false}]
            }),
        );
        assert_eq!(s.next_command().unwrap().0, "sites.transfer.list");
        s.reply("sites.transfer.listResult", &json!({"transfers":[]}));

        let local = self.0.join(if upload { "put.bin" } else { "get.bin" });
        if upload {
            fs::write(&local, b"abc").unwrap();
            s.review_device_files(std::slice::from_ref(&local));
        } else {
            assert!(s.action("sites.pick:0").is_none());
            assert!(s.can_receive_device());
            let rx = DeviceRead::review(s.id(), "/bucket/get.bin", 3, &self.0).unwrap();
            s.review_device(Direction::Receive(rx), &local);
        }
        let review = s.confirm.as_ref().unwrap().lines.join("\n");
        assert!(review.contains("Host: Lab"));
        assert!(review.contains(local.to_str().unwrap()));
        assert!(review.contains(if upload {
            "/bucket/put.bin"
        } else {
            "/bucket/get.bin"
        }));
        assert!(s.action("sites.confirm").is_none()); // Not yet paged through.
        assert_eq!(fs::read_dir(&self.0).unwrap().count(), usize::from(upload));
        s.last_page = 0;
        s
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn opened(s: &mut Sites, file: &str) {
    s.reply(
        "sites.device.stream",
        &json!({"ok":true,"streamId":STREAM,"name":file,"size":3}),
    );
}

fn begin_read(s: &mut Sites) {
    assert_eq!(
        s.action("sites.confirm").unwrap(),
        (
            "sites.device.readOpen".into(),
            json!({"id":SITE,"path":"/bucket/get.bin","listing":LISTING})
        )
    );
    opened(s, "get.bin");
    assert_eq!(
        s.next_command().unwrap(),
        ("sites.device.read".into(), json!({"streamId":STREAM}))
    );
    s.track_read("read-1");
    assert!(s.current_read("read-1"));
}

#[test]
fn managed_read_publishes_only_after_the_final_chunk() {
    let folder = Folder::new();
    let mut s = folder.review(false);
    begin_read(&mut s);
    let file = folder.0.join("get.bin");
    assert!(!file.exists());
    s.reply(
        "sites.device.chunk",
        &json!({"ok":true,"done":true,"data":"YWJj"}),
    );
    assert_eq!(fs::read(file).unwrap(), b"abc");
    assert!(!s.current_read("read-1"));
    assert!(!s.modal() && s.next_command().is_none());
    assert_eq!(s.notice, "Saved to this PC.");
}

#[test]
fn cancel_retires_late_read_before_close_and_drains_a_late_open() {
    for pending_open in [false, true] {
        let folder = Folder::new();
        let mut s = folder.review(false);
        let close = if pending_open {
            assert_eq!(
                s.action("sites.confirm").unwrap().0,
                "sites.device.readOpen"
            );
            assert!(s.action("sites.cancel").is_none());
            opened(&mut s, "get.bin");
            s.next_command()
        } else {
            begin_read(&mut s);
            let close = s.action("sites.cancel");
            // The screen dispatcher checks this before delivering a late chunk.
            assert!(!s.current_read("read-1"));
            close
        };
        assert_eq!(
            close.unwrap(),
            ("sites.device.close".into(), json!({"streamId":STREAM}))
        );
        assert!(s.modal());
        s.reply("sites.result", &json!({"ok":true}));
        assert_eq!(s.notice, "Download cancelled.");
        assert!(!s.modal() && s.next_command().is_none());
        assert_eq!(fs::read_dir(&folder.0).unwrap().count(), 0);
    }
}

#[test]
fn account_change_retires_read_and_drains_exactly_one_close() {
    for disabled in [false, true] {
        let folder = Folder::new();
        let mut s = folder.review(false);
        begin_read(&mut s);
        let mut other = s.site.clone();
        if !disabled {
            other["authorizationRevision"] = json!(2);
        }
        let change = json!({"sites":[other],"status":{"enabled":!disabled}});
        s.reply("sites.changed", &change);
        assert!(s.id().is_empty());
        assert!(!s.current_read("read-1")); // Dispatcher drops its late reply.
        assert_eq!(fs::read_dir(&folder.0).unwrap().count(), 0);
        assert_eq!(
            s.next_command().unwrap(),
            ("sites.device.close".into(), json!({"streamId":STREAM}))
        );
        s.reply("sites.changed", &change);
        assert!(s.next_command().is_none());
        s.reply("sites.result", &json!({"ok":true}));
        assert!(s.pending.is_none() && s.device.is_none() && !s.modal());
        assert!(s.next_command().is_none());
        assert!(s.notice.contains("Remote changed"));
    }
}

#[test]
fn removed_account_drains_late_open_without_transferring_bytes() {
    for upload in [false, true] {
        let folder = Folder::new();
        let mut s = folder.review(upload);
        s.action("sites.confirm").unwrap();
        s.reply("sites.changed", &json!({"sites":[]}));
        assert!(s.next_command().is_none());
        opened(&mut s, if upload { "put.bin" } else { "get.bin" });
        assert_eq!(
            s.next_command().unwrap(),
            ("sites.device.close".into(), json!({"streamId":STREAM}))
        );
        s.reply("error", &Value::Null);
        assert!(s.pending.is_none() && !s.modal() && s.next_command().is_none());
    }
}

#[test]
fn changed_account_never_refreshes_or_replays_final_upload() {
    for success in [true, false] {
        let folder = Folder::new();
        let mut s = folder.review(true);
        s.action("sites.confirm").unwrap();
        opened(&mut s, "put.bin");
        assert_eq!(s.next_command().unwrap().1["last"], true);
        s.reply("sites.changed", &json!({"sites":[]}));
        if success {
            s.reply("sites.device.chunk", &json!({"ok":true,"done":true}));
            assert!(s.notice.starts_with("Uploaded from this PC."));
        } else {
            s.reply("error", &Value::Null);
            assert_eq!(s.take_device_close().unwrap().0, "sites.device.close");
            s.reply("error", &Value::Null);
            assert!(s.notice.starts_with("Upload outcome unknown."));
        }
        assert!(s.pending.is_none() && !s.modal() && s.next_command().is_none());
    }
}

#[test]
fn failed_open_has_no_stream_to_close_or_replay() {
    for upload in [false, true] {
        let folder = Folder::new();
        let mut s = folder.review(upload);
        s.action("sites.confirm").unwrap();
        s.reply("error", &json!({"streamId":STREAM}));
        assert!(s.take_device_close().is_none());
        assert!(!s.modal() && s.next_command().is_none());
        assert_eq!(
            fs::read_dir(&folder.0).unwrap().count(),
            usize::from(upload)
        );
    }
}

#[test]
fn failed_read_removes_part_and_failed_close_is_terminal() {
    let folder = Folder::new();
    let mut s = folder.review(false);
    begin_read(&mut s);
    s.reply("error", &Value::Null);
    assert!(!s.current_read("read-1"));
    assert_eq!(fs::read_dir(&folder.0).unwrap().count(), 0);
    assert_eq!(
        s.take_device_close().unwrap(),
        ("sites.device.close".into(), json!({"streamId":STREAM}))
    );
    assert!(s.take_device_close().is_none());
    s.reply("error", &Value::Null);
    assert!(s.notice.contains("did not confirm closing"));
    assert!(!s.modal() && s.next_command().is_none());
}

#[test]
fn lost_final_write_closes_once_without_resolving_publication() {
    for failure in ["error", "host.actionResult", "protocol.error"] {
        for closed in [true, false] {
            let folder = Folder::new();
            let mut s = folder.review(true);
            assert_eq!(
                s.action("sites.confirm").unwrap().0,
                "sites.device.createOpen"
            );
            opened(&mut s, "put.bin");
            assert!(s.take_device_close().is_none());
            assert_eq!(s.next_command().unwrap().1["last"], true);
            assert!(s.action("sites.cancel").is_none());
            s.reply(failure, &json!({"ok":false}));
            assert_eq!(
                s.take_device_close().unwrap(),
                ("sites.device.close".into(), json!({"streamId":STREAM}))
            );
            assert!(s.action("sites.cancel").is_none());
            assert!(s.take_device_close().is_none());
            let kind = if closed { "sites.result" } else { "error" };
            s.reply(kind, &json!({"ok":closed}));
            assert!(s.notice.starts_with("Upload outcome unknown."));
            assert!(!s.modal() && s.next_command().is_none());
        }
    }
}

#[test]
fn rejected_or_stale_reviews_never_start_a_transfer() {
    for upload in [false, true] {
        for change in ["cancel", "listing", "endpoint"] {
            let folder = Folder::new();
            let mut s = folder.review(upload);
            match change {
                "cancel" => assert!(s.action("sites.cancel").is_none()),
                "listing" => s.remote.listing = "dddddddddddddddddddddddddddddddd".into(),
                _ => {
                    let mut other = s.site.clone();
                    other["endpoint"] = json!("other.example");
                    s.reply("sites.changed", &json!({"sites":[other]}));
                }
            }
            assert!(s.action("sites.confirm").is_none());
            assert!(s.device.is_none() && !s.modal() && s.next_command().is_none());
            assert_eq!(
                fs::read_dir(&folder.0).unwrap().count(),
                usize::from(upload)
            );
        }
    }
}

#[test]
fn managed_drop_requires_the_rendered_destination_and_explicit_review() {
    let folder = Folder::new();
    let mut s = folder.review(true);
    s.action("sites.cancel");
    s.regions[2] = Rect::new(300., 0., 500., 440.);
    s.draw_drop_rows(&[(0, "")]);
    let paths = [folder.0.join("put.bin")];
    s.explorer_drop(&paths, Some((360., 120.)), true, true);
    assert!(!s.modal()); // Existing file, not a folder.
    s.explorer_drop(&paths, Some((360., 230.)), true, true);
    assert!(s.modal());
    assert!(s.next_command().is_none());
    s.action("sites.cancel");
    s.remote.listing = "changed".into();
    s.explorer_drop(&paths, Some((360., 230.)), true, true);
    assert!(!s.modal());
    assert!(s.next_command().is_none());
}

#[test]
fn managed_upload_sends_only_reviewed_name_and_bytes_then_refreshes() {
    let folder = Folder::new();
    let mut s = folder.review(true);
    fs::write(folder.0.join("put.bin"), b"changed").unwrap();
    assert_eq!(
        s.action("sites.confirm").unwrap(),
        (
            "sites.device.createOpen".into(),
            json!({
                "id":SITE,"folder":"/bucket","listing":LISTING,
                "name":"put.bin","size":3,"replace":false
            })
        )
    );
    opened(&mut s, "put.bin");
    assert_eq!(
        s.next_command().unwrap(),
        (
            "sites.device.write".into(),
            json!({"streamId":STREAM,"data":"YWJj","last":true})
        )
    );
    assert!(s.pending.as_ref().unwrap().1.is_null());
    s.reply("sites.device.chunk", &json!({"ok":true,"done":true}));
    assert_eq!(s.notice, "Uploaded from this PC.");
    assert!(!s.modal());
    let (kind, body) = s.next_command().unwrap();
    assert_eq!(kind, "sites.browse");
    assert_eq!(body["id"], SITE);
    assert_eq!(body["path"], "/bucket");
    assert_eq!(body["refresh"], true);
    assert!(!body.to_string().contains("inbound-device-"));
}
