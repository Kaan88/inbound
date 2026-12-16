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
    ui.torrent_controls = Some(true);
    let mut job = active();
    job["torrent"]["awaitingFileChoice"] = json!(true);
    ui.tab = 1;
    ui.files = json!({"files":[{"index":9,"path":"one","wanted":true},
        {"index":4,"path":"two","wanted":true}]});
    assert!(
        paint(&mut ui, &job)
            .hits
            .contains_key("inspector.choice:wanted:9")
    );
    assert!(ui.activate("inspector.choice:wanted:9"));
    assert!(
        paint(&mut ui, &job)
            .hits
            .contains_key("inspector.priority:4")
    );
    // Clicking the priority arrow opens the drop-down without cycling.
    assert!(ui.activate("inspector.priority:4"));
    assert!(ui.priority_menu_open());
    assert_eq!(
        ui.start_files(&job),
        Some(json!({"jobId":"t","fileIndexes":[4],
        "priorities":[{"index":4,"priority":"normal"}]}))
    );
    let menu = paint(&mut ui, &job);
    assert!(menu.hits.contains_key("inspector.priority.high:4"));
    assert!(ui.activate("inspector.priority.high:4"));
    assert!(!ui.priority_menu_open());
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
            .as_chunks::<6400>()
            .0
            .iter()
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

#[test]
fn options_tab_supports_all_seed_goals_and_preserves_order_independently() {
    let job = active();
    let mut ui = Inspector::default();
    ui.tab = 5;
    ui.torrent_controls = Some(true);
    ui.options = json!({"ok":true,"options":{"jobId":"t","downloadLimit":0,"uploadLimit":0,
        "seedGoal":"hours","seedGoalValue":2,"sequential":false}});

    let hours_frame = paint(&mut ui, &job);
    for goal in ["global", "ratio", "hours", "never"] {
        assert!(
            hours_frame
                .hits
                .contains_key(&format!("inspector.goal:{goal}")),
            "missing goal radio {goal}"
        );
    }
    assert!(hours_frame.hits.contains_key("inspector.goalValue"));
    assert!(hours_frame.hits.contains_key("inspector.limit"));
    assert!(hours_frame.hits.contains_key("inspector.uploadLimit"));
    assert!(hours_frame.hits.contains_key("inspector.sequential"));
    assert!(hours_frame.hits.contains_key("inspector.apply"));

    // Switching from Time (hours) to Ratio keeps the numeric field enabled and changes layout.
    assert_eq!(ui.edit_action("inspector.goal:ratio"), None);
    let ratio_frame = paint(&mut ui, &job);
    assert!(ratio_frame.hits.contains_key("inspector.goalValue"));
    assert!(ratio_frame.bitmap.pixels != hours_frame.bitmap.pixels);
    // Blank ratio is rejected without emitting IPC.
    assert_eq!(ui.edit_action("inspector.apply"), None);

    // Global and Never disable the numeric value input and omit seedGoalValue on Apply.
    for goal in ["global", "never"] {
        assert_eq!(ui.edit_action(&format!("inspector.goal:{goal}")), None);
        let frame = paint(&mut ui, &job);
        assert!(
            !frame.hits.contains_key("inspector.goalValue"),
            "{goal} should disable goalValue input"
        );
    }
    let (kind, body) = ui.edit_action("inspector.apply").expect("apply never goal");
    assert_eq!(kind, "torrent.setOptions");
    assert_eq!(body, json!({"jobId":"t","seedGoal":"never"}));
    // Pending apply blocks duplicate sends until reply arrives.
    assert_eq!(ui.edit_action("inspector.apply"), None);
    ui.edit_reply(
        "torrent.optionsResult",
        &json!({"ok":true,"options":{"jobId":"t","seedGoal":"never","sequential":false}}),
    );
    let _ = paint(&mut ui, &job);

    // Download order toggles independently without touching the seeding goal.
    assert_eq!(ui.edit_action("inspector.sequential"), None);
    let (kind, body) = ui
        .edit_action("inspector.apply")
        .expect("apply independent sequential");
    assert_eq!(kind, "torrent.setOptions");
    assert_eq!(body, json!({"jobId":"t","sequential":true}));
}

