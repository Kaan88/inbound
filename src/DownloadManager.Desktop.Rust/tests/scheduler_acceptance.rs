#![cfg(windows)]

use inbound_desktop::{desktop::Desktop, ipc::Update, queues::Queues};
use mdshared_text::Bitmap;
use mdshared_ui::gfx::{Gfx, Painter, Rect};
use serde_json::{Value, json};
use std::collections::HashMap;

const Q_MAIN: &str = "01010101-0000-4000-8000-000000000001";
const Q_NIGHT: &str = "02020202-0000-4000-8000-000000000002";
const Q_EXTRA: &str = "03030303-0000-4000-8000-000000000003";
const JOB_A: &str = "11111111-0000-4000-8000-000000000011";
const JOB_B: &str = "22222222-0000-4000-8000-000000000022";
const JOB_C: &str = "33333333-0000-4000-8000-000000000033";
const JOB_D: &str = "44444444-0000-4000-8000-000000000044";
const SCHED_1: &str = "aaaaaaaa-0000-4000-8000-000000000001";
const SCHED_2: &str = "bbbbbbbb-0000-4000-8000-000000000002";

const BOUNDS: Rect = Rect::new(0., 0., 1120., 840.);

fn full_hello(managed: bool) -> Value {
    json!({
        "hostKind": "windows",
        "managed": managed,
        "capabilities": [
            "jobs",
            "settings",
            "queueIdentity",
            "settingsCompareAndSwap",
            "queueConditionalMove",
            "completionActions",
            "programSettings",
            "sites"
        ]
    })
}

fn base_settings() -> Value {
    json!({
        "revision": 7,
        "defaultQueueId": 1,
        "allowSystemCompletionActions": false,
        "queues": [
            {
                "id": 1,
                "generation": Q_MAIN,
                "order": 0,
                "name": "Main",
                "isRunning": true,
                "maxConcurrentDownloads": 3,
                "quotaEnabled": true,
                "quotaBytes": 209715200,
                "quotaWindowHours": 5,
                "quotaBytesUsed": 4096,
                "jobOrder": [JOB_A, JOB_B]
            },
            {
                "id": 2,
                "generation": Q_NIGHT,
                "order": 1,
                "name": "Night",
                "isRunning": false,
                "maxConcurrentDownloads": 1,
                "quotaEnabled": false,
                "quotaBytes": 209715200,
                "quotaWindowHours": 5,
                "quotaBytesUsed": 0,
                "jobOrder": [JOB_C]
            }
        ],
        "schedules": [],
        "preventSleepWhileDownloading": true
    })
}

fn sample_jobs() -> Vec<Value> {
    vec![
        json!({"id": JOB_A, "fileName": "alpha.iso", "state": "queued", "queueId": 1, "isQueued": true, "priority": 0, "totalBytes": 1048576}),
        json!({"id": JOB_B, "fileName": "beta.iso", "state": "queued", "queueId": 1, "isQueued": true, "priority": 0, "totalBytes": 2097152}),
        json!({"id": JOB_C, "fileName": "gamma.iso", "state": "paused", "queueId": 2, "isQueued": true, "priority": 0, "totalBytes": 524288}),
    ]
}

fn render(q: &mut Queues, dark: bool) -> HashMap<String, Rect> {
    let mut gfx = Gfx::new();
    let mut bitmap = Bitmap::new(BOUNDS.w as u32, BOUNDS.h as u32);
    let mut hits = HashMap::new();
    q.draw(
        &mut Painter::new(&mut bitmap, &mut gfx, 1.),
        BOUNDS,
        dark,
        &mut |r, id| {
            assert!(id.starts_with("queue."), "unexpected hit id {id}");
            assert!(
                r.w > 0.
                    && r.h > 0.
                    && r.x >= 0.
                    && r.y >= 0.
                    && r.right() <= BOUNDS.w
                    && r.bottom() <= BOUNDS.h,
                "hit target {id} outside bounds: {r:?}"
            );
            hits.insert(id.to_owned(), r);
        },
    );
    hits
}

