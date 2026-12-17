//! Queue management and Scheduler share one frozen editing snapshot. A reply
//! never silently rebases an open editor onto a new queue with a reused ID.
use crate::field_input::FieldInput;
use mdshared_ui::{
    controls::field::{self, FramedField},
    gfx::{Face, Painter, Rect},
    host::{Cx, Event},
    keys::KeyName,
    textfield::{FieldColors, FieldOutcome},
    theme::{DARK, LIGHT, Palette},
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet, VecDeque};
use uuid::Uuid;

mod files;
mod form;
mod merge;
mod reconnect;
#[cfg(test)]
mod tests;
mod view;

type Command = (String, Value);
const MEMBERSHIP_CHANGED: &str = "Membership changed. Review files, then save again.";
const DAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Page {
    #[default]
    Closed,
    List,
    Edit,
    Delete,
    Files,
    Scheduler,
}
#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Tab {
    #[default]
    Schedule,
    Files,
    Limits,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum CompletionHost {
    #[default]
    Unavailable,
    Windows,
    Linux,
    Mac,
}

impl CompletionHost {
    fn from_hello(hello: &Value) -> Self {
        if !crate::local_desktop(hello) {
            Self::Unavailable
        } else if hello["hostKind"] == "windows" {
            Self::Windows
        } else if cfg!(target_os = "macos") {
            // Both Unix desktops advertise hostKind "linux".
            Self::Mac
        } else {
            Self::Linux
        }
    }

    fn supports_force(self, schedule: &Value) -> bool {
        // Linux only bypasses systemctl inhibitors. loginctl and Mac
        // loginwindow events ignore the force flag.
        self == Self::Windows
            || self == Self::Linux
                && !text(&schedule["shutdownMode"]).eq_ignore_ascii_case("logoff")
    }
}

#[derive(Default)]
pub struct Queues {
    page: Page,
    parent: Page,
    tab: Tab,
    discard: bool,
    discard_for_exit: bool,
    confirmation_focus: view::ConfirmationFocus,
    completion_host: CompletionHost,
    offline: bool,
    uncertain: bool,
    caps: Vec<String>,
    saved: Value,
    draft: Value,
    jobs: Vec<Value>,
    selected: usize,
    destination: Option<usize>,
    choose_destination: bool,
    deferred_settings: Option<Value>,
    schedule: Option<usize>,
    editor: Value,
    original_editor: Value,
    file: usize,
    moves: VecDeque<Value>,
    batch: files::Batch,
    review: Option<(i64, Vec<String>)>,
    uncertain_moves: Vec<Value>,
    // Each permutation also freezes membership. Hidden outgoing jobs stay
    // in it until the Host acknowledges their move.
    orders: BTreeMap<i64, Vec<String>>,
    pending: Option<Command>,
    continuing: bool,
    applied: usize,
    notice: String,
    fields: Vec<form::Editor>,
    focus: Option<usize>,
    anchor: Option<Rect>,
    scroll: f32,
    max_scroll: f32,
    scroll_bar: crate::scrollbar::Bar,
    scroll_page: f32,
    sidebar: usize,
}