#[test]
fn waiting_files_filter_disables_empty_start_and_terminal_states_lock_file_controls() {
    let mut job = active();
    job["state"] = json!("paused");
    job["canResume"] = json!(true);
    job["torrent"]["awaitingFileChoice"] = json!(true);

    let mut ui = Inspector::default();
    ui.tab = 0;
    ui.torrent_controls = Some(true);
    ui.files = json!({"files":[
        {"index":10,"path":"docs/readme.txt","size":100,"done":0,"wanted":true,"priority":"high"},
        {"index":3,"path":"video/clip.mkv","size":500,"done":0,"wanted":true,"priority":"normal"}
    ]});

    // Overview guides a waiting torrent straight to Files via Choose files.
    let overview = paint(&mut ui, &job);
    assert!(overview.hits.contains_key("inspector.tab:1"));
    assert!(!overview.hits.contains_key("inspector.resume"));

    // On Files tab with a filter, Select none only skips the visible file, keeping Start active.
    assert!(ui.activate("inspector.tab:1"));
    ui.filter = "mkv".into();
    let filtered = paint(&mut ui, &job);
    assert!(filtered.hits.contains_key("inspector.choice:selectNone"));
    assert!(filtered.hits.contains_key("inspector.startFiles"));
    assert!(ui.activate("inspector.choice:selectNone"));
    let after_filtered_none = paint(&mut ui, &job);
    assert!(
        after_filtered_none
            .hits
            .contains_key("inspector.startFiles")
    );
    assert_eq!(
        ui.start_files(&job),
        Some(json!({"jobId":"t","fileIndexes":[10],
            "priorities":[{"index":10,"priority":"high"}]}))
    );

    // Clearing filter and skipping all files disables Start until a file is re-selected.
    ui.filter.clear();
    let _ = paint(&mut ui, &job);
    assert!(ui.activate("inspector.choice:selectNone"));
    let none_selected = paint(&mut ui, &job);
    assert!(!none_selected.hits.contains_key("inspector.startFiles"));
    assert_eq!(ui.start_files(&job), None);

    // Re-selecting via priority drop-down (without cycling on arrow click) enables Start.
    assert!(ui.activate("inspector.priority:3"));
    assert!(ui.priority_menu_open());
    assert_eq!(ui.start_files(&job), None);
    let dropdown = paint(&mut ui, &job);
    assert!(dropdown.hits.contains_key("inspector.priority.normal:3"));
    assert!(ui.activate("inspector.priority.normal:3"));
    assert!(!ui.priority_menu_open());
    let reselected = paint(&mut ui, &job);
    assert!(reselected.hits.contains_key("inspector.startFiles"));
    assert_eq!(
        ui.start_files(&job),
        Some(json!({"jobId":"t","fileIndexes":[3],
            "priorities":[{"index":3,"priority":"normal"}]}))
    );

    // Verifying, completed and cancelled torrents lock file mutation controls.
    for state in ["verifying", "completed", "cancelled"] {
        let mut locked = job.clone();
        locked["state"] = json!(state);
        let frame = paint(&mut ui, &locked);
        assert!(
            !frame.hits.contains_key("inspector.startFiles"),
            "{state} must disable Start"
        );
        assert!(
            !frame.hits.keys().any(|k| k.contains("selectAll")
                || k.contains("selectNone")
                || k.contains("wanted:")
                || k.contains("priority:")),
            "{state} must lock file checkboxes and priority controls"
        );
    }
}