fn click(q: &mut Queues, dark: bool, id: &str) -> Option<(String, Value)> {
    let hits = render(q, dark);
    assert!(
        hits.contains_key(id),
        "expected visible enabled hit target '{id}', got {:?}",
        hits.keys().collect::<Vec<_>>()
    );
    q.action(id)
}

#[test]
fn visibly_exercisable_scheduler_workflow_covers_schedule_actions_limits_and_dirty_guard() {
    let mut q = Queues::default();
    q.open(
        "scheduler",
        &full_hello(false),
        &base_settings(),
        &sample_jobs(),
    );
    assert!(q.visible());

    // Empty schedule state exposes + New schedule; Apply stays disabled while clean.
    let hits = render(&mut q, true);
    assert!(hits.contains_key("queue.newSchedule"));
    assert!(!hits.contains_key("queue.save"));
    assert!(hits.contains_key("queue.select:0"));
    assert!(hits.contains_key("queue.select:1"));

    // Create a schedule, toggle days, remote transfers, reassign to Night queue.
    assert!(click(&mut q, true, "queue.newSchedule").is_none());
    let top = render(&mut q, false);
    assert!(top.contains_key("queue.save"));
    assert!(top.contains_key("queue.day:Fri"));
    assert!(top.contains_key("queue.every"));
    assert!(top.contains_key("queue.target"));
    assert!(top.contains_key("queue.clearStop"));
    assert!(top.contains_key("queue.check:siteTransfers"));
    assert!(top.contains_key("queue.next"));

    click(&mut q, false, "queue.day:Fri");
    click(&mut q, false, "queue.check:siteTransfers");
    click(&mut q, false, "queue.target");

    // Scroll down via visible footer paging button until completion actions and run options appear.
    for _ in 0..4 {
        let h = render(&mut q, true);
        if h.contains_key("queue.retry") && h.contains_key("queue.allow") {
            break;
        }
        click(&mut q, true, "queue.next");
    }
    let bottom = render(&mut q, true);
    assert!(bottom.contains_key("queue.check:openFileWhenDone"));
    assert!(bottom.contains_key("queue.check:shutdownWhenDone"));
    assert!(bottom.contains_key("queue.allow"));
    assert!(bottom.contains_key("queue.retry"));
    assert!(
        !bottom.contains_key("queue.mode"),
        "mode must stay disabled until shutdownWhenDone is checked"
    );

    // Check finish-file (opens completing download) + shutdown -> enables mode & force.
    click(&mut q, true, "queue.check:openFileWhenDone");
    click(&mut q, true, "queue.check:shutdownWhenDone");
    assert!(render(&mut q, true).contains_key("queue.mode"));
    click(&mut q, true, "queue.mode"); // shutdown -> restart
    click(&mut q, true, "queue.check:forceShutdown");
    click(&mut q, true, "queue.retry");

    // Action permission guard: Apply refuses enabling shutdown until allow is checked.
    assert!(click(&mut q, true, "queue.save").is_none());
    click(&mut q, true, "queue.allow");

    // Dirty close asks Discard? and Cancel keeps editing.
    click(&mut q, true, "queue.cancel");
    let confirm = render(&mut q, true);
    assert!(confirm.contains_key("queue.discard"));
    assert!(confirm.contains_key("queue.cancel"));
    assert!(!confirm.contains_key("queue.save"));
    click(&mut q, true, "queue.cancel");

    // Switch to Limits tab and toggle quota on Night queue while Main's quotaBytesUsed stays intact.
    click(&mut q, true, "queue.tab:limits");
    assert!(render(&mut q, true).contains_key("queue.quota"));
    click(&mut q, true, "queue.quota");

    // Apply emits settings.update with CAS expectedRevision and preserved fields.
    let (kind, body) = click(&mut q, true, "queue.save").expect("expected settings.update");
    assert_eq!(kind, "settings.update");
    assert_eq!(body["expectedRevision"], 7);
    let sent = &body["settings"];
    assert_eq!(sent["allowSystemCompletionActions"], true);
    assert_eq!(sent["preventSleepWhileDownloading"], true);
    assert_eq!(sent["queues"][0]["quotaBytesUsed"], 4096);
    assert_eq!(sent["queues"][1]["quotaEnabled"], true);
    assert_eq!(sent["queues"][1]["retryLimit"], 3);
    let sched = &sent["schedules"][0];
    assert_eq!(sched["queueId"], 2);
    assert_eq!(sched["days"], "Mon,Tue,Wed,Thu,Sat,Sun");
    assert_eq!(sched["siteTransfers"], true);
    assert_eq!(sched["openFileWhenDone"], true);
    assert_eq!(sched["shutdownWhenDone"], true);
    assert_eq!(sched["shutdownMode"], "restart");
    assert_eq!(sched["forceShutdown"], true);

    // Reply clears dirty state and returns Apply to disabled.
    let mut ack = sent.clone();
    ack["revision"] = json!(8);
    q.reply("settings.result", &json!({"ok": true, "settings": ack}));
    assert!(!render(&mut q, true).contains_key("queue.save"));
}