fn list(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
fn number(v: &Value) -> i64 {
    v.as_i64().unwrap_or_default()
}
pub(crate) fn identity(q: &Value) -> Option<i64> {
    let id = q["id"].as_i64()?;
    let generation = Uuid::parse_str(text(&q["generation"])).ok()?;
    (id >= 0 && id <= i32::MAX as i64 && !generation.is_nil()).then_some(id)
}
fn member(j: &Value, q: &Value) -> bool {
    j["isQueued"] == true && j["queueId"] == q["id"]
}

// Duplicate names are legal, and queue numbers can be reused. Compare
// the palette's original target with the current snapshot before dispatch.
pub(crate) struct Shortcut {
    id: i64,
    generation: String,
    name: String,
    verb: &'static str,
}
impl Shortcut {
    pub(crate) fn label(&self) -> String {
        let verb = if self.verb == "start" {
            "Start"
        } else {
            "Stop"
        };
        format!("{verb} queue #{} — {}", self.id, self.name)
    }
    pub(crate) fn request(&self, settings: &Value, jobs: &[Value]) -> Option<Value> {
        let mut rows = list(&settings["queues"])
            .iter()
            .filter(|q| q["id"] == self.id);
        let q = rows.next()?;
        if rows.next().is_some()
            || q["generation"] != self.generation
            || q["name"] != self.name
            || !eligible(q, jobs, self.verb)
        {
            return None;
        }
        Some(
            json!({"queueId":self.id,"expectedQueueGeneration":self.generation,"action":self.verb}),
        )
    }
}
pub(crate) fn eligible(q: &Value, jobs: &[Value], verb: &str) -> bool {
    match (q["isRunning"].as_bool(), verb) {
        (Some(true), "stop") | (Some(false), "start") => true,
        (Some(true), "start") => jobs.iter().any(|j| member(j, q) && waiting(j)),
        _ => false,
    }
}
pub(crate) fn shortcuts(settings: &Value, jobs: &[Value]) -> Vec<Shortcut> {
    let mut rows = Vec::new();
    let queues = list(&settings["queues"]);
    let mut seen = HashSet::new();
    let duplicates: HashSet<_> = queues
        .iter()
        .filter_map(|q| q["id"].as_i64())
        .filter(|id| !seen.insert(*id))
        .collect();
    for q in queues {
        let Some(id) = identity(q) else { continue };
        let name = text(&q["name"]);
        if duplicates.contains(&id) || name.trim().is_empty() {
            continue;
        }
        for verb in ["start", "stop"] {
            if eligible(q, jobs, verb) {
                rows.push(Shortcut {
                    id,
                    generation: text(&q["generation"]).into(),
                    name: name.into(),
                    verb,
                });
            }
        }
    }
    rows
}
fn waiting(j: &Value) -> bool {
    (j["state"] == "queued" && text(&j["startMode"]).eq_ignore_ascii_case("later"))
        || (j["state"] == "paused" && j["pausedByUser"] != true)
}

impl Queues {
    pub fn visible(&self) -> bool {
        self.page != Page::Closed
    }
    pub(crate) fn defer_window_close(&mut self) -> bool {
        if !self.visible() {
            return false;
        }
        // Never retarget a dialog-only discard or interrupt a chained Apply.
        if self.discard || self.pending.is_some() || self.continuing {
            return true;
        }
        if !self.dirty() {
            return false;
        }
        self.action("queue.cancel");
        self.discard_for_exit = self.discard;
        true
    }
    pub(crate) fn confirm_window_discard(&mut self) -> bool {
        if !self.discard_for_exit || !self.discard || self.pending.is_some() || self.continuing {
            return false;
        }
        self.action("queue.discard");
        true
    }
    pub fn caret(&self) -> Option<Rect> {
        self.anchor
    }
    fn has(&self, cap: &str) -> bool {
        self.caps.iter().any(|c| c == cap)
    }
    fn writable(&self) -> bool {
        !self.offline && !self.uncertain && self.has("settings") && self.has("queueIdentity")
    }
    fn completion_actions(&self) -> bool {
        self.completion_host != CompletionHost::Unavailable && self.has("completionActions")
    }
    // A trigger change can arm an existing local action just as surely as
    // checking the box. Match WebSettingsRules.SameTrigger for managed hosts.
    fn trigger_locked(&self, s: &Value) -> bool {
        !self.completion_actions()
            && (s["openFileWhenDone"] == true
                || s["exitWhenDone"] == true
                || s["shutdownWhenDone"] == true)
    }
    fn can_schedule(&self) -> bool {
        self.writable()
            && self.has("settingsCompareAndSwap")
            && self.saved["revision"].as_u64().is_some()
            && self.queues().iter().all(|q| identity(q).is_some())
    }
    fn queues(&self) -> &[Value] {
        list(&self.draft["queues"])
    }
    fn q(&self) -> &Value {
        &self.draft["queues"][self.selected]
    }
    fn schedules(&self) -> &[Value] {
        list(&self.draft["schedules"])
    }
    fn dirty(&self) -> bool {
        self.saved != self.draft
            || !self.moves.is_empty()
            || !self.orders.is_empty()
            || (self.page == Page::Edit && self.editor != self.original_editor)
    }
    fn reset_view(&mut self) {
        self.confirmation_focus = Default::default();
        self.fields.clear();
        self.focus = None;
        self.anchor = None;
        self.scroll = 0.;
        self.max_scroll = 0.;
        self.scroll_bar.clear();
    }
    fn default_destination(&self) -> Option<usize> {
        self.queues()
            .iter()
            .position(|q| q["id"] == self.draft["defaultQueueId"] && q["id"] != self.q()["id"])
            .or_else(|| (0..self.queues().len()).find(|n| *n != self.selected))
    }
    pub(crate) fn focus_queue(&mut self, id: &Value) {
        if let Some(i) = self.queues().iter().position(|q| q["id"] == *id) {
            self.select(i);
        }
    }
    fn select(&mut self, i: usize) {
        self.selected = i.min(self.queues().len().saturating_sub(1));
        self.destination = if self.choose_destination {
            None
        } else {
            self.default_destination()
        };
        self.schedule = self
            .schedules()
            .iter()
            .position(|s| s["queueId"] == self.q()["id"]);
        self.file = 0;
        self.reset_view();
    }
    fn load(&mut self, mut settings: Value, selected: &Value) {
        let schedule_id = self
            .schedule
            .and_then(|i| self.schedules().get(i))
            .and_then(|s| s["id"].as_str())
            .map(str::to_owned);
        if let Some(qs) = settings["queues"].as_array_mut() {
            qs.sort_by_key(|q| (number(&q["order"]), number(&q["id"])));
        }
        self.saved = settings;
        self.draft = self.saved.clone();
        self.select(
            self.queues()
                .iter()
                .position(|q| q["id"] == *selected)
                .unwrap_or_default(),
        );
        if let Some(id) = schedule_id
            && let Some(i) = self
                .schedules()
                .iter()
                .position(|s| s["id"] == id && s["queueId"] == self.q()["id"])
        {
            self.schedule = Some(i);
        }
    }
    pub fn open(
        &mut self,
        id: &str,
        hello: &Value,
        settings: &Value,
        jobs: &[Value],
    ) -> Option<Command> {
        let page = match id {
            "queues" => Page::List,
            "scheduler" => Page::Scheduler,
            _ => return None,
        };
        *self = Self {
            page,
            parent: page,
            completion_host: CompletionHost::from_hello(hello),
            caps: list(&hello["capabilities"])
                .iter()
                .map(|c| text(c).to_owned())
                .collect(),
            jobs: jobs.to_vec(),
            ..Default::default()
        };
        self.load(settings.clone(), &settings["defaultQueueId"]);
        if !self.writable() {
            self.notice = "Read only: Host lacks queue identity checks.".into();
        } else if page == Page::Scheduler && !self.can_schedule() {
            self.notice = "Schedule editing needs settings revision checks.".into();
        }
        None
    }
    fn files(&self) -> Vec<&Value> {
        let q = self.q();
        let order = self.orders.get(&number(&q["id"]));
        self.ordered_members(q, order)
    }
    fn ordered_members(&self, q: &Value, order: Option<&Vec<String>>) -> Vec<&Value> {
        let mut files: Vec<_> = self
            .jobs
            .iter()
            .filter(|j| member(j, q) && !self.moves.iter().any(|m| m["jobId"] == j["id"]))
            .collect();
        let positions: std::collections::HashMap<_, _> = match order {
            Some(ids) => ids.iter().map(String::as_str).zip(0..).collect(),
            None => list(&q["jobOrder"]).iter().map(text).zip(0..).collect(),
        };
        files.sort_by_key(|j| {
            (
                std::cmp::Reverse(number(&j["priority"])),
                positions.get(text(&j["id"])).copied().unwrap_or(usize::MAX),
                text(&j["createdAt"]),
            )
        });
        files
    }
    fn membership_changed(&self, q: &Value) -> bool {
        let Some(order) = self.orders.get(&number(&q["id"])) else {
            return false;
        };
        let mut expected: HashSet<_> = order.iter().map(String::as_str).collect();
        expected.len() != order.len()
            || self
                .jobs
                .iter()
                .filter(|j| member(j, q))
                .any(|j| !expected.remove(text(&j["id"])))
            || !expected.is_empty()
    }
    fn failure(&mut self, error: &str) {
        self.notice = if self.applied > 0 {
            format!("{} saved before failure. {error}", self.applied)
        } else {
            error.to_owned()
        };
    }
    fn stage(&mut self, id: &str) {
        let Some(source) = identity(self.q()) else {
            return;
        };
        if matches!(id, "up" | "down") && self.order_uncertain(source) {
            self.failure(files::UNCLEAR);
            return;
        }
        if self.membership_changed(self.q()) {
            self.failure(MEMBERSHIP_CHANGED);
            return;
        }
        let files = self.files();
        let Some(job) = files.get(self.file) else {
            return;
        };
        let job_id = text(&job["id"]).to_owned();
        if self.uncertain_moves.iter().any(|m| m["jobId"] == job_id) {
            self.failure(files::UNCLEAR);
            return;
        }
        if Uuid::parse_str(&job_id).is_err() {
            return;
        }
        let mut ids = files
            .iter()
            .map(|j| text(&j["id"]).to_owned())
            .collect::<Vec<_>>();
        if matches!(id, "up" | "down") {
            let next = if id == "up" {
                self.file.saturating_sub(1)
            } else {
                self.file + 1
            };
            if next == self.file
                || files
                    .get(next)
                    .is_none_or(|j| j["priority"] != job["priority"])
            {
                return;
            }
            ids.swap(self.file, next);
            ids.extend(
                self.jobs
                    .iter()
                    .filter(|j| {
                        member(j, self.q()) && self.moves.iter().any(|m| m["jobId"] == j["id"])
                    })
                    .map(|j| text(&j["id"]).to_owned()),
            );
            self.orders.insert(source, ids);
            self.file = next;
        } else if self.has("queueConditionalMove") {
            let mut body = json!({"jobId":job_id,"expectedQueueId":source,"expectedSourceQueueGeneration":self.q()["generation"],"detach":id=="detach"});
            if id == "move" {
                let Some(dest) = self.destination.and_then(|i| self.queues().get(i)) else {
                    return;
                };
                if identity(dest).is_none() || dest["id"] == source {
                    return;
                }
                body["queueId"] = dest["id"].clone();
                body["expectedDestinationQueueGeneration"] = dest["generation"].clone();
            }
            self.moves.push_back(body);
            self.file = self.file.min(ids.len().saturating_sub(2));
        }
    }
    fn send(&mut self, kind: &str, body: Value) -> Option<Command> {
        if !self.writable() {
            return None;
        }
        self.pending = Some((kind.to_owned(), body));
        self.notice = "Saving…".into();
        self.pending.clone()
    }
    fn queue_action(&mut self, action: &str, mut body: Value) -> Option<Command> {
        self.batch = Default::default();
        body["action"] = json!(action);
        if action != "create" {
            body["queueId"] = json!(identity(self.q())?);
            body["expectedQueueGeneration"] = self.q()["generation"].clone();
        }
        self.send("queue.action", body)
    }
    fn apply(&mut self) -> Option<Command> {
        if self.saved != self.draft {
            if !self.can_schedule() {
                return None;
            }
            let mut s = self.draft.clone();
            if let Err(msg) = form::normalize(&mut s, &self.saved) {
                self.notice = msg.into();
                return None;
            }
            if !self.permits_completion_changes(&s) {
                self.notice = "Completion permissions changed. Reopen Scheduler.".into();
                return None;
            }
            return self.send(
                "settings.update",
                json!({"settings":s,"expectedRevision":self.saved["revision"]}),
            );
        }
        self.apply_files()
    }
    /// Call after a correlated reply to drain a multi-command Apply. A shell
    /// without chaining can also use the visible Continue button.
    pub fn take_command(&mut self) -> Option<Command> {
        if std::mem::take(&mut self.continuing) {
            self.apply()
        } else {
            None
        }
    }
    pub fn action(&mut self, id: &str) -> Option<Command> {
        let id = id.strip_prefix("queue.")?;
        if !self.visible() || self.pending.is_some() {
            return None;
        }
        if self.discard && id != "discard" {
            if id == "cancel" {
                self.discard = false;
                self.discard_for_exit = false;
            }
            return None;
        }
        if id == "cancel" || self.discard {
            if !self.discard && self.dirty() {
                self.discard = true;
                self.reset_view();
            } else if matches!(self.page, Page::Edit | Page::Delete | Page::Files) {
                self.discard = false;
                self.discard_for_exit = false;
                self.continuing = false;
                self.choose_destination = false;
                self.page = self.parent;
                self.moves.clear();
                self.orders.clear();
                self.batch = Default::default();
                self.review = None;
                self.applied = 0;
                self.notice.clear();
                self.refresh_after_moves();
                self.select(self.selected);
            } else {
                *self = Self::default();
            }
            return None;
        }
        if self.continuing {
            return if id == "save" {
                self.take_command()
            } else {
                None
            };
        }
        if self.offline || self.uncertain {
            return None;
        }
        let (verb, arg) = id.split_once(':').unwrap_or((id, ""));
        let index = arg.parse::<usize>().ok();
        let manager = matches!(self.page, Page::List | Page::Scheduler);
        let scheduler = self.page == Page::Scheduler;
        let files = self.page == Page::Files || scheduler && self.tab == Tab::Files;
        self.notice.clear();
        match verb {
            "prev" => self.scroll = (self.scroll - 180.).max(0.),
            "next" => self.scroll = (self.scroll + 180.).min(self.max_scroll),
            "sideprev" => self.sidebar = self.sidebar.saturating_sub(1),
            "sidenext" => {
                self.sidebar = (self.sidebar + 1).min(self.queues().len().saturating_sub(1))
            }
            "select" if scheduler => self.select(index?),
            "tab" if scheduler => {
                self.tab = match arg {
                    "files" => Tab::Files,
                    "limits" => Tab::Limits,
                    _ => Tab::Schedule,
                };
                self.reset_view();
            }
            "cycle" if scheduler && self.tab == Tab::Schedule => {
                if let Some(i) = self.schedule {
                    let queue = self.q()["id"].clone();
                    let len = self.schedules().len();
                    self.schedule = (1..=len)
                        .map(|k| (i + k) % len)
                        .find(|k| self.schedules()[*k]["queueId"] == queue);
                    self.reset_view();
                }
            }
            "file" if files => self.file = self.files().iter().position(|j| j["id"] == arg)?,
            "destination" if files || self.page == Page::Delete => {
                let n = self.queues().len();
                if files {
                    self.choose_destination = false;
                }
                self.destination = (1..=n)
                    .map(|k| (self.destination.unwrap_or_default() + k) % n)
                    .find(|i| *i != self.selected);
            }
            _ if !self.writable() => self.notice = "Host lacks queue identity checks.".into(),
            "edit" | "files" | "start" | "stop" | "delete" | "moveup" | "movedown" | "new"
                if manager =>
            {
                if self.dirty() {
                    self.notice = "Apply your changes first.".into();
                    return None;
                }
                if verb != "new" {
                    let i = index.unwrap_or(self.selected);
                    identity(self.queues().get(i)?)?;
                    self.select(i);
                }
                match verb {
                    "new" | "edit" => {
                        self.editor = if verb == "new" {
                            json!({"name":"","maxConcurrentDownloads":1,"quotaEnabled":false,"quotaBytes":209715200,"quotaWindowHours":5})
                        } else {
                            self.q().clone()
                        };
                        self.original_editor = self.editor.clone();
                        self.page = Page::Edit;
                        self.reset_view();
                    }
                    "files" if !scheduler => self.page = Page::Files,
                    "files" => return None,
                    "delete" => {
                        self.destination = self.default_destination();
                        if self.q()["id"] != self.saved["defaultQueueId"]
                            && self.destination.is_some()
                        {
                            self.page = Page::Delete;
                        }
                    }
                    _ => return self.queue_action(verb, json!({})),
                }
            }
            "confirm" if self.page == Page::Delete => {
                let dest = self.queues().get(self.destination?)?;
                if self.q()["id"] == self.saved["defaultQueueId"] || dest["id"] == self.q()["id"] {
                    return None;
                }
                return self.queue_action("delete",json!({"moveContentsToQueueId":identity(dest)?,"expectedDestinationQueueGeneration":dest["generation"]}));
            }
            "save" if self.page == Page::Edit => {
                let mut q = self.editor.clone();
                if let Err(msg) = form::policy(&mut q) {
                    self.notice = msg.into();
                    return None;
                }
                let action = if q["id"].is_null() {
                    "create"
                } else {
                    "policy"
                };
                return self.queue_action(action,json!({"name":q["name"],"maxConcurrentDownloads":q["maxConcurrentDownloads"],"quotaEnabled":q["quotaEnabled"],"quotaBytes":q["quotaBytes"],"quotaWindowHours":q["quotaWindowHours"]}));
            }
            "save" if scheduler || files => {
                self.applied = 0;
                self.batch = Default::default();
                self.review_order();
                return self.apply();
            }
            "up" | "down" | "detach" | "move" if files && self.has("jobs") => self.stage(verb),
            "quota"
                if self.page == Page::Edit
                    || scheduler && self.can_schedule() && self.tab == Tab::Limits =>
            {
                let original = &self.saved["queues"][self.selected];
                let q = if scheduler {
                    &mut self.draft["queues"][self.selected]
                } else {
                    &mut self.editor
                };
                q["quotaEnabled"] = json!(q["quotaEnabled"] != true);
                if q["quotaEnabled"] == false {
                    q["quotaBytes"] = if q["id"].is_null() {
                        json!(209715200)
                    } else {
                        original["quotaBytes"].clone()
                    };
                    q["quotaWindowHours"] = if q["id"].is_null() {
                        json!(5)
                    } else {
                        original["quotaWindowHours"].clone()
                    };
                }
                self.reset_view();
            }
            _ if scheduler
                && self.tab == Tab::Schedule
                && self.can_schedule()
                && !self.queues().is_empty() =>
            {
                self.schedule_action(verb, arg)
            }
            _ => {}
        }
        None
    }
    pub fn reply(&mut self, kind: &str, body: &Value) {
        // Follow membership while keeping the selected download by GUID.
        if self.visible() && matches!(kind, "job.event" | "jobs.snapshot") {
            let track = matches!(self.page, Page::Scheduler | Page::Files);
            let selected = track.then(|| self.files().get(self.file).map(|j| j["id"].clone()));
            if kind == "jobs.snapshot" {
                if let Some(jobs) = body["jobs"].as_array() {
                    self.jobs.clone_from(jobs);
                }
            } else if body["job"]["id"].is_string() {
                let job = &body["job"];
                if let Some(i) = self.jobs.iter().position(|j| j["id"] == job["id"]) {
                    if body["eventType"] == "removed" {
                        self.jobs.remove(i);
                    } else {
                        self.jobs[i] = job.clone();
                    }
                } else if body["eventType"] != "removed" {
                    self.jobs.push(job.clone());
                }
            }
            if let Some(selected) = selected {
                self.file = self
                    .files()
                    .iter()
                    .position(|j| Some(&j["id"]) == selected.as_ref())
                    .unwrap_or(usize::MAX);
            }
            return;
        }
        let Some((command, _)) = &self.pending else {
            return;
        };
        let moved = command == "job.moveToQueue";
        let expected = if moved {
            "job.actionResult"
        } else {
            "settings.result"
        };
        if kind != expected && kind != command && kind != "error" && kind != "protocol.error" {
            return;
        }
        let (_, request) = self.pending.take().unwrap();
        if body["ok"] != true || kind.ends_with("error") {
            let error = body["error"]
                .as_str()
                .unwrap_or("Save failed. Reopen to refresh.");
            if moved {
                let rejected = kind == expected
                    && body["ok"] == false
                    && (body["job"].is_null() || body["job"]["id"] == request["jobId"]);
                self.move_failed(request, error, rejected, kind.ends_with("error"));
            } else if self.batch.failed() {
                self.after_failure(true);
                self.notice = format!("{error} {}", self.notice);
            } else {
                self.failure(error);
            }
            return;
        }
        if moved {
            let job = &body["job"];
            if job["id"] != request["jobId"]
                || (request["detach"] == true && job["isQueued"] != false)
                || (request["detach"] != true
                    && (job["queueId"] != request["queueId"] || job["isQueued"] != true))
            {
                self.move_failed(request, files::UNCLEAR, false, false);
                return;
            }
            if let Some(j) = self.jobs.iter_mut().find(|j| j["id"] == job["id"]) {
                *j = job.clone();
            }
            if let Some(order) = self.orders.get_mut(&number(&request["expectedQueueId"])) {
                order.retain(|id| id != text(&request["jobId"]));
            }
            if let Some(dest) = request["queueId"].as_i64()
                && let Some(order) = self.orders.get_mut(&dest)
            {
                order.push(text(&request["jobId"]).to_owned());
            }
            self.moves.pop_front();
        } else {
            let settings = &body["settings"];
            if !settings["queues"].is_array() {
                self.failure("Missing settings. Reopen to refresh.");
                return;
            }
            let mut selected = self.q()["id"].clone();
            if request["action"] == "delete" {
                selected = request["moveContentsToQueueId"].clone();
                for job in &mut self.jobs {
                    if job["queueId"] == request["queueId"] {
                        job["queueId"] = selected.clone();
                    }
                }
            } else if request["action"] == "create" {
                if let Some(q) = list(&settings["queues"]).iter().find(|q| {
                    !self
                        .queues()
                        .iter()
                        .any(|old| old["generation"] == q["generation"])
                }) {
                    selected = q["id"].clone();
                }
            } else if request["action"] == "reorderfiles" {
                self.orders.remove(&number(&request["queueId"]));
            }
            if self.dirty()
                && !self.orders.is_empty()
                && self.orders.keys().any(|id| {
                    let current = list(&settings["queues"]).iter().find(|q| q["id"] == *id);
                    self.queues()
                        .iter()
                        .find(|q| q["id"] == *id)
                        .is_none_or(|old| {
                            current.is_none_or(|new| new["generation"] != old["generation"])
                        })
                })
            {
                self.applied += 1;
                self.failure("Queue replaced. Close and reopen.");
                return;
            }
            // A chained reorder may complete after another queue refused a move.
            // Loading the reply must not select the first row for the user's retry.
            let retry = self.choose_destination.then(|| {
                (
                    self.q()["generation"].clone(),
                    self.files().get(self.file).map(|j| j["id"].clone()),
                )
            });
            self.load(settings.clone(), &selected);
            if let Some((generation, id)) = retry {
                self.file = self
                    .files()
                    .iter()
                    .position(|j| {
                        self.q()["generation"] == generation && Some(&j["id"]) == id.as_ref()
                    })
                    .unwrap_or(usize::MAX);
            }
            if self.page == Page::Edit {
                self.original_editor = self.editor.clone();
            }
        }
        if self.batch.failed() {
            self.applied += 1;
            self.after_failure(false);
            return;
        }
        self.continuing = self.dirty();
        if self.continuing {
            self.applied += 1;
        } else {
            self.applied = 0;
            self.page = self.parent;
            // Once the draft is committed a replaced source may be loaded.
            self.choose_destination = false;
            self.refresh_after_moves();
            self.reset_view();
        }
        self.notice = if self.continuing {
            "More changes to save."
        } else {
            "Saved"
        }
        .into();
    }
}
