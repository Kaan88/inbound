#![cfg(windows)]

use inbound_desktop::{desktop::Desktop, ipc::Update};
use mdshared_text::Bitmap;
use mdshared_ui::gfx::{Gfx, Painter, Rect};
use serde_json::json;

#[test]
fn finishing_while_inspecting_a_child_returns_to_its_updated_package_details() {
    let mut ui = Desktop::default();
    let mut child = json!({
        "id":"b", "fileName":"second.zip", "state":"downloading",
        "totalBytes":4096, "receivedBytes":1024, "progress":0.25,
        "canPause":true, "quietWindows":true
    });
    ui.apply(Update::Ready {
        hello: json!({"hostKind":"windows"}),
        snapshot: json!({
            "jobs":[{"id":"a","fileName":"first.zip","state":"completed"},child],
            "settings":{"showCompletionDialog":true,
                "downloadGroups":[{"id":"p","name":"Pair","jobIds":["a","b"]}]}
        }),
    });
    let mut gfx = Gfx::new();
    let mut inspector = |ui: &mut Desktop| {
        let mut bitmap = Bitmap::new(1600, 1000);
        ui.draw(
            &mut Painter::new(&mut bitmap, &mut gfx, 1.),
            Rect::new(0., 0., 1600., 1000.),
        );
        bitmap
            .pixels
            .as_chunks::<6400>()
            .0
            .iter()
            .take(900)
            .skip(166)
            .flat_map(|row| row[1200 * 4..].iter().copied())
            .collect::<Vec<_>>()
    };

    ui.command("expand:p");
    ui.command("package:p");
    ui.command("inspector.file:b");
    let active_package = inspector(&mut ui);
    ui.command("inspector.child:b");
    let active_child = inspector(&mut ui);
    assert!(active_child != active_package);

    child["state"] = json!("completed");
    child["receivedBytes"] = json!(4096);
    child["progress"] = json!(1.0);
    child["canPause"] = json!(false);
    ui.apply(Update::Events(vec![json!({
        "type":"job.event","payload":{"eventType":"completed","job":child}
    })]));
    let finished_child = inspector(&mut ui);
    assert!(
        finished_child != active_child,
        "child progress stayed stale"
    );
    ui.command("inspector.back");
    let returned = inspector(&mut ui);
    assert!(returned != finished_child && returned != active_package);

    // Compare Back with explicit selection on the same live Host state.
    ui.command("package:p");
    ui.command("inspector.file:a");
    assert!(
        inspector(&mut ui) != returned,
        "Back selected the first file"
    );
    ui.command("inspector.file:b");
    assert!(
        inspector(&mut ui) == returned,
        "Back lost the finished file"
    );
}
