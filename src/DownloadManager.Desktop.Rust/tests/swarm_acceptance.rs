#![cfg(windows)]

use inbound_desktop::{
    desktop::Desktop,
    inspector::{Inspector, draw},
    ipc::Update,
};
use mdshared_text::Bitmap;
use mdshared_ui::gfx::{Gfx, Painter, Rect};
use serde_json::{Value, json};
use std::collections::HashMap;

fn active() -> Value {
    json!({"id":"t","state":"downloading","receivedBytes":128,"fileName":"sample",
        "torrent":{"name":"sample","hasMetadata":true,"seedGoal":"hours","seedGoalValue":2}})
}

struct Frame {
    hits: HashMap<String, Rect>,
    bitmap: Bitmap,
}

impl Frame {
    fn rows(&self, header: &str) -> &[u8] {
        let y = self.hits[header].bottom().ceil() as usize;
        &self.bitmap.pixels[y * 640 * 4..(y + 61) * 640 * 4]
    }
}

fn paint(ui: &mut Inspector, job: &Value) -> Frame {
    let mut bitmap = Bitmap::new(640, 1100);
    let mut hits = HashMap::new();
    draw(
        &mut Painter::new(&mut bitmap, &mut Gfx::new(), 1.),
        Rect::new(0., 46., 640., 1054.),
        ui,
        job,
        true,
        &mut |r, id| {
            hits.insert(id.to_owned(), r);
        },
    );
    Frame { hits, bitmap }
}

#[test]
fn fresh_values_hold_by_endpoint_and_tracker_tier_until_pointer_leaves() {
    let job = active();
    for (tab, header) in [(2, "inspector.sort:Down"), (3, "inspector.sort:Seeds")] {
        let mut ui = Inspector::default();
        ui.tab = tab;
        ui.torrent_controls = Some(true);
        let refresh = |ui: &mut Inspector, reverse: bool| {
            let mut a = json!({"address":"192.0.2.1","port":1,"client":"First",
                "url":"https://same.invalid","tier":1,"status":"working"});
            let mut b = json!({"address":"192.0.2.1","port":2,"client":"Second",
                "url":"https://same.invalid","tier":2,"status":"updating"});
            let field = if tab == 2 { "downloadRate" } else { "seeds" };
            a[field] = json!(if reverse { 10 } else { 50 });
            b[field] = json!(if reverse { 80 } else { 20 });
            let rows = if reverse { [b, a] } else { [a, b] };
            if tab == 2 {
                ui.peers = json!({"ok":true,"peers":rows});
            } else {
                ui.trackers = json!({"ok":true,"trackers":rows});
            }
        };
        refresh(&mut ui, false);
        let cell = paint(&mut ui, &job).hits[header];
        assert!(ui.activate(header));
        let before = paint(&mut ui, &job);
        ui.pointer = Some((cell.cx(), cell.bottom() + 15.));
        refresh(&mut ui, true);
        let held = paint(&mut ui, &job);
        assert!(held.rows(header) != before.rows(header), "{header}: stale");
        ui.pointer = None;
        let released = paint(&mut ui, &job);
        assert!(
            released.rows(header) != held.rows(header),
            "{header}: identity lost"
        );
        // Fresh values now have the opposite ranking. Ascending reproduces
        // precisely the held rows, including client/status and both counts.
        assert!(ui.activate(header));
        assert!(paint(&mut ui, &job).rows(header) == held.rows(header));
    }
}

#[test]
fn pieces_match_inclusive_ranges_and_controls_follow_the_host_and_job() {
    let mut ui = Inspector::default();
    ui.tab = 4;
    let mut job = active();
    // 0x81, 0x40 spans both a base64 digit and a byte boundary.
    ui.pieces = json!({"count":10,"have":3,"bitmap":"gUA="});
    let probing = paint(&mut ui, &job);
    ui.torrent_controls = Some(false);
    let unsupported = paint(&mut ui, &job);
    for frame in [&probing, &unsupported] {
        assert!(!frame.hits.contains_key("inspector.announce"));
        assert!(!frame.hits.contains_key("inspector.recheck"));
    }
    assert!(probing.bitmap.pixels != unsupported.bitmap.pixels);
    ui.torrent_controls = Some(true);
    let bitmap = paint(&mut ui, &job);
    assert!(bitmap.hits.contains_key("inspector.announce"));
    assert!(bitmap.hits.contains_key("inspector.recheck"));
    ui.pieces = json!({"count":10,"have":3,"ranges":[[0,0],[7,7],[9,9]]});
    assert!(paint(&mut ui, &job).bitmap.pixels == bitmap.bitmap.pixels);
    ui.pieces["ranges"][1] = json!([6, 6]);
    assert!(paint(&mut ui, &job).bitmap.pixels != bitmap.bitmap.pixels);
    job["state"] = json!("paused");
    let paused = paint(&mut ui, &job);
    assert!(!paused.hits.contains_key("inspector.announce"));
    assert!(paused.hits.contains_key("inspector.recheck"));
    job["torrent"]["checking"] = json!(true);
    assert!(!paint(&mut ui, &job).hits.contains_key("inspector.recheck"));
}