#[test]
fn readonly_scheduler_cycles_schedules_and_blocks_writes() {
    let mut settings = base_settings();
    settings["schedules"] = json!([
        {"id": SCHED_1, "queueId": 1, "name": "Morning", "kind": "daily", "days": "Mon", "startTime": "08:00", "enabled": true, "timedStartEnabled": true},
        {"id": SCHED_2, "queueId": 1, "name": "Evening", "kind": "daily", "days": "Fri", "startTime": "20:00", "enabled": true, "timedStartEnabled": true}
    ]);
    let readonly_hello = json!({
        "hostKind": "windows",
        "capabilities": ["jobs", "settings", "queueIdentity"]
    });
    let mut q = Queues::default();
    q.open("scheduler", &readonly_hello, &settings, &sample_jobs());
    let hits = render(&mut q, false);
    assert!(
        hits.contains_key("queue.cycle"),
        "read-only Scheduler must allow cycling schedules"
    );
    assert!(!hits.contains_key("queue.newSchedule"));
    assert!(!hits.contains_key("queue.removeSchedule"));
    assert!(!hits.contains_key("queue.save"));
    assert!(click(&mut q, false, "queue.cycle").is_none());
}

#[test]
fn files_tab_exercises_visible_reorder_membership_review_and_partial_failure() {
    let mut q = Queues::default();
    q.open(
        "scheduler",
        &full_hello(false),
        &base_settings(),
        &sample_jobs(),
    );
    click(&mut q, true, "queue.tab:files");

    // Reorder JOB_A below JOB_B and stage moving JOB_A to Night.
    let hits = render(&mut q, true);
    assert!(hits.contains_key(&format!("queue.file:{JOB_A}")));
    assert!(hits.contains_key(&format!("queue.file:{JOB_B}")));
    assert!(hits.contains_key("queue.down"));
    assert!(!hits.contains_key("queue.up"));

    click(&mut q, true, "queue.down");
    click(&mut q, true, &format!("queue.file:{JOB_B}"));
    click(&mut q, true, "queue.move");

    // Apply sends move first, then reorderfiles; test partial failure on move rejection.
    let (kind, req) = click(&mut q, true, "queue.save").expect("expected moveToQueue");
    assert_eq!(kind, "job.moveToQueue");
    assert_eq!(req["jobId"], JOB_B);
    assert_eq!(req["expectedSourceQueueGeneration"], Q_MAIN);
    assert_eq!(req["expectedDestinationQueueGeneration"], Q_NIGHT);

    q.reply(
        "job.actionResult",
        &json!({"ok": false, "error": "Destination replaced"}),
    );
    assert!(q.take_command().is_none());
    // After rejected move, Move is disabled until destination is re-chosen explicitly.
    let after_fail = render(&mut q, true);
    assert!(!after_fail.contains_key("queue.move"));
    assert!(after_fail.contains_key("queue.destination"));

    // Membership change arrives (JOB_D joins Main) before reorder: first Apply forces review, second sends merged order.
    q.reply(
        "job.event",
        &json!({"job": {"id": JOB_D, "fileName": "delta.iso", "state": "queued", "queueId": 1, "isQueued": true, "priority": 0}}),
    );
    assert!(
        click(&mut q, true, "queue.save").is_none(),
        "first Apply must require reviewing changed membership"
    );
    let (kind, reorder) =
        click(&mut q, true, "queue.save").expect("second Apply after review sends reorderfiles");
    assert_eq!(kind, "queue.action");
    assert_eq!(reorder["action"], "reorderfiles");
    assert_eq!(reorder["expectedQueueGeneration"], Q_MAIN);
    assert_eq!(reorder["jobOrder"], json!([JOB_B, JOB_A, JOB_D]));
}

