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
fn reconnect_keeps_draft_but_only_a_read_can_safely_be_retried() {
    for reading in [false, true] {
        let mut q = open("scheduler");
        q.action("queue.newSchedule");
        let (_, request) = q.action("queue.save").unwrap();
        let hello = json!({"capabilities": q.caps});
        let mut live = q.saved.clone();
        live["revision"] = json!(20);
        live["recentUrls"] = json!(["new"]);
        q.suspend(reading);
        assert!(q.dirty() && q.action("queue.save").is_none());
        q.resume(&hello, &live, &[]);
        assert!(q.dirty() && q.take_command().is_none());
        assert_eq!(q.action("queue.save").is_some(), reading);
        if reading {
            let write = q.checked_settings(&request, &live).unwrap();
            assert_eq!(write["expectedRevision"], 20);
            assert_eq!(write["settings"]["recentUrls"], live["recentUrls"]);
            assert_eq!(
                write["settings"]["schedules"],
                request["settings"]["schedules"]
            );
        }
    }
}

#[test]
fn staged_move_cannot_run_after_reconnect_to_read_only_jobs() {
    let mut q = open("scheduler");
    q.action("queue.tab:files");
    q.action("queue.move");
    assert_eq!(q.moves.len(), 1);
    let settings = q.saved.clone();
    let jobs = q.jobs.clone();
    q.suspend(false);
    q.resume(
        &json!({"capabilities":["settings","settingsCompareAndSwap","queueIdentity"]}),
        &settings,
        &jobs,
    );
    assert!(q.action("queue.save").is_none());
    assert!(q.pending.is_none() && q.dirty());
}

#[test]
fn settings_push_preserves_file_and_invalidates_replaced_destination() {
    let mut q = open("scheduler");
    q.action("queue.tab:files");
    q.action(&format!("queue.file:{FIRST}"));
    let mut live = q.saved.clone();
    live["queues"][1]["generation"] = json!(THIRD);
    live["revision"] = json!(20);
    q.live_settings(&live);
    assert_eq!(q.files()[q.file]["id"], FIRST);
    assert_eq!(q.destination, None);
    q.action("queue.move");
    assert!(q.moves.is_empty());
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
    assert_eq!(q.notice, "1 saved before failure. membership changed");
    assert!(q.take_command().is_none());
}

#[test]
fn completion_uses_only_the_host_download_and_requires_local_permission() {
    let mut q = open("scheduler");
    let settings = q.saved.clone();
    let mut hello = json!({"hostKind":"windows","capabilities":q.caps});
    q.open("scheduler", &hello, &settings, &[]);
    q.action("queue.newSchedule");
    q.action("queue.check:openFileWhenDone");
    q.action("queue.check:forceShutdown");
    q.action("queue.mode");
    let (_, request) = q.action("queue.save").unwrap();
    let s = &request["settings"]["schedules"][0];
    assert_eq!(s["openFileWhenDone"], true);
    assert_eq!(s["shutdownMode"], "shutdown");
    assert!(s["forceShutdown"].is_null());
    q.reply(
        "settings.result",
        &json!({"ok":true,"settings":request["settings"]}),
    );
    q.action("queue.check:exitWhenDone");
    q.action("queue.allow");
    assert!(q.action("queue.save").is_none());
    assert!(q.notice.contains("Allow computer actions"));

    hello["capabilities"]
        .as_array_mut()
        .unwrap()
        .push(json!("programSettings"));
    q.open("scheduler", &hello, &settings, &[]);
    q.action("queue.newSchedule");
    q.action("queue.check:shutdownWhenDone");
    q.action("queue.mode");
    q.action("queue.check:forceShutdown");
    assert!(q.action("queue.save").is_none());
    q.action("queue.allow");
    let (_, body) = q.action("queue.save").unwrap();
    assert_eq!(body["settings"]["allowSystemCompletionActions"], true);
    let s = &body["settings"]["schedules"][0];
    assert_eq!(s["shutdownMode"], "restart");
    assert_eq!(s["forceShutdown"], true);
}