#[test]
fn waiting_start_then_completed_seeding_and_independent_order_edit() {
    let mut ui = Inspector::default();
    let mut job = active();
    job["torrent"]["awaitingFileChoice"] = json!(true);
    ui.tab = 1;
    ui.files = json!({"files":[{"index":9,"path":"one","wanted":true},
        {"index":4,"path":"two","wanted":true}]});
    for id in ["inspector.choice:wanted:9", "inspector.choice:priority:4"] {
        assert!(paint(&mut ui, &job).hits.contains_key(id));
        assert!(ui.activate(id));
    }
    ui.files["files"].as_array_mut().unwrap().reverse();
    assert!(
        paint(&mut ui, &job)
            .hits
            .contains_key("inspector.startFiles")
    );
    assert_eq!(
        ui.start_files(&job),
        Some(json!({"jobId":"t","fileIndexes":[4],
        "priorities":[{"index":4,"priority":"high"}]}))
    );
    job["torrent"]["awaitingFileChoice"] = json!(false);
    ui.activate("inspector.tab:5");
    ui.options = json!({"options":{"jobId":"t","seedGoal":"hours",
        "seedGoalValue":2,"sequential":false}});
    let options = paint(&mut ui, &job);
    for goal in ["global", "ratio", "hours", "never"] {
        assert!(options.hits.contains_key(&format!("inspector.goal:{goal}")));
    }
    assert!(options.hits.contains_key("inspector.sequential"));
    ui.edit_action("inspector.sequential");
    assert_eq!(
        ui.edit_action("inspector.apply"),
        Some((
            "torrent.setOptions".into(),
            json!({"jobId":"t","sequential":true})
        ))
    );
    ui.activate("inspector.tab:0");
    job["state"] = json!("completed");
    ui.can_start_seeding = true;
    assert!(
        paint(&mut ui, &job)
            .hits
            .contains_key("inspector.startSeeding")
    );
    job["torrent"]["seeding"] = json!(true);
    let seeding = paint(&mut ui, &job);
    assert!(seeding.hits.contains_key("inspector.stopSeeding"));
    assert!(!seeding.hits.contains_key("inspector.startSeeding"));
}

#[test]
fn desktop_repaints_piece_controls_on_same_job_events() {
    let mut ui = Desktop::default();
    let mut job = active();
    ui.apply(Update::Ready {
        hello: json!({"hostKind":"windows","capabilities":["torrents"]}),
        snapshot: json!({"jobs":[job],"settings":{"torrentsEnabled":true}}),
    });
    ui.select("t");
    ui.command("inspector.tab:4");
    ui.command("dismiss");
    let render = |ui: &mut Desktop| {
        let mut bitmap = Bitmap::new(1600, 1000);
        ui.draw(
            &mut Painter::new(&mut bitmap, &mut Gfx::new(), 1.),
            Rect::new(0., 0., 1600., 1000.),
        );
        bitmap
            .pixels
            .chunks_exact(6400)
            .skip(140)
            .take(360)
            .flat_map(|row| row[4800..].iter().copied())
            .collect::<Vec<_>>()
    };
    ui.broadcast(
        "torrent.piecesResult",
        json!({"count":8,"have":1,"bitmap":"gA=="}),
    );
    let first = render(&mut ui);
    ui.broadcast(
        "torrent.piecesResult",
        json!({"count":8,"have":1,"bitmap":"AQ=="}),
    );
    let last = render(&mut ui);
    assert!(first != last);
    job["torrent"]["checking"] = json!(true);
    ui.apply(Update::Events(vec![json!({"type":"job.event",
        "payload":{"eventType":"progress","job":job}})]));
    assert!(last != render(&mut ui));
}
