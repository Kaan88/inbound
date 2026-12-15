//! Snapshot-based commands. Screens owns request ID + dialog generation correlation;
//! this dialog additionally checks the expected result and returned target.
use crate::field_input::FieldInput;
use mdshared_ui::{controls::field::FramedField, gfx::Rect, textfield::EditKey};
use serde_json::{Value, json};
use std::collections::{HashSet, VecDeque};
use uuid::Uuid;
#[cfg(test)]
mod tests;
mod view;
type Request = (String, Value);

struct Editor {
    field: FramedField,
    input: FieldInput,
    rect: Rect,
}

#[derive(Default)]
pub struct JobTools {
    mode: &'static str,
    title: &'static str,
    note: String,
    error: String,
    blocked: bool,
    targets: Vec<Value>,
    groups: Vec<Value>,
    queues: Vec<Value>,
    choices: Vec<(String, Value)>,
    choice: usize,
    start: usize,
    fields: Vec<Editor>,
    server: bool,
    picker: bool,
    folders: Option<Value>,
    focus: String,
    order: Vec<String>,
    caret: Option<Rect>,
    remaining: VecDeque<Request>,
    pending: Option<Request>,
    keyboard: Option<Request>,
    sent: usize,
    failed: usize,
    category_failures: Vec<String>,
    review_source: Option<Value>,
    review_requested: bool,
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
fn items(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}
fn split(path: &str) -> Option<(&str, &str)> {
    let i = if path.starts_with('/') {
        path.rfind('/')
    } else {
        path.rfind(['\\', '/'])
    }?;
    let end = if i == 0 || (i == 2 && path.as_bytes()[1] == b':') {
        i + 1
    } else {
        i
    };
    Some((&path[..end], &path[i + 1..]))
}
fn target(folder: &str, name: &str) -> Result<String, &'static str> {
    let dir = folder.trim();
    let unix = dir.starts_with('/');
    let drive = dir.as_bytes();
    if !unix
        && !dir.starts_with("\\\\")
        && !(drive.len() >= 3
            && drive[0].is_ascii_alphabetic()
            && drive[1] == b':'
            && matches!(drive[2], b'/' | b'\\'))
    {
        return Err("Enter an absolute folder on the download host.");
    }
    if name.trim().is_empty()
        || matches!(name, "." | "..")
        || name.contains('/')
        || name.chars().any(char::is_control)
        || (!unix
            && (name.contains(['\\', ':', '*', '?', '"', '<', '>', '|'])
                || name.ends_with(['.', ' '])))
    {
        return Err("Enter a file name without a path.");
    }
    Ok(if unix {
        format!("{}/{name}", dir.trim_end_matches('/'))
    } else {
        format!("{}\\{name}", dir.trim_end_matches(['\\', '/']))
    })
}
fn suggested(name: &str) -> &str {
    let Some((stem, ext)) = name.rsplit_once('.') else {
        return name;
    };
    if ext.eq_ignore_ascii_case("rar")
        && let Some((base, part)) = stem.rsplit_once('.')
        && part
            .get(..4)
            .is_some_and(|s| s.eq_ignore_ascii_case("part"))
        && part.len() > 4
        && part[4..].bytes().all(|c| c.is_ascii_digit())
    {
        return base;
    }
    stem
}
pub(crate) fn queue<'a>(queues: &'a [Value], id: &Value) -> Option<&'a Value> {
    let mut found = queues.iter().filter(|q| q["id"] == *id);
    let q = found.next()?;
    (found.next().is_none()
        && id.as_u64()? <= i32::MAX as u64
        && !Uuid::parse_str(text(&q["generation"])).ok()?.is_nil())
    .then_some(q)
}

struct MatchedGroup<'a> {
    group: &'a Value,
    job_ids: Vec<&'a Value>,
}

struct PackagePlan<'a> {
    groups: Vec<MatchedGroup<'a>>,
    members: usize,
    total: usize,
}

fn has_capability(hello: &Value, key: &str) -> bool {
    items(&hello["capabilities"]).iter().any(|c| c == key)
}

