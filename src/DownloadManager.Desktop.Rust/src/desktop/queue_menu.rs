use super::*;
use crate::job_tools::queue;

pub(super) struct Toolbar {
    pub label: String,
    pub start: String,
    pub stop: String,
    pub can_start: bool,
    pub can_stop: bool,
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
        let label = format!("#{} · {name}", q["id"]);
        let key = format!("{}:{label}", q["generation"].as_str()?);
        let ready = self.can_control_queue();
        Some(Toolbar {
            start: format!("queueStart:{key}"),
            stop: format!("queueStop:{key}"),
            label,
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
fn toolbar_dispatch_is_bound_to_the_displayed_queue_and_live_state() {
    let mut ui = Desktop::default();
    ui.online = true;
    ui.hello = json!({"capabilities":["settings","settingsCompareAndSwap","queueIdentity"]});
    ui.settings = json!({"defaultQueueId":0,"queues":[
        {"name":"Same","generation":"e503282d-962b-4d24-901a-0ee1fdf6e4f0","id":7,"isRunning":true},
        {"name":"Same","generation":"e503282d-962b-4d24-901a-0ee1fdf6e4f1","id":0,"isRunning":false}
    ]});
    let default = ui.toolbar_queue().unwrap();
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
    let mut ui = Desktop::default();
    ui.hello = json!({"capabilities":["jobs","queueConditionalMove","queueIdentity"]});
    ui.settings = json!({"queues":[{"id":1,"generation":"e503282d-962b-4d24-901a-0ee1fdf6e4f0"}]});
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
