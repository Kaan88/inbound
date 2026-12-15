use super::*;
use crate::job_tools::queue;

#[derive(Default)]
pub(super) struct Actions {
    pub priority: bool,
    pub assign: bool,
    pub detach: bool,
}

impl Desktop {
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