fn validate_package_action<'j, 'g>(
    mode: &str,
    hello: &Value,
    jobs: impl IntoIterator<Item = &'j Value>,
    groups: &'g [Value],
) -> Result<PackagePlan<'g>, &'static str> {
    if !matches!(mode, "ungroup" | "renamePackage") {
        return Err("Select an action.");
    }
    if !has_capability(hello, "jobs") {
        return Err("This host does not offer download controls.");
    }
    let mut ids = HashSet::new();
    let mut total = 0usize;
    let mut has_torrent = false;
    for job in jobs {
        total += 1;
        let id = text(&job["id"]);
        if id.is_empty() || !ids.insert(id) {
            return Err("Refresh the selection before trying again.");
        }
        if !job["torrent"].is_null() {
            has_torrent = true;
        }
    }
    if total == 0 {
        return Err("Select a download first.");
    }
    if has_torrent {
        return Err("This action is unavailable for torrents.");
    }
    let mut members = HashSet::new();
    let mut matched = Vec::new();
    for group in groups {
        let selected: Vec<&'g Value> = items(&group["jobIds"])
            .iter()
            .filter(|id| ids.contains(text(id)))
            .collect();
        if selected.is_empty() {
            continue;
        }
        if text(&group["id"]).is_empty() || selected.iter().any(|id| !members.insert(text(id))) {
            return Err("Package membership changed. Refresh and try again.");
        }
        matched.push(MatchedGroup {
            group,
            job_ids: selected,
        });
    }
    if mode == "renamePackage" {
        if matched.len() != 1 || members.len() != total {
            return Err("Select downloads from a single package.");
        }
    } else if members.is_empty() {
        return Err("Select downloads that belong to a package.");
    }
    Ok(PackagePlan {
        groups: matched,
        members: members.len(),
        total,
    })
}

/// Validate whether `"ungroup"` or `"renamePackage"` is eligible for the selected
/// jobs, mirroring `JobTools::prepare` validation.
pub(crate) fn package_menu_eligibility<'a>(
    mode: &str,
    hello: &Value,
    jobs: impl IntoIterator<Item = &'a Value>,
    groups: &[Value],
) -> Result<bool, &'static str> {
    // An ungroup review also determines whether the entire selection can be renamed.
    validate_package_action(mode, hello, jobs, groups)
        .map(|plan| plan.groups.len() == 1 && plan.members == plan.total)
}
impl JobTools {
    pub(crate) fn offer_routes(&mut self, job: &Value) {
        if self.mode == "redownload"
            && !self.blocked
            && job["id"] == self.targets[0]["id"]
            && crate::add::clipboard_url(text(&job["url"]))
            && !text(&job["destinationDirectory"]).trim().is_empty()
            && job["remoteSource"].is_null()
        {
            self.review_source = Some(json!({"id":job["id"],"url":job["url"],
                "destinationDirectory":job["destinationDirectory"],"state":job["state"]}));
        }
    }

