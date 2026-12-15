use super::*;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

const PACKAGE_QUIET: Duration = Duration::from_secs(10);
pub(super) const ACTIVATION_TTL: Duration = Duration::from_secs(60);

struct PendingPackage {
    members: Vec<Value>,
    due: Instant,
    cli: bool,
    expires: Instant,
}

// The Windows Host already handles non-CLI completions. Gather the remaining
// transitions once, starting the timer at the first finish in a burst.
#[derive(Default)]
pub(super) struct Burst {
    ids: Vec<String>,
    armed: Option<Instant>,
    cli_due: Option<Instant>,
    ready: VecDeque<String>,
    jobs: HashMap<String, Instant>,
    packages: HashMap<String, PendingPackage>,
    // A delayed start launch can see the same snapshot as the finish launch.
    shown: VecDeque<(String, String)>,
}

// Match DownloadWindows.OpensWindows. Single CLI completions have their own
// event path above; an activation must never produce a second dialog for them.
fn host_window(job: &Value) -> bool {
    job["quietWindows"] != true
        && job["addedFromAnotherDevice"] != true
        && !matches!(
            job["source"].as_str(),
            Some("cli" | "cliBatch" | "cliImport" | "remote")
        )
}

fn wants_finish(job: &Value, settings: &Value) -> bool {
    job["showCompletionDialog"]
        .as_bool()
        .unwrap_or(settings["showCompletionDialog"] == true)
}

fn finish_stamp(package: Option<&str>, job: &Value) -> (String, String) {
    let key = match package {
        Some(id) => format!("package:{id}"),
        None => format!("row:{}", job["id"].as_str().unwrap_or_default()),
    };
    (
        key,
        job["completedAt"].as_str().unwrap_or_default().to_owned(),
    )
}

impl Burst {
    pub(super) fn disconnected(&mut self) {
        // Event-only CLI bursts belong to the old connection. Keep the
        // expiring launch requests and deduplication history for this host.
        self.ids.clear();
        self.ready.clear();
        self.cli_due = None;
        self.armed = None;
        self.packages.retain(|_, pending| !pending.cli);
    }

    pub(super) fn defer(&mut self, id: String, package: bool, expires: Instant) {
        if package {
            self.packages.entry(id).or_insert_with(|| PendingPackage {
                members: Vec::new(),
                due: Instant::now(),
                expires,
                cli: false,
            });
        } else {
            self.jobs.entry(id).or_insert(expires);
        }
    }

    pub(super) fn expire(&mut self, now: Instant) {
        self.jobs.retain(|_, expires| *expires > now);
        self.packages.retain(|_, pending| pending.expires > now);
    }

    pub(super) fn waiting(&self) -> bool {
        !self.jobs.is_empty() || !self.packages.is_empty()
    }

