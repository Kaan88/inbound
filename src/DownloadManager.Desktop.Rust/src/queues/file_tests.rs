use super::*;

const A: &str = "01010101-0000-4000-8000-000000000001";
const B: &str = "02020202-0000-4000-8000-000000000002";
const C: &str = "03030303-0000-4000-8000-000000000003";
const D: &str = "04040404-0000-4000-8000-000000000004";

fn job(id: &str, queue: i64) -> Value {
    json!({"id":id,"fileName":format!("{}.zip", &id[..2]),"queueId":queue,"isQueued":true,"priority":0})
}

fn open(page: &str) -> Queues {
    let mut q = Queues::default();
    q.open(
        page,
        &json!({"capabilities":["jobs","settings","queueIdentity","queueConditionalMove"]}),
        &json!({"defaultQueueId":1,"queues":[
            {"id":1,"generation":A,"name":"One"},{"id":2,"generation":B,"name":"Two"}
        ]}),
        &[job(A, 1), job(B, 1), job(C, 2), job(D, 2)],
    );
    q.action("queue.tab:files");
    q
}

#[test]
fn failed_detach_defers_only_its_own_order_and_retries_only_on_manual_apply() {
    let mut q = open("scheduler");
    q.action("queue.down");
    q.action("queue.detach");
    q.action("queue.select:1");
    q.action("queue.down");
    q.action("queue.detach");
    assert_eq!(q.action("queue.save").unwrap().1["jobId"], A);
    q.reply("job.actionResult", &json!({"ok":false,"error":"Busy"}));
    assert_eq!(q.take_command().unwrap().1["jobId"], C);
    q.reply(
        "job.actionResult",
        &json!({"ok":true,"job":{"id":C,"isQueued":false}}),
    );
    let order = q.take_command().unwrap().1;
    assert_eq!(order["queueId"], 2);
    assert_eq!(order["jobOrder"], json!([D]));
    q.reply("settings.result", &json!({"ok":true,"settings":q.saved}));
    assert!(q.take_command().is_none());
    assert!(q.notice.contains("01.zip: Busy") && q.notice.contains("2 saved"));
    assert_eq!(q.orders[&1], [B, A]);
    assert_eq!(q.action("queue.save").unwrap().1["jobId"], A);
    q.reply(
        "job.actionResult",
        &json!({"ok":true,"job":{"id":A,"isQueued":false}}),
    );
    assert_eq!(q.take_command().unwrap().1["jobOrder"], json!([B]));
}

#[test]
fn rejected_move_restores_file_and_requires_an_explicit_live_destination() {
    for target in [2, 3] {
        let mut q = open("scheduler");
        q.action("queue.down");
        q.action("queue.move");
        let live = json!({"defaultQueueId":1,"queues":[
            {"id":1,"generation":A,"name":"One"},
            {"id":target,"generation":D,"name":"New"}
        ]});
        q.live_settings(&live);
        let old = q.action("queue.save").unwrap().1;
        assert_eq!(old["expectedDestinationQueueGeneration"], B);
        q.reply("job.actionResult", &json!({"ok":false,"error":"Replaced"}));
        assert!(q.take_command().is_none() && q.moves.is_empty());
        assert_eq!(q.orders[&1], [B, A]);
        assert_eq!(q.files()[q.file]["id"], A);
        assert_eq!(q.destination, None);
        q.action("queue.move");
        assert!(q.moves.is_empty());
        q.action("queue.destination");
        q.action("queue.move");
        let new = q.action("queue.save").unwrap().1;
        assert_eq!(new["jobId"], A);
        assert_eq!(new["queueId"], target);
        assert_eq!(new["expectedDestinationQueueGeneration"], D);
    }
}