#[test]
fn unix_force_is_only_available_for_systemctl_actions() {
    for mode in ["shutdown", "restart", "logoff"] {
        let schedule = json!({"shutdownMode":mode});
        assert_eq!(
            CompletionHost::Linux.supports_force(&schedule),
            mode != "logoff"
        );
        assert!(!CompletionHost::Mac.supports_force(&schedule));
    }
}

#[cfg(unix)]
#[test]
fn unix_scheduler_uses_local_permissions_on_open_and_reconnect() {
    let mut q = open("scheduler");
    let settings = q.saved.clone();
    let mut hello = json!({"hostKind":"linux","capabilities":q.caps});
    q.open("scheduler", &hello, &settings, &[]);
    q.action("queue.newSchedule");
    q.action("queue.check:openFileWhenDone");
    q.action("queue.check:exitWhenDone");
    q.action("queue.allow");
    assert_eq!(q.schedules()[0]["openFileWhenDone"], true);
    assert_eq!(q.schedules()[0]["exitWhenDone"], true);
    assert!(q.action("queue.save").is_none());
    assert!(q.notice.contains("Allow computer actions"));

    hello["capabilities"]
        .as_array_mut()
        .unwrap()
        .push(json!("programSettings"));
    q.suspend(true);
    q.resume(&hello, &settings, &[]);
    q.action("queue.allow");
    q.action("queue.check:shutdownWhenDone");
    q.action("queue.mode");
    q.action("queue.check:forceShutdown");
    assert_eq!(q.schedules()[0]["shutdownMode"], "restart");
    assert_eq!(
        q.schedules()[0]["forceShutdown"] == true,
        cfg!(target_os = "linux")
    );
    q.action("queue.mode");
    let before = q.draft.clone();
    q.action("queue.check:forceShutdown");
    assert_eq!(q.draft, before);
    let (_, body) = q.action("queue.save").unwrap();
    assert_eq!(body["settings"]["schedules"][0]["shutdownMode"], "logoff");
    assert_eq!(body["settings"]["allowSystemCompletionActions"], true);
}

#[test]
fn reconnect_cannot_replay_local_completion_edits_after_permission_loss() {
    let kind = if cfg!(unix) { "linux" } else { "windows" };
    for lost in ["managed", "completionActions", "programSettings"] {
        let mut q = open("scheduler");
        let settings = q.saved.clone();
        let mut hello = json!({"hostKind":kind,"capabilities":q.caps});
        hello["capabilities"]
            .as_array_mut()
            .unwrap()
            .push(json!("programSettings"));
        q.open("scheduler", &hello, &settings, &[]);
        q.action("queue.newSchedule");
        if lost == "programSettings" {
            q.action("queue.allow");
        } else {
            q.action("queue.check:openFileWhenDone");
        }
        let (_, request) = q.action("queue.save").unwrap();
        q.suspend(true);
        if lost == "managed" {
            hello["managed"] = json!(true);
        } else {
            hello["capabilities"]
                .as_array_mut()
                .unwrap()
                .retain(|cap| cap != lost);
        }
        q.resume(&hello, &settings, &[]);
        assert!(q.checked_settings(&request, &settings).is_err());
        assert!(q.action("queue.save").is_none());
        assert!(q.notice.contains("Completion permissions changed"));
    }
}

