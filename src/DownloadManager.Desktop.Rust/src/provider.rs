//! My TorBox. All I/O, including the destination picker, belongs to the shell.
mod local;
#[cfg(test)]
mod tests;
pub(crate) mod tree;
mod view;
mod waiting;
use crate::field_input::FieldInput;
use mdshared_ui::{
    gfx::Rect,
    host::{Cx, Event},
    keys::{KeyName, Mods},
    textfield::{FieldArea, FieldOutcome, TextField},
};
use serde_json::{Value, json};
use tree::Tree;
use waiting::Waiting;

type Request = Option<(String, Value)>;
const KINDS: [&str; 3] = ["torrents", "webdl", "usenet"];
const TABS: [&str; 3] = ["Torrents", "Web Downloads", "Usenet"];
const COLUMNS: [&str; 7] = [
    "name",
    "kind",
    "stage",
    "size",
    "fileCount",
    "createdAt",
    "expiresAt",
];
const QUERY: usize = 0;
const DEST: usize = 1;
const SEARCH: usize = 2;
const PASSWORD: usize = 3;

/// The shell owns the notice while the download list is visible.
pub struct Added {
    pub job_id: String,
    pub message: String,
    kind: String,
    item: String,
}
impl Added {
    pub fn back(&self) -> String {
        format!("provider:item:{}:{}", self.kind, self.item)
    }
}

/// Resolve a waiting row, package or local file selection to one catalog item.
pub fn catalog_job<'a>(ids: &[String], jobs: &'a [Value], groups: &[Value]) -> Option<&'a str> {
    let mut found = None;
    for id in ids {
        let job = jobs.iter().find(|j| {
            torbox(j)
                && j["state"] != "removed"
                && !text(j, "itemId").is_empty()
                && (j["id"] == id.as_str()
                    || groups.iter().any(|g| {
                        !text(g, "id").is_empty()
                            && g["id"] == j["packageId"]
                            && (g["id"] == id.as_str()
                                || list(g, "jobIds").iter().any(|x| x == id.as_str()))
                    }))
        })?;
        let key = job["id"].as_str().filter(|s| !s.is_empty())?;
        if found.is_some_and(|old| old != key) {
            return None;
        }
        found = Some(key);
    }
    found
}

pub fn list_targets(id: &str, jobs: &[Value], groups: &[Value]) -> Vec<String> {
    let Some(job) = jobs
        .iter()
        .find(|j| torbox(j) && j["id"] == id && j["state"] != "removed")
    else {
        return vec![];
    };
    if let Some(group) = groups
        .iter()
        .find(|g| !text(g, "id").is_empty() && g["id"] == job["packageId"])
    {
        let members: Vec<_> = list(group, "jobIds")
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
        if !members.is_empty() {
            return members;
        }
    }
    if job["state"] == "localStarted" {
        vec![]
    } else {
        vec![id.into()]
    }
}

fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}
fn list<'a>(v: &'a Value, k: &str) -> &'a [Value] {
    v[k].as_array().map_or(&[], Vec::as_slice)
}
fn torbox(v: &Value) -> bool {
    text(v, "provider").eq_ignore_ascii_case("torbox")
}
fn valid_delete(job: &Value, dequeue: bool) -> bool {
    !text(job, "id").is_empty()
        && KINDS.contains(&text(job, "kind"))
        && if dequeue {
            job["itemId"].is_null() || job["itemId"] == ""
        } else {
            !text(job, "itemId").trim().is_empty()
        }
}
fn guarded_delete(job: &Value, dequeue: bool) -> Option<Value> {
    let id = text(job, "id");
    let kind = text(job, "kind");
    let item = text(job, "itemId");
    if !valid_delete(job, dequeue) {
        return None;
    }
    Some(json!({"jobId":id,"confirmed":true,"expectedItemId":item,
        "expectedItemKind":kind,"dequeueOnly":dequeue}))
}
fn failed(item: &Value) -> bool {
    item["stage"] == "failed" || !text(item, "error").trim().is_empty()
}
fn checkable(job: &Value) -> bool {
    torbox(job)
        && job["heldForApproval"] != true
        && matches!(
            text(job, "state"),
            "intended" | "submissionUnknown" | "waiting" | "blocked" | "awaitingSelection"
        )
}
fn on_list(job: &Value) -> bool {
    !matches!(text(job, "state"), "removed" | "failed")
}
fn bytes(value: &Value) -> String {
    let Some(mut n) = value.as_f64() else {
        return "—".into();
    };
    for unit in ["B", "KB", "MB", "GB", "TB", "PB"] {
        if n < 1024. {
            return if unit == "B" {
                format!("{n:.0} B")
            } else {
                format!("{n:.1} {unit}")
            };
        }
        n /= 1024.;
    }
    format!("{n:.1} EB")
}
fn status<'a>(item: &Value, job: Option<&'a Value>) -> &'a str {
    if let Some(j) = job.filter(|j| j["state"] != "failed") {
        return match text(j, "state") {
            "awaitingSelection" => "Select files",
            "localStarted" => j["status"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or("On list"),
            "blocked" => "Blocked",
            "submitting" => "Sending to TorBox",
            "submissionUnknown" => "Checking submission",
            "intended" if j["approvalNeeded"] == true => "Approval needed",
            _ if !text(j, "status").is_empty() => text(j, "status"),
            _ => "Waiting for TorBox",
        };
    }
    if failed(item) {
        return "Failed on TorBox";
    }
    match text(item, "stage") {
        "ready" if item["cached"] == true => "Cached on TorBox",
        "ready" => "Ready to download",
        "metadataPending" => "Waiting for file list",
        "processing" => "Processing on TorBox",
        "stalled" => "Stalled on TorBox",
        "queued" => "Queued on TorBox",
        _ => "Waiting for TorBox",
    }
}
#[derive(Default)]
struct Row {
    item: Value,
    tree: Tree,
}
impl Row {
    fn id(&self) -> &str {
        text(&self.item, "itemId")
    }
    fn name(&self) -> &str {
        self.item["name"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| self.id())
    }
}
#[derive(Default)]
struct Page {
    rows: Vec<Row>,
    selected: Option<usize>,
    offset: usize,
    more: bool,
    loaded: bool,
    complete: bool,
    scroll: f32,
    // None: ordinary browsing. Some: never substitute a different item for a deep link.
    target: Option<String>,
    reveal: bool,
    lookup: bool,
}
#[derive(Default)]
struct Editor {
    field: TextField,
    input: FieldInput,
    area: Option<FieldArea>,
}