#[test]
fn independent_reorder_does_not_redirect_a_rejected_move_to_the_first_file() {
    let mut q = open("scheduler");
    let mut settings = q.saved.clone();
    settings["queues"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":3,"generation":C,"name":"Three"}));
    q.live_settings(&settings);
    q.action("queue.select:1");
    q.action("queue.down");
    q.action("queue.select:0");
    q.action(&format!("queue.file:{B}"));
    q.action("queue.destination");
    q.action("queue.move");
    let first = q.action("queue.save").unwrap().1;
    assert_eq!(first["jobId"], B);
    assert_eq!(first["queueId"], 3);
    q.reply(
        "job.actionResult",
        &json!({"ok":false,"error":"Queue unavailable"}),
    );
    assert_eq!(q.take_command().unwrap().1["queueId"], 2);
    settings["queues"][1]["jobOrder"] = json!([D, C]);
    q.reply("settings.result", &json!({"ok":true,"settings":settings}));
    assert!(q.take_command().is_none());
    assert!(q.destination.is_none());
    q.action("queue.destination");
    q.action("queue.move");
    assert_eq!(q.action("queue.save").unwrap().1["jobId"], B);
}

#[test]
fn rejection_never_rebases_an_order_onto_a_reused_queue_id() {
    let mut q = open("scheduler");
    q.action("queue.select:1");
    q.action("queue.down");
    q.action("queue.select:0");
    q.action("queue.move");
    q.action("queue.save").unwrap();
    let mut live = q.saved.clone();
    live["queues"][1]["generation"] = json!(D);
    q.live_settings(&live);
    q.reply("job.actionResult", &json!({"ok":false,"error":"Replaced"}));
    assert!(q.take_command().is_none() && q.moves.is_empty());
    assert_eq!(q.orders[&2], [D, C]);
    assert_eq!(q.queues()[1]["generation"], B);
    let order = q.action("queue.save").unwrap().1;
    assert_eq!(order["expectedQueueGeneration"], B);
}

#[test]
fn ambiguous_move_is_never_replayed_or_counted_as_a_success() {
    let mut q = open("scheduler");
    q.action("queue.move");
    q.action("queue.move");
    assert_eq!(q.action("queue.save").unwrap().1["jobId"], A);
    q.reply("job.actionResult", &json!({"ok":true,"job":job(B,2)}));
    assert_eq!(q.take_command().unwrap().1["jobId"], B);
    q.reply("job.actionResult", &json!({"ok":true,"job":job(B,2)}));
    assert!(q.take_command().is_none());
    assert!(q.notice.contains("1 saved, 1 failed") && q.notice.contains("Reopen"));
    q.action(&format!("queue.file:{A}"));
    q.action("queue.move");
    assert!(q.action("queue.save").is_none());
}

#[test]
fn transport_loss_stops_the_chain_and_quarantines_the_pending_move() {
    let mut q = open("scheduler");
    q.action("queue.down");
    q.action("queue.move");
    q.action("queue.move");
    assert_eq!(q.action("queue.save").unwrap().1["jobId"], A);
    q.reply("error", &json!({"ok":false,"error":"Lost connection"}));
    assert!(q.take_command().is_none());
    assert_eq!(q.moves.len(), 1);
    assert_eq!(q.moves.front().unwrap()["jobId"], B);
    assert!(q.order_uncertain(1) && q.order_uncertain(2));
}

#[test]
fn changed_preview_needs_another_review_and_preserves_survivors() {
    let mut q = open("scheduler");
    q.action("queue.down");
    q.action("queue.select:1");
    q.reply(
        "jobs.snapshot",
        &json!({"jobs":[job(C,1),job(A,1),job(B,1)]}),
    );
    assert!(q.action("queue.save").is_none());
    assert_eq!(q.q()["id"], 1);
    q.reply("job.event", &json!({"job":job(D,1)}));
    q.reply("job.event", &json!({"eventType":"removed","job":{"id":C}}));
    assert!(q.action("queue.save").is_none());
    assert_eq!(
        q.action("queue.save").unwrap().1["jobOrder"],
        json!([B, A, D])
    );
}

#[test]
fn list_refreshes_snapshot_and_events_before_opening_files() {
    let mut q = open("queues");
    q.reply("jobs.snapshot", &json!({"jobs":[job(D,1),job(A,1)]}));
    q.reply("job.event", &json!({"eventType":"removed","job":{"id":A}}));
    q.action("queue.files:0");
    assert_eq!(q.files(), vec![&job(D, 1)]);
}
