use super::*;
use std::collections::{HashSet, VecDeque};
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
    // Scoped to the selected server (Desktop is reset on switch).
    managed_seen: HashSet<String>,
    managed_windows: VecDeque<Instant>,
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
                let members = group["jobIds"].as_array().unwrap();
                let managed = self.managed_seen.contains(&id);
                let settled = members.iter().all(|v| {
                    let state = v.as_str().and_then(|id| by_id.get(id).copied());
                    state == Some("completed")
                        || (managed && matches!(state, Some("failed" | "cancelled")))
                });
                if !settled {
                    continue;
                }
                if !managed || members.len() > 1 {
                    key = format!("package:{gid}");
                }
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
    pub(super) fn observe_managed_completion(
        &mut self,
        event: &str,
        job: &Value,
        pos: Option<usize>,
    ) {
        let Some(id) = job["id"].as_str().filter(|id| !id.trim().is_empty()) else {
            return;
        };
        if !self.managed.remote()
            || !matches!(event, "completed" | "failed")
            || job["state"] != event
            || !pos.is_some_and(|i| {
                self.jobs[i]["state"]
                    .as_str()
                    .is_some_and(|state| state != "completed" && state != event)
            })
        {
            return;
        }
        // Only a package can finish on a failure. A lone failure can retry.
        if event == "failed"
            && !self.list.groups.iter().any(|g| {
                g["jobIds"]
                    .as_array()
                    .is_some_and(|ids| ids.len() > 1 && ids.iter().any(|v| v == id))
            })
        {
            return;
        }
        let burst = &mut self.finishes;
        if burst.managed_seen.len() >= 20_000 || !burst.managed_seen.insert(id.to_owned()) {
            return;
        }
        let prefs = &self.lifecycle.completion_prefs;
        if event == "completed" && prefs["notifyOnCompletion"] == true {
            self.notice = format!(
                "Completed on {}: {}",
                self.managed.name(),
                job["fileName"].as_str().unwrap_or("Download")
            );
        }
        if prefs["showCompletionDialog"] == true && job["quietWindows"] != true {
            burst.ids.push(id.to_owned());
        }
    }

    fn show_managed_finish(&mut self, now: Instant) {
        let burst = &mut self.finishes;
        let prefs = &self.lifecycle.completion_prefs;
        burst
            .managed_windows
            .retain(|at| now.duration_since(*at) < Duration::from_secs(60));
        if prefs["showCompletionDialog"] != true
            || self.hello["managed"] != true
            || burst.managed_windows.len() >= 3
        {
            burst.ready.clear();
            return;
        }
        while let Some(key) = burst.ready.pop_front() {
            if let Some(id) = key.strip_prefix("row:") {
                if let Some(job) = self.jobs.iter().find(|j| {
                    j["id"] == id && j["state"] == "completed" && j["quietWindows"] != true
                }) {
                    self.screens.open_finish(job, prefs, &self.hello);
                }
            } else if let Some(id) = key.strip_prefix("package:")
                && let Some(group) = self.list.groups.iter().find(|g| g["id"] == id)
            {
                self.screens
                    .open_package(group, &self.jobs, prefs, &self.hello);
            }
            if self.screens.covers_inspector() {
                burst.managed_windows.push_back(now);
                return;
            }
        }
    }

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
        // A managed launch can reveal a row, but only a live transition
        // observed on this PC can request a managed completion dialog.
        if self.managed.remote() {
            self.finishes.jobs.remove(id);
            self.finishes.packages.remove(id);
            return false;
        }
        let offers_torrents = (self.supports("torrents")
            && self.settings["torrentsEnabled"] == true)
            || self.provider_configured == Some(true);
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
            Some(group) => {
                self.screens
                    .open_package(group, &self.jobs, &self.settings, &self.hello)
            }
            None => self.screens.open_finish(last, &self.settings, &self.hello),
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
        if self.finishes.ready.is_empty() || self.finish_blocked() {
            return;
        }
        if self.managed.remote() {
            return self.show_managed_finish(Instant::now());
        }
        while let Some(key) = self.finishes.ready.front() {
            if let Some(id) = key.strip_prefix("row:") {
                if let Some(job) = self
                    .jobs
                    .iter()
                    .find(|j| j["id"] == id && j["state"] == "completed")
                {
                    if !self.screens.open_finish(job, &self.settings, &self.hello) {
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

#[cfg(test)]
fn managed_fixture(prefs: Value) -> Desktop {
    let mut ui = Desktop::default();
    ui.lifecycle.completion_prefs = prefs;
    ui.managed_seed_for_test();
    assert!(ui.activate_host(Some("unavailable")));
    ui.apply(Update::Ready {
        hello: json!({"hostKind":"windows","capabilities":["shellOpen","folderPicker"]}),
        snapshot: json!({"jobs":[{"id":"a","state":"downloading"}],
            "settings":{"showCompletionDialog":false,"notifyOnCompletion":false}}),
    });
    ui
}

#[test]
fn managed_completion_requires_a_transition_and_uses_only_this_pc_preferences() {
    let mut ui = managed_fixture(json!({"showCompletionDialog":true,"notifyOnCompletion":true}));
    let done = json!({"id":"a","state":"completed","fileName":"a.zip","source":"remote",
        "showCompletionDialog":false,"addedFromAnotherDevice":true});
    ui.observe_managed_completion("completed", &done, None);
    assert!(ui.finishes.ids.is_empty());
    let event = json!({"type":"job.event","payload":{"eventType":"completed","job":done}});
    ui.apply(Update::Events(vec![event.clone()]));
    assert_eq!(ui.notice, "Completed on Offline fixture: a.zip");
    ui.notice.clear();
    ui.apply(Update::Events(vec![event]));
    assert!(ui.notice.is_empty());
    assert_eq!(ui.finishes.ids, ["a"]);
    ui.finishes.settle(&ui.jobs, &[]);
    ui.show_next_finish();
    assert!(ui.screens.covers_inspector());
    for action in [
        "properties.hide",
        "properties.open",
        "properties.folder",
        "properties.cancel",
    ] {
        ui.screen_action(action);
    }
    assert!(!ui.screens.covers_inspector());
    assert!(!ui.pending_write());
    assert_eq!(ui.lifecycle.completion_prefs["showCompletionDialog"], true);
}

#[test]
fn managed_quiet_and_disabled_dialogs_do_not_follow_server_overrides() {
    for quiet in [false, true] {
        let mut ui =
            managed_fixture(json!({"showCompletionDialog":quiet,"notifyOnCompletion":false}));
        ui.settings = json!({"notifyOnCompletion":true,"showCompletionDialog":true});
        ui.notice.clear();
        let done =
            json!({"id":"a","state":"completed","quietWindows":quiet,"showCompletionDialog":true});
        ui.observe_managed_completion("completed", &done, Some(0));
        assert!(ui.notice.is_empty());
        assert!(ui.finishes.ids.is_empty());
        ui.jobs[0] = done;
        assert!(!ui.activate_finish("a", false));
    }
}

#[test]
fn managed_burst_counts_a_settled_package_once_and_limits_dialogs_per_minute() {
    let mut ui = managed_fixture(json!({"showCompletionDialog":true}));
    ui.list.groups = vec![json!({"id":"p","jobIds":["a","b"]})];
    ui.jobs.clear();
    for id in ["a", "b", "c", "d", "e"] {
        let index = ui.jobs.len();
        ui.jobs.push(json!({"id":id,"state":"downloading"}));
        let state = if id == "b" { "failed" } else { "completed" };
        let job = json!({"id":id,"state":state});
        ui.observe_managed_completion(state, &job, Some(index));
        ui.jobs[index] = job;
    }
    ui.finishes.settle(&ui.jobs, &ui.list.groups);
    assert_eq!(ui.finishes.ready, ["package:p", "row:c", "row:d", "row:e"]);
    for _ in 0..3 {
        ui.show_next_finish();
        assert!(ui.screens.covers_inspector());
        ui.screen_action("properties.cancel");
    }
    ui.show_next_finish();
    assert!(!ui.screens.covers_inspector());
    assert!(ui.finishes.ready.is_empty());
}

#[test]
fn automatic_finish_obeys_host_policy_and_single_member_identity() {
    let mut ui = Desktop {
        online: true,
        settings: json!({"showCompletionDialog":true}),
        ..Default::default()
    };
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
    let mut ui = Desktop {
        online: true,
        settings: json!({"showCompletionDialog":true}),
        jobs: vec![
            json!({"id":"a","state":"completed","completedAt":"2026-12-15T10:00:00Z"}),
            json!({"id":"b","state":"completed","completedAt":"2026-12-15T11:00:00Z","showCompletionDialog":false}),
        ],
        ..Default::default()
    };
    ui.list.groups =
        vec![json!({"id":"p","jobIds":["a","b","c"],"completedAt":"2026-12-15T11:00:00Z"})];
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
    let mut ui = Desktop {
        online: true,
        settings: json!({"showCompletionDialog":true}),
        jobs: vec![json!({"id":"a","state":"completed"})],
        ..Default::default()
    };
    ui.list.groups =
        vec![json!({"id":"p","jobIds":["a","b"],"completedAt":"2026-12-15T11:00:00Z"})];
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
    let mut ui = Desktop {
        online: true,
        settings: json!({"showCompletionDialog":true}),
        jobs: vec![json!({"id":"a","state":"completed"})],
        ..Default::default()
    };
    ui.list.groups = vec![json!({"id":"p","jobIds":["a"]})];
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