#[test]
fn managed_windows_cannot_enable_or_retarget_local_actions() {
    let mut q = open("scheduler");
    let mut settings = q.saved.clone();
    settings["schedules"] = json!([{"id":FIRST,"queueId":7,"name":"Daily","enabled":true,
        "openFileWhenDone":true,"startTime":"09:00","days":"Mon","kind":"daily"}]);
    let hello = json!({"managed":true,"hostKind":"windows","capabilities":[
        "settings","queueIdentity","settingsCompareAndSwap","completionActions","programSettings","sites"]});
    q.open("scheduler", &hello, &settings, &[]);
    for action in [
        "target",
        "day:Tue",
        "check:enabled",
        "check:openFileWhenDone",
        "allow",
    ] {
        q.action(&format!("queue.{action}"));
    }
    assert!(!q.dirty());
    q.action("queue.newSchedule");
    q.action("queue.check:openFileWhenDone");
    q.action("queue.check:shutdownWhenDone");
    q.action("queue.allow");
    q.action("queue.check:siteTransfers");
    q.action("queue.target");
    q.action("queue.retry");
    q.draft["queues"][1]["retryLimit"] = json!("0");
    let (_, request) = q.action("queue.save").unwrap();
    let result = &request["settings"];
    assert_eq!(result["schedules"][0], settings["schedules"][0]);
    let new = &result["schedules"][1];
    assert_eq!(new["siteTransfers"], true);
    assert_eq!(new["queueId"], 9);
    assert!(new["openFileWhenDone"].is_null() && new["shutdownWhenDone"].is_null());
    assert!(result["allowSystemCompletionActions"].is_null());
    assert_eq!(result["queues"][1]["retryLimit"], 0);
    q.reply("settings.result", &json!({"ok":true,"settings":result}));
    q.action("queue.retry");
    let (_, request) = q.action("queue.save").unwrap();
    assert!(request["settings"]["queues"][1]["retryLimit"].is_null());
}

#[test]
fn apply_keeps_selected_schedule_but_rejects_membership_drift_after_settings_save() {
    let mut q = open("scheduler");
    q.action("queue.newSchedule");
    q.action("queue.newSchedule");
    let selected = q.schedules()[1]["id"].clone();
    q.action("queue.tab:files");
    q.action("queue.down");
    q.action("queue.select:1");
    q.reply(
        "jobs.snapshot",
        &json!({"jobs":[
            {"id":FIRST,"queueId":7,"isQueued":true,"priority":0},
            {"id":SECOND,"queueId":7,"isQueued":true,"priority":0},
            {"id":A,"queueId":7,"isQueued":true,"priority":0,"createdAt":"2026-12-02"},
            {"id":B,"queueId":7,"isQueued":true,"priority":0,"createdAt":"2026-12-01"}
        ]}),
    );
    q.action("queue.select:0");
    q.action("queue.tab:schedule");
    q.action("queue.cycle");
    let (_, request) = q.action("queue.save").unwrap();
    q.reply(
        "settings.result",
        &json!({"ok":true,"settings":request["settings"]}),
    );
    assert_eq!(q.schedules()[q.schedule.unwrap()]["id"], selected);
    assert!(q.take_command().is_none());
    assert_eq!(
        q.notice,
        format!("1 saved before failure. {MEMBERSHIP_CHANGED}")
    );
    assert!(q.dirty());
    assert!(q.action("queue.save").is_none());
    assert_eq!(q.notice, MEMBERSHIP_CHANGED);
}

#[test]
fn further_reordering_cannot_absorb_a_join_or_departure() {
    for page in ["scheduler", "queues"] {
        for event in [
            json!({"job":{"id":A,"isQueued":true,"queueId":7,"priority":0}}),
            json!({"eventType":"removed","job":{"id":THIRD}}),
        ] {
            let mut q = open(page);
            q.action(if page == "scheduler" {
                "queue.tab:files"
            } else {
                "queue.files:0"
            });
            q.action("queue.down");
            q.reply("job.event", &event);
            q.action("queue.up");
            assert_eq!(q.orders[&7], [FIRST, SECOND, THIRD]);
            assert!(q.action("queue.save").is_none());
            assert_eq!(q.notice, MEMBERSHIP_CHANGED);
            assert!(q.pending.is_none());
        }
    }
}

