use super::*;
use crate::job_tools::queue;

// Describe only observable blockers. Queue order alone cannot predict the
// next admission (global slots, worker state and other queues also matter).
pub(super) fn waiting_queue<'a>(settings: &'a Value, job: &Value) -> Option<&'a Value> {
    if job["state"] != "queued" || job["isQueued"] != true {
        return None;
    }
    let q = queue(settings["queues"].as_array()?, &job["queueId"])?;
    q["name"].as_str()?;
    Some(q)
}

pub(super) fn waiting_note(settings: &Value, job: &Value) -> Option<String> {
    let q = waiting_queue(settings, job)?;
    let name = q["name"].as_str()?.trim();
    let reason = if q["quotaEnabled"] == true
        && q["quotaBytes"]
            .as_u64()
            .is_some_and(|n| n > 0 && q["quotaBytesUsed"].as_u64().is_some_and(|used| used >= n))
    {
        "Transfer quota reached. Check the quota or wait for it to reset."
    } else if q["isRunning"] == false {
        "Queue stopped. Start it to allow downloads."
    } else if let Some(reason) = q["conditionWaitReason"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
    {
        reason
    } else if job["torrent"].is_object() && settings["torrentsEnabled"] == false {
        "Torrents are turned off in Options."
    } else if job["startMode"]
        .as_str()
        .is_some_and(|s| s.eq_ignore_ascii_case("later"))
    {
        "Set to download later. Start the queue to release waiting items."
    } else {
        "Waiting to start. Check the queue order and download limits."
    };
    Some(format!("{name} · {reason}"))
}

#[test]
#[cfg(windows)]
fn queued_inspector_opens_the_members_queue_instead_of_the_default() {
    let mut ui = Desktop::default();
    ui.apply(Update::Ready {
        hello: json!({"capabilities":["settings","settingsCompareAndSwap","queueIdentity","jobs"]}),
        snapshot: json!({"jobs":[{"id":"waiting","fileName":"file.zip","state":"queued","queueId":7,"isQueued":true,"startMode":"later"}],
            "settings":{"revision":1,"defaultQueueId":0,"queues":[
                {"id":0,"name":"Main","generation":"e503282d-962b-4d24-901a-0ee1fdf6e4f0"},
                {"id":7,"name":"Films","isRunning":false,"generation":"e503282d-962b-4d24-901a-0ee1fdf6e4f1"}]}}),
    });
    ui.command("row:waiting");
    let mut bitmap = mdshared_text::Bitmap::new(1440, 900);
    let mut gfx = mdshared_ui::gfx::Gfx::new();
    ui.draw(
        &mut Painter::new(&mut bitmap, &mut gfx, 1.),
        Rect::new(0., 0., 1440., 900.),
    );
    assert!(ui.hits.iter().any(|(_, id)| id == "inspector.queue"));
    ui.command("inspector.queue");
    let (kind, request) = ui.screens.queues.action("queue.start").unwrap();
    assert_eq!(kind, "queue.action");
    assert_eq!(request["queueId"], 7);
}

#[test]
fn waiting_reasons_follow_the_current_queue_and_never_guess_a_slot() {
    let mut settings = json!({"queues":[{"id":2,"generation":"a90803c7-d670-4cf6-a281-9966047294d0","name":"Films","isRunning":false,"quotaEnabled":true,"quotaBytes":42,"quotaBytesUsed":42}]});
    let mut j = json!({"state":"queued","queueId":2,"isQueued":true,"startMode":"later"});
    assert!(
        waiting_note(&settings, &j)
            .unwrap()
            .contains("quota reached")
    );
    settings["queues"][0]["quotaBytesUsed"] = json!(12);
    assert!(
        waiting_note(&settings, &j)
            .unwrap()
            .contains("Queue stopped")
    );
    settings["queues"][0]["isRunning"] = json!(true);
    settings["queues"][0]["conditionWaitReason"] = json!("Waiting for Wi-Fi");
    assert_eq!(
        waiting_note(&settings, &j).unwrap(),
        "Films · Waiting for Wi-Fi"
    );
    settings["queues"][0]["conditionWaitReason"] = Value::Null;
    assert!(
        waiting_note(&settings, &j)
            .unwrap()
            .contains("download later")
    );
    j["isQueued"] = json!(false);
    assert_eq!(waiting_note(&settings, &j), None);
}

pub(super) struct Toolbar {
    pub label: String,
    pub start: String,
    pub stop: String,
    pub can_start: bool,
    pub can_stop: bool,
    pub running: bool,
}

impl Toolbar {
    pub fn enabled(&self, id: &str) -> bool {
        (id == self.start && self.can_start) || (id == self.stop && self.can_stop)
    }
}

#[derive(Default)]
pub(super) struct Actions {
    pub priority: bool,
    pub assign: bool,
    pub detach: bool,
}

impl Desktop {
    pub(super) fn rail_queues(&self) -> Vec<(i64, String, String)> {
        let Some(rows) = self.settings["queues"].as_array() else {
            return vec![];
        };
        let mut names = std::collections::HashMap::new();
        let mut ids = std::collections::HashMap::new();
        for q in rows {
            *names
                .entry(q["name"].as_str().unwrap_or("").trim().to_lowercase())
                .or_insert(0usize) += 1;
            if let Some(id) = q["id"].as_i64() {
                *ids.entry(id).or_insert(0usize) += 1;
            }
        }
        rows.iter()
            .filter_map(|q| {
                let id = crate::queues::identity(q)?;
                let name = q["name"].as_str()?.trim();
                if name.is_empty() || ids[&id] != 1 {
                    return None;
                }
                let label = if names[&name.to_lowercase()] > 1 {
                    format!("#{id} · {name}")
                } else {
                    name.to_owned()
                };
                Some((
                    id,
                    format!("queue:{id}:{}", q["generation"].as_str()?),
                    label,
                ))
            })
            .collect()
    }

    fn target_queue(&self) -> Option<&Value> {
        let id = self
            .list
            .toolbar_queue(&self.jobs, &self.settings["defaultQueueId"])?;
        queue(self.settings["queues"].as_array()?, id)
    }

    pub(super) fn toolbar_queue(&self) -> Option<Toolbar> {
        if !self.online
            || !self.supports("queueIdentity")
            || !self.supports("settings")
            || !self.supports("settingsCompareAndSwap")
        {
            return None;
        }
        let q = self.target_queue()?;
        let name = q["name"].as_str()?.trim();
        if name.is_empty() {
            return None;
        }
        let label = if self.settings["queues"]
            .as_array()?
            .iter()
            .filter(|v| {
                v["name"]
                    .as_str()
                    .is_some_and(|s| s.trim().eq_ignore_ascii_case(name))
            })
            .count()
            > 1
        {
            format!("#{} · {name}", q["id"])
        } else {
            name.to_string()
        };
        let key = format!("{}-{}:{label}", q["id"], q["generation"].as_str()?);
        let ready = self.can_control_queue();
        Some(Toolbar {
            start: format!("queueStart:{key}"),
            stop: format!("queueStop:{key}"),
            label,
            running: q["isRunning"].as_bool()?,
            can_start: ready && crate::queues::eligible(q, &self.jobs, "start"),
            can_stop: ready && crate::queues::eligible(q, &self.jobs, "stop"),
        })
    }

    pub(super) fn toolbar_request(&self, id: &str) -> Option<Value> {
        let bar = self.toolbar_queue().filter(|bar| bar.enabled(id))?;
        let q = self.target_queue()?;
        let verb = if id == bar.start { "start" } else { "stop" };
        Some(json!({"queueId":q["id"],"expectedQueueGeneration":q["generation"],"action":verb}))
    }
    pub(super) fn selection_actions<'a>(&self, jobs: impl Iterator<Item = &'a Value>) -> Actions {
        if !self.supports("jobs") {
            return Actions::default();
        }
        let queues = self.settings["queues"]
            .as_array()
            .map_or(&[][..], Vec::as_slice);
        let guarded = self.supports("queueConditionalMove") && self.supports("queueIdentity");
        let unqueued = self.supports("queueUnqueuedPrecondition");
        let mut all_sources = true;
        let mut first_queue = None;
        let mut multiple_queues = false;
        let mut has_unqueued = false;
        let mut count = 0;
        let mut priority = false;
        for j in jobs {
            count += 1;
            priority |= j["state"] != "completed";
            if j["isQueued"] == true {
                multiple_queues |= *first_queue.get_or_insert(&j["queueId"]) != &j["queueId"];
                all_sources &= queue(queues, &j["queueId"]).is_some();
            } else {
                has_unqueued = true;
                all_sources &= j["isQueued"] == false;
            }
        }
        if count == 0 || count != self.list.selected.len() {
            return Actions::default();
        }
        let verified = guarded && all_sources;
        Actions {
            priority,
            assign: verified
                && (unqueued || !has_unqueued)
                && queues.iter().any(|q| {
                    (has_unqueued || multiple_queues || first_queue != Some(&q["id"]))
                        && queue(queues, &q["id"]).is_some()
                }),
            detach: verified && first_queue.is_some(),
        }
    }
}