#[derive(Default)]
struct ScrollBar {
    bar: crate::scrollbar::Bar,
    max: f32,
    page: f32,
}
impl ScrollBar {
    fn event(&mut self, event: &Event, offset: &mut f32) -> bool {
        self.bar.event(event, offset, self.max, self.page)
    }
}

#[derive(Default)]
pub struct Provider {
    detail_hidden: bool,
    page: bool,
    hosters: bool,
    tab: usize,
    pages: [Page; 3],
    jobs: Vec<Value>,
    removed_jobs: std::collections::HashSet<String>,
    local: local::Local,
    looking_up: bool,
    fields: [Editor; 4],
    waiting: Option<Waiting>,
    adding: Option<Added>,
    added: Option<Added>,
    focus: Option<usize>,
    filter: usize,
    pub table: crate::list::ProviderLayout,
    columns: bool,
    header: Option<Rect>,
    header_focus: Option<usize>,
    grips: Vec<(Rect, usize)>,
    resizing: Option<(usize, f32, f32)>,
    tree_rect: Option<Rect>,
    table_bar: ScrollBar,
    tree_bar: ScrollBar,
    modal_bar: ScrollBar,
    workspace: Option<Rect>,
    row_hits: Vec<(Rect, usize)>,
    menu: Option<(f32, f32)>,
    menu_rect: Option<Rect>,
    show_job: Option<String>,
    over_tree: bool,
    hosts: Vec<Value>,
    down: bool,
    hosts_scroll: f32,
    host_note: String,
    notice: String,
    pending: &'static str,
    offset: usize,
    confirm: Option<Value>,
    deleting: Option<String>,
    queue: i64,
    folders: Vec<String>,
    folder_menu: bool,
    folder_scroll: f32,
    destination_dirty: bool,
    caret: Option<Rect>,
    space: Option<Value>,
    server: bool,
    linux: bool,
    account: Value,
    after_account: bool,
    fresh: bool,
    watch: waiting::Watch,
    need_space: bool,
    unsupported: bool,
    removal_guard: bool,
}
impl Provider {
    pub fn visible(&self) -> bool {
        self.page || self.hosters || self.waiting.is_some()
    }
    pub fn caret(&self) -> Option<Rect> {
        self.caret
    }
    pub fn modal(&self) -> bool {
        self.columns
            || self.waiting.is_some()
            || self.hosters
            || self.confirm.is_some()
            || self.folder_menu
            || self.menu.is_some()
    }
    /// "Show in download list" hands the shell a RemoteJobDto.id.
    pub fn take_show_job(&mut self) -> Option<String> {
        self.show_job.take()
    }
    pub fn take_added(&mut self) -> Option<Added> {
        self.added.take()
    }
    pub(crate) fn set_detail_hidden(&mut self, hidden: bool) {
        if hidden && self.focus == Some(DEST) && self.page && !self.modal() {
            self.focus = None;
        }
        self.detail_hidden = hidden;
    }
    pub(crate) fn page_shortcuts(&self) -> bool {
        self.page && !self.modal() && self.focus.is_none()
    }
    pub fn showing_hosters(&self) -> bool {
        self.hosters
    }
    pub fn close(&mut self) {
        *self = Self {
            table: std::mem::take(&mut self.table),
            ..Self::default()
        }
    }
    pub fn open(&mut self, id: &str, hello: &Value, jobs: &[Value]) -> Request {
        if id == "torbox-hosters" && self.page {
            return self.action("provider.hosters");
        }
        self.close();
        self.hosters = id == "torbox-hosters";
        let target = id.strip_prefix("provider:");
        self.page = id == "torbox" || target.is_some();
        if !self.visible() {
            return None;
        }
        self.linux = hello["hostKind"] == "server" || hello["hostKind"] == "linux";
        self.server = (hello["managed"] == true || hello["hostKind"] == "server")
            && !list(hello, "capabilities").iter().any(|v| v == "folders");
        self.settings(&hello["settings"]);
        self.jobs = jobs
            .iter()
            .filter(|j| torbox(j) && j["state"] != "removed")
            .cloned()
            .collect();
        self.unsupported = hello["capabilities"].is_array()
            && !list(hello, "capabilities").iter().any(|c| c == "remote");
        self.removal_guard = list(hello, "capabilities")
            .iter()
            .any(|c| c == "remoteRemovalGuard");
        if self.unsupported {
            self.notice = "This Host does not offer TorBox.".into();
            self.host_note = self.notice.clone();
            return None;
        }
        if let Some(spec) = target.and_then(|s| s.strip_prefix("waiting:")) {
            self.page = false;
            return self.open_waiting(spec);
        }
        if self.hosters {
            return self.read_account(false);
        }
        if let Some((kind, item)) = target
            .and_then(|s| s.strip_prefix("item:"))
            .and_then(|s| s.split_once(':'))
        {
            self.tab = KINDS.iter().position(|k| *k == kind)?;
            self.pages[self.tab].target = Some(format!("item:{item}"));
        } else if let Some(id) = target {
            let job = self
                .jobs
                .iter()
                .find(|j| !id.is_empty() && text(j, "id") == id);
            let Some(tab) = job.and_then(|j| KINDS.iter().position(|k| *k == text(j, "kind")))
            else {
                self.pages[0].target = Some(String::new());
                self.notice="This TorBox job is no longer available. Refresh the download list or choose a category.".into();
                return None;
            };
            self.tab = tab;
            self.pages[tab].target = Some(id.to_owned());
        }
        self.read_account(false)
    }
    fn read_account(&mut self, fresh: bool) -> Request {
        self.after_account = false;
        self.fresh = fresh;
        self.request(
            "remote.account.get",
            json!({"provider":"torbox","refresh":fresh}),
        )
    }
    fn capable(&self, capability: &str) -> bool {
        self.account["hasKey"] == true
            && self.account["keyUnreadable"] != true
            && list(&self.account, "capabilities").iter().any(|c| {
                c.as_str()
                    .is_some_and(|s| s.eq_ignore_ascii_case(capability))
            })
    }
    fn available(&self, tab: usize) -> bool {
        self.capable("catalog")
            && list(&self.account, "itemKinds")
                .iter()
                .any(|k| k == KINDS[tab])
    }
    pub(crate) fn catalog_count(&self) -> Option<usize> {
        let kinds = list(&self.account, "itemKinds");
        if kinds.is_empty() || kinds.iter().any(|k| !KINDS.iter().any(|known| k == *known)) {
            return None;
        }
        let mut count = 0;
        for (i, page) in self.pages.iter().enumerate() {
            if kinds.iter().any(|k| k == KINDS[i]) {
                if !self.available(i) || !page.complete {
                    return None;
                }
                count += page.rows.len();
            }
        }
        Some(count)
    }
    fn apply_account(&mut self, body: &Value) {
        self.account = list(body, "accounts")
            .iter()
            .find(|a| torbox(a))
            .cloned()
            .unwrap_or_default();
        for i in 0..KINDS.len() {
            if !self.available(i) {
                let target = self.pages[i].target.take();
                self.pages[i] = Page {
                    target,
                    ..Default::default()
                };
            }
        }
        let problem = if self.account["hasKey"] != true || self.account["keyUnreadable"] == true {
            "No usable TorBox API key. Add one in Options → TorBox account."
        } else if self.hosters {
            if self.capable("hosterList") {
                self.after_account = true;
                return;
            }
            "This account does not offer a host list."
        } else if self.available(self.tab) {
            self.after_account = true;
            return;
        } else if self.current().target.is_some() {
            "This category is unavailable for this account. Choose another category."
        } else if let Some(tab) = (0..KINDS.len()).find(|&i| self.available(i)) {
            self.tab = tab;
            self.after_account = true;
            return;
        } else {
            "This account does not offer a supported catalog."
        };
        self.notice = problem.into();
        self.host_note = problem.into();
    }
    fn settings(&mut self, s: &Value) {
        self.local.groups(&s["downloadGroups"]);
        self.queue = s["defaultQueueId"].as_i64().unwrap_or(0);
        self.folders.clear();
        for path in [
            text(s, "lastDestinationDirectory"),
            text(s, "defaultDownloadDirectory"),
        ]
        .into_iter()
        .chain(list(s, "favoriteFolders").iter().map(|f| text(f, "path")))
        {
            if !path.is_empty() && !self.folders.iter().any(|v| v == path) {
                self.folders.push(path.into())
            }
        }
        if !self.destination_dirty
            && let Some(first) = self.folders.first()
        {
            self.fields[DEST].field.set_text(first);
            self.need_space = true;
        }
    }
    fn request(&mut self, kind: &'static str, body: Value) -> Request {
        self.pending = kind;
        Some((kind.to_owned(), body))
    }
    fn load(&mut self, more: bool, fresh: bool) -> Request {
        if !self.available(self.tab) {
            return None;
        }
        self.notice.clear();
        self.looking_up = false;
        self.pages[self.tab].lookup = false;
        self.offset = if more { self.current().offset } else { 0 };
        self.request("remote.item.get",json!({"provider":"torbox","kind":KINDS[self.tab],"includeFiles":true,"fresh":fresh,"offset":self.offset,"limit":50}))
    }
    fn current(&self) -> &Page {
        &self.pages[self.tab]
    }
    fn row(&self) -> Option<&Row> {
        self.current().rows.get(self.current().selected?)
    }
    fn target_item(&self) -> Option<&str> {
        let id = self.current().target.as_deref().filter(|s| !s.is_empty())?;
        if let Some(item) = id.strip_prefix("item:") {
            return Some(item);
        }
        self.jobs
            .iter()
            .find(|j| {
                text(j, "id") == id && j["kind"] == KINDS[self.tab] && j["state"] != "removed"
            })
            .map(|j| text(j, "itemId"))
            .filter(|s| !s.trim().is_empty())
    }
    fn target_note(&self) -> &'static str {
        let Some(id) = self.current().target.as_deref() else {
            return "";
        };
        if self.row().is_some() {
            return "";
        }
        if id.starts_with("item:") {
            return "The added item isn't in this view. Clear filters or refresh.";
        }
        if id.is_empty()
            || !self
                .jobs
                .iter()
                .any(|j| j["id"] == id && j["state"] != "removed" && j["kind"] == KINDS[self.tab])
        {
            "This TorBox job is no longer available. Refresh the download list or select an item."
        } else if self.target_item().is_none() {
            "TorBox has not assigned an item yet. Check now or refresh after submission."
        } else if self.current().more {
            "This item is not shown. Load more, clear filters or refresh to try again."
        } else {
            "This item is not in the current TorBox list. Clear filters or refresh to try again."
        }
    }
    fn local_status(&self, item: &Value) -> String {
        let job = self.job(item);
        job.and_then(|j| self.local.progress(j))
            .map_or_else(|| status(item, job).to_owned(), |p| p.status)
    }
    fn job(&self, item: &Value) -> Option<&Value> {
        self.jobs
            .iter()
            .filter(|j| {
                torbox(j)
                    && j["state"] != "removed"
                    && j["kind"] == item["kind"]
                    && j["itemId"] == item["itemId"]
            })
            .max_by_key(|j| (j["state"] != "failed", text(j, "updatedAt")))
    }
    fn locked(&self) -> Option<&Value> {
        self.job(&self.row()?.item)
            .filter(|j| j["state"] != "failed")
    }
    fn destination(&self) -> &str {
        self.locked().map_or_else(
            || self.fields[DEST].field.text().trim(),
            |j| text(j, "destination"),
        )
    }
    fn matches(&self, row: &Row, needle: &str) -> bool {
        (match self.filter {
            1 => row.item["cached"] == true,
            2 => self.job(&row.item).is_some_and(on_list),
            _ => true,
        }) && (needle.is_empty() || row.name().to_lowercase().contains(needle))
    }
    fn visible_rows(&self) -> Vec<usize> {
        let needle = self.fields[QUERY].field.text().trim().to_lowercase();
        let rows = &self.current().rows;
        let mut indices: Vec<_> = rows
            .iter()
            .enumerate()
            .filter_map(|(i, r)| self.matches(r, &needle).then_some(i))
            .collect();
        if let Some((col, desc)) = self.table.sort {
            let key = COLUMNS[col];
            indices.sort_by(|&a, &b| {
                let (a, b) = (&rows[a].item, &rows[b].item);
                if a[key].is_null() != b[key].is_null() {
                    return a[key].is_null().cmp(&b[key].is_null());
                }
                let order = match col {
                    2 => self.local_status(a).cmp(&self.local_status(b)),
                    3 | 4 => a[key].as_i64().cmp(&b[key].as_i64()),
                    _ => text(a, key)
                        .to_lowercase()
                        .cmp(&text(b, key).to_lowercase()),
                };
                if desc { order.reverse() } else { order }
            });
        }
        indices
    }
    fn reconcile(&mut self) {
        self.menu = None;
        self.folder_menu = false;
        let indices = self.visible_rows();
        let target = self.target_item().and_then(|id| {
            indices
                .iter()
                .copied()
                .find(|&i| self.current().rows[i].id() == id)
        });
        let page = &mut self.pages[self.tab];
        if page.target.is_some() {
            page.reveal |= target.is_some() && page.selected != target;
            page.selected = target;
        } else if !page.selected.is_some_and(|i| indices.contains(&i)) {
            page.selected = indices.first().copied()
        }
        self.need_space = true;
    }
    fn can_delete(&self) -> bool {
        self.row().is_some_and(|row| {
            self.job(&row.item)
                .is_none_or(|job| self.removal_guard && valid_delete(job, false))
        })
    }
    fn delete_target(&self) -> Option<Value> {
        let row = self.row()?;
        if let Some(job) = self.job(&row.item) {
            if !self.removal_guard {
                return None;
            }
            return guarded_delete(job, false);
        }
        Some(json!({"provider":"torbox","kind":KINDS[self.tab],"itemId":row.id(),"confirmed":true}))
    }
    fn download(&mut self, all: bool) -> Request {
        let row = self.row()?;
        if failed(&row.item) {
            return None;
        }
        let chosen = row.tree.chosen();
        if !all && chosen.is_empty() {
            return None;
        }
        let ids = (!all).then_some(chosen);
        let count = if all {
            row.tree.selectable
        } else {
            ids.as_ref()?.len()
        };
        let files = match count {
            0 => "all files".into(),
            1 => "1 file".into(),
            n => format!("{n} files"),
        };
        let notice = Added {
            job_id: self.locked().map_or("", |j| text(j, "id")).into(),
            message: format!("Added {files} from {}", row.name()),
            kind: KINDS[self.tab].into(),
            item: row.id().into(),
        };
        if let Some(job) = self.locked() {
            let body = json!({"jobId":job["id"],"all":all,"fileIds":ids});
            self.adding = Some(notice);
            return self.request("remote.select", body);
        }
        let dest = self.destination();
        if !dest.is_empty()
            && !(if self.linux {
                dest.starts_with('/')
            } else {
                std::path::Path::new(dest).is_absolute()
            })
        {
            self.notice = "Enter a full folder path or leave it empty for the default.".into();
            return None;
        }
        let body = json!({"provider":"torbox","itemKind":KINDS[self.tab],"itemId":row.id(),"destination":(!dest.is_empty()).then_some(dest),"queueId":self.queue,"startMode":"startNow","selection":if all{"all"}else{"chosen"},"fileIds":ids});
        self.adding = Some(notice);
        self.request("remote.add", body)
    }
    fn space(&mut self) -> Request {
        self.need_space = false;
        let path = self.destination();
        if path.is_empty() {
            return None;
        }
        self.request("folders.space", json!({"paths":[path]}))
    }
    pub fn action(&mut self, id: &str) -> Request {
        let id = id.strip_prefix("provider.")?;
        if !self.visible() {
            return None;
        }
        if self.waiting.is_some() {
            return self.waiting_action(id);
        }
        if id == "close" || id == "cancel" {
            if std::mem::take(&mut self.columns) {
                return None;
            }
            if self.menu.take().is_some() {
                return None;
            }
            if std::mem::take(&mut self.folder_menu) {
                return None;
            }
            if self.confirm.take().is_none() {
                if self.hosters && self.page {
                    self.hosters = false;
                    self.focus = None
                } else {
                    self.close()
                }
            }
            return None;
        }
        if self.unsupported {
            return None;
        }
        let (cmd, arg) = id.split_once(':').unwrap_or((id, ""));
        let index = || arg.parse::<usize>().ok();
        if self.columns {
            match cmd {
                "column" => self.table.toggle(index()?),
                "reset" => self.table.reset_column(index()?),
                _ => {}
            }
            return None;
        }
        if self.folder_menu {
            if cmd == "pick" && self.locked().is_none() {
                let path = self.folders.get(index()?)?;
                self.fields[DEST].field.set_text(path);
                self.destination_dirty = true;
                self.folder_menu = false;
                return self.space();
            }
            return None;
        }
        if self.confirm.is_some() {
            if id == "confirm"
                && let Some(target) = self.confirm.take()
                && Some(&target) == self.delete_target().as_ref()
            {
                self.deleting = Some(self.row()?.id().to_owned());
                return self.request("remote.deleteRemote", target);
            }
            return None;
        }
        if id == "next" {
            if !self.pending.is_empty() || self.menu.is_some() {
                return None;
            }
            if std::mem::take(&mut self.after_account) {
                if self.hosters && self.capable("hosterList") {
                    return self.request("remote.hosters", json!({}));
                }
                return self.load(false, self.fresh);
            }
            if self.hosters || !self.available(self.tab) {
                return None;
            }
            // A full first page may not contain the requested item. Fetch it
            // directly once without advancing the catalog's pagination offset.
            if std::mem::take(&mut self.pages[self.tab].lookup)
                && self.row().is_none()
                && let Some(id) = self.target_item().map(str::to_owned)
            {
                self.looking_up = true;
                return self.request(
                    "remote.item.get",
                    json!({"provider":"torbox","kind":KINDS[self.tab],"itemId":id}),
                );
            }
            if self.need_space
                && self
                    .space
                    .as_ref()
                    .is_none_or(|s| text(s, "path") != self.destination())
            {
                return self.space();
            }
            return None;
        }
        self.focus = None;
        self.header_focus = None;
        self.menu = None;
        if self.hosters {
            match cmd {
                "search" => self.focus = Some(SEARCH),
                "down" => {
                    self.down = !self.down;
                    self.hosts_scroll = 0.
                }
                "reload" if self.pending.is_empty() => {
                    if !self.capable("hosterList") {
                        return self.read_account(false);
                    }
                    return self.request("remote.hosters", json!({}));
                }
                _ => {}
            }
            return None;
        }
        if !self.pending.is_empty() {
            return None;
        }
        match cmd {
            "choose" => {
                self.over_tree = true;
            }
            "copy" => {
                let name = self.row()?.name();
                self.notice = if mdshared_ui::platform::set_clipboard_text(name) {
                    "Name copied."
                } else {
                    "Clipboard unavailable."
                }
                .into();
            }
            "show" => {
                let id = if arg.is_empty() {
                    text(self.locked()?, "id")
                } else {
                    // A badge belongs to the painted job, not the current selection.
                    self.visible_rows().into_iter().find_map(|i| {
                        let job = self.job(&self.current().rows[i].item)?;
                        (on_list(job) && job["id"] == arg).then_some(arg)
                    })?
                };
                if id.is_empty() {
                    return None;
                }
                let id = id.to_owned();
                self.close();
                self.show_job = Some(id);
            }
            "query" => self.focus = Some(QUERY),
            "destination" if self.locked().is_none() => self.focus = Some(DEST),
            "hosters" if self.capable("hosterList") => {
                self.hosters = true;
                return self.request("remote.hosters", json!({}));
            }
            "refresh" => return self.read_account(true),
            "more" if self.current().more => return self.load(true, false),
            "tab" => {
                self.tab = index().filter(|i| *i < KINDS.len() && self.available(*i))?;
                self.notice.clear();
                self.reconcile();
                if !self.current().loaded {
                    return self.load(false, false);
                }
            }
            "filter" => {
                self.filter = index().filter(|i| *i < 3)?;
                self.pages[self.tab].scroll = 0.;
                self.reconcile()
            }
            "columns" => self.columns = true,
            "sort" => {
                let col = index().filter(|i| self.table.visible(*i))?;
                self.header_focus = Some(col);
                self.table.sort = Some((col, self.table.sort == Some((col, false))));
                self.pages[self.tab].scroll = 0.
            }
            "row" => {
                let i = index().filter(|i| self.visible_rows().contains(i))?;
                self.pages[self.tab].target = None;
                self.pages[self.tab].selected = Some(i);
                self.notice.clear();
                self.need_space = true;
            }
            "all" | "none" | "tick" | "fold" => {
                let i = self.current().selected?;
                self.pages[self.tab].rows[i].tree.action(cmd, index());
            }
            "check" if self.jobs.iter().any(checkable) => {
                let body = self
                    .row()
                    .and_then(|r| self.job(&r.item))
                    .filter(|j| checkable(j))
                    .map_or_else(
                        || json!({"provider":"torbox"}),
                        |j| json!({"jobId":j["id"]}),
                    );
                return self.request("remote.checkNow", body);
            }
            "browse" if self.locked().is_none() && !self.server => {
                return self.request("host.pickFolder", json!({"initialPath":self.destination()}));
            }
            "space" => return self.space(),
            "folder" if self.locked().is_none() && !self.folders.is_empty() => {
                self.folder_menu = true;
                self.folder_scroll = 0.;
            }
            "selected" | "download" => return self.download(cmd == "download"),
            "delete" => self.confirm = self.delete_target(),
            _ => {}
        }
        None
    }
    fn apply_page(&mut self, body: &Value) {
        let lookup = std::mem::take(&mut self.looking_up);
        let target = self.target_item().map(str::to_owned);
        let page = &mut self.pages[self.tab];
        let selected = page
            .selected
            .and_then(|i| page.rows.get(i))
            .map(|r| r.id().to_owned());
        let items = list(body, "items");
        let mut old = std::collections::HashMap::new();
        if self.offset == 0 && !lookup {
            for row in page.rows.drain(..) {
                old.insert(row.id().to_owned(), row.tree);
            }
        }
        for item in items {
            let id = text(item, "itemId");
            if lookup && target.as_deref() != Some(id) {
                continue;
            }
            if !torbox(item) || item["kind"] != KINDS[self.tab] || id.is_empty() {
                continue;
            }
            let slot = page.rows.iter().position(|r| r.id() == id);
            let previous = slot.map(|i| &page.rows[i].tree).or_else(|| old.get(id));
            let row = Row {
                item: item.clone(),
                tree: Tree::new(list(item, "files"), previous),
            };
            if let Some(i) = slot {
                page.rows[i] = row
            } else {
                page.rows.push(row)
            }
        }
        page.selected = page
            .rows
            .iter()
            .position(|r| Some(r.id()) == selected.as_deref());
        page.loaded = true;
        if !lookup {
            page.more = body["hasMore"] == true && !items.is_empty();
            page.offset = self.offset + items.len();
            page.complete = body["hasMore"] == false
                && body["items"].is_array()
                && page.offset == page.rows.len();
            page.lookup = self.offset == 0 && page.more && target.is_some();
            page.reveal = page.target.is_some();
        }
        self.reconcile();
    }
    fn remove_job(&mut self, id: &str) {
        if !id.is_empty() {
            self.removed_jobs.insert(id.to_owned());
            self.jobs.retain(|j| j["id"] != id);
        }
    }
    fn update_job(&mut self, job: &Value) {
        let id = text(job, "id");
        if !torbox(job) || id.is_empty() || self.removed_jobs.contains(id) {
            return;
        }
        if job["state"] == "removed" {
            self.remove_job(id);
        } else if let Some(old) = self.jobs.iter_mut().find(|j| j["id"] == id) {
            let time = |j: &Value| crate::list::timestamp(text(j, "updatedAt"));
            if time(job).zip(time(old)).is_some_and(|(new, old)| new < old) {
                return;
            }
            *old = job.clone();
        } else {
            self.jobs.push(job.clone())
        }
    }
    pub fn reply(&mut self, kind: &str, body: &Value) {
        if !self.visible() {
            return;
        }
        let kind = match kind {
            "remote.item.result" => "remote.item.get",
            "remote.account.result" => "remote.account.get",
            "remote.hostersResult" => "remote.hosters",
            "remote.addResult" => "remote.add",
            "remote.filesResult" => "remote.files",
            "remote.actionResult"
                if matches!(
                    self.pending,
                    "remote.select"
                        | "remote.checkNow"
                        | "remote.deleteRemote"
                        | "remote.retry"
                        | "remote.remove"
                        | "remote.startQueued"
                ) =>
            {
                self.pending
            }
            "host.folderPicked" => "host.pickFolder",
            "folders.spaceResult" => "folders.space",
            k => k,
        };
        match kind {
            "job.event" => {
                self.local
                    .update(&body["job"], body["eventType"] == "removed");
                return;
            }
            "groups.changed" => {
                self.local.groups(body);
                return;
            }
            "remote.list" | "remote.listResult"
                if body["ok"] != false && body["jobs"].is_array() =>
            {
                let jobs = list(body, "jobs");
                let ids: std::collections::HashSet<_> = jobs
                    .iter()
                    .filter(|j| torbox(j))
                    .map(|j| text(j, "id"))
                    .collect();
                self.jobs.retain(|j| ids.contains(text(j, "id")));
                for job in jobs {
                    self.update_job(job);
                }
                self.reconcile();
                return;
            }
            "remote.changed" => {
                if torbox(&body["account"]) && body["change"] == "account" {
                    self.close();
                    return;
                }
                if body["change"] == "removed" {
                    self.remove_job(text(body, "jobId"))
                } else {
                    self.update_job(&body["job"])
                }
                self.reconcile();
                return;
            }
            "settings.changed" | "jobs.snapshot" => {
                if kind == "jobs.snapshot" {
                    self.local.snapshot(body)
                }
                if kind == "settings.changed" || body["settings"].is_object() {
                    self.folder_menu = false;
                    self.settings(body.get("settings").unwrap_or(body));
                }
                return;
            }
            _ => {}
        }
        if kind != self.pending || kind.is_empty() {
            return;
        }
        // The same reply type serves every tab, page and single-item lookup.
        // An older page must not consume the outstanding request.
        if kind == "remote.item.get" && body["ok"] == true {
            let items = list(body, "items");
            let offset = if self.looking_up { 0 } else { self.offset };
            if body["offset"].as_u64().is_some_and(|n| n != offset as u64)
                || (!items.is_empty()
                    && !items
                        .iter()
                        .any(|item| torbox(item) && item["kind"] == KINDS[self.tab]))
            {
                return;
            }
        }
        self.pending = "";
        if self.waiting.is_some() {
            self.waiting_reply(kind, body);
            return;
        }
        if body["ok"] != true {
            if kind == "remote.account.get" {
                self.apply_account(&Value::Null);
            }
            self.adding = None;
            self.looking_up = false;
            if body["cancelled"] == true {
                return;
            }
            let err = body["error"]
                .as_str()
                .or(body["message"].as_str())
                .unwrap_or("No confirmation from the Host. Check the list before trying again.");
            if self.hosters {
                self.host_note = err.into()
            } else {
                self.notice = err.into()
            }
            return;
        }
        match kind {
            "remote.item.get" => self.apply_page(body),
            "remote.account.get" => self.apply_account(body),
            "remote.hosters" => {
                self.hosts = list(body, "hosters").to_vec();
                self.host_note = format!("{}  {}", text(body, "problem"), text(body, "fetchedAt"));
                self.hosts_scroll = 0.;
            }
            "host.pickFolder" => {
                if let Some(path) = body["path"].as_str() {
                    self.fields[DEST].field.set_text(path);
                    self.destination_dirty = true;
                    self.need_space = true;
                }
            }
            "folders.space" => self.space = list(body, "folders").first().cloned(),
            "remote.deleteRemote" => {
                if let Some(id) = self.deleting.take()
                    && let Some(i) = self.current().rows.iter().position(|r| r.id() == id)
                {
                    let page = &mut self.pages[self.tab];
                    let row = page.rows.remove(i);
                    page.offset = page.offset.saturating_sub(1);
                    self.jobs.retain(|j| {
                        j["itemId"] != row.item["itemId"] || j["kind"] != row.item["kind"]
                    });
                    self.notice = format!("Deleted {} from TorBox.", row.name());
                    self.reconcile();
                }
            }
            "remote.checkNow" => {
                self.update_job(&body["job"]);
                self.notice = "Checking TorBox now. Status updates when it answers.".into()
            }
            "remote.add" | "remote.select" => {
                let job = &body["job"];
                let Some(mut added) = self.adding.take() else {
                    return;
                };
                self.update_job(job);
                if !text(body, "note").is_empty() {
                    self.notice = text(body, "note").into()
                } else if matches!(text(job, "state"), "blocked" | "failed" | "removed")
                    || (kind == "remote.add" && text(job, "id").is_empty())
                {
                    self.notice = job["failureMessage"]
                        .as_str()
                        .unwrap_or("Download did not start. Check your list.")
                        .into()
                } else {
                    if kind == "remote.add" {
                        added.job_id = text(job, "id").into();
                    }
                    self.close();
                    self.added = Some(added);
                }
            }
            _ => {}
        }
    }
    pub fn scroll(&mut self, dy: f32) {
        if let Some(w) = &mut self.waiting {
            w.tree.scroll = (w.tree.scroll + dy).max(0.);
            return;
        }
        if self.confirm.is_some() || self.menu.is_some() || self.columns {
            return;
        }
        let offset = if self.folder_menu {
            &mut self.folder_scroll
        } else if self.hosters {
            &mut self.hosts_scroll
        } else if self.over_tree
            && let Some(i) = self.current().selected
        {
            &mut self.pages[self.tab].rows[i].tree.scroll
        } else {
            &mut self.pages[self.tab].scroll
        };
        *offset = (*offset + dy).max(0.);
    }
    fn header_key(&mut self, key: KeyName, mods: Mods, repeat: bool) -> bool {
        use KeyName::*;
        let Some(header) = self.header else {
            return false;
        };
        if self.modal() || self.unsupported || !self.pending.is_empty() {
            return false;
        }
        if mods.ctrl || mods.alt {
            return key == Delete && self.header_focus.is_some();
        }
        // The responsive layout can omit additional columns at narrow widths.
        let widths = self.table.widths(header.w);
        let mut visible = (0..widths.len()).filter(|&i| widths[i] > 0.);
        let Some(col) = self.header_focus else {
            if !matches!(key, Tab | F(6)) {
                return false;
            }
            self.header_focus = if mods.shift {
                visible.next_back()
            } else {
                visible.next()
            };
            self.focus = None;
            return true;
        };
        match key {
            Escape | F(6) | Down => self.header_focus = None,
            Left | Right if mods.shift => {
                self.table
                    .resize(col, header.w, if key == Left { -10. } else { 10. });
            }
            Home if mods.shift => self.table.reset_column(col),
            F(10) if mods.shift => self.columns = true,
            Home => self.header_focus = visible.next(),
            End => self.header_focus = visible.next_back(),
            Tab | Left | Right => {
                let back = key == Left || (key == Tab && mods.shift);
                let next = if back {
                    visible.rfind(|&i| i < col)
                } else {
                    visible.find(|&i| i > col)
                };
                if next.is_some() || key == Tab {
                    self.header_focus = next;
                }
            }
            Enter | Space if !repeat => {
                self.action(&format!("provider.sort:{col}"));
            }
            Delete | Enter | Space => {}
            _ => return false,
        }
        true
    }
    fn header_input(&mut self, event: &Event) -> bool {
        use mdshared_ui::host::Button;
        if matches!(event, Event::Press { .. }) && !self.modal() {
            self.header_focus = None;
        }
        match *event {
            Event::Key(ref k) => {
                return k
                    .name
                    .clone()
                    .is_some_and(|key| self.header_key(key, k.mods, k.repeat));
            }
            Event::Press {
                x,
                y,
                button,
                clicks,
            } if !self.modal()
                && self.pending.is_empty()
                && self.header.is_some_and(|r| r.contains(x, y)) =>
            {
                if button == Button::Right {
                    self.focus = None;
                    self.columns = true;
                    return true;
                }
                if button == Button::Left
                    && let Some(&(_, col)) = self.grips.iter().find(|(r, _)| r.contains(x, y))
                {
                    self.focus = None;
                    self.header_focus = Some(col);
                    if clicks == 2 {
                        self.table.reset_column(col)
                    } else if let Some(header) = self.header {
                        self.resizing = Some((col, header.w, x))
                    }
                    return true;
                }
            }
            Event::PointerMove { x, .. } if let Some((col, width, last)) = self.resizing => {
                self.table.resize(col, width, x - last);
                self.resizing = Some((col, width, x));
                return true;
            }
            Event::Release {
                button: Button::Left,
                ..
            } => return self.resizing.take().is_some(),
            Event::Focus(false) | Event::Scale(_) | Event::PressLost { .. } => self.resizing = None,
            _ => {}
        }
        false
    }
    fn scroll_input(&mut self, event: &Event) -> bool {
        if self.resizing.is_some() || self.columns || self.menu.is_some() || self.confirm.is_some()
        {
            return false;
        }
        if let Some(w) = &mut self.waiting {
            return self.modal_bar.event(event, &mut w.tree.scroll);
        }
        if self.hosters {
            return self.modal_bar.event(event, &mut self.hosts_scroll);
        }
        if self.folder_menu {
            return self.modal_bar.event(event, &mut self.folder_scroll);
        }
        if let Event::PointerMove { x, y } = event {
            self.over_tree = self.tree_rect.is_some_and(|r| r.contains(*x, *y));
        }
        // Both bars need pointer moves when crossing directly between them.
        let page = &mut self.pages[self.tab];
        let table = self.table_bar.event(event, &mut page.scroll);
        let tree = page
            .selected
            .and_then(|i| page.rows.get_mut(i))
            .is_some_and(|row| self.tree_bar.event(event, &mut row.tree.scroll));
        table || tree
    }
    fn editor_enabled(&self, i: usize) -> bool {
        if self.columns || self.fields[i].area.is_none() {
            return false;
        }
        if let Some(w) = &self.waiting {
            return i == PASSWORD && w.mode == "password" && self.pending.is_empty();
        }
        self.visible()
            && i != PASSWORD
            && self.menu.is_none()
            && self.confirm.is_none()
            && !self.folder_menu
            && !matches!(
                self.pending,
                "remote.add" | "remote.select" | "remote.deleteRemote" | "host.pickFolder"
            )
            && self.hosters == (i == SEARCH)
            && (i != DEST || self.locked().is_none())
    }

    fn editor_event<M: 'static>(&mut self, cx: &mut Cx<'_, M>, i: usize, event: &Event) -> bool {
        let e = &mut self.fields[i];
        let Some(area) = e.area else { return false };
        let outcome = e.input.on_event(
            cx,
            &mut e.field,
            area,
            i == PASSWORD || self.focus == Some(i),
            event,
        );
        if outcome == FieldOutcome::Focus {
            self.focus = Some(i)
        }
        if outcome == FieldOutcome::Edited {
            match i {
                QUERY => {
                    self.pages[self.tab].scroll = 0.;
                    self.reconcile()
                }
                DEST => {
                    self.destination_dirty = true;
                    self.space = None;
                    self.need_space = true
                }
                SEARCH => self.hosts_scroll = 0.,
                _ => {}
            }
        }
        outcome.taken()
    }

    fn cancel_inactive_editors(&mut self, event: &Event) -> bool {
        let reset = matches!(
            event,
            Event::Focus(false) | Event::PressLost { .. } | Event::Scale(_)
        );
        let mut redraw = false;
        for i in 0..self.fields.len() {
            if reset || self.focus != Some(i) || !self.editor_enabled(i) {
                let e = &mut self.fields[i];
                redraw |= e.input.cancel() | e.field.set_preedit(None);
            }
        }
        redraw
    }

    pub fn input<M: 'static>(&mut self, cx: &mut Cx<'_, M>, event: &Event) -> bool {
        if self.cancel_inactive_editors(event) {
            cx.request_redraw_all();
        }
        if let Some(i) = self.focus
            && self.fields[i].input.menu_open()
        {
            // The shell scrolls the page on any unhandled wheel.
            return self.editor_event(cx, i, event) || matches!(event, Event::Wheel { .. });
        }
        if self.scroll_input(event) || self.header_input(event) {
            cx.request_redraw_all();
            return true;
        }
        if self.columns {
            return false;
        }
        if self.tree_input(event, cx.mods().ctrl) {
            cx.request_redraw_all();
            return true;
        }
        if self.waiting.is_some() {
            return self.editor_enabled(PASSWORD) && self.editor_event(cx, PASSWORD, event);
        }
        if let Event::Press { x, y, button, .. } = event {
            if self.menu.is_some() && !self.menu_rect.is_some_and(|r| r.contains(*x, *y)) {
                self.menu = None;
                cx.request_redraw_all();
                return true;
            }
            if !self.modal()
                && self.pending.is_empty()
                && matches!(button, mdshared_ui::host::Button::Right)
                && let Some(&(_, i)) = self.row_hits.iter().find(|(r, _)| r.contains(*x, *y))
                && self.current().rows.get(i).is_some()
            {
                self.pages[self.tab].target = None;
                self.pages[self.tab].selected = Some(i);
                self.focus = None;
                self.menu = Some((*x, *y));
                cx.request_redraw_all();
                return true;
            }
        }
        [QUERY, DEST, SEARCH]
            .into_iter()
            .any(|i| self.editor_enabled(i) && self.editor_event(cx, i, event))
    }
}