#[test]
fn detach_staged_before_reorder_changes_membership_only_on_success() {
    let mut q = open("queues");
    q.action("queue.files:0");
    q.action(&format!("queue.file:{THIRD}"));
    q.action("queue.detach");
    q.action(&format!("queue.file:{SECOND}"));
    q.action("queue.down");
    assert_eq!(q.orders[&7], [FIRST, SECOND, THIRD]);
    assert_eq!(q.action("queue.save").unwrap().1["jobId"], THIRD);
    q.reply("job.actionResult", &json!({"ok":false,"error":"Busy"}));
    assert!(q.take_command().is_none());
    assert_eq!(q.orders[&7], [FIRST, SECOND, THIRD]);
    assert_eq!(q.action("queue.save").unwrap().1["jobId"], THIRD);
    q.reply(
        "job.actionResult",
        &json!({"ok":true,"job":{"id":THIRD,"isQueued":false}}),
    );
    assert_eq!(
        q.take_command().unwrap().1["jobOrder"],
        json!([FIRST, SECOND])
    );
}

#[test]
fn only_acknowledged_incoming_moves_extend_the_destination_order() {
    for drift in [false, true] {
        let mut q = open("scheduler");
        q.jobs[2]["queueId"] = json!(9);
        q.action("queue.tab:files");
        q.action("queue.down");
        q.action("queue.select:1");
        q.action("queue.move");
        let (_, request) = q.action("queue.save").unwrap();
        assert_eq!(request["jobId"], THIRD);
        let job = json!({"id":THIRD,"queueId":7,"isQueued":true});
        q.reply("job.event", &json!({"job":job}));
        assert_eq!(q.orders[&7], [FIRST, SECOND]);
        if drift {
            q.reply(
                "job.event",
                &json!({"job":{"id":A,"queueId":7,"isQueued":true}}),
            );
        }
        q.reply("job.actionResult", &json!({"ok":true,"job":job}));
        let next = q.take_command();
        if drift {
            assert!(next.is_none());
            assert_eq!(
                q.notice,
                format!("1 saved before failure. {MEMBERSHIP_CHANGED}")
            );
            assert!(q.moves.is_empty() && q.dirty());
        } else {
            assert_eq!(next.unwrap().1["jobOrder"], json!([FIRST, SECOND, THIRD]));
        }
    }
}

