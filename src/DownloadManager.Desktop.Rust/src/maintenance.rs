//! Local download-list transfer and Host-owned partial-file cleanup.
//! The shell correlates replies and drops the dialog on a connection change.
#[cfg(test)]
mod export_tests;
mod files;
mod import;
mod list;
#[cfg(test)]
mod tests;
mod view;

use crate::field_input::FieldInput;
use list::text;
use mdshared_ui::{controls::field::FramedField, gfx::Rect};
use serde_json::{Value, json};
use std::collections::{HashSet, VecDeque};

type Request = (String, Value);
const CLOSE: &str = "maintenance.close";
const FIELD: &str = "maintenance.path";
const SUBMIT: &str = "maintenance.submit";
const CONFIRM: &str = "maintenance.confirm";
const DELETE: &str = "maintenance.delete";
const QUARANTINE: &str = "maintenance.quarantine";
const SKIP: &str = "maintenance.skip";
const CLEAN: &str = "Clean up leftover partial files";
const IMPORT: &str = "Import download list";
const EXPORT: &str = "Export download list";

#[derive(Default, PartialEq, Clone, Copy)]
enum View {
    #[default]
    Closed,
    Path,
    Waiting,
    Orphans,
    Clean(bool),
    Replace,
    Import,
    Review(bool),
    Result,
}
#[derive(Default)]
pub struct Maintenance {
    view: View,
    title: &'static str,
    message: String,
    field: FramedField,
    input: FieldInput,
    rect: Rect,
    caret: Option<Rect>,
    focus: &'static str,
    controls: Vec<(&'static str, Rect)>,
    scroll: f32,
    max_scroll: f32,
    scroll_page: f32,
    bar: crate::scrollbar::Bar,
    pending: &'static str,
    next: Option<Request>,
    paths: Vec<String>,
    clean: Option<bool>,
    path: String,
    stamp: files::Stamp,
    jobs: Vec<Value>,
    pages: Value,
    cursor: Option<uuid::Uuid>,
    encoded: Vec<u8>,
    existing: usize,
    provider_notes: Vec<String>,
    remote: bool,
    queue: i64,
    entries: Vec<Value>,
    classify: VecDeque<String>,
    review: VecDeque<(String, bool)>,
    direct: VecDeque<Value>,
    chunks: VecDeque<Vec<Value>>,
    sent: usize,
    total: usize,
    added: usize,
    failed: usize,
    skipped: usize,
    omitted: usize,
    first_error: String,
    reason: String,
}

impl Maintenance {
    pub fn visible(&self) -> bool {
        self.view != View::Closed
    }
    pub fn take_request(&mut self) -> Option<Request> {
        self.next.take()
    }
    fn show(&mut self, view: View, title: &'static str, message: impl Into<String>) {
        self.view = view;
        self.title = title;
        self.message = message.into();
        if matches!(view, View::Review(_) | View::Result) && self.existing > 0 {
            self.message += &format!("\n{} existing provider download(s) skipped.", self.existing);
            for note in &self.provider_notes {
                self.message.push('\n');
                self.message.push_str(note);
            }
        }
        self.focus = if view == View::Path { FIELD } else { CLOSE };
        self.controls.clear();
        self.caret = None;
        self.scroll = 0.;
        self.max_scroll = 0.;
        self.bar.clear();
    }
    fn finish(&mut self, title: &'static str, message: impl Into<String>) {
        self.show(View::Result, title, message);
        *self = Self {
            view: View::Result,
            title,
            message: std::mem::take(&mut self.message),
            focus: CLOSE,
            ..Default::default()
        };
    }
    fn send(&mut self, command: &str, body: Value, reply: &'static str) {
        self.pending = reply;
        self.next = Some((command.into(), body));
        self.show(
            View::Waiting,
            self.title,
            match command {
                "host.status" => "Checking the Host’s last scan…".into(),
                "host.cleanOrphans" => "Cleaning up leftover partial files…".into(),
                "remote.classify" => {
                    format!("Checking addresses… {} remaining", self.classify.len())
                }
                "job.add" | "torrent.import" | "remote.add" => {
                    format!("Adding downloads… {} of {} added", self.added, self.total)
                }
                _ => "Waiting for the Host…".to_owned(),
            },
        );
    }
    pub fn open(
        &mut self,
        id: &str,
        hello: &Value,
        settings: &Value,
        _jobs: &[Value],
    ) -> Option<Request> {
        if self.visible() || hello["managed"] == true || !hello["serverUrl"].is_null() {
            return None;
        }
        match id {
            "clean-orphans" if hello["hostKind"] == "windows" => {
                if !hello["capabilities"]
                    .as_array()
                    .is_some_and(|c| c.iter().any(|v| v == "orphanScanGuard"))
                {
                    return None;
                }
                self.title = CLEAN;
                self.send("host.status", json!({}), "host.statusResult");
            }
            "export-list" | "import-list" => {
                // The local macOS Host also uses the Linux path contract.
                if !(cfg!(windows) && hello["hostKind"] == "windows"
                    || cfg!(unix) && hello["hostKind"] == "linux")
                {
                    return None;
                }
                self.remote = hello["capabilities"]
                    .as_array()
                    .is_some_and(|a| a.iter().any(|v| v == "remote"));
                self.queue = settings["defaultQueueId"].as_i64().unwrap_or(0);
                let export = id.contains("export");
                self.show(
                    View::Path,
                    if export { EXPORT } else { IMPORT },
                    if export {
                        "The file can contain private download links. Keep it somewhere safe."
                    } else {
                        "Choose a download list from a trusted source."
                    },
                );
                self.field = FramedField::new();
                self.field.set_escape_clears(false);
                self.field.field_mut().set_text(&files::default_path());
                self.input = FieldInput::new().timer_name("maintenance.input");
            }
            _ => return None,
        }
        self.take_request()
    }
    pub fn action(&mut self, id: &str) -> Option<Request> {
        if id == CLOSE {
            *self = Self::default();
            return None;
        }
        if !self.pending.is_empty() || self.next.is_some() {
            return None;
        }
        match (self.view, id) {
            (View::Path, SUBMIT) => {
                self.path = self.field.text().trim().to_owned();
                if !files::local(&self.path) || !self.path.to_ascii_lowercase().ends_with(".json") {
                    self.message = "Enter the full path of a local .json file.".into();
                    return None;
                }
                if self.title == EXPORT {
                    self.send("jobs.query", json!({}), "jobs.snapshot");
                } else {
                    match files::read(&self.path)
                        .map_err(|e| e.to_string())
                        .and_then(|bytes| list::parse(&bytes))
                    {
                        Err(e) => self.finish("Could not import download list", e),
                        Ok(rows) => self.preview(rows),
                    }
                }
            }
            (View::Orphans, DELETE | QUARANTINE) if !self.paths.is_empty() => {
                let delete = id == DELETE;
                let verb = if delete {
                    "Permanently delete"
                } else {
                    "Quarantine"
                };
                self.show(View::Clean(delete),CLEAN,format!("{verb} the listed partial files on this PC? If the list changes, you’ll need to review it again.\n\nLast scan ({}):\n{}",self.paths.len(),self.paths.join("\n")));
            }
            (View::Clean(delete), CONFIRM) if !self.paths.is_empty() => {
                self.clean = Some(delete);
                self.send("host.status", json!({}), "host.statusResult");
            }
            (View::Replace, CONFIRM) if self.stamp.is_some() => self.save(),
            (View::Import, CONFIRM) if !self.entries.is_empty() => self.prepare(),
            (View::Review(provider), CONFIRM) => {
                let (url, route) = self.review.pop_front()?;
                if provider != route {
                    return None;
                }
                if provider {
                    self.send(
                        "remote.add",
                        json!({"input":url,"queueId":self.queue,"startMode":"later"}),
                        "remote.addResult",
                    );
                } else {
                    self.send("job.add",list::add(&json!({"url":url,"queueId":self.queue,"startMode":"later","conflictPolicy":"rename"})),"job.addResult");
                }
            }
            (View::Review(_), SKIP) => {
                self.review.pop_front()?;
                self.omitted += 1;
                self.advance();
            }
            _ => return None,
        }
        self.take_request()
    }
    pub fn reply(&mut self, kind: &str, b: &Value) {
        if self.pending.is_empty() || self.next.is_some() {
            return;
        }
        if matches!(kind, "error" | "protocol.error" | "host.actionResult") {
            let message = b["message"]
                .as_str()
                .or_else(|| b["error"].as_str())
                .unwrap_or(
                    "The Host did not complete the request. Check the list before trying again.",
                );
            // An older Host can skip torrent imports, but a magnet-only
            // export would silently discard the user's file selection.
            if message
                .trim()
                .to_ascii_lowercase()
                .starts_with("unknown message type")
            {
                match self.pending {
                    "torrent.listEntriesResult" => {
                        return self.finish(
                            EXPORT,
                            "This Host cannot export torrent file selections. No file was written.",
                        );
                    }
                    "torrent.importResult" => {
                        self.pending = "";
                        self.skipped +=
                            self.sent + self.chunks.drain(..).map(|page| page.len()).sum::<usize>();
                        self.reason = "This Host does not support torrent import.".into();
                        return self.advance();
                    }
                    _ => {}
                }
            }
            self.finish("Request failed", message);
            return;
        }
        if kind != self.pending {
            return;
        }
        self.pending = "";
        match kind {
            "host.statusResult" => self.status(b),
            "host.cleanOrphansResult" => self.cleaned(b),
            "jobs.snapshot" => {
                let Some(jobs) = b["jobs"].as_array() else {
                    return self.finish(EXPORT, "Could not read the download list.");
                };
                self.jobs = jobs.clone();
                self.pages = json!({});
                if jobs.iter().any(|j| !j["torrent"].is_null()) {
                    self.send(
                        "torrent.listEntries",
                        json!({"after":null}),
                        "torrent.listEntriesResult",
                    );
                } else {
                    self.export_ready()
                }
            }
            "torrent.listEntriesResult" => {
                if b["ok"] != true || !b["entries"].is_object() {
                    return self.finish(EXPORT, "Could not read the torrent entries.");
                }
                let mut last = None;
                for (key, t) in b["entries"].as_object().unwrap() {
                    let Some(id) = list::guid(key) else {
                        return self
                            .finish(EXPORT, "Invalid torrent entry ID. No file was written.");
                    };
                    let key = id.to_string();
                    if Some(id) <= self.cursor || self.pages.get(&key).is_some() || !t.is_object() {
                        return self.finish(
                            EXPORT,
                            "Invalid or repeated torrent entry. No file was written.",
                        );
                    }
                    self.pages[key] = t.clone();
                    last = last.max(Some(id));
                }
                if !b["next"].is_null() {
                    // Runtime pages in Guid.CompareTo order, with Next equal
                    // to the last returned ID, strictly beyond the prior page.
                    let Some(next) = b["next"]
                        .as_str()
                        .and_then(list::guid)
                        .filter(|id| Some(*id) == last)
                    else {
                        return self.finish(
                            EXPORT,
                            "Invalid or repeated torrent page cursor. No file was written.",
                        );
                    };
                    self.cursor = Some(next);
                    self.send(
                        "torrent.listEntries",
                        json!({"after":next.to_string()}),
                        "torrent.listEntriesResult",
                    );
                } else {
                    self.export_ready()
                }
            }
            "remote.account.result" => {
                let Some(accounts) = b["accounts"].as_array().filter(|_| b["ok"] == true) else {
                    return self.finish(
                        IMPORT,
                        "Could not check provider accounts. No downloads added.",
                    );
                };
                self.remote = accounts
                    .iter()
                    .any(|a| a["hasKey"] == true && a["keyUnreadable"] != true);
                self.confirm_import(accounts.iter().any(|a| a["keyUnreadable"] == true));
            }
            "remote.classifyResult" => {
                let Some(url) = self.classify.pop_front() else {
                    return;
                };
                let route = text(b, "kind");
                let uncertain = b["ok"] != true || route == "undetermined";
                if uncertain || !matches!(route, "ordinaryLink" | "providerDirectLink") {
                    let n = self.direct.len();
                    self.direct.retain(|e| e["url"] != url);
                    let removed = n - self.direct.len();
                    if uncertain
                        || matches!(route, "hosterLink" | "magnet" | "torrentFile")
                        || (route == "folderLink"
                            && ["itemId", "itemKind", "provider"]
                                .iter()
                                .all(|k| !text(b, k).is_empty()))
                    {
                        self.omitted += removed.saturating_sub(1);
                        self.review.push_back((url, !uncertain));
                    } else {
                        self.failure(
                            removed,
                            b["reason"].as_str().unwrap_or("Unsupported address."),
                        );
                    }
                }
                self.advance();
            }
            "torrent.importResult" => {
                let count = |k: &str| b[k].as_u64().unwrap_or(0).min(self.sent as u64 + 1) as usize;
                let (added, skipped, failed) = (count("added"), count("skipped"), count("failed"));
                if added + skipped + failed != self.sent {
                    return self.finish(
                        IMPORT,
                        "Incomplete torrent import result. Check the list before trying again.",
                    );
                }
                self.added += added;
                self.skipped += skipped;
                if self.reason.is_empty() {
                    self.reason = text(b, "skipReason").into()
                }
                if failed > 0 {
                    self.failure(failed, text(b, "firstError"))
                }
                self.advance();
            }
            "job.addResult" | "remote.addResult" => {
                if kind == "remote.addResult" && b["existing"] == true {
                    self.existing += 1;
                    let note = text(b, "note").trim();
                    if !note.is_empty() && !self.provider_notes.iter().any(|n| n == note) {
                        self.provider_notes.push(note.into());
                    }
                } else if b[if kind == "job.addResult" {
                    "accepted"
                } else {
                    "ok"
                }] == true
                {
                    self.added += 1
                } else {
                    self.failure(
                        1,
                        b["error"]
                            .as_str()
                            .unwrap_or("The Host refused a download."),
                    )
                }
                self.advance();
            }
            _ => {}
        }
    }
    fn status(&mut self, b: &Value) {
        let Some(mut paths) = b["orphanPartFiles"].as_array().and_then(|a| {
            a.iter()
                .map(|p| p.as_str().filter(|s| files::part(s)).map(str::to_owned))
                .collect::<Option<Vec<_>>>()
        }) else {
            return self.finish("Clean up failed", "Could not verify the Host’s last scan.");
        };
        paths.sort_by_cached_key(|path| path.to_ascii_lowercase());
        if paths.windows(2).any(|a| a[0].eq_ignore_ascii_case(&a[1])) {
            return self.finish("Clean up failed", "Duplicate partial file in scan.");
        }
        if paths.is_empty() {
            return self.finish(CLEAN,"Nothing to clean up\n\nNo leftover partial files were found at the last scan. Partial files of existing downloads are never touched.");
        }
        if let Some(delete) = self.clean {
            if paths != self.paths {
                return self.finish(CLEAN,"The list of leftover files changed. Nothing was cleaned. Review the list again.");
            }
            self.send(
                "host.cleanOrphans",
                json!({"delete":delete,"expectedPaths":self.paths}),
                "host.cleanOrphansResult",
            );
            return;
        }
        self.paths = paths;
        self.show(View::Orphans,CLEAN,format!("{} partial file(s) are not attached to any download.\nQuarantine moves them into a .dm-orphans folder next to where they were found. The folder goes once it is empty.\n\n{}",self.paths.len(),self.paths.join("\n")));
    }
    fn cleaned(&mut self, b: &Value) {
        if b["ok"] != true && !b["failed"].as_array().is_some_and(|a| !a.is_empty()) {
            return self.finish(
                "Clean up failed",
                b["error"]
                    .as_str()
                    .unwrap_or("Check the leftover files before trying again."),
            );
        }
        let (Some(processed), Some(failed)) = (b["processed"].as_array(), b["failed"].as_array())
        else {
            return self.finish("Clean up failed", "No cleanup summary was returned.");
        };
        let mut summary = format!(
            "{} {} file(s).",
            if self.clean == Some(true) {
                "Deleted"
            } else {
                "Quarantined"
            },
            processed.len()
        );
        if !failed.is_empty() {
            summary += &format!(
                "\n{} could not be cleaned (in use?):\n{}",
                failed.len(),
                failed
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join("\n")
            )
        } else if b["ok"] != true {
            summary += b["error"].as_str().unwrap_or(" Cleanup failed.")
        }
        self.finish(CLEAN, summary);
    }
    fn export_ready(&mut self) {
        match list::export(&self.jobs, &self.pages) {
            Err(e) => return self.finish("Could not export download list", e),
            Ok(rows) if rows.is_empty() => {
                return self.finish(EXPORT, "There are no downloads to export.");
            }
            Ok(rows) => {
                self.total = rows.len();
                self.encoded = match files::encode(&rows) {
                    Ok(bytes) => bytes,
                    Err(e) => return self.finish("Could not export download list", e.to_string()),
                };
                self.jobs.clear();
                self.pages = Value::Null;
            }
        }
        match files::stamp(&self.path) {
            Err(e) => self.finish("Could not export download list", e.to_string()),
            Ok(None) => self.save(),
            Ok(stamp) => {
                self.stamp = stamp;
                self.show(
                    View::Replace,
                    "Replace download list?",
                    format!(
                        "Replace this existing file with {} downloads? The previous file will be kept as a backup in the same folder.\n\n{}",
                        self.total,
                        self.path
                    ),
                );
            }
        }
    }
    fn save(&mut self) {
        let result = files::write(&self.path, self.stamp.take(), &self.encoded);
        match result {
            Ok(backup) => self.finish(
                EXPORT,
                format!(
                    "Exported {} downloads to {}.{}",
                    self.total,
                    self.path,
                    backup
                        .map(|p| format!("\nPrevious file saved at {}", p.display()))
                        .unwrap_or_default()
                ),
            ),
            Err(e) => self.finish("Could not export download list", e.to_string()),
        }
    }
}
