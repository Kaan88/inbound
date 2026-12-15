use super::*;
const A: &str = "01010101-0000-4000-8000-000000000001";
const B: &str = "02020202-0000-4000-8000-000000000002";
const FIRST: &str = "11111111-0000-4000-8000-000000000003";
const SECOND: &str = "22222222-0000-4000-8000-000000000004";
const THIRD: &str = "33333333-0000-4000-8000-000000000005";

fn open(id: &str) -> Queues {
    let mut q = Queues::default();
    let hello = json!({"capabilities":["jobs","settings","queueIdentity","settingsCompareAndSwap","queueConditionalMove","completionActions"]});
    let settings = json!({"revision":19,"defaultQueueId":7,"queues":[
        {"id":9,"generation":B,"order":2,"name":"Night","maxConcurrentDownloads":1,"quotaBytes":209715200,"quotaWindowHours":5},
        {"id":7,"generation":A,"order":1,"name":"Main","maxConcurrentDownloads":2,"quotaBytes":209715200,"quotaWindowHours":5,"jobOrder":[SECOND,FIRST],"quotaBytesUsed":24}
    ],"schedules":[],"other":{"untouched":true}});
    let jobs = [(FIRST, 0), (SECOND, 0), (THIRD, -1)]
        .map(|(job, priority)| json!({"id":job,"queueId":7,"isQueued":true,"priority":priority}));
    q.open(id, &hello, &settings, &jobs);
    q
}

#[test]
fn delete_freezes_both_generations_and_protects_default() {
    let mut q = open("queues");
    q.action("queue.delete:0");
    assert!(q.action("queue.confirm").is_none());
    q.action("queue.delete:1");
    q.action("queue.select:0");
    q.reply("settings.changed", &json!({"settings":{"queues":[]}}));
    let (kind, body) = q.action("queue.confirm").unwrap();
    assert_eq!(kind, "queue.action");
    assert_eq!(
        body,
        json!({"action":"delete","queueId":9,"expectedQueueGeneration":B,"moveContentsToQueueId":7,"expectedDestinationQueueGeneration":A})
    );
    assert!(q.action("queue.confirm").is_none());
    q.reply("settings.result", &json!({"ok":false,"error":"replaced"}));
    assert_eq!(q.notice, "replaced");
    q.action("queue.cancel");
    assert!(q.action("queue.confirm").is_none());
}

#[test]
fn reorder_preserves_priority_and_follows_acknowledged_moves() {
    let mut q = open("queues");
    q.action("queue.files:0");
    assert_eq!(q.files()[0]["id"], SECOND);
    q.action("queue.down");
    q.action("queue.down");
    assert_eq!(q.files()[1]["id"], SECOND);
    q.action(&format!("queue.file:{THIRD}"));
    q.action("queue.move");
    let (kind, body) = q.action("queue.save").unwrap();
    assert_eq!(kind, "job.moveToQueue");
    assert_eq!(
        body,
        json!({"expectedSourceQueueGeneration":A,"expectedDestinationQueueGeneration":B,"expectedQueueId":7,"queueId":9,"jobId":THIRD,"detach":false})
    );
    assert!(q.take_command().is_none());
    q.reply(
        "job.actionResult",
        &json!({"ok":true,"job":{"id":THIRD,"isQueued":true,"queueId":9}}),
    );
    let (_, body) = q.take_command().unwrap();
    assert_eq!(
        body,
        json!({"action":"reorderfiles","queueId":7,"expectedQueueGeneration":A,"jobOrder":[FIRST,SECOND]})
    );
    q.reply(
        "settings.result",
        &json!({"ok":false,"error":"membership changed"}),
    );
    assert!(q.moves.is_empty());
    assert!(q.dirty());
    assert!(q.take_command().is_none());
}

#[test]
fn scheduler_drafts_survive_navigation_and_use_revision() {
    let mut q = open("scheduler");
    q.action("queue.newSchedule");
    q.action("queue.day:Fri");
    q.action("queue.check:siteTransfers");
    q.action("queue.retry");
    q.action("queue.select:1");
    q.action("queue.tab:limits");
    q.action("queue.quota");
    q.action("queue.cancel");
    assert!(q.discard);
    q.action("queue.cancel");
    let (kind, body) = q.action("queue.save").unwrap();
    assert_eq!(kind, "settings.update");
    assert_eq!(body["expectedRevision"], 19);
    let settings = &body["settings"];
    assert_eq!(settings["other"]["untouched"], true);
    assert_eq!(settings["queues"][0]["generation"], A);
    assert_eq!(settings["queues"][0]["quotaBytesUsed"], 24);
    assert_eq!(settings["queues"][0]["retryLimit"], 3);
    assert_eq!(settings["queues"][1]["quotaEnabled"], true);
    assert_eq!(settings["schedules"][0]["days"], "Mon,Tue,Wed,Thu,Sat,Sun");
    assert!(settings["schedules"][0]["siteTransfers"].is_null());
    q.reply(
        "settings.result",
        &json!({"ok":false,"error":"stale","settings":{"revision":20}}),
    );
    assert!(q.dirty());
    assert_eq!(q.saved["revision"], 19);
}