    pub(super) fn observe(
        &mut self,
        event: &str,
        job: &Value,
        old: Option<&Value>,
        settings: &Value,
    ) {
        if event != "completed"
            || job["source"] != "cli"
            || job["quietWindows"] == true
            || old.is_some_and(|j| j["state"] == job["state"])
            || !wants_finish(job, settings)
        {
            return;
        }
        if let Some(id) = job["id"].as_str() {
            self.ids.push(id.to_owned());
        }
    }
    pub(super) fn schedule(&mut self, cx: &mut Cx<'_, Update>) {
        let now = Instant::now();
        if !self.ids.is_empty() && self.cli_due.is_none() {
            self.cli_due = Some(now + Duration::from_millis(1200));
        }
        let next = self
            .packages
            .values()
            .map(|p| p.due)
            .chain(self.packages.values().map(|p| p.expires))
            .chain(self.jobs.values().copied())
            .filter(|due| *due > now)
            .chain(self.cli_due)
            .min();
        if let Some(due) = next
            && self.armed.is_none_or(|armed| due < armed)
        {
            self.armed = Some(due);
            cx.timer_at("finish-burst", due);
        }
    }
    pub(super) fn settle(&mut self, jobs: &[Value], groups: &[Value]) {
        self.armed = None;
        if self.cli_due.is_some_and(|due| due > Instant::now()) {
            return;
        }
        self.cli_due = None;
        if self.ids.is_empty() {
            return;
        }
        let by_id: HashMap<_, _> = jobs
            .iter()
            .filter_map(|j| Some((j["id"].as_str()?, j["state"].as_str()?)))
            .collect();
        for id in self.ids.drain(..) {
            let mut key = format!("row:{id}");
            if let Some(group) = groups.iter().find(|g| {
                g["jobIds"]
                    .as_array()
                    .is_some_and(|ids| ids.iter().any(|v| v == id.as_str()))
            }) {
                let Some(gid) = group["id"].as_str() else {
                    continue;
                };
                let settled =
                    group["jobIds"].as_array().unwrap().iter().all(|v| {
                        v.as_str().and_then(|id| by_id.get(id).copied()) == Some("completed")
                    });
                if !settled {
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
    pub(super) fn retry_finishes(&mut self) {
        self.finishes.expire(Instant::now());
        if self.finish_blocked() {
            return;
        }
        // Only explicit automatic launches wait for a later snapshot/event.
        // Manual and extension selections never subscribe to completions.
        if !self.finishes.jobs.is_empty() {
            let mut ready = Vec::new();
            self.finishes.jobs.retain(|id, expires| {
                let Some(job) = self.jobs.iter().find(|j| j["id"] == id.as_str()) else {
                    return true;
                };
                if job["state"] == "completed" {
                    ready.push((id.clone(), *expires));
                }
                !matches!(job["state"].as_str(), Some("failed" | "cancelled"))
            });
            for (id, expires) in ready {
                if self.try_finish(&id, false, false, expires) && self.screens.covers_inspector() {
                    return;
                }
            }
        }
        for id in self.finishes.packages.keys().cloned().collect::<Vec<_>>() {
            let pending = &self.finishes.packages[&id];
            let group = self.list.groups.iter().find(|g| g["id"] == id);
            if group.is_none_or(|g| {
                g["jobIds"].as_array() == Some(&pending.members)
                    && g["completedAt"].is_null()
                    && Instant::now() < pending.due
            }) {
                continue;
            }
            if self.try_finish(&id, true, pending.cli, pending.expires)
                && self.screens.covers_inspector()
            {
                return;
            }
        }
    }

    #[cfg(test)]
    fn activate_finish(&mut self, id: &str, package: bool) -> bool {
        self.try_finish(id, package, false, Instant::now() + ACTIVATION_TTL)
    }

    // The Host uses identical arguments at start and finish. Return false
    // only when the caller should reveal the existing row instead.
    pub(super) fn try_finish(
        &mut self,
        id: &str,
        package: bool,
        cli: bool,
        expires: Instant,
    ) -> bool {
        if self.finish_blocked() || expires <= Instant::now() {
            return true;
        }
        let offers_torrents = !self.managed.remote()
            && ((self.supports("torrents") && self.settings["torrentsEnabled"] == true)
                || self.provider_configured == Some(true));
        let offered = |job: &Value| offers_torrents && job["torrentFileReady"] == true;
        let (group, last) = if package {
            let previous = self.finishes.packages.remove(id);
            let Some(group) = self.list.groups.iter().find(|g| g["id"] == id) else {
                self.finishes.defer(id.to_owned(), true, expires);
                return true;
            };
            let Some(ids) = group["jobIds"].as_array() else {
                return false;
            };
            // PackageCompletion.cs latches the latest completion only after
            // the quiet period. DownloadGroupDto currently omits that latch;
            // use a monotonic quiet period from the last observed membership.
            let due = previous
                .filter(|p| p.members == *ids)
                .map_or_else(|| Instant::now() + PACKAGE_QUIET, |p| p.due);
            let by_id: HashMap<_, _> = self
                .jobs
                .iter()
                .filter_map(|j| Some((j["id"].as_str()?, j)))
                .collect();
            let mut last = None;
            let mut latest = f64::NEG_INFINITY;
            let mut all_offered = true;
            let mut active = false;
            let mut missing = ids.is_empty();
            for member in ids {
                let Some(&job) = member.as_str().and_then(|key| by_id.get(key)) else {
                    missing = true;
                    continue;
                };
                if !(host_window(job)
                    || (cli
                        && job["source"] == "cli"
                        && job["quietWindows"] != true
                        && job["addedFromAnotherDevice"] != true))
                {
                    return false;
                }
                all_offered &= offered(job);
                match job["state"].as_str() {
                    Some("completed") => {
                        let time = job["completedAt"]
                            .as_str()
                            .and_then(crate::list::timestamp)
                            .unwrap_or(f64::NEG_INFINITY);
                        if last.is_none() || time > latest {
                            latest = time;
                            last = Some(job);
                        }
                    }
                    Some("failed" | "cancelled") | None => return false,
                    _ => active = true,
                }
            }
            let settled = if group["completedAt"].is_null() {
                Instant::now() >= due
            } else {
                group["completedAt"]
                    .as_str()
                    .and_then(crate::list::timestamp)
                    .is_some_and(|marker| marker >= latest)
            };
            if !active
                && !missing
                && let Some(job) = last
                && self.finish_shown((ids.len() > 1).then_some(id), job)
            {
                return true;
            }
            if missing || active || !settled {
                self.finishes.packages.insert(
                    id.to_owned(),
                    PendingPackage {
                        members: ids.clone(),
                        due,
                        cli,
                        expires,
                    },
                );
                return missing;
            }
            let Some(last) = last else { return false };
            if all_offered {
                return false;
            }
            ((ids.len() > 1).then_some(group), last)
        } else {
            self.finishes.jobs.remove(id);
            let Some(job) = self.jobs.iter().find(|j| j["id"] == id) else {
                self.finishes.jobs.insert(id.to_owned(), expires);
                return true;
            };
            if !host_window(job) || offered(job) {
                return false;
            }
            if let Some(group) = self.list.groups.iter().find(|g| {
                g["jobIds"]
                    .as_array()
                    .is_some_and(|ids| ids.iter().any(|v| v == id))
            }) {
                if group["jobIds"].as_array().is_some_and(|ids| ids.len() == 1)
                    && let Some(gid) = group["id"].as_str().map(str::to_owned)
                {
                    return self.try_finish(&gid, true, cli, expires);
                }
                return false;
            }
            match job["state"].as_str() {
                Some("completed") => {}
                Some("failed" | "cancelled") | None => return false,
                _ => {
                    self.finishes.jobs.insert(id.to_owned(), expires);
                    return false;
                }
            }
            (None, job)
        };
        if !wants_finish(last, &self.settings) {
            return false;
        }
        let package_id = group.map(|_| id);
        if self.finish_shown(package_id, last) {
            return true;
        }
        let opened = match group {
            Some(group) => self.screens.open_package(group, &self.jobs, &self.settings),
            None => self.screens.open_finish(last, &self.settings),
        };
        if opened && self.screens.covers_inspector() {
            if self.finishes.shown.len() >= 512 {
                self.finishes.shown.pop_front();
            }
            self.finishes
                .shown
                .push_back(finish_stamp(package_id, last));
            return true;
        }
        false
    }

    fn finish_shown(&self, package: Option<&str>, job: &Value) -> bool {
        self.finishes.shown.contains(&finish_stamp(package, job))
    }

    pub(super) fn finish_blocked(&self) -> bool {
        !self.online
            || !self.shell_input()
            || self.pressed.is_some()
            || self.searching
            || self.file_search
            || (self.inspector_editable() && self.inspector.edit_caret().is_some())
            || self.inspector_write.is_some()
            || self.limit.is_some()
            || !self.bulk_pending.is_empty()
            || self.pending_write()
    }

    pub(super) fn show_next_finish(&mut self) {
        if self.finish_blocked() {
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
            } else if let Some(id) = key.strip_prefix("package:") {
                let id = id.to_owned();
                self.finishes.ready.pop_front();
                if self.try_finish(&id, true, true, Instant::now() + ACTIVATION_TTL)
                    && self.screens.covers_inspector()
                {
                    return;
                }
                continue;
            }
            self.finishes.ready.pop_front();
        }
    }
}
#[test]
fn automatic_finish_obeys_host_policy_and_single_member_identity() {
    let mut ui = Desktop::default();
    ui.online = true;
    ui.settings = json!({"showCompletionDialog":true});
    for job in [
        json!({"id":"a","state":"downloading"}),
        json!({"id":"a","state":"failed"}),
        json!({"id":"a","state":"completed","quietWindows":true}),
        json!({"id":"a","state":"completed","addedFromAnotherDevice":true}),
        json!({"id":"a","state":"completed","source":"cli"}),
        json!({"id":"a","state":"completed","source":"remote"}),
        json!({"id":"a","state":"completed","showCompletionDialog":false}),
    ] {
        ui.jobs = vec![job];
        assert!(!ui.activate_finish("a", false));
        assert!(!ui.screens.covers_inspector());
    }
    ui.settings = json!({"showCompletionDialog":false});
    ui.jobs = vec![json!({"id":"a","state":"completed","showCompletionDialog":true})];
    ui.list.groups = vec![json!({"id":"p","jobIds":["a"],"completedAt":"2026-12-15T10:00:00Z"})];
    assert!(ui.activate_finish("p", true));
    assert!(ui.screens.covers_inspector());
    ui.screens = Default::default();
    assert!(ui.activate_finish("a", false));
    assert!(!ui.screens.covers_inspector());
}

#[test]
fn package_requires_every_member_settled_and_uses_last_success_preference() {
    let mut ui = Desktop::default();
    ui.online = true;
    ui.settings = json!({"showCompletionDialog":true});
    ui.list.groups =
        vec![json!({"id":"p","jobIds":["a","b","c"],"completedAt":"2026-12-15T11:00:00Z"})];
    ui.jobs = vec![
        json!({"id":"a","state":"completed","completedAt":"2026-12-15T10:00:00Z"}),
        json!({"id":"b","state":"completed","completedAt":"2026-12-15T11:00:00Z","showCompletionDialog":false}),
    ];
    assert!(!ui.activate_finish("a", false));
    assert!(ui.activate_finish("p", true));
    assert!(!ui.screens.covers_inspector());
    assert!(ui.finishes.waiting());
    ui.jobs.push(json!({"id":"c","state":"completed"}));
    assert!(!ui.activate_finish("p", true));
    ui.jobs[1]["showCompletionDialog"] = json!(true);
    for state in ["downloading", "failed", "cancelled"] {
        ui.jobs[2]["state"] = json!(state);
        assert!(!ui.activate_finish("p", true));
        assert!(!ui.screens.covers_inspector());
    }
    ui.jobs[2]["state"] = json!("completed");
    ui.jobs[2]["quietWindows"] = json!(true);
    assert!(!ui.activate_finish("p", true));
    ui.jobs[2]["quietWindows"] = json!(false);
    ui.list.groups[0]["completedAt"] = json!("2026-12-15T10:00:00Z");
    assert!(!ui.activate_finish("p", true));
    ui.list.groups[0]["completedAt"] = json!("2026-12-15T11:00:00Z");
    ui.retry_finishes();
    assert!(ui.screens.covers_inspector());
}

#[test]
fn missing_package_member_can_arrive_late_but_cannot_extend_deadline() {
    let mut ui = Desktop::default();
    ui.online = true;
    ui.settings = json!({"showCompletionDialog":true});
    ui.list.groups =
        vec![json!({"id":"p","jobIds":["a","b"],"completedAt":"2026-12-15T11:00:00Z"})];
    ui.jobs = vec![json!({"id":"a","state":"completed"})];
    let before = Instant::now();
    assert!(ui.activate_finish("p", true));
    let expires = ui.finishes.packages["p"].expires;
    assert!(expires >= before + Duration::from_secs(60));
    ui.retry_finishes();
    assert_eq!(ui.finishes.packages["p"].expires, expires);
    assert!(!ui.screens.covers_inspector());
    ui.apply(Update::Events(vec![json!({"type":"job.event","payload":{
        "eventType":"completed","job":{"id":"b","state":"completed"}}})]));
    ui.pressed = Some("search".into());
    ui.retry_finishes();
    assert!(!ui.screens.covers_inspector());
    ui.pressed = None;
    ui.retry_finishes();
    assert!(ui.screens.covers_inspector());
    assert!(!ui.finishes.waiting());
}

#[test]
fn package_quiet_period_restarts_on_join_and_rechecks_state_without_another_launch() {
    let mut ui = Desktop::default();
    ui.online = true;
    ui.settings = json!({"showCompletionDialog":true});
    ui.list.groups = vec![json!({"id":"p","jobIds":["a"]})];
    ui.jobs = vec![json!({"id":"a","state":"completed"})];
    let before = Instant::now();
    assert!(!ui.activate_finish("a", false));
    assert!(ui.finishes.packages["p"].due >= before + Duration::from_secs(10));
    ui.finishes.packages.get_mut("p").unwrap().due = Instant::now();
    ui.list.groups[0]["jobIds"] = json!(["a", "b"]);
    ui.jobs.push(json!({"id":"b","state":"downloading"}));
    ui.retry_finishes();
    assert!(!ui.screens.covers_inspector());
    assert!(ui.finishes.packages["p"].due > Instant::now());
    ui.jobs[1]["state"] = json!("completed");
    ui.retry_finishes();
    assert!(!ui.screens.covers_inspector());
    ui.finishes.packages.get_mut("p").unwrap().due = Instant::now();
    ui.retry_finishes();
    assert!(ui.screens.covers_inspector());
    assert!(!ui.finishes.waiting());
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
    assert!(b.ready.is_empty());
    let mut successful = jobs.clone();
    successful[1]["state"] = json!("completed");
    for job in &successful.as_array().unwrap()[..2] {
        b.observe(
            "completed",
            job,
            None,
            &json!({"showCompletionDialog":true}),
        );
    }
    b.settle(
        successful.as_array().unwrap(),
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
