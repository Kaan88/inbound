//! Offscreen G27 interactions. No Host, browser, or installer is started.
use inbound_desktop::updates::Updates;
use mdshared_text::Bitmap;
use mdshared_ui::gfx::{Gfx, Painter, Rect};
use serde_json::json;
use std::collections::HashMap;

fn frame(dialog: &mut Updates) -> HashMap<String, Rect> {
    let mut bitmap = Bitmap::new(640, 400);
    let mut gfx = Gfx::new();
    let mut hits = HashMap::new();
    dialog.draw(
        &mut Painter::new(&mut bitmap, &mut gfx, 1.),
        Rect::new(0., 0., 640., 400.),
        false,
        &mut |area, id| {
            hits.insert(id.to_owned(), area);
        },
    );
    hits
}

#[test]
fn long_notes_scroll_without_moving_actions_and_reset_on_download() {
    let mut dialog = Updates::default();
    let hello = json!({"hostKind":"windows","hostVersion":"0.9.3","capabilities":["updater"]});
    assert_eq!(dialog.open(&hello).unwrap().0, "update.check");
    let notes: Vec<_> = (1..=24)
        .map(|i| json!({"tags":["windows"],"text":format!("Change {i} in the download list.")}))
        .collect();
    dialog.reply(
        "update.checkResult",
        &json!({"ok":true,"status":"updateAvailable","availableVersion":"0.9.4",
                "size":1024,"sha256":"ab".repeat(32),"notes":notes}),
    );

    let top = frame(&mut dialog);
    assert!(top.contains_key("update.down"));
    assert!(!top.contains_key("update.up"));
    assert!(!top.contains_key("update.notes"));
    let mut hits = top.clone();
    for _ in 0..32 {
        if !hits.contains_key("update.down") {
            break;
        }
        assert!(dialog.action("update.down").is_none());
        hits = frame(&mut dialog);
        for id in ["update.later", "update.download"] {
            let (a, b) = (top[id], hits[id]);
            assert_eq!((a.x, a.y, a.w, a.h), (b.x, b.y, b.w, b.h));
        }
    }
    assert!(!hits.contains_key("update.down"));
    assert!(hits.contains_key("update.up"));
    assert!(hits["update.notes"].bottom() <= hits["update.later"].y);
    assert!(dialog.action("update.up").is_none());
    assert!(!frame(&mut dialog).contains_key("update.notes"));

    // Download from mid-scroll: the new progress header must be in view.
    assert_eq!(
        dialog.action("update.download").unwrap().0,
        "update.download"
    );
    let progress = frame(&mut dialog);
    assert!(progress.contains_key("update.cancel"));
    assert!(progress.contains_key("update.down"));
    assert!(!progress.contains_key("update.up"));
    assert!(!progress.contains_key("update.notes"));
    assert!(!progress.contains_key("update.download"));

    dialog.reply(
        "update.downloadResult",
        &json!({"ok":true,"size":1024,"sha256":"ab".repeat(32)}),
    );
    assert!(frame(&mut dialog).contains_key("update.install"));
    for _ in 0..8 {
        dialog.action("update.down");
    }
    assert!(frame(&mut dialog).contains_key("update.up"));
    let active = json!({"job":{"id":"live","state":"downloading"}});
    dialog.reply("job.event", &active);
    let warning = frame(&mut dialog);
    assert!(warning.contains_key("update.installAnyway"));
    assert!(
        !warning.contains_key("update.up"),
        "new warning must be in view"
    );
    dialog.action("update.down");
    dialog.reply("job.event", &active);
    assert!(frame(&mut dialog).contains_key("update.up"));
}