#[test]
fn missing_guards_never_send_unguarded_commands() {
    let mut q = open("queues");
    q.caps.retain(|c| c != "queueConditionalMove");
    q.action("queue.files:0");
    q.action("queue.detach");
    assert!(!q.dirty());
    q.action("queue.cancel");
    q.draft["queues"][0]["generation"] = Value::Null;
    assert!(q.action("queue.start:0").is_none());
    q.caps.clear();
    assert!(q.action("queue.stop:1").is_none());
    let mut q = open("scheduler");
    q.caps.retain(|c| c != "settingsCompareAndSwap");
    q.action("queue.newSchedule");
    assert!(q.action("queue.save").is_none());
}

#[test]
fn validates_calendar_times_limits_and_converts_decimal_megabytes() {
    let mut q = open("scheduler");
    q.action("queue.newSchedule");
    q.draft["schedules"][0]["startDate"] = json!("2100-02-29");
    assert!(q.action("queue.save").is_none());
    q.draft["schedules"][0]["startDate"] = json!("2028-02-29");
    q.draft["schedules"][0]["stopTime"] = json!("24:00");
    assert!(q.action("queue.save").is_none());
    q.draft["schedules"][0]["stopTime"] = json!("00:05");
    q.draft["queues"][0]["quotaBytes"] = json!("NaN");
    assert!(q.action("queue.save").is_none());
    q.draft["queues"][0]["quotaBytes"] = json!("1.25");
    let (_, body) = q.action("queue.save").unwrap();
    assert_eq!(body["settings"]["queues"][0]["quotaBytes"], 1310720);
    assert_eq!(body["settings"]["schedules"][0]["kind"], "oneTime");
}

#[test]
fn scheduler_removal_does_not_retarget_detach() {
    let mut q = open("scheduler");
    q.action("queue.tab:files");
    q.reply(
        "job.event",
        &json!({"eventType":"removed","job":{"id":SECOND}}),
    );
    q.action("queue.detach");
    assert!(!q.dirty());
    q.action(&format!("queue.file:{FIRST}"));
    q.action("queue.detach");
    let (_, body) = q.action("queue.save").unwrap();
    assert_eq!(body["jobId"], FIRST);
    assert_eq!(body["detach"], true);
    assert_eq!(body["expectedSourceQueueGeneration"], A);
}

#[cfg(windows)]
#[test]
fn rendered_modal_exposes_only_enabled_visible_targets() {
    use mdshared_text::Bitmap;
    use mdshared_ui::gfx::Gfx;
    let mut gfx = Gfx::new();
    let mut bitmap = Bitmap::new(1080, 720);
    let mut draw = |q: &mut Queues, dark| {
        let mut hits = std::collections::HashSet::new();
        let bounds = Rect::new(0., 0., 1080., 720.);
        q.draw(
            &mut Painter::new(&mut bitmap, &mut gfx, 1.),
            bounds,
            dark,
            &mut |r, id| {
                assert!(id.starts_with("queue."));
                assert!(r.y >= 0. && r.bottom() <= 720.);
                hits.insert(id.to_string());
            },
        );
        hits
    };
    let mut q = open("queues");
    let hits = draw(&mut q, true);
    assert!(hits.contains("queue.delete:1"));
    assert!(!hits.contains("queue.delete:0"));
    q.action("queue.edit:1");
    assert!(draw(&mut q, false).contains("queue.quota"));
    q.action("queue.cancel");
    q.action("queue.files:0");
    assert!(draw(&mut q, false).contains("queue.move"));
    let mut q = open("scheduler");
    assert!(draw(&mut q, true).contains("queue.newSchedule"));
    q.action("queue.newSchedule");
    let hits = draw(&mut q, false);
    assert!(hits.contains("queue.every"));
    assert!(!hits.contains("queue.retry"));
    q.scroll = q.max_scroll;
    let hits = draw(&mut q, true);
    assert!(hits.contains("queue.retry"));
    assert!(!hits.contains("queue.allow"));
    assert!(!hits.contains("queue.removeSchedule"));
    q.action("queue.tab:limits");
    assert!(draw(&mut q, true).contains("queue.quota"));
    q.action("queue.tab:files");
    assert!(draw(&mut q, true).contains("queue.detach"));
    q.action("queue.cancel");
    let hits = draw(&mut q, true);
    assert!(hits.contains("queue.discard") && !hits.contains("queue.detach"));
}