#[test]
fn files_progress_hold_keeps_row_under_pointer_and_releases_on_leave() {
    let job = active();
    let mut ui = Inspector::default();
    ui.tab = 1;
    ui.torrent_controls = Some(true);
    ui.files = json!({"files":[
        {"index":1,"path":"first.bin","size":100,"done":80,"wanted":true,"priority":"normal"},
        {"index":2,"path":"second.bin","size":100,"done":20,"wanted":true,"priority":"normal"}
    ]});

    let header = "inspector.sort:Progress";
    let cell = paint(&mut ui, &job).hits[header];
    assert!(ui.activate(header));
    let before = paint(&mut ui, &job);

    // Pointer rests on the first row while file 2 overtakes file 1.
    ui.pointer = Some((cell.cx(), cell.bottom() + 15.));
    ui.files = json!({"files":[
        {"index":2,"path":"second.bin","size":100,"done":90,"wanted":true,"priority":"normal"},
        {"index":1,"path":"first.bin","size":100,"done":85,"wanted":true,"priority":"normal"}
    ]});
    let held = paint(&mut ui, &job);
    assert!(
        held.rows(header) != before.rows(header),
        "held rows must repaint fresh progress"
    );

    ui.pointer = None;
    let released = paint(&mut ui, &job);
    assert!(
        released.rows(header) != held.rows(header),
        "leaving pointer must release held file order"
    );
    // Ascending progress now matches the held order (first.bin 85% before second.bin 90%).
    assert!(ui.activate(header));
    assert!(paint(&mut ui, &job).rows(header) == held.rows(header));
}

#[test]
fn peers_render_encrypted_and_incoming_flags_distinctly() {
    let job = active();
    let mut ui = Inspector::default();
    ui.tab = 2;
    ui.torrent_controls = Some(true);
    ui.peers = json!({"ok":true,"peers":[
        {"address":"192.0.2.10","port":51413,"client":"qBittorrent 5.3","flags":["utp","seed"],"progress":1.0,"downloadRate":1024}
    ]});
    let plain = paint(&mut ui, &job);
    ui.peers = json!({"ok":true,"peers":[
        {"address":"192.0.2.10","port":51413,"client":"qBittorrent 5.3","flags":["utp","encrypted","incoming","seed"],"progress":1.0,"downloadRate":1024}
    ]});
    let encrypted_in = paint(&mut ui, &job);
    assert!(
        plain.bitmap.pixels != encrypted_in.bitmap.pixels,
        "encrypted and incoming peer flags must render distinctly"
    );
}

#[test]
fn overview_and_trackers_enforce_control_reasons_across_host_and_job_states() {
    let mut ui = Inspector::default();
    ui.tab = 3;
    ui.trackers = json!({"ok":true,"trackers":[
        {"url":"https://tracker.example/announce","tier":0,"status":"working","seeds":12}
    ]});
    let mut job = active();

    // Probing vs older Host both disable Announce now with distinct explanations.
    let probing = paint(&mut ui, &job);
    ui.torrent_controls = Some(false);
    let older = paint(&mut ui, &job);
    assert!(!probing.hits.contains_key("inspector.announce"));
    assert!(!older.hits.contains_key("inspector.announce"));
    assert!(probing.bitmap.pixels != older.bitmap.pixels);

    // Confirmed Host enables Announce while running, seeding or repairing; disables when paused or idle completed.
    ui.torrent_controls = Some(true);
    for (state, seeding, repairing, want_announce) in [
        ("downloading", false, false, true),
        ("connecting", false, false, true),
        ("verifying", false, false, true),
        ("paused", false, false, false),
        ("completed", false, false, false),
        ("completed", true, false, true),
        ("completed", false, true, true),
    ] {
        job["state"] = json!(state);
        job["torrent"]["seeding"] = json!(seeding);
        job["torrent"]["repairing"] = json!(repairing);
        let frame = paint(&mut ui, &job);
        assert_eq!(
            frame.hits.contains_key("inspector.announce"),
            want_announce,
            "state={state} seeding={seeding} repairing={repairing}"
        );
    }

    // Overview tab: Force recheck, Stop repair, Start seeding and cancelled terminal state.
    ui.tab = 0;
    ui.can_start_seeding = true;
    job["state"] = json!("completed");
    job["torrent"]["seeding"] = json!(false);
    job["torrent"]["repairing"] = json!(true);
    let repairing = paint(&mut ui, &job);
    assert!(!repairing.hits.contains_key("inspector.recheck"));
    assert!(repairing.hits.contains_key("inspector.stopSeeding"));
    assert!(!repairing.hits.contains_key("inspector.startSeeding"));

    job["torrent"]["repairing"] = json!(false);
    job["fileRemovedAfterExtraction"] = json!(true);
    let removed = paint(&mut ui, &job);
    assert!(!removed.hits.contains_key("inspector.recheck"));
    assert!(!removed.hits.contains_key("inspector.startSeeding"));

    job["fileRemovedAfterExtraction"] = json!(false);
    let intact = paint(&mut ui, &job);
    assert!(intact.hits.contains_key("inspector.recheck"));
    assert!(intact.hits.contains_key("inspector.startSeeding"));

    job["state"] = json!("cancelled");
    job["canResume"] = json!(false);
    job["canPause"] = json!(false);
    let cancelled = paint(&mut ui, &job);
    assert!(!cancelled.hits.contains_key("inspector.recheck"));
    assert!(!cancelled.hits.contains_key("inspector.stop"));
    assert!(!cancelled.hits.contains_key("inspector.resume"));
    assert!(cancelled.hits.contains_key("inspector.delete"));
}