#[test]
fn dirty_queue_editors_keep_edits_until_discard_or_successful_save() {
    for action in ["queue.new", "queue.edit:1"] {
        let mut q = open("queues");
        q.action(action);
        q.action("queue.cancel");
        assert!(q.page == Page::List && !q.discard);
        q.action(action);
        q.action("queue.quota");
        q.action("queue.cancel");
        assert!(q.discard);
        q.action("queue.cancel");
        assert!(q.page == Page::Edit && q.editor["quotaEnabled"] == true);
        q.action("queue.cancel");
        q.action("queue.discard");
        assert!(q.page == Page::List && !q.dirty());
    }
    let mut q = open("queues");
    q.action("queue.edit:1");
    q.action("queue.quota");
    let (_, request) = q.action("queue.save").unwrap();
    let mut settings = q.saved.clone();
    settings["queues"][1]["quotaEnabled"] = request["quotaEnabled"].clone();
    q.reply("settings.result", &json!({"ok":true,"settings":settings}));
    assert!(q.page == Page::List && !q.dirty() && !q.continuing);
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

#[test]
fn acknowledged_move_loads_replaced_source_on_return_to_list() {
    let mut q = open("queues");
    q.action("queue.files:0");
    q.action("queue.move");
    let (_, request) = q.action("queue.save").unwrap();
    let mut live = q.saved.clone();
    live["revision"] = json!(101);
    live["queues"][0]["generation"] = json!(THIRD);
    q.live_settings(&live);
    q.reply(
        "job.actionResult",
        &json!({"ok":true,"job":{"id":request["jobId"],"isQueued":true,"queueId":9}}),
    );
    assert!(q.page == Page::List);
    assert_eq!(q.q()["generation"], THIRD);
    assert_eq!(q.saved["revision"], 101);
}

#[test]
fn discard_move_keeps_concurrent_host_policy() {
    let mut files = open("queues");
    files.action("queue.files:0");
    files.action("queue.move");
    let mut live = files.saved.clone();
    live["revision"] = json!(100);
    live["queues"][0]["retryLimit"] = json!(7);
    files.live_settings(&live);
    assert!(files.deferred_settings.is_some());
    files.action("queue.cancel");
    files.action("queue.discard");
    assert!(files.page == Page::List);
    assert_eq!(files.saved["revision"], 100);
    assert_eq!(files.q()["retryLimit"], 7);
    assert!(files.deferred_settings.is_none());
}

#[test]
fn g24_regressions_cycle_mode_days_quota_and_discard_cleanup() {
    // 1. Read-only Scheduler can still cycle multiple schedules on a queue.
    let mut q = open("scheduler");
    let mut settings = q.saved.clone();
    settings["schedules"] = json!([
        {"id":FIRST,"queueId":7,"name":"One-time","kind":"oneTime","startDate":"2026-12-20","days":"","startTime":"09:00","enabled":true,"timedStartEnabled":true},
        {"id":SECOND,"queueId":7,"name":"Second","kind":"daily","days":"Mon","startTime":"22:00","enabled":true,"timedStartEnabled":true,"shutdownWhenDone":true}
    ]);
    let readonly = json!({"hostKind":"windows","capabilities":["jobs","settings","queueIdentity"]});
    q.open("scheduler", &readonly, &settings, &[]);
    assert_eq!(q.schedules()[q.schedule.unwrap()]["id"], FIRST);
    q.action("queue.cycle");
    assert_eq!(q.schedules()[q.schedule.unwrap()]["id"], SECOND);
    assert!(q.action("queue.newSchedule").is_none());

    // 2. Converting one-time with empty days -> recurring fills all days;
    //    omitted shutdownMode advances to "restart" on first click;
    //    toggling retry ON then OFF when omitted leaves draft clean and mergeable.
    let mut full = open("scheduler");
    let mut hello = json!({"hostKind":"windows","capabilities":full.caps});
    hello["capabilities"]
        .as_array_mut()
        .unwrap()
        .push(json!("programSettings"));
    settings["queues"][0]["name"] = json!(" Main ");
    settings["queues"][0]["quotaBytes"] = json!(0);
    full.open("scheduler", &hello, &settings, &[]);
    full.action("queue.retry");
    assert!(full.dirty());
    full.action("queue.retry");
    assert!(
        !full.dirty(),
        "reverting omitted retryLimit must clear dirty"
    );

    // Numeric quota=0 must be rejected when quotaEnabled is turned on.
    full.action("queue.tab:limits");
    full.action("queue.quota");
    assert!(full.action("queue.save").is_none());
    full.draft["queues"][0]["quotaBytes"] = json!("10");
    full.action("queue.tab:schedule");
    // Convert first schedule from one-time (with empty days) to recurring.
    full.draft["schedules"][0]["startDate"] = json!("");
    // Cycle to second schedule whose shutdownMode was omitted and click mode once -> "restart".
    full.action("queue.cycle");
    full.action("queue.mode");
    assert_eq!(full.schedules()[1]["shutdownMode"], "restart");
    let (_, req) = full.action("queue.save").unwrap();
    assert_eq!(req["settings"]["schedules"][0]["kind"], "daily");
    assert_eq!(
        req["settings"]["schedules"][0]["days"],
        "Mon,Tue,Wed,Thu,Fri,Sat,Sun"
    );
    // Merge succeeds even though saved queue name had surrounding spaces
    // and live Host updated retryLimit concurrently.
    let mut live = full.saved.clone();
    live["revision"] = json!(20);
    live["queues"][0]["retryLimit"] = json!(5);
    let merged = full.checked_settings(&req, &live).unwrap();
    assert_eq!(merged["settings"]["queues"][0]["retryLimit"], 5);
    assert_eq!(
        merged["settings"]["queues"][0]["quotaBytes"],
        10 * 1_048_576
    );
    assert_eq!(
        merged["settings"]["schedules"][1]["shutdownMode"],
        "restart"
    );

    // 3. Discarding Page::Files after a rejected move resets choose_destination.
    let mut files = open("queues");
    files.action("queue.files:0");
    files.action("queue.move");
    files.action("queue.save").unwrap();
    files.reply("job.actionResult", &json!({"ok":false,"error":"Replaced"}));
    assert!(files.choose_destination && files.destination.is_none());
    files.action("queue.cancel");
    assert!(files.page == Page::List);
    files.action("queue.files:0");
    assert!(!files.choose_destination && files.destination.is_some());
}

#[cfg(windows)]
#[test]
fn offline_and_readonly_disable_dead_write_targets_and_arrows_guard_confirmations() {
    use mdshared_text::Bitmap;
    use mdshared_ui::gfx::Gfx;
    use mdshared_ui::host::KeyPress;

    let key = |name: KeyName, shift: bool| {
        let mut k = KeyPress {
            name: Some(name),
            mods: Default::default(),
            text: None,
            repeat: false,
        };
        k.mods.shift = shift;
        Event::Key(k)
    };
    let mut gfx = Gfx::new();
    let mut bitmap = Bitmap::new(1080, 820);
    let mut draw = |q: &mut Queues| {
        let mut hits = std::collections::HashSet::new();
        q.draw(
            &mut Painter::new(&mut bitmap, &mut gfx, 1.),
            Rect::new(0., 0., 1080., 820.),
            true,
            &mut |_, id| {
                hits.insert(id.to_string());
            },
        );
        hits
    };

    // Offline disables Apply while preserving dirty draft; Delete disables confirm & destination.
    let mut q = open("scheduler");
    q.action("queue.newSchedule");
    assert!(draw(&mut q).contains("queue.save"));
    q.suspend(false);
    assert!(!draw(&mut q).contains("queue.save"));
    assert!(q.dirty());

    let mut del = open("queues");
    let mut three = del.saved.clone();
    three["queues"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":11,"generation":THIRD,"order":3,"name":"Extra"}));
    del.live_settings(&three);
    del.action("queue.delete:1");
    assert!(draw(&mut del).contains("queue.confirm"));
    assert!(draw(&mut del).contains("queue.destination"));
    // Bounded arrow keys on Delete confirmation (3 queues): Cancel -> Left -> Primary, Right -> Cancel, Up -> Destination, Down -> Cancel.
    assert_eq!(del.confirmation_action(&key(KeyName::Right, false)), None);
    assert_eq!(
        del.confirmation_action(&key(KeyName::Enter, false)),
        Some("queue.cancel")
    );
    assert_eq!(del.confirmation_action(&key(KeyName::Left, true)), None);
    assert_eq!(
        del.confirmation_action(&key(KeyName::Enter, false)),
        Some("queue.cancel")
    );
    del.confirmation_action(&key(KeyName::Left, false));
    del.confirmation_action(&key(KeyName::Left, false)); // bounded, no wrap
    assert_eq!(
        del.confirmation_action(&key(KeyName::Space, false)),
        Some("queue.confirm")
    );
    del.confirmation_action(&key(KeyName::Up, false));
    assert_eq!(
        del.confirmation_action(&key(KeyName::Space, false)),
        Some("queue.destination")
    );
    del.confirmation_action(&key(KeyName::Down, false));
    assert_eq!(
        del.confirmation_action(&key(KeyName::Enter, false)),
        Some("queue.cancel")
    );
    del.suspend(false);
    let hits = draw(&mut del);
    assert!(!hits.contains("queue.confirm"));
    assert!(!hits.contains("queue.destination"));
}
