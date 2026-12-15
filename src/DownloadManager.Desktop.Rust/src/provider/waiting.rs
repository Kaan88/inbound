use super::*;
use std::collections::{HashSet, VecDeque};
use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct Watch {
    ids: HashSet<String>,
    armed: Option<Instant>,
    overflow: bool,
}

impl Watch {
    fn include(&mut self, job: &Value) {
        if !self.overflow && allows(job, "choose") {
            self.ids.insert(text(job, "id").to_owned());
            // Truncating could make an ambiguous batch look like a single job.
            if self.ids.len() > 256 {
                self.ids.clear();
                self.overflow = true;
            }
        }
    }
}

// Keep this order in sync with RemoteRowActions.Primary.
pub(super) const ACTIONS: &[(&str, &str)] = &[
    ("choose", "Choose files"),
    ("approve", "Add to TorBox"),
    ("password", "Enter link password"),
    ("retry", "Retry"),
    ("check", "Check now"),
    ("take-all", "Download All Files"),
    ("start", "Start now"),
    ("remove", "Remove from list"),
    ("dequeue", "Remove from TorBox queue"),
    ("erase", "Delete from TorBox"),
];

fn allows(j: &Value, mode: &str) -> bool {
    let state = text(j, "state");
    if !torbox(j) || text(j, "id").is_empty() || matches!(state, "" | "removed" | "localStarted") {
        return false;
    }
    match mode {
        "choose" => {
            state == "awaitingSelection"
                || (j["heldForApproval"] != true
                    && j["approvalNeeded"] != true
                    && matches!(text(j, "selectionMode"), "askWhenReady" | "askIfCached")
                    && matches!(
                        state,
                        "intended" | "submitting" | "submissionUnknown" | "waiting"
                    ))
        }
        "take-all" => state == "awaitingSelection",
        "approve" => state == "intended" && j["approvalNeeded"] == true,
        "password" => state == "failed" && j["failureKind"] == "linkPasswordRequired",
        "retry" => matches!(state, "failed" | "blocked"),
        "check" => checkable(j),
        "start" | "dequeue" => {
            state == "waiting" && j["stage"] == "queued" && text(j, "itemId").is_empty()
        }
        "remove" => true,
        "erase" => !text(j, "itemId").trim().is_empty(),
        _ => false,
    }
}

#[derive(Default)]
pub(super) struct Waiting {
    pub mode: &'static str,
    // Never substitute the current selection after a prompt opens.
    rows: VecDeque<Value>,
    running: bool,
    pub archives: bool,
    pub tree: Tree,
    pub ready: bool,
    pub errors: Vec<String>,
    released: Watch,
    removal_guard: bool,
    refresh_ids: Option<HashSet<String>>,
}

impl Waiting {
    pub fn name(&self) -> String {
        match self.rows.front() {
            None => "TorBox".into(),
            Some(_) if self.rows.len() > 1 && self.mode != "choose" => {
                format!("{} selected items", self.rows.len())
            }
            Some(j) => ["name", "displayHost", "id"]
                .iter()
                .map(|k| text(j, k))
                .find(|s| !s.is_empty())
                .unwrap_or("TorBox")
                .into(),
        }
    }
    pub fn offers(&self, mode: &str) -> bool {
        if matches!(mode, "dequeue" | "erase")
            && (!self.removal_guard
                || self
                    .rows
                    .iter()
                    .any(|j| !valid_delete(j, mode == "dequeue")))
        {
            return false;
        }
        if matches!(mode, "retry" | "check") {
            return self.rows.iter().any(|j| allows(j, mode));
        }
        if mode == "take-all" {
            return self.rows.iter().filter(|j| allows(j, mode)).count() >= 2;
        }
        !self.rows.is_empty()
            && (mode != "password" || self.rows.len() == 1)
            && self.rows.iter().all(|j| allows(j, mode))
    }
    pub fn current<'a>(&self, jobs: &'a [Value]) -> Option<&'a Value> {
        let old = self.rows.front()?;
        jobs.iter().find(|j| {
            j["id"] == old["id"]
                && j["kind"] == old["kind"]
                && allows(j, self.mode)
                && (self.mode != "erase" || j["itemId"] == old["itemId"])
        })
    }
    pub fn confirming(&self) -> bool {
        !self.running && matches!(self.mode, "remove" | "dequeue" | "erase")
    }
    pub fn can_continue(&self) -> bool {
        self.mode == "choose" && self.ready && self.rows.len() > 1
    }
}