#[test]
fn queues_dialog_exercises_list_edit_delete_and_desktop_entry() {
    let mut settings = base_settings();
    settings["queues"].as_array_mut().unwrap().push(json!({
        "id": 3,
        "generation": Q_EXTRA,
        "order": 2,
        "name": "Extra",
        "isRunning": false,
        "maxConcurrentDownloads": 1,
        "quotaEnabled": false,
        "quotaBytes": 209715200,
        "quotaWindowHours": 5
    }));

    // Verify Desktop opens Scheduler visibly and paints a changed frame over the main shell.
    let mut ui = Desktop::default();
    ui.dark = true;
    ui.apply(Update::Ready {
        hello: full_hello(false),
        snapshot: json!({"jobs": sample_jobs(), "settings": settings}),
    });
    let mut gfx = Gfx::new();
    let mut base_bmp = Bitmap::new(1280, 840);
    ui.draw(
        &mut Painter::new(&mut base_bmp, &mut gfx, 1.),
        Rect::new(0., 0., 1280., 840.),
    );
    ui.command("scheduler");
    let mut sched_bmp = Bitmap::new(1280, 840);
    ui.draw(
        &mut Painter::new(&mut sched_bmp, &mut gfx, 1.),
        Rect::new(0., 0., 1280., 840.),
    );
    assert!(
        base_bmp.pixels != sched_bmp.pixels,
        "opening Scheduler must visibly render the modal"
    );

    // Exercise Queues list: default queue cannot be deleted; non-default freezes source & destination generations.
    let mut q = Queues::default();
    q.open("queues", &full_hello(false), &settings, &sample_jobs());
    let hits = render(&mut q, false);
    assert!(
        !hits.contains_key("queue.delete:0"),
        "default queue delete must be disabled"
    );
    assert!(hits.contains_key("queue.delete:1"));
    assert!(hits.contains_key("queue.start:1"));
    assert!(hits.contains_key("queue.stop:0"));
    assert!(hits.contains_key("queue.movedown:0"));
    assert!(hits.contains_key("queue.moveup:1"));

    click(&mut q, false, "queue.delete:1");
    let confirm = render(&mut q, false);
    assert!(confirm.contains_key("queue.destination"));
    assert!(confirm.contains_key("queue.confirm"));
    click(&mut q, false, "queue.destination"); // Main (0) -> Extra (2)
    let (kind, body) = click(&mut q, false, "queue.confirm").expect("expected delete action");
    assert_eq!(kind, "queue.action");
    assert_eq!(
        body,
        json!({
            "action": "delete",
            "queueId": 2,
            "expectedQueueGeneration": Q_NIGHT,
            "moveContentsToQueueId": 3,
            "expectedDestinationQueueGeneration": Q_EXTRA
        })
    );
}
