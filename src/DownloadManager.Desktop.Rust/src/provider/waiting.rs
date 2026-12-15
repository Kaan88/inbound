use super::*;
use std::collections::VecDeque;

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
}

impl Provider {
    /// `provider:waiting:<menu|enter|action>:<id>,...` in displayed list order.
    pub(super) fn open_waiting(&mut self, spec: &str) -> Request {
        let (action, ids) = spec.split_once(':')?;
        let mut w = Waiting::default();
        for id in ids.split(',') {
            let job = self
                .jobs
                .iter()
                .find(|j| j["id"] == id && allows(j, "remove"))?;
            if !w.rows.iter().any(|j| j["id"] == id) {
                w.rows.push_back(job.clone())
            }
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
            self.close();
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
        } else if w.mode == "choose" && w.ready {
            let job = w.current(&self.jobs)?;
            let (cmd, arg) = id.split_once(':').unwrap_or((id, ""));
            match cmd {
                "all" | "none" | "fold" | "tick" => w.tree.action(cmd, arg.parse().ok()),
                "reload" => {
                    w.ready = false;
                    return self.request("remote.files", json!({"jobId":job["id"]}));
                }
                "selected" | "download" => {
                    let chosen = w.tree.chosen();
                    if cmd == "selected" && chosen.is_empty() {
                        return None;
                    }
                    let all = cmd == "download" || chosen.len() == w.tree.selectable;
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
                "dequeue" | "erase" => {
                    body["confirmed"] = true.into();
                    "remote.deleteRemote"
                }
                _ => return None,
            };
            return self.request(kind, body);
        }
        if w.errors.is_empty() {
            self.close()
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
            if job["state"] == "awaitingSelection" && !chosen.is_empty() {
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
        w.rows.pop_front();
        w.ready = false;
        w.tree = Tree::default();
        self.notice.clear();
        if w.rows.is_empty() && w.errors.is_empty() {
            self.close();
        } else if body["ok"] == true {
            self.update_job(&body["job"])
        }
    }
}