#[test]
fn rail_filters_only_members_and_expires_with_the_queue_generation() {
    let mut ui = Desktop {
        settings: json!({"queues":[{"id":7,"name":"Archive","generation":"e503282d-962b-4d24-901a-0ee1fdf6e4f0"}]}),
        jobs: vec![
            json!({"id":"a","queueId":7,"isQueued":false}),
            json!({"id":"b","isQueued":true,"queueId":7}),
            json!({"id":"c","isQueued":true,"queueId":3}),
        ],
        ..Default::default()
    };
    ui.refresh();
    ui.filter(&ui.rail_queues[0].1.clone());
    assert_eq!(ui.visible(), &ui.jobs[1..2]);
    ui.settings["queues"][0]["generation"] = json!("e503282d-962b-4d24-901a-0ee1fdf6e4f1");
    ui.refresh();
    assert_eq!(ui.active, "all");
    assert_eq!(ui.visible(), &ui.jobs);
}

#[test]
fn toolbar_dispatch_is_bound_to_the_displayed_queue_and_live_state() {
    let mut ui = Desktop {
        online: true,
        hello: json!({"capabilities":["settings","settingsCompareAndSwap","queueIdentity"]}),
        settings: json!({"defaultQueueId":0,"queues":[
            {"name":"Same","generation":"e503282d-962b-4d24-901a-0ee1fdf6e4f0","id":7,"isRunning":true},
            {"name":"Same","generation":"e503282d-962b-4d24-901a-0ee1fdf6e4f1","id":0,"isRunning":false}
        ]}),
        ..Default::default()
    };
    let default = ui.toolbar_queue().unwrap();
    let entries = ui.rail_queues();
    assert_ne!(entries[0].2, entries[1].2);
    assert_eq!(ui.toolbar_request(&default.start).unwrap()["queueId"], 0);
    assert!(ui.toolbar_request(&default.stop).is_none());
    ui.jobs = vec![
        json!({"id":"a","isQueued":false,"queueId":7}),
        json!({"id":"b","isQueued":true,"queueId":7,"state":"queued","startMode":"later"}),
    ];
    ui.list.selected.insert("a".into());
    assert_eq!(ui.target_queue().unwrap()["id"], 0);
    ui.jobs[0]["isQueued"] = json!(true);
    let target = ui.toolbar_queue().unwrap();
    assert!(ui.toolbar_request(&default.start).is_none());
    assert_eq!(ui.toolbar_request(&target.stop).unwrap()["queueId"], 7);
    assert!(target.can_start);
    ui.jobs[1]["startMode"] = json!("now");
    assert!(ui.toolbar_request(&target.start).is_none());
    ui.settings["queues"][0]["generation"] = json!("e503282d-962b-4d24-901a-0ee1fdf6e4f2");
    assert!(ui.toolbar_request(&target.stop).is_none());
    ui.list.groups = vec![json!({"id":"p","jobIds":["a","b"]})];
    ui.list.package = Some("p".into());
    ui.jobs[0]["isQueued"] = json!(false);
    assert_eq!(ui.target_queue().unwrap()["id"], 0);
    ui.jobs[0]["isQueued"] = json!(true);
    assert_eq!(ui.target_queue().unwrap()["id"], 7);
    ui.jobs[1]["queueId"] = json!(0);
    assert_eq!(ui.target_queue().unwrap()["id"], 0);
    ui.online = false;
    assert!(ui.toolbar_request(&default.start).is_none());
}