#[test]
fn desktop_repaints_recheck_pending_and_themes_render_all_torrent_tabs() {
    let mut ui = Desktop::default();
    let mut job = active();
    job["state"] = json!("paused");
    ui.apply(Update::Ready {
        hello: json!({"hostKind":"windows","capabilities":["torrents"]}),
        snapshot: json!({"jobs":[job.clone()],"settings":{"torrentsEnabled":true}}),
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
            .as_chunks::<6400>()
            .0
            .iter()
            .skip(140)
            .take(400)
            .flat_map(|row| row[4800..].iter().copied())
            .collect::<Vec<_>>()
    };

    let idle = render(&mut ui);
    job["torrent"]["recheckPending"] = json!(true);
    ui.apply(Update::Events(vec![json!({"type":"job.event",
        "payload":{"eventType":"updated","job":job}})]));
    let queued = render(&mut ui);
    assert!(
        idle != queued,
        "recheckPending banner must repaint Pieces tab"
    );

    // Light vs dark theme sanity across all 6 torrent tabs.
    let mut insp = Inspector::default();
    insp.torrent_controls = Some(true);
    insp.can_start_seeding = true;
    insp.files = json!({"files":[{"index":0,"path":"a.iso","size":1024,"done":512,"wanted":true}]});
    insp.peers = json!({"ok":true,"peers":[{"address":"2001:db8::1","port":51413,"client":"qBittorrent 5.3","flags":["utp","encrypted"],"progress":0.5,"downloadRate":2048}]});
    insp.trackers = json!({"ok":true,"trackers":[{"url":"udp://tracker.example:1337/announce","tier":0,"status":"working","seeds":5}]});
    insp.pieces = json!({"count":16,"have":4,"ranges":[[0,3]]});
    insp.options = json!({"ok":true,"options":{"jobId":"t","seedGoal":"hours","seedGoalValue":12,"sequential":true}});
    let active_job = active();
    for tab in 0..6 {
        insp.tab = tab;
        let mut dark = Bitmap::new(640, 1100);
        let mut light = Bitmap::new(640, 1100);
        draw(
            &mut Painter::new(&mut dark, &mut Gfx::new(), 1.),
            Rect::new(0., 46., 640., 1054.),
            &mut insp,
            &active_job,
            true,
            &mut |_, _| {},
        );
        draw(
            &mut Painter::new(&mut light, &mut Gfx::new(), 1.),
            Rect::new(0., 46., 640., 1054.),
            &mut insp,
            &active_job,
            false,
            &mut |_, _| {},
        );
        assert!(dark.pixels != light.pixels, "tab {tab} must react to theme");
    }
}

#[test]
fn older_host_and_unconfirmed_probe_gate_options_and_priority_ui_and_dispatch() {
    let mut job = active();
    job["torrent"]["downloadLimit"] = json!(2048);
    job["torrent"]["sequential"] = json!(false);

    // 1. Options tab UI and edit_action gating across None, Some(false), Some(true).
    let mut ui = Inspector::default();
    ui.tab = 5;
    ui.options = json!({
        "ok": true,
        "options": {
            "jobId": "t",
            "downloadLimit": 2048,
            "uploadLimit": 512,
            "seedGoal": "hours",
            "seedGoalValue": 2,
            "sequential": false
        }
    });
    let probing = paint(&mut ui, &job);
    ui.torrent_controls = Some(false);
    let unsupported = paint(&mut ui, &job);
    for (label, frame) in [("probing", &probing), ("unsupported", &unsupported)] {
        for id in [
            "inspector.limit",
            "inspector.uploadLimit",
            "inspector.goal:global",
            "inspector.goal:ratio",
            "inspector.goal:hours",
            "inspector.goal:never",
            "inspector.goalValue",
            "inspector.sequential",
            "inspector.apply",
        ] {
            assert!(
                !frame.hits.contains_key(id),
                "{label} Options tab must not expose {id}"
            );
        }
    }
    assert!(
        probing.bitmap.pixels != unsupported.bitmap.pixels,
        "probing and Older Host notes must render distinctly on Options tab"
    );

    // Direct dispatch on Older Host / unconfirmed probe emits nothing and preserves values.
    for state in [None, Some(false)] {
        ui.torrent_controls = state;
        for id in [
            "inspector.sequential",
            "inspector.goal:never",
            "inspector.apply",
        ] {
            assert_eq!(ui.edit_action(id), None, "must block {id} when {state:?}");
        }
    }

    // Confirming T3 support restores Options targets and preserves untouched existing values.
    ui.torrent_controls = Some(true);
    let supported = paint(&mut ui, &job);
    assert!(supported.hits.contains_key("inspector.limit"));
    assert!(supported.hits.contains_key("inspector.uploadLimit"));
    assert!(supported.hits.contains_key("inspector.goalValue"));
    assert!(supported.hits.contains_key("inspector.sequential"));
    assert!(supported.hits.contains_key("inspector.apply"));
    assert!(supported.bitmap.pixels != unsupported.bitmap.pixels);

    // 2. Files tab priority column and choice/sort gating across None, Some(false), Some(true).
    ui.activate("inspector.tab:1");
    ui.files = json!({"files":[
        {"index":1,"path":"alpha.mkv","size":2048,"done":512,"wanted":true,"priority":"high"},
        {"index":2,"path":"beta.nfo","size":512,"done":0,"wanted":true,"priority":"normal"}
    ]});
    for state in [None, Some(false)] {
        ui.torrent_controls = state;
        let files = paint(&mut ui, &job);
        assert!(files.hits.contains_key("inspector.wanted:1"));
        assert!(files.hits.contains_key("inspector.selectAll"));
        assert!(files.hits.contains_key("inspector.selectNone"));
        assert!(!files.hits.contains_key("inspector.sort:Priority"));
        assert!(!files.hits.contains_key("inspector.priority:1"));
    }
    ui.torrent_controls = Some(false);
    assert!(!ui.activate("inspector.sort:Priority"));

    // Waiting file choice keeps wanted selection and Start while hiding/blocking priority.
    let mut waiting = job.clone();
    waiting["state"] = json!("paused");
    waiting["torrent"]["awaitingFileChoice"] = json!(true);
    let waiting_old = paint(&mut ui, &waiting);
    assert!(waiting_old.hits.contains_key("inspector.choice:wanted:1"));
    assert!(waiting_old.hits.contains_key("inspector.startFiles"));
    assert!(!waiting_old.hits.contains_key("inspector.priority:1"));
    assert!(!waiting_old.hits.contains_key("inspector.choice:priority:1"));
    assert!(!waiting_old.hits.contains_key("inspector.sort:Priority"));
    assert!(!ui.activate("inspector.priority:1"));
    assert!(!ui.activate("inspector.choice:priority:1"));
    assert!(!ui.priority_menu_open());

    // Confirming T3 support restores Priority column and hit targets.
    ui.torrent_controls = Some(true);
    let files_supported = paint(&mut ui, &job);
    assert!(files_supported.hits.contains_key("inspector.sort:Priority"));
    assert!(files_supported.hits.contains_key("inspector.priority:1"));

    // 3. Desktop dispatch blocks priority & Options commands while unconfirmed and on Older Host.
    let mut desktop = Desktop::default();
    desktop.apply(Update::Ready {
        hello: json!({"hostKind":"windows","capabilities":["torrents"]}),
        snapshot: json!({"jobs":[job.clone()],"settings":{"torrentsEnabled":true}}),
    });
    desktop.select("t");
    desktop.broadcast("torrent.filesResult", ui.files.clone());
    desktop.command("inspector.tab:1");
    for id in [
        "inspector.priority:1",
        "inspector.choice:priority:1",
        "inspector.sort:Priority",
    ] {
        desktop.command(id);
    }
    desktop.command("inspector.tab:5");
    desktop.broadcast("torrent.optionsResult", ui.options.clone());
    let mut bitmap = Bitmap::new(1600, 1000);
    desktop.draw(
        &mut Painter::new(&mut bitmap, &mut Gfx::new(), 1.),
        Rect::new(0., 0., 1600., 1000.),
    );
    let before = bitmap.pixels.clone();
    desktop.command("inspector.sequential");
    desktop.command("inspector.apply");
    desktop.draw(
        &mut Painter::new(&mut bitmap, &mut Gfx::new(), 1.),
        Rect::new(0., 0., 1600., 1000.),
    );
    assert!(
        bitmap.pixels == before,
        "blocked Options commands on unconfirmed Host must not mutate Options UI"
    );
}

#[test]
fn options_preserves_existing_legacy_and_boundary_rates_while_applying_other_changes() {
    let mut ui = Inspector::default();
    ui.tab = 5;
    ui.torrent_controls = Some(true);
    let job = active();
    ui.options = json!({
        "ok": true,
        "options": {
            "jobId": "t",
            "downloadLimit": i32::MAX,
            "uploadLimit": 512,
            "seedGoal": "hours",
            "seedGoalValue": 2,
            "sequential": false
        }
    });
    let before = paint(&mut ui, &job);
    assert!(before.hits.contains_key("inspector.apply"));

    // Editing sequential leaves untouched i32::MAX downloadLimit and sub-1 KB/s uploadLimit intact.
    assert_eq!(ui.edit_action("inspector.sequential"), None);
    let (kind, body) = ui
        .edit_action("inspector.apply")
        .expect("applying sequential must preserve existing limits");
    assert_eq!(kind, "torrent.setOptions");
    assert_eq!(body, json!({"jobId":"t","sequential":true}));

    ui.edit_reply(
        "torrent.optionsResult",
        &json!({
            "ok": true,
            "running": true,
            "options": {
                "jobId": "t",
                "downloadLimit": i32::MAX,
                "uploadLimit": 512,
                "seedGoal": "hours",
                "seedGoalValue": 2,
                "sequential": true
            }
        }),
    );
    let after = paint(&mut ui, &job);
    assert!(after.bitmap.pixels != before.bitmap.pixels);

    // Older Host error reply to an in-flight torrent.setOptions downgrades controls and blocks further edits.
    assert_eq!(ui.edit_action("inspector.goal:never"), None);
    assert!(ui.edit_action("inspector.apply").is_some());
    ui.edit_reply(
        "error",
        &json!({"message":"Unknown message type 'torrent.setOptions'."}),
    );
    assert_eq!(ui.torrent_controls, Some(false));
    let downgraded = paint(&mut ui, &job);
    assert!(!downgraded.hits.contains_key("inspector.apply"));
    assert_eq!(ui.edit_action("inspector.apply"), None);
}

fn paint_ordered(ui: &mut Inspector, job: &Value) -> (Vec<(Rect, String)>, Bitmap) {
    let mut bitmap = Bitmap::new(640, 1100);
    let mut hits = Vec::new();
    draw(
        &mut Painter::new(&mut bitmap, &mut Gfx::new(), 1.),
        Rect::new(0., 46., 640., 1054.),
        ui,
        job,
        true,
        &mut |r, id| {
            hits.push((r, id.to_owned()));
        },
    );
    (hits, bitmap)
}

fn hit_at(hits: &[(Rect, String)], x: f32, y: f32) -> &str {
    hits.iter()
        .rev()
        .find(|(r, _)| r.contains(x, y))
        .map_or("", |(_, id)| id.as_str())
}

#[test]
fn priority_dropdown_shows_winui_order_blocks_click_through_and_updates_selection_count() {
    let mut waiting = active();
    waiting["state"] = json!("paused");
    waiting["torrent"]["awaitingFileChoice"] = json!(true);

    let mut ui = Inspector::default();
    ui.tab = 1;
    ui.torrent_controls = Some(true);
    ui.files = json!({
        "jobId": "t",
        "files": [
            {"index": 1, "path": "alpha.mkv", "size": 2048, "done": 0, "wanted": true, "priority": "normal"},
            {"index": 2, "path": "beta.nfo", "size": 512, "done": 0, "wanted": true, "priority": "high"}
        ]
    });

    let closed = paint(&mut ui, &waiting);
    let checkbox_2 = closed.hits["inspector.choice:wanted:2"];
    let select_none = closed.hits["inspector.choice:selectNone"];
    let start_btn = closed.hits["inspector.startFiles"];
    let other_priority = closed.hits["inspector.priority:2"];
    assert!(!closed.hits.contains_key("inspector.priority.high:1"));

    // Clicking the arrow opens the drop-down and never cycles file 1's priority.
    assert!(ui.activate("inspector.priority:1"));
    assert!(ui.priority_menu_open());
    assert_eq!(
        ui.start_files(&waiting).unwrap()["priorities"],
        json!([
            {"index": 1, "priority": "normal"},
            {"index": 2, "priority": "high"}
        ])
    );

    let (ordered, open_bitmap) = paint_ordered(&mut ui, &waiting);
    assert!(open_bitmap.pixels != closed.bitmap.pixels);
    let by_id: HashMap<_, _> = ordered.iter().map(|(r, id)| (id.clone(), *r)).collect();
    let high = by_id["inspector.priority.high:1"];
    let normal = by_id["inspector.priority.normal:1"];
    let low = by_id["inspector.priority.low:1"];
    let skip = by_id["inspector.priority.skip:1"];
    assert!(
        high.y < normal.y && normal.y < low.y && low.y < skip.y,
        "menu order must be High, Normal, Low, Skip"
    );

    // Menu items resolve to themselves; every control underneath resolves to dismiss (no click-through).
    assert_eq!(
        hit_at(&ordered, high.cx(), high.cy()),
        "inspector.priority.high:1"
    );
    assert_eq!(
        hit_at(&ordered, normal.cx(), normal.cy()),
        "inspector.priority.normal:1"
    );
    assert_eq!(
        hit_at(&ordered, low.cx(), low.cy()),
        "inspector.priority.low:1"
    );
    assert_eq!(
        hit_at(&ordered, skip.cx(), skip.cy()),
        "inspector.priority.skip:1"
    );
    for under in [checkbox_2, select_none, start_btn, other_priority] {
        let target = hit_at(&ordered, under.cx(), under.cy());
        assert!(
            target == "inspector.priority.dismiss" || target.starts_with("inspector.priority."),
            "underlying control must not be clicked through while menu is open; got {target}"
        );
        assert_ne!(target, "inspector.choice:wanted:2");
        assert_ne!(target, "inspector.choice:selectNone");
        assert_ne!(target, "inspector.startFiles");
        assert_ne!(target, "inspector.priority:2");
    }

    // Dismissing closes the menu without changing priority or selection count.
    assert!(ui.activate("inspector.priority.dismiss"));
    assert!(!ui.priority_menu_open());
    assert_eq!(
        ui.start_files(&waiting).unwrap()["priorities"],
        json!([
            {"index": 1, "priority": "normal"},
            {"index": 2, "priority": "high"}
        ])
    );

    // Picking Skip from the drop-down updates the waiting selection count and disables Start when 0.
    let before_skip = paint(&mut ui, &waiting);
    assert!(ui.activate("inspector.priority:1"));
    assert!(ui.activate("inspector.priority.skip:1"));
    assert!(!ui.priority_menu_open());
    let one_selected = paint(&mut ui, &waiting);
    assert!(one_selected.bitmap.pixels != before_skip.bitmap.pixels);
    assert!(one_selected.hits.contains_key("inspector.startFiles"));
    assert_eq!(
        ui.start_files(&waiting),
        Some(json!({"jobId":"t","fileIndexes":[2],"priorities":[{"index":2,"priority":"high"}]}))
    );

    assert!(ui.activate("inspector.priority:2"));
    assert!(ui.activate("inspector.priority.skip:2"));
    let zero_selected = paint(&mut ui, &waiting);
    assert!(!zero_selected.hits.contains_key("inspector.startFiles"));
    assert_eq!(ui.start_files(&waiting), None);

    // Picking Low on a skipped file re-selects it and re-enables Start with Low priority.
    assert!(ui.activate("inspector.priority:1"));
    assert!(ui.activate("inspector.priority.low:1"));
    let restored = paint(&mut ui, &waiting);
    assert!(restored.hits.contains_key("inspector.startFiles"));
    assert_eq!(
        ui.start_files(&waiting),
        Some(json!({"jobId":"t","fileIndexes":[1],"priorities":[{"index":1,"priority":"low"}]}))
    );
}

#[test]
fn priority_dropdown_dismisses_on_host_downgrade_scroll_tab_switch_and_identity_changes() {
    let existing = active();
    let mut ui = Inspector::default();
    ui.tab = 1;
    ui.torrent_controls = Some(true);
    ui.files = json!({
        "jobId": "t",
        "files": [
            {"index": 1, "path": "alpha.mkv", "size": 2048, "done": 512, "wanted": true, "priority": "normal"},
            {"index": 2, "path": "beta.nfo", "size": 512, "done": 0, "wanted": true, "priority": "low"}
        ]
    });

    // Existing torrent opens drop-down with all four options and never cycles on arrow click.
    let _ = paint(&mut ui, &existing);
    assert!(ui.activate("inspector.priority:1"));
    assert!(ui.priority_menu_open());
    let open = paint(&mut ui, &existing);
    for level in ["high", "normal", "low", "skip"] {
        assert!(
            open.hits
                .contains_key(&format!("inspector.priority.{level}:1"))
        );
    }
    // Clicking the arrow again toggles the drop-down closed without mutating priority.
    assert!(ui.activate("inspector.priority:1"));
    assert!(!ui.priority_menu_open());

    // Downgrading Host controls hides the column and auto-dismisses the open menu.
    for downgraded in [None, Some(false)] {
        ui.torrent_controls = Some(true);
        let _ = paint(&mut ui, &existing);
        assert!(ui.activate("inspector.priority:1"));
        assert!(ui.priority_menu_open());
        ui.torrent_controls = downgraded;
        let hidden = paint(&mut ui, &existing);
        assert!(!ui.priority_menu_open());
        assert!(!hidden.hits.contains_key("inspector.priority:1"));
        assert!(!hidden.hits.contains_key("inspector.priority.high:1"));
    }

    // Re-confirming controls: scrolling, switching tabs, switching job, or filtering out the file dismisses.
    ui.torrent_controls = Some(true);
    let _ = paint(&mut ui, &existing);
    assert!(ui.activate("inspector.priority:1"));
    ui.scroll = 12.;
    let _ = paint(&mut ui, &existing);
    assert!(!ui.priority_menu_open());

    ui.scroll = 0.;
    let _ = paint(&mut ui, &existing);
    assert!(ui.activate("inspector.priority:1"));
    assert!(ui.activate("inspector.tab:2"));
    assert!(!ui.priority_menu_open());

    assert!(ui.activate("inspector.tab:1"));
    let _ = paint(&mut ui, &existing);
    assert!(ui.activate("inspector.priority:1"));
    let mut other_job = existing.clone();
    other_job["id"] = json!("other");
    let _ = paint(&mut ui, &other_job);
    assert!(!ui.priority_menu_open());

    let _ = paint(&mut ui, &existing);
    assert!(ui.activate("inspector.priority:1"));
    ui.filter = "beta".into();
    let _ = paint(&mut ui, &existing);
    assert!(!ui.priority_menu_open());

    // Transitioning to a terminal state dismisses the open menu and locks priority controls.
    ui.filter.clear();
    let _ = paint(&mut ui, &existing);
    assert!(ui.activate("inspector.priority:1"));
    let mut completed = existing.clone();
    completed["state"] = json!("completed");
    let locked = paint(&mut ui, &completed);
    assert!(!ui.priority_menu_open());
    assert!(!locked.hits.contains_key("inspector.priority:1"));
    assert!(!locked.hits.contains_key("inspector.priority.high:1"));
}