impl Provider {
    /// Arm once per completed add batch, with only that batch's returned jobs.
    pub fn arm_file_choice(&mut self, jobs: &[Value]) {
        self.disarm_file_choice();
        for job in jobs {
            self.watch.include(job);
        }
        self.watch.armed = Some(Instant::now());
    }
    /// Call on key/pointer press, focus loss and Host switch.
    pub fn disarm_file_choice(&mut self) {
        self.watch = Watch::default();
    }
    /// Check after arming and after applying updates to the shell's full job list.
    pub fn take_file_choice(
        &mut self,
        jobs: &[Value],
        foreground: bool,
        popup_open: bool,
    ) -> Option<String> {
        if !foreground || self.watch.armed?.elapsed() > Duration::from_secs(30) {
            self.disarm_file_choice();
            return None;
        }
        self.watch.ids.retain(|id| {
            jobs.iter()
                .any(|j| j["id"] == id.as_str() && allows(j, "choose"))
        });
        if self.watch.ids.is_empty() {
            self.disarm_file_choice();
            return None;
        }
        if self.watch.ids.len() != 1 {
            return None;
        }
        let id = self.watch.ids.iter().next()?;
        let job = jobs
            .iter()
            .find(|j| j["id"] == id.as_str() && allows(j, "take-all"))?;
        self.disarm_file_choice();
        (!popup_open && !self.visible())
            .then(|| format!("provider:waiting:choose:{}", text(job, "id")))
    }
    fn finish_waiting(&mut self) {
        let released = self.waiting.take().map(|w| w.released);
        self.close();
        if let Some(mut watch) = released.filter(|w| !w.ids.is_empty()) {
            watch.armed = Some(Instant::now());
            self.watch = watch;
        }
    }
    /// `provider:waiting:<menu|enter|action>:<id>,...` in displayed list order.
    pub(super) fn open_waiting(&mut self, spec: &str) -> Request {
        let (action, ids) = spec.split_once(':')?;
        let mut w = Waiting {
            removal_guard: self.removal_guard,
            ..Default::default()
        };
        for id in ids.split(',') {
            let Some(job) = self
                .jobs
                .iter()
                .find(|j| j["id"] == id && allows(j, "remove"))
            else {
                if matches!(action, "retry" | "check") {
                    continue;
                }
                return None;
            };
            if !w.rows.iter().any(|j| j["id"] == id) {
                w.rows.push_back(job.clone())
            }
        }
        if w.rows.is_empty() {
            return None;
        }
        let action = if action == "enter" {
            ACTIONS
                .iter()
                .take(if w.rows.len() == 1 { 5 } else { 2 })
                .find(|(id, _)| w.offers(id))?
                .0
        } else {
            action
        };
        self.waiting = Some(w);
        self.waiting_action(action)
    }
    pub(super) fn waiting_action(&mut self, id: &str) -> Request {
        if matches!(id, "close" | "cancel") {
            if self.waiting.as_ref().is_some_and(|w| w.mode == "done") {
                self.finish_waiting();
            } else {
                self.close();
            }
            return None;
        }
        if !self.pending.is_empty() {
            return None;
        }
        let w = self.waiting.as_mut()?;
        if w.mode.is_empty() {
            let mode = ACTIONS.iter().find(|(key, _)| *key == id)?.0;
            if !w.offers(mode) {
                return None;
            }
            w.mode = mode;
            w.rows.retain(|j| allows(j, mode));
            if mode == "password" {
                self.fields[PASSWORD].field.set_secret(true);
                self.focus = Some(PASSWORD);
                return None;
            }
            if w.confirming() {
                return None;
            }
            w.running = true;
        } else if w.confirming() {
            // 'next', Enter, a stale generic confirm, or another prompt's button can't authorize this.
            if id.strip_prefix("confirm-") != Some(w.mode) {
                return None;
            }
            w.running = true;
        } else if w.mode == "password" {
            let job = w.current(&self.jobs)?;
            let reuse = job["hasArchivePassword"] != true;
            if id == "archives" && reuse {
                w.archives = !w.archives;
                return None;
            }
            if id != "submit" || self.fields[PASSWORD].field.text().is_empty() {
                return None;
            }
            let secret = std::mem::take(&mut self.fields[PASSWORD]);
            self.focus = None;
            let body = json!({"jobId":job["id"],"linkPassword":secret.field.text(),"linkPasswordForArchives":reuse && w.archives});
            return self.request("remote.retry", body);
        } else if id == "continue"
            && w.can_continue()
            && (!self.notice.is_empty() || w.current(&self.jobs).is_none())
        {
            w.rows.pop_front();
            w.ready = false;
            w.refresh_ids = None;
            w.tree = Tree::default();
            self.notice.clear();
        } else if w.mode == "choose" && w.ready {
            let job = w.current(&self.jobs)?;
            let (cmd, arg) = id.split_once(':').unwrap_or((id, ""));
            match cmd {
                "all" | "none" | "fold" | "tick" => w.tree.action(cmd, arg.parse().ok()),
                "reload" => {
                    if w.tree.selectable > 0 {
                        w.refresh_ids =
                            Some(w.tree.chosen().into_iter().map(str::to_owned).collect());
                    }
                    w.ready = false;
                    return self.request("remote.files", json!({"jobId":job["id"]}));
                }
                "selected" | "download" => {
                    let chosen = w.tree.chosen();
                    if cmd == "selected" && chosen.is_empty() {
                        return None;
                    }
                    let all = cmd == "download";
                    let body =
                        json!({"jobId":job["id"],"all":all,"fileIds":(!all).then_some(chosen)});
                    return self.request("remote.select", body);
                }
                _ => {}
            }
            return None;
        } else if id != "next" || !w.running {
            return None;
        }

        while !w.rows.is_empty() {
            let Some(job) = w.current(&self.jobs) else {
                if matches!(w.mode, "remove" | "dequeue" | "erase") {
                    w.errors
                        .push("The target changed. Review the list and try again.".into());
                    w.rows.clear();
                    break;
                }
                w.rows.pop_front();
                continue;
            };
            let mut body = json!({"jobId":job["id"]});
            let kind = match w.mode {
                "choose" => "remote.files",
                "take-all" => {
                    body["all"] = true.into();
                    "remote.select"
                }
                "approve" => {
                    body["approveUncached"] = true.into();
                    "remote.retry"
                }
                "retry" => "remote.retry",
                "check" => "remote.checkNow",
                "start" => "remote.startQueued",
                "remove" => "remote.remove",
                "dequeue" | "erase" if self.removal_guard => {
                    body = guarded_delete(job, w.mode == "dequeue")?;
                    "remote.deleteRemote"
                }
                _ => return None,
            };
            return self.request(kind, body);
        }
        if w.errors.is_empty() {
            self.finish_waiting()
        } else {
            w.mode = "done";
            w.running = false
        }
        None
    }
    pub(super) fn waiting_reply(&mut self, kind: &str, body: &Value) {
        let Some(w) = &mut self.waiting else { return };
        if kind == "remote.files" {
            let Some(job) = w.current(&self.jobs) else {
                w.rows.pop_front();
                w.refresh_ids = None;
                w.tree = Tree::default();
                self.notice.clear();
                return;
            };
            w.ready = true;
            w.tree = Tree::new(list(body, "files"), None);
            self.notice = if body["ok"] != true {
                w.tree = Tree::default();
                body["error"]
                    .as_str()
                    .unwrap_or("Could not get files.")
                    .into()
            } else if body["pending"] == true || w.tree.nodes.is_empty() {
                "TorBox has not listed the files yet.".into()
            } else {
                String::new()
            };
            let chosen = list(job, "selectedFileIds");
            if let Some(ids) = &w.refresh_ids {
                for n in &mut w.tree.nodes {
                    n.checked = n.id.as_ref().is_some_and(|id| ids.contains(id));
                }
            } else if job["state"] == "awaitingSelection" && !chosen.is_empty() {
                for n in &mut w.tree.nodes {
                    n.checked =
                        n.id.as_deref()
                            .is_some_and(|id| chosen.iter().any(|v| v == id));
                }
            }
            return;
        }
        if body["ok"] != true {
            let error = if w.mode == "password" {
                "Password retry failed. Enter the password again."
            } else {
                body["error"]
                    .as_str()
                    .unwrap_or("No confirmation from the Host.")
            };
            if matches!(w.mode, "password" | "choose") {
                self.notice = error.into();
                if w.mode == "password" {
                    self.fields[PASSWORD].field.set_secret(true);
                    self.focus = Some(PASSWORD)
                }
                return;
            }
            if let Some(j) = w.rows.front() {
                w.errors.push(format!("{}: {error}", text(j, "name")))
            }
        }
        if w.mode == "approve"
            && body["ok"] == true
            && w.rows.front().is_some_and(|j| j["id"] == body["job"]["id"])
        {
            w.released.include(&body["job"]);
        }
        w.rows.pop_front();
        w.ready = false;
        w.refresh_ids = None;
        w.tree = Tree::default();
        self.notice.clear();
        if w.rows.is_empty() && w.errors.is_empty() {
            self.finish_waiting();
        } else if body["ok"] == true {
            self.update_job(&body["job"])
        }
    }
}

#[cfg(test)]
#[test]
fn stale_or_oversized_batches_never_open_a_choice() {
    let jobs: Vec<_> = (0..257)
        .map(|id| json!({"provider":"torbox","id":id.to_string(),"state":"awaitingSelection"}))
        .collect();
    let mut p = Provider::default();
    p.arm_file_choice(&jobs);
    assert!(p.take_file_choice(&jobs[..1], true, false).is_none());
    p.arm_file_choice(&jobs[..1]);
    p.watch.armed = Some(Instant::now() - Duration::from_secs(31));
    assert!(p.take_file_choice(&jobs, true, false).is_none());
}
