use super::*;
use std::collections::VecDeque;

// The Windows Host already handles non-CLI completions. Gather the remaining
// transitions once, starting the timer at the first finish in a burst.
#[derive(Default)]
pub(super) struct Burst {
    ids: Vec<String>,
    armed: bool,
    ready: VecDeque<String>,
}

impl Burst {
    pub(super) fn observe(
        &mut self,
        event: &str,
        job: &Value,
        old: Option<&Value>,
        settings: &Value,
    ) {
        if !matches!(event, "completed" | "failed")
            || job["source"] != "cli"
            || job["quietWindows"] == true
            || old.is_some_and(|j| j["state"] == job["state"])
            || !job["showCompletionDialog"]
                .as_bool()
                .unwrap_or(settings["showCompletionDialog"] == true)
        {
            return;
        }
        if let Some(id) = job["id"].as_str() {
            self.ids.push(id.to_owned());
        }
    }
    pub(super) fn schedule(&mut self, cx: &mut Cx<'_, Update>) {
        if !self.armed && !self.ids.is_empty() {
            self.armed = true;
            cx.timer_at(
                "finish-burst",
                std::time::Instant::now() + std::time::Duration::from_millis(1200),
            );
        }
    }
    pub(super) fn settle(&mut self, jobs: &[Value], groups: &[Value]) {
        self.armed = false;
        let by_id: HashMap<_, _> = jobs
            .iter()
            .filter_map(|j| Some((j["id"].as_str()?, j["state"].as_str()?)))
            .collect();
        for id in self.ids.drain(..) {
            let mut key = format!("row:{id}");
            if let Some(group) = groups.iter().find(|g| {
                g["jobIds"]
                    .as_array()
                    .is_some_and(|ids| ids.len() > 1 && ids.contains(&Value::String(id.clone())))
            }) {
                let Some(gid) = group["id"].as_str() else {
                    continue;
                };
                let mut saved = false;
                let settled = group["jobIds"].as_array().unwrap().iter().all(|v| {
                    let state = v.as_str().and_then(|id| by_id.get(id).copied());
                    saved |= state == Some("completed");
                    matches!(state, Some("completed" | "failed" | "cancelled"))
                });
                if !settled || !saved {
                    continue;
                }
                key = format!("package:{gid}");
            } else if by_id.get(id.as_str()) != Some(&"completed") {
                continue;
            }
            if !self.ready.contains(&key) {
                self.ready.push_back(key);
            }
        }
    }
}
impl Desktop {
    pub(super) fn show_next_finish(&mut self) {
        if !self.online
            || self.managed.ui.visible()
            || self.pressed.is_some()
            || self.searching
            || self.file_search
            || self.overlay.visible()
            || self.add.is_some()
            || self.info.visible()
            || self.notice_modal()
            || self.archive.visible()
            || self.archive.inline()
            || self.updates.visible()
        {
            return;
        }
        while let Some(key) = self.finishes.ready.front() {
            if let Some(id) = key.strip_prefix("row:") {
                if let Some(job) = self
                    .jobs
                    .iter()
                    .find(|j| j["id"] == id && j["state"] == "completed")
                {
                    if !self.screens.open_finish(job, &self.settings) {
                        return;
                    }
                    self.finishes.ready.pop_front();
                    return;
                }
            } else if let Some(id) = key.strip_prefix("package:")
                && let Some(group) = self.list.groups.iter().find(|g| g["id"] == id)
            {
                if !self.screens.open_package(group, &self.jobs, &self.settings) {
                    return;
                }
                self.finishes.ready.pop_front();
                return;
            }
            self.finishes.ready.pop_front();
        }
    }
}
#[test]
fn local_completion_deduplicates_bursts_and_skips_quiet_and_batch_jobs() {
    let jobs = json!([{"id":"a","state":"completed","source":"cli"},{"id":"b","state":"failed","source":"cli"},
        {"id":"q","state":"completed","source":"cli","quietWindows":true},{"id":"z","state":"completed","source":"cliBatch"},
        {"id":"o","state":"completed","source":"cli","showCompletionDialog":false}]);
    let mut b = Burst::default();
    for j in jobs.as_array().unwrap() {
        b.observe(
            j["state"].as_str().unwrap(),
            j,
            None,
            &json!({"showCompletionDialog":true}),
        );
    }
    b.settle(
        jobs.as_array().unwrap(),
        &[json!({"id":"p","jobIds":["a","b"]})],
    );
    assert_eq!(b.ready, ["package:p"]);
    b.observe(
        "completed",
        &jobs[0],
        Some(&jobs[0]),
        &json!({"showCompletionDialog":true}),
    );
    assert!(b.ids.is_empty());
}
