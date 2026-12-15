#![cfg(windows)]

use inbound_desktop::archive::{Archive, label};
use mdshared_text::Bitmap;
use mdshared_ui::gfx::{Gfx, Painter, Rect};
use serde_json::{Value, json};
use std::collections::HashSet;

#[derive(Default)]
struct Workflow {
    archive: Archive,
    dark: bool,
}

impl Workflow {
    fn snapshot(&mut self, record: Value) {
        // A linked archive remains in the job list even when the disk record disappears.
        let linked = json!({"id":"linked","state":"completed","jobIds":["job"]});
        if record.is_null() {
            self.archive.update(&[linked]);
        } else {
            self.archive.update(&[linked, record]);
        }
    }

    fn hits(&mut self) -> HashSet<String> {
        let bounds = Rect::new(0., 0., 900., 560.);
        let mut bitmap = Bitmap::new(900, 560);
        let mut gfx = Gfx::new();
        let mut p = Painter::new(&mut bitmap, &mut gfx, 1.);
        let mut hits = HashSet::new();
        let mut hit = |r: Rect, id: &str| {
            assert!(
                r.w > 0. && r.h > 0. && bounds.contains(r.cx(), r.cy()),
                "{id}"
            );
            hits.insert(id.to_owned());
        };
        let rest = self.archive.bar(&mut p, bounds, self.dark, &mut hit);
        if self.archive.visible() {
            hits.clear();
            self.archive.draw(&mut p, bounds, self.dark, &mut |_, id| {
                hits.insert(id.to_owned());
            });
        } else {
            self.archive.standalone(
                &mut p,
                rest,
                self.dark,
                &[json!({"id":"job"})],
                "",
                &mut hit,
            );
        }
        assert!(!hits.iter().any(|id| id.ends_with(":linked")));
        hits
    }

    fn click(&mut self, id: &str, expected: Option<&str>) {
        let hits = self.hits();
        assert!(hits.contains(id), "missing {id} in {hits:?}");
        assert_eq!(
            self.archive.action(id),
            expected.map(|kind| (kind.to_owned(), json!({"setId":"disk"})))
        );
    }

    fn accepted(&mut self) {
        self.archive
            .reply("archive.actionResult", &json!({"ok":true}));
    }
}

fn record(state: &str) -> Value {
    json!({"id":"disk","name":"sample.zip","directory":"C:\\fixture","jobIds":[],"state":state})
}

#[test]
fn cancel_retry_complete_open_and_confirm_extract_again() {
    let mut ui = Workflow::default();
    let mut waiting = record("waiting");
    waiting["downloadingVolumes"] = json!(["sample.zip.002"]);
    waiting["heldVolumes"] = waiting["downloadingVolumes"].clone();
    assert_eq!(label(&waiting), "Waiting: 1 held");
    ui.snapshot(waiting);
    ui.click("archive.details:disk", None);
    assert!(ui.hits().contains("archive.cancel"));
    ui.snapshot(record("extracting"));
    assert!(!ui.hits().contains("archive.remove"));
    ui.click("archive.cancel", Some("archive.cancel"));
    assert!(!ui.hits().contains("archive.cancel"));
    ui.accepted();
    let mut cancelled = record("failed");
    cancelled["failureKind"] = json!("cancelled");
    assert_eq!(label(&cancelled), "Cancelled");
    ui.snapshot(cancelled);
    ui.click("archive.details:disk", None);
    ui.click("archive.retry", Some("archive.retry"));
    ui.accepted();
    ui.snapshot(record("extracting"));
    let mut done = record("completed");
    done["destination"] = json!("C:\\fixture\\out");
    ui.snapshot(done.clone());
    ui.click("archive.output:disk", None);
    assert_eq!(
        ui.archive.take_folder().as_deref(),
        Some("C:\\fixture\\out")
    );
    assert!(ui.archive.take_folder().is_none());
    ui.snapshot(done);
    assert!(!ui.hits().contains("archive.output:disk"));
    ui.click("archive.details:disk", None);
    ui.click("archive.source", None);
    assert_eq!(ui.archive.take_folder().as_deref(), Some("C:\\fixture"));
    ui.click("archive.retry", None);
    ui.click("archive.confirm", Some("archive.retry"));
    ui.accepted();
    assert!(!ui.archive.visible());
}

#[test]
fn source_removal_retires_repeat_but_preserves_output_and_record_only_deletion() {
    let mut ui = Workflow {
        dark: true,
        ..Default::default()
    };
    let mut done = record("completed");
    done["destination"] = json!("C:\\fixture\\out");
    ui.snapshot(done.clone());
    assert!(!ui.archive.has_notice());
    ui.click("archive.details:disk", None);
    ui.click("archive.retry", None);
    assert!(ui.hits().contains("archive.confirm"));
    done["archivesDeleted"] = json!(true);
    ui.snapshot(done.clone());
    let hits = ui.hits();
    for disabled in ["archive.confirm", "archive.retry", "archive.password"] {
        assert!(!hits.contains(disabled));
        assert!(ui.archive.action(disabled).is_none());
    }
    ui.click("archive.output", None);
    assert_eq!(
        ui.archive.take_folder().as_deref(),
        Some("C:\\fixture\\out")
    );
    ui.click("archive.remove", None);
    ui.click("archive.close", None);
    ui.click("archive.details:disk", None);
    ui.click("archive.remove", None);
    ui.click("archive.confirm", Some("archive.remove"));
    assert!(!ui.hits().contains("archive.confirm"));
    ui.snapshot(Value::Null);
    ui.accepted();
    assert!(ui.hits().is_empty());
}

#[test]
fn remote_completion_offers_details_and_restarted_record_loses_delete_confirmation() {
    let mut ui = Workflow::default();
    ui.archive.configure(true, true);
    ui.snapshot(record("extracting"));
    let mut done = record("completed");
    done["destination"] = json!("/fixture/out");
    ui.snapshot(done);
    assert!(ui.hits().contains("archive.dismissReady"));
    ui.click("archive.details:disk", None);
    let hits = ui.hits();
    assert!(!hits.contains("archive.output") && !hits.contains("archive.source"));
    ui.click("archive.remove", None);
    assert!(ui.hits().contains("archive.confirm"));
    ui.snapshot(record("extracting"));
    assert!(!ui.hits().contains("archive.confirm"));
    assert!(ui.archive.action("archive.confirm").is_none());
    assert!(ui.hits().contains("archive.cancel"));
    assert!(ui.archive.take_folder().is_none());
}