    pub(crate) fn take_review(&mut self) -> Option<Value> {
        if !std::mem::take(&mut self.review_requested) {
            return None;
        }
        let source = self.review_source.take()?;
        *self = Self::default();
        Some(source)
    }
    pub fn visible(&self) -> bool {
        !self.mode.is_empty()
    }
    pub fn caret(&self) -> Option<Rect> {
        self.caret
    }
    pub fn open(
        &mut self,
        id: &str,
        hello: &Value,
        settings: &Value,
        selected: &[Value],
        groups: &[Value],
        selected_rows: usize,
    ) -> Option<Request> {
        if self.visible() {
            return None;
        }
        (self.mode, self.title) = match id {
            "moveRename" => ("moveRename", "Move or rename"),
            "redownload" => ("redownload", "Redownload"),
            "group" => ("group", "Group into package"),
            "ungroup" => ("ungroup", "Remove from package"),
            "renamePackage" => ("renamePackage", "Rename package"),
            "changeCategory" => ("changeCategory", "Change category"),
            "priority" => ("priority", "Set priority"),
            "assignQueue" => ("assignQueue", "Move to queue"),
            "detachQueue" => ("detachQueue", "Remove from queue"),
            _ => return None,
        };
        self.focus = "jt.cancel".into();
        if let Err(reason) = self.prepare(hello, settings, selected, groups, selected_rows) {
            self.blocked = true;
            self.error = reason.into();
        }
        None
    }
    fn edit(&mut self, value: &str, stem: bool) {
        let mut field = FramedField::new().with_undo();
        field.set_escape_clears(false);
        let model = field.field_mut();
        model.set_text(value);
        if self.fields.is_empty() {
            self.focus = "jt.field0".into();
            model.select_all();
            if stem
                && let Some((base, ext)) = value.rsplit_once('.')
                && !base.is_empty()
            {
                for _ in 0..=ext.chars().count() {
                    model.key(EditKey::Left, false, true);
                }
            }
        }
        self.fields.push(Editor {
            field,
            input: FieldInput::new(),
            rect: Rect::default(),
        });
    }
    fn prepare(
        &mut self,
        hello: &Value,
        settings: &Value,
        jobs: &[Value],
        groups: &[Value],
        selected_rows: usize,
    ) -> Result<(), &'static str> {
        let has = |key: &str| has_capability(hello, key);
        if !has("jobs") {
            return Err("This host does not offer download controls.");
        }
        let first = jobs.first().ok_or("Select a download first.")?;
        let mut ids = HashSet::new();
        if jobs
            .iter()
            .any(|j| text(&j["id"]).is_empty() || !ids.insert(text(&j["id"])))
        {
            return Err("Refresh the selection before trying again.");
        }
        if matches!(self.mode, "moveRename" | "redownload") && jobs.len() != 1 {
            return Err("Select exactly one download.");
        }
        if matches!(
            self.mode,
            "moveRename" | "redownload" | "group" | "ungroup" | "renamePackage"
        ) && jobs.iter().any(|j| !j["torrent"].is_null())
        {
            return Err("This action is unavailable for torrents.");
        }
        self.targets = jobs
            .iter()
            .map(|j| {
                json!({
                    "id":j["id"],"fileName":j["fileName"],"state":j["state"],"isQueued":j["isQueued"],
                    "queueId":j["queueId"],"finalFilePath":j["finalFilePath"]
                })
            })
            .collect();
        let filename = text(&first["fileName"]);
        self.note = match self.mode {
            "moveRename" => {
                if !has("moveSourceGuard") {
                    return Err("Update the Host to verify the source before moving files.");
                }
                if first["state"] != "completed" || first["fileRemovedAfterExtraction"] == true {
                    return Err("Select a completed download with a saved file.");
                }
                let (folder, name) = split(text(&first["finalFilePath"]))
                    .ok_or("The saved file path is unavailable.")?;
                self.server = has("folders");
                self.picker = self.server || (has("folderPicker") && hello["hostKind"] != "server");
                self.edit(name, true);
                self.edit(folder, false);
                "Existing files will not be overwritten.".into()
            }
            "redownload" => {
                if !matches!(text(&first["state"]), "completed" | "failed" | "cancelled") {
                    return Err("Stop the current download before redownloading.");
                }
                if first["isRemote"] == true
                    || text(&first["url"])
                        .get(..9)
                        .is_some_and(|s| s.eq_ignore_ascii_case("remote://"))
                {
                    return Err("Add this file again from the provider account.");
                }
                let masked = text(&first["url"]).split(['?', '&', ';', '#']).any(|pair| {
                    pair.split_once('=').is_some_and(|(key, value)| {
                        key.eq_ignore_ascii_case("token") && value == "***"
                    })
                });
                if first["addressHidden"] == true || masked {
                    return Err("Paste the original link into Add URL to download again.");
                }
                format!("Download another copy of {filename}? The original stays in place.")
            }
            "group" => {
                if selected_rows < 2 {
                    return Err("Select at least two rows to create a package.");
                }
                if !(2..=1000).contains(&jobs.len()) {
                    return Err("Select between 2 and 1,000 downloads.");
                }
                self.edit(suggested(filename), false);
                format!(
                    "Move {} downloads out of any current packages into a new one.",
                    jobs.len()
                )
            }
            "ungroup" | "renamePackage" => {
                let plan = validate_package_action(self.mode, hello, jobs, groups)?;
                self.groups = plan
                    .groups
                    .into_iter()
                    .map(|g| json!({"id":g.group["id"],"name":g.group["name"],"jobIds":g.job_ids}))
                    .collect();
                if self.mode == "renamePackage" {
                    let name = text(&self.groups[0]["name"]).to_owned();
                    self.edit(&name, false);
                    "The package name changes for all its downloads.".into()
                } else {
                    format!(
                        "Remove {} of {} from packages? Downloads and files are kept.",
                        plan.members, plan.total
                    )
                }
            }
            "changeCategory" => {
                self.choices
                    .push(("Automatic (file extension)".into(), json!("")));
                for label in [
                    "Compressed",
                    "Documents",
                    "Music",
                    "Programs",
                    "Video",
                    "Other",
                ] {
                    self.choices
                        .push((label.into(), json!(label.to_ascii_lowercase())));
                }
                for c in items(&settings["customCategories"]) {
                    if !text(&c["id"]).is_empty() {
                        self.choices
                            .push((text(&c["name"]).into(), c["id"].clone()));
                    }
                }
                format!(
                    "Change category for {} download(s). Existing files stay in place.",
                    jobs.len()
                )
            }
            "priority" => {
                self.targets.retain(|j| j["state"] != "completed");
                if self.targets.is_empty() {
                    return Err("Finished downloads have no priority.");
                }
                self.choices = vec![
                    ("Normal".into(), json!(0)),
                    ("High".into(), json!(1)),
                    ("Low".into(), json!(-1)),
                ];
                format!(
                    "Apply to {} of {} downloads. Finished items are skipped.",
                    self.targets.len(),
                    jobs.len()
                )
            }
            _ => {
                if !has("queueConditionalMove") || !has("queueIdentity") {
                    return Err("This host cannot verify queue identities.");
                }
                self.queues = items(&settings["queues"]).to_vec();
                if self.mode == "detachQueue" {
                    self.targets.retain(|j| j["isQueued"] == true);
                    if self.targets.is_empty() {
                        return Err("No selected downloads belong to a queue.");
                    }
                } else {
                    for q in &self.queues {
                        if queue(&self.queues, &q["id"]).is_some() {
                            self.choices
                                .push((text(&q["name"]).into(), q["id"].clone()));
                        }
                    }
                    if self.choices.is_empty() {
                        return Err("No verified destination queue is available.");
                    }
                }
                for j in &self.targets {
                    if j["isQueued"] == true {
                        queue(&self.queues, &j["queueId"])
                            .ok_or("Refresh the source queue before trying again.")?;
                    } else if j["isQueued"] != false || !has("queueUnqueuedPrecondition") {
                        return Err("This host cannot verify unqueued downloads.");
                    }
                }
                format!(
                    "Change queue membership for {} of {} downloads.",
                    self.targets.len(),
                    jobs.len()
                )
            }
        };
        Ok(())
    }
    fn build(&self) -> Result<VecDeque<Request>, &'static str> {
        let mut out = VecDeque::new();
        let mut send = |k: &str, v| out.push_back((k.to_owned(), v));
        let first = &self.targets[0];
        let choice = || {
            self.choices
                .get(self.choice)
                .map(|c| &c.1)
                .ok_or("Choose an option.")
        };
        match self.mode {
            "moveRename" => {
                let path = target(self.fields[1].field.text(), self.fields[0].field.text())?;
                if first["finalFilePath"] == path {
                    return Err("Choose a different name or folder.");
                }
                send(
                    "job.update",
                    json!({"jobId":first["id"],"newFilePath":path,"expectedSourcePath":first["finalFilePath"]}),
                );
            }
            "redownload" => send("job.redownload", json!({"jobId":first["id"]})),
            "group" | "renamePackage" => {
                let name = self.fields[0].field.text().trim();
                if !(1..=100).contains(&name.encode_utf16().count())
                    || name.chars().any(char::is_control)
                {
                    return Err("Enter a package name of 1–100 characters.");
                }
                send(
                    "group.action",
                    if self.mode == "group" {
                        json!({"action":"create","name":name,"jobIds":self.targets.iter().map(|j|&j["id"]).collect::<Vec<_>>()})
                    } else {
                        json!({"action":"rename","name":name,"groupId":self.groups[0]["id"]})
                    },
                );
            }
            "ungroup" => {
                for g in &self.groups {
                    // Detach even for the entire group: delete could swallow newly joined members.
                    send(
                        "group.action",
                        json!({"action":"detach","groupId":g["id"],"jobIds":g["jobIds"]}),
                    );
                }
            }
            "changeCategory" | "priority" => {
                for j in &self.targets {
                    let mut v = json!({"jobId":j["id"]});
                    v[if self.mode == "priority" {
                        "priority"
                    } else {
                        "categoryId"
                    }] = choice()?.clone();
                    send("job.update", v);
                }
            }
            "assignQueue" | "detachQueue" => {
                for j in &self.targets {
                    let mut v = json!({"jobId":j["id"],"detach":self.mode=="detachQueue"});
                    if j["isQueued"] == true {
                        let src = queue(&self.queues, &j["queueId"])
                            .ok_or("Refresh the source queue.")?;
                        v["expectedQueueId"] = src["id"].clone();
                        v["expectedSourceQueueGeneration"] = src["generation"].clone();
                    } else {
                        v["expectedUnqueued"] = json!(true);
                    }
                    if self.mode == "assignQueue" {
                        let dest = queue(&self.queues, choice()?)
                            .ok_or("Refresh the destination queue.")?;
                        if j["isQueued"] == true && j["queueId"] == dest["id"] {
                            continue;
                        }
                        v["queueId"] = dest["id"].clone();
                        v["expectedDestinationQueueGeneration"] = dest["generation"].clone();
                    }
                    send("job.moveToQueue", v);
                }
            }
            _ => return Err("Select an action."),
        }
        if out.is_empty() {
            return Err("Already in that queue.");
        }
        Ok(out)
    }
    pub fn take_request(&mut self) -> Option<Request> {
        if let Some(req) = self.keyboard.take() {
            return Some(req);
        }
        if self.pending.is_some() || self.blocked {
            return None;
        }
        let req = self.remaining.pop_front()?;
        self.sent += 1;
        self.pending = Some(req.clone());
        Some(req)
    }
    fn paths(&self) -> Vec<String> {
        let Some(v) = &self.folders else {
            return vec![];
        };
        items(&v["roots"])
            .iter()
            .chain(items(&v["folders"]).iter().map(|f| &f["path"]))
            .filter_map(|p| p.as_str().map(str::to_owned))
            .collect()
    }
    pub fn action(&mut self, id: &str) -> Option<Request> {
        if !self.visible() {
            return None;
        }
        if id == "jt.cancel" {
            if self.folders.is_some() && self.pending.is_none() {
                self.folders = None;
                self.focus = "jt.browse".into();
                self.error.clear();
                self.start = 0;
            } else {
                *self = Self::default();
            }
            return None;
        }
        if self.pending.is_some() || !self.remaining.is_empty() {
            return None;
        }
        let count = if self.blocked {
            self.category_failures.len()
        } else if self.folders.is_some() {
            self.paths().len()
        } else {
            self.choices.len()
        };
        match id {
            "jt.next" if self.start + view::PAGE < count => self.start += view::PAGE,
            "jt.prev" => self.start = self.start.saturating_sub(view::PAGE),
            _ if self.blocked => return None,
            "jt.routes" if self.review_source.is_some() => self.review_requested = true,
            "jt.apply" if self.folders.is_none() => {
                self.error.clear();
                match self.build() {
                    Ok(req) => {
                        self.remaining = req;
                        self.focus = "jt.cancel".into();
                        return self.take_request();
                    }
                    Err(reason) => self.error = reason.into(),
                }
            }
            "jt.use" if self.folders.is_some() => {
                let path = self.folders.as_ref()?["path"].as_str()?;
                self.fields[1].field.field_mut().set_text(path);
                self.folders = None;
                self.start = 0;
                self.focus = "jt.field1".into();
                self.error.clear();
            }
            "jt.browse" if self.picker && self.folders.is_none() => {
                let path = self.fields[1].field.text();
                self.pending = Some(if self.server {
                    ("folders.browse".into(), json!({"path":path}))
                } else {
                    ("host.pickFolder".into(), json!({"initialPath":path}))
                });
                return self.pending.clone();
            }
            _ if self.folders.is_some() => {
                let path = match id {
                    "jt.up" => self.folders.as_ref()?["parent"].clone(),
                    "jt.roots" => Value::Null,
                    _ => json!(
                        self.paths()
                            .get(id.strip_prefix("jt.dir:")?.parse::<usize>().ok()?)?
                    ),
                };
                self.pending = Some(("folders.browse".into(), json!({"path":path})));
                return self.pending.clone();
            }
            _ => {
                let i = id.strip_prefix("jt.choice:")?.parse::<usize>().ok()?;
                self.choices.get(i)?;
                self.choice = i;
                self.focus = id.into();
                self.error.clear();
            }
        }
        None
    }
    pub fn reply(&mut self, kind: &str, v: &Value) {
        let Some((cmd, req)) = &self.pending else {
            return;
        };
        let result = match cmd.as_str() {
            "host.pickFolder" => "host.folderPicked",
            "folders.browse" => "folders.browseResult",
            "group.action" => "group.actionResult",
            _ => "job.actionResult",
        };
        let transport = matches!(kind, "error" | "protocol.error");
        if !transport && kind != result && kind != cmd {
            return;
        }
        if !transport
            && cmd != "job.redownload"
            && v["job"]["id"].is_string()
            && v["job"]["id"] != req["jobId"]
        {
            return;
        }
        if !transport
            && req["groupId"].is_string()
            && v["groupId"].is_string()
            && req["groupId"] != v["groupId"]
        {
            return;
        }
        if self.mode == "changeCategory" && (transport || v["ok"] != true) {
            // One request per target in snapshot order. Never echo reply text or job details.
            let name = text(&self.targets[self.sent - 1]["fileName"]);
            let status = if !transport && v["ok"] == false {
                "Failed"
            } else {
                "Result unknown"
            };
            self.category_failures
                .push(format!("{status} · #{}  {name}", self.sent));
        }
        self.pending = None;
        self.error.clear();
        if result == "folders.browseResult" || result == "host.folderPicked" {
            if v["cancelled"] == true {
                return;
            }
            if transport || v["ok"] != true {
                self.error = "Folder unavailable. Choose an allowed folder.".into();
                if result == "folders.browseResult" && self.folders.is_none() {
                    self.folders = Some(json!({"roots":v["roots"]}));
                }
            } else if result == "folders.browseResult" {
                self.folders = Some(v.clone());
                self.start = 0;
                self.focus = "jt.cancel".into();
            } else if let Some(path) = v["path"].as_str() {
                self.fields[1].field.field_mut().set_text(path);
            }
            return;
        }
        if transport || !v["ok"].is_boolean() {
            self.blocked = true;
            self.start = 0;
            self.remaining.clear();
            self.error =
                "Result unknown. Refresh before retrying. Remaining changes stopped.".into();
            return;
        }
        if v["ok"] != true {
            self.failed += 1;
        }
        if !self.remaining.is_empty() {
            return;
        }
        if self.failed == 0 {
            *self = Self::default();
        } else if self.mode == "moveRename" {
            self.sent = 0;
            self.failed = 0;
            if v["errorCode"] == "outside_roots" {
                if self.server {
                    self.error =
                        "Destination outside allowed folders. Select Roots to browse.".into();
                    self.folders = Some(json!({}));
                    self.focus = "jt.roots".into();
                } else {
                    self.error = "Choose a destination inside an allowed folder.".into();
                    self.focus = "jt.field1".into();
                }
                return;
            }
            self.error = match text(&v["error"]) {
                "The target file already exists." => "The target file already exists.",
                "The completed file no longer exists." => "The completed file no longer exists.",
                _ => "Move refused. Check the name and allowed folder.",
            }
            .into();
            self.focus = "jt.field0".into();
        } else if matches!(self.mode, "group" | "renamePackage") {
            self.error = "Package change refused. Check the name and membership.".into();
            self.sent = 0;
            self.failed = 0;
            self.focus = "jt.field0".into();
        } else {
            self.blocked = true;
            self.start = 0;
            self.error = format!(
                "{} of {} requests failed. Refresh before trying again.",
                self.failed, self.sent
            );
        }
    }
}