#[test]
fn queue_commands_require_verifiable_membership_and_priority_skips_finished() {
    let mut ui = Desktop {
        hello: json!({"capabilities":["jobs","queueConditionalMove","queueIdentity"]}),
        settings: json!({"queues":[{"id":1,"generation":"e503282d-962b-4d24-901a-0ee1fdf6e4f0"}]}),
        ..Default::default()
    };
    let mut jobs = [
        json!({"id":"a","state":"completed","isQueued":false}),
        json!({"id":"b","state":"paused","isQueued":true,"queueId":1}),
    ];
    ui.list.selected.insert("a".into());
    let a = ui.selection_actions(jobs[..1].iter());
    assert!(!a.priority && !a.detach && !a.assign);
    ui.list.selected.insert("b".into());
    let a = ui.selection_actions(jobs.iter());
    assert!(a.priority && a.detach && !a.assign);
    ui.hello["capabilities"]
        .as_array_mut()
        .unwrap()
        .push(json!("queueUnqueuedPrecondition"));
    assert!(ui.selection_actions(jobs.iter()).assign);
    ui.list.selected.remove("a");
    let a = ui.selection_actions(jobs[1..].iter());
    assert!(a.detach && !a.assign);
    ui.list.selected.insert("a".into());
    jobs[1]["queueId"] = json!(2);
    let a = ui.selection_actions(jobs.iter());
    assert!(!a.assign && !a.detach);
}