#[cfg(test)]
mod header_tests {
    use super::*;
    use KeyName::*;

    fn page(width: f32) -> Provider {
        Provider {
            page: true,
            header: Some(Rect::new(0., 0., width, 29.)),
            ..Default::default()
        }
    }

    #[test]
    fn only_the_active_provider_editor_keeps_its_menu_until_blur() {
        let mut p = page(900.);
        p.focus = Some(DEST);
        let mut gfx = mdshared_ui::gfx::Gfx::new();
        let area = mdshared_ui::controls::field::FramedField::new()
            .input_area(Rect::new(0., 0., 180., 30.), 1.);
        for i in [QUERY, DEST] {
            let e = &mut p.fields[i];
            e.area = Some(area);
            e.input.secondary_press(
                &mut e.field,
                &mut gfx,
                area,
                (10., 10.),
                std::time::Instant::now(),
            );
        }
        assert!(p.cancel_inactive_editors(&Event::PointerLeave));
        assert!(!p.fields[QUERY].input.menu_open());
        assert!(p.fields[DEST].input.menu_open());
        assert!(p.cancel_inactive_editors(&Event::Focus(false)));
        assert!(!p.fields[DEST].input.menu_open());
    }

    #[test]
    fn resize_reset_and_sort_keep_selected_item_and_file_choices() {
        let mut p = page(900.);
        p.apply_page(&json!({"items":[
            {"provider":"torbox","kind":"torrents","itemId":"a","size":20},
            {"provider":"torbox","kind":"torrents","itemId":"b","size":10,
             "files":[{"fileId":"1","relativePath":"a.zip","selectable":true}]}
        ]}));
        p.action("provider.row:1");
        p.action("provider.all");
        assert_eq!(p.row().unwrap().tree.chosen(), ["1"]);
        p.table.toggle(1);
        let plain = Mods::default();
        let shift = Mods {
            shift: true,
            ..plain
        };
        assert!(p.header_key(Tab, plain, false));
        assert!(p.header_key(Right, plain, false));
        assert_eq!(p.header_focus, Some(2));
        assert!(p.header_key(Tab, plain, false));
        let original = p.table.layout();
        assert!(p.header_key(Right, shift, false));
        assert_eq!(p.table.widths(900.)[3], 84.);
        assert!(p.header_key(Left, shift, true));
        assert_eq!(p.table.widths(900.)[3], 74.);
        assert!(p.header_key(Home, shift, false));
        assert_eq!(p.table.layout(), original);
        assert!(p.header_key(Enter, plain, false));
        assert!(p.header_key(Enter, plain, true));
        assert_eq!(p.visible_rows(), [1, 0]);
        assert!(p.header_key(Delete, shift, false));
        assert!(p.confirm.is_none() && p.pending.is_empty());
        assert_eq!(p.row().unwrap().id(), "b");
        assert_eq!(p.row().unwrap().tree.chosen(), ["1"]);
    }

    #[test]
    fn reverse_tab_skips_collapsed_headers_and_modal_owns_keys() {
        let mut p = page(300.);
        let shift = Mods {
            shift: true,
            ..Default::default()
        };
        assert!(p.header_key(Tab, shift, false));
        assert_eq!(p.header_focus, Some(2));
        assert!(p.header_key(F(10), shift, false));
        assert!(p.columns);
        assert!(!p.header_key(Right, shift, false));
        p.action("provider.cancel");
        assert!(p.header_key(Escape, Mods::default(), false));
        assert!(p.header_focus.is_none() && p.visible());
    }
}
