mod completion;
mod damage;
mod focus;
mod footer;
mod graph;
mod lifecycle;
mod limit;
#[cfg(any(target_os = "macos", test))]
pub(crate) mod mac_title;
mod managed;
mod mini;
mod options_guard;
mod panels;
mod polling;
mod priority_input;
mod queue_menu;
mod quick;
mod removal;
mod screens;
mod search;
mod strip;
mod telemetry;
mod torrent;
mod undo;
use crate::{
    filters,
    inspector::{self, Inspector},
    ipc::{Client, Update},
    list::{self, List},
    shell::{self, Shell, Tone},
};
use mdshared_ui::{
    gfx::{Face, Painter, Rect},
    host::{self, Button, Cx, Event},
    keys::{KeyName, Mods},
};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

#[derive(Default)]
struct FileRead {
    inline: bool,
    inspector: bool,
    reopened: bool,
    edited: bool,
}

#[derive(Default)]
pub struct Desktop {
    floating: Option<crate::floating::Floating>,
    pub dark: bool,
    acrylic: bool,
    contrast: Option<mdshared_ui::tokens::SystemColors>,
    key_focus: String,
    update_opener: Option<String>,
    rail: shell::Rail,
    stable_size: Option<(f32, f32)>,
    rescaling: bool,
    announcements: crate::access::Announcements,
    client: Option<Client>,
    managed: managed::Managed,
    lifecycle: lifecycle::Lifecycle,
    online: bool,
    disconnected: bool,
    unreachable: String,
    hello: Value,
    settings: Value,
    host_status: Value,
    disk: footer::Space,
    limit: Option<(String, crate::settings_model::SettingsModel)>,
    meeting: Option<limit::Meeting>,
    meeting_start: Option<String>,
    jobs: Vec<Value>,
    filtered: Vec<Value>,
    list: List,
    inspector: Inspector,
    inspector_write: Option<String>,
    hide_inspector: bool,
    pairing_ended: bool,
    reopen_options: bool,
    choice_batch: Vec<Value>,
    active: String,
    query: search::Search,
    searching: bool,
    list_focus: bool,
    file_search: bool,
    folded: HashSet<String>,
    rail_queues: Vec<(i64, String, String)>,
    compact: bool,
    graph: bool,
    graph_summary: bool,
    graph_suspended: Option<std::time::Instant>,
    stats_suspended: bool,
    chart: graph::Graph,
    history_bounds: Option<Rect>,
    status_bounds: Option<Rect>,
    graph_refresh: bool,
    graph_timer: bool,
    history: Vec<(f32, f32)>,
    hits: Vec<(Rect, String)>,
    hover: String,
    pressed: Option<String>,
    feedback: crate::feedback::Feedback,
    pointer: (f32, f32),
    pane: Rect,
    pending: HashMap<String, (String, Option<String>)>,
    file_reads: HashMap<String, FileRead>,
    notice: String,
    overlay: crate::overlay::Overlay,
    archive: crate::archive::Archive,
    info: crate::info::Info,
    browser: crate::info::browser::Browser,
    server_notice: crate::updates::server::ServerNotice,
    screens: screens::Screens,
    finishes: completion::Burst,
    updates: crate::updates::Updates,
    offline_version: String,
    statistics: bool,
    stats_timer: bool,
    repair_timer: bool,
    cancel_package: Option<Value>,
    cancel_job: Option<Value>,
    return_group: Option<(String, String, usize)>,
    archive_pending: Option<String>,
    removal: Vec<Value>,
    removing: removal::Plan,
    undo: Option<undo::Offer>,
    next_review: Option<(Value, Value)>,
    next_pending: Option<(String, Value)>,
    telemetry: telemetry::Telemetry,
    add: Option<crate::add::Add>,
    add_pending: std::collections::HashSet<String>,
    sites: Vec<Value>,
    network: Value,
    items: Vec<Value>,
    torbox_count: Option<usize>,
    startup_transfers: Option<String>,
    provider: Vec<Value>,
    provider_configured: Option<bool>,
    provider_added: Option<crate::provider::Added>,
    bulk: std::collections::VecDeque<(&'static str, Value, String)>,
    bulk_pending: HashMap<String, String>,
    bulk_details: Vec<String>,
    refused: usize,
    press_origin: (f32, f32),
    press_ctrl: bool,
}

fn can_drag(hello: &Value, job: &Value) -> bool {
    crate::local_desktop(hello)
        && hello["capabilities"]
            .as_array()
            .is_some_and(|caps| caps.iter().any(|v| v == "fileDrag"))
        && job["state"] == "completed"
        && job["torrent"].is_null()
        && job["fileRemovedAfterExtraction"] != true
        && job["finalFilePath"].as_str().is_some_and(|s| !s.is_empty())
}

fn hide_live_metrics(job: &mut Value) {
    for key in ["bytesPerSecond", "estimatedRemaining", "activeConnections"] {
        if let Some(value) = job.get_mut(key) {
            *value = Value::Null;
        }
    }
    if let Some(rate) = job.get_mut("torrent").and_then(|t| t.get_mut("uploadRate")) {
        *rate = Value::Null;
    }
}

fn rate(bps: f64) -> String {
    if bps >= 1048576. {
        format!("{:.1} MB/s", bps / 1048576.)
    } else if bps >= 1024. {
        format!("{:.0} KB/s", bps / 1024.)
    } else {
        format!("{bps:.0} B/s")
    }
}

impl Desktop {
    fn visible(&self) -> &[Value] {
        if self.active == "all" && self.query.is_empty() {
            &self.jobs
        } else {
            &self.filtered
        }
    }
    fn refresh(&mut self) {
        self.archive.sync_jobs(&self.jobs);
        self.rail_queues = self.rail_queues();
        self.list.queue_names = self
            .rail_queues
            .iter()
            .map(|(id, _, name)| (*id, name.clone()))
            .collect();
        let queue_filter = self
            .rail_queues
            .iter()
            .find(|(_, key, _)| key == &self.active)
            .map(|q| q.0);
        if self.active.starts_with("queue:") && queue_filter.is_none() {
            self.active = "all".into();
            self.list.clear();
        }
        self.browser.update(
            self.online && !self.managed.remote(),
            &self.host_status,
            &self.jobs,
        );
        if self.active.is_empty() {
            self.active = "all".into();
        }
        self.refresh_provider();
        self.list.show_extraction = self.active == "extractions";
        self.list.torrents = self.active.starts_with("tor:") || self.active == "tor";
        self.list.provider_view = self.active == "waitTB";
        if self.active == "all" && self.query.is_empty() {
            self.filtered.clear();
            self.list.reconcile(&self.jobs);
        } else {
            let key = filters::resolve_key(&self.settings, &self.active);
            self.filtered = self
                .jobs
                .iter()
                .filter(|j| {
                    if let Some(id) = queue_filter {
                        j["isQueued"] == true
                            && j["queueId"] == id
                            && filters::matches(j, "all", self.query.text())
                    } else {
                        filters::matches(j, &key, self.query.text())
                    }
                })
                .cloned()
                .collect();
            self.list.reconcile_filtered(&self.jobs, &self.filtered);
        }
        self.list.quick_queue_jobs = self.quick_queue_jobs();
        self.sync_package_target();
        self.refresh_inline_files();
    }

    fn refresh_inline_files(&mut self) {
        if !self.online || self.client.is_none() || !self.supports("torrents") {
            return;
        }
        let jobs = if self.active == "all" && self.query.is_empty() {
            &self.jobs
        } else {
            &self.filtered
        };
        for id in self.list.torrent_reads(jobs) {
            self.request_files(&id, true);
        }
    }

    // FilesResult has no job ID. Share the exact request, never the current selection.
    fn request_files(&mut self, job: &str, inline: bool) {
        let pending = self.pending.iter().find(|(_, (kind, id))| {
            id.as_deref() == Some(job)
                && matches!(kind.as_str(), "torrent.files" | "torrent.setFiles")
        });
        let request = match pending {
            Some((_, (kind, _))) if kind == "torrent.setFiles" => return,
            Some((request, _)) => Some(request.clone()),
            None if self.online && self.client.is_some() => {
                self.send("torrent.files", json!({"jobId":job}), false)
            }
            None => None,
        };
        let Some(request) = request else {
            if inline {
                self.list.track_torrent_read(job, None);
            }
            return;
        };
        let read = self.file_reads.entry(request.clone()).or_default();
        if read.edited {
            return;
        }
        if !inline {
            read.inspector = true;
        } else if read.inline {
            // Closed and reopened during this read. Don't bind its stale result again.
            read.reopened = true;
        } else {
            read.inline = true;
            self.list.track_torrent_read(job, Some(request));
        }
    }

    fn open_torrent_files(&mut self) {
        let Some(id) = self.list.focused_torrent_file().map(str::to_owned) else {
            return;
        };
        if self.hide_inspector {
            self.hide_inspector = false;
            self.details();
        }
        self.inspector.tab = 1;
        self.inspector.scroll = 0.;
        self.request_files(&id, false);
    }

    fn files_changed(&mut self, id: &str) {
        self.list.invalidate_torrent_reads(Some(id));
        // Start Files can finish before a progress read. Wait for that read to
        // drain; its pre-edit snapshot must not reach either consumer.
        if let Some((request, _)) = self
            .pending
            .iter()
            .find(|(_, (kind, job))| kind == "torrent.files" && job.as_deref() == Some(id))
        {
            self.file_reads.entry(request.clone()).or_default().edited = true;
            return;
        }
        self.refresh_inline_files();
        if self.list.focus.as_deref() == Some(id) && self.list.package.is_none() {
            self.request_files(id, false);
        }
    }

    fn send(&mut self, kind: &str, payload: Value, slow: bool) -> Option<String> {
        if kind == "host.pickFolder" && self.managed.remote() {
            return self.pick_managed();
        }
        let job = payload["jobId"].as_str().map(str::to_owned);
        if let Some(id) = self
            .client
            .as_ref()
            .and_then(|c| c.send(kind, payload, slow))
        {
            self.pending.insert(id.clone(), (kind.into(), job));
            Some(id)
        } else {
            self.notice = "Command not sent. Check the Host connection.".into();
            None
        }
    }
    fn pump_bulk(&mut self) {
        while self.bulk_pending.len() < 8
            && let Some((kind, job, name)) = self.bulk.pop_front()
        {
            let payload = if kind == "job.cancel" {
                json!({"jobId":job,"onlyIfUnfinished":true,"deleteFile":false})
            } else {
                json!({"jobId":job})
            };
            if let Some(id) = self.send(kind, payload, false) {
                self.bulk_pending.insert(id, name);
            } else {
                self.bulk_failure(&name, "Not sent. Check the connection.");
                self.refused += self.bulk.len();
                self.bulk.clear();
            }
        }
        self.finish_bulk();
    }
    fn finish_bulk(&mut self) {
        if self.bulk_pending.is_empty() && self.refused != 0 {
            let actions = if self.refused == 1 {
                "action was"
            } else {
                "actions were"
            };
            self.notice = format!(
                "{} {actions} refused, unconfirmed or not sent. Check the list before retrying.\n{}",
                self.refused,
                self.bulk_details.join("\n")
            );
            self.bulk_details.clear();
            self.refused = 0;
        }
    }
    fn bulk_failure(&mut self, name: &str, reason: &str) {
        self.refused += 1;
        if self.bulk_details.len() < 5 {
            let line = format!("{name}: {reason}");
            self.bulk_details.push(
                line.chars()
                    .take(320)
                    .map(|c| if c.is_control() { ' ' } else { c })
                    .collect(),
            );
        }
    }
    fn refresh_provider(&mut self) {
        self.list.provider.clear();
        if !matches!(self.active.as_str(), "all" | "waitTB") {
            return;
        }
        let query = self.query.text().to_lowercase();
        for row in &self.provider {
            if !filters::matches(row, &self.active, "") {
                continue;
            }
            if !query.is_empty()
                && !row["name"]
                    .as_str()
                    .unwrap_or_default()
                    .to_lowercase()
                    .contains(&query)
            {
                continue;
            }
            let mut row = row.clone();
            if let Some(item) = self.items.iter().find(|i| {
                ["provider", "kind", "itemId"]
                    .iter()
                    .all(|&k| i[k] == row[k])
            }) {
                row["size"] = item["size"].clone();
            }
            self.list.provider.push(row);
        }
    }
    fn details(&mut self) {
        self.telemetry.reset_target();
        self.return_group = None;
        self.file_search = false;
        let archive_sets = self.inspector.archive_sets.take();
        self.inspector = Inspector {
            torrent_controls: self.inspector.torrent_controls,
            archive_sets,
            ..Default::default()
        };
        if let Some(group) = self
            .list
            .package
            .as_ref()
            .and_then(|id| self.list.groups.iter().find(|g| g["id"] == *id))
            && let Some(id) = group["jobIds"][0].as_str()
        {
            self.inspector.selected_file = id.to_owned();
        }
    }
    fn apply_local_theme(&mut self, settings: &Value) {
        let Some(name) = settings["theme"].as_str() else {
            return;
        };
        let preference = match name.to_ascii_lowercase().as_str() {
            "light" => Some(false),
            "dark" => Some(true),
            "system" => None,
            _ => return,
        };
        if self.lifecycle.local_theme != preference {
            self.lifecycle.local_theme = preference;
            self.dark = preference.unwrap_or_else(mdshared_ui::platform::system_is_dark);
        }
    }
    fn cache_completion_preferences(&mut self, settings: &Value) {
        self.apply_local_theme(settings);
        self.lifecycle.completion_prefs = json!({
            "notifyOnCompletion":settings["notifyOnCompletion"],
            "showCompletionDialog":settings["showCompletionDialog"]
        });
    }
    fn can_control_queue(&self) -> bool {
        self.online
            && self.supports("queueIdentity")
            && self.supports("settings")
            && self.supports("settingsCompareAndSwap")
            && !self.pending_write()
    }
    fn press_inspector_scroll(&mut self, x: f32, y: f32) -> bool {
        let Some((track, thumb)) = self.inspector.scrollbar() else {
            return false;
        };
        if !self.pane.contains(x, y) || !track.contains(x, y) {
            return false;
        }
        self.focus_pointer("", x, y);
        self.pressed = None;
        if thumb.contains(x, y) {
            self.press_origin.1 = y - thumb.y;
            self.pressed = Some("inspector:thumb".into());
        } else {
            let page = self.inspector.scroll_view.h;
            self.inspector.scroll = (self.inspector.scroll
                + if y < thumb.y { -page } else { page })
            .clamp(0., self.inspector.max_scroll);
        }
        true
    }
    pub fn select(&mut self, id: &str) {
        self.activate(&format!("row:{id}"), Mods::default());
    }
    pub fn filter(&mut self, key: &str) {
        self.activate(&format!("nav:{key}"), Mods::default());
    }
    pub fn command(&mut self, id: &str) {
        self.activate(id, Mods::default());
    }
    pub fn prefill(&mut self, text: &str) {
        if let Some(id) = crate::intake::route(text) {
            self.intake(id, text);
            return;
        }
        if self.online && self.shell_input() {
            self.open_add(Some(text));
        }
    }
    fn open_add(&mut self, input: Option<&str>) {
        let mut add = crate::add::Add::default();
        add.set_route_capabilities(&self.hello);
        add.set_provider_configured(
            self.supports("remote") && self.provider_configured.unwrap_or(self.client.is_some()),
        );
        if self.managed.remote() {
            add.set_managed(self.managed.name());
        }
        add.reply(
            "jobs.snapshot",
            &json!({"jobs":self.jobs,"settings":self.settings}),
        );
        if let Some(link) = input.or_else(|| self.overlay.pasted_link()) {
            add.set_links(link);
        } else if self.client.is_some() && !self.managed.remote() {
            add.seed_clipboard(mdshared_ui::platform::clipboard_text);
        }
        self.overlay.close();
        self.add = Some(add);
    }
    pub fn add_text_matches(&self, expected: &str) -> bool {
        self.add
            .as_ref()
            .is_some_and(|add| add.input_text() == expected)
    }
    pub fn add_caret(&self) -> Option<Rect> {
        self.add.as_ref()?.caret()
    }
    pub fn set_sites_local_listing(&mut self, body: &Value) {
        assert!(self.client.is_none());
        self.screens.sites.prefill_local(body);
    }
    pub fn set_sites_field(&mut self, key: &str, value: &str) {
        assert!(self.client.is_none());
        self.screens.sites.prefill_form(key, value);
    }
    pub fn search(&mut self, text: &str) {
        self.query.set_text(text);
        self.refresh();
    }
    pub fn connection_error(&mut self, server: &str) {
        self.apply(Update::Offline);
        self.unreachable = server.to_owned();
    }
    fn groups(&mut self, rows: &Value) {
        self.list.groups = rows.as_array().cloned().unwrap_or_default();
        if self
            .list
            .package
            .as_ref()
            .is_some_and(|id| !self.list.groups.iter().any(|g| g["id"] == *id))
        {
            self.list.package = None;
            self.details();
        }
        self.sync_package_target();
    }
    fn sync_package_target(&mut self) {
        if self.list.package.is_none() || self.detail_id().is_some() {
            return;
        }
        let members = self
            .list
            .groups
            .iter()
            .find(|g| g["id"].as_str() == self.list.package.as_deref())
            .and_then(|g| g["jobIds"].as_array());
        let by_id: std::collections::HashMap<_, _> = self
            .jobs
            .iter()
            .filter_map(|j| Some((j["id"].as_str()?, j)))
            .collect();
        let mut jobs = members
            .into_iter()
            .flatten()
            .filter_map(|id| by_id.get(id.as_str()?).copied());
        let id = jobs
            .clone()
            .find(|j| j["state"] == "downloading")
            .or_else(|| jobs.next());
        self.inspector.selected_file = id
            .and_then(|j| j["id"].as_str())
            .unwrap_or_default()
            .to_owned();
        self.inspector.segments = Value::Null;
    }
    /// Set local release data for a manual preview, independently of the Host.
    pub fn preview_release(&mut self, version: &str, catalog: Value) -> bool {
        self.info.preview_release(version, catalog)
    }

    pub fn broadcast(&mut self, kind: &str, mut body: Value) {
        if kind == "speed.meetingState" {
            self.observe_meeting(&body);
            return;
        }
        if kind == "extensions.seen" && !self.managed.remote() && body["seen"].is_object() {
            if !self.host_status.is_object() {
                self.host_status = json!({});
            }
            self.host_status["extensionsSeen"] = body["seen"].clone();
            self.browser
                .update(self.online, &self.host_status, &self.jobs);
        }
        if kind == "update.dockerLatest" && !self.managed.remote() {
            self.server_notice
                .local_latest(body["latestVersion"].as_str().unwrap_or_default());
        }
        if kind == "sites.transfer.changed" {
            self.startup_transfers = None;
        }
        self.screen_event(kind, &body);
        self.panel_reply(kind, &body);
        match kind {
            "groups.changed" => self.groups(&body),
            "group.actionResult" => {
                // Control results can contain membership from before a newer
                // groups.changed push. Only snapshots and pushes own membership.
                if let Some(failed) = body["failedJobs"].as_object().filter(|m| !m.is_empty()) {
                    self.notice = format!(
                        "{} package actions failed. Check the affected downloads.",
                        failed.len()
                    );
                }
            }
            "remote.listResult" => {
                self.provider = body["jobs"]
                    .as_array_mut()
                    .map(std::mem::take)
                    .unwrap_or_default();
                self.refresh_provider();
            }
            "remote.item.result" => {
                // Only a complete cached list can supply a rail count. Paged
                // provider-screen requests are handled by screen_response.
                self.torbox_count = body["items"]
                    .as_array()
                    .filter(|_| {
                        body["ok"] == true
                            && body["offset"] == 0
                            && body["hasMore"] == false
                            && body["limit"].as_u64().is_some_and(|n| n > 0)
                    })
                    .map(|items| items.iter().filter(|i| i["provider"] == "torbox").count());
                self.items = body["items"]
                    .as_array_mut()
                    .map(std::mem::take)
                    .unwrap_or_default();
                self.refresh_provider();
            }
            "torrent.networkResult" => self.network = body,
            "torrent.detailsResult" => self.inspector.detail = body,
            "torrent.trackersResult" => self.inspector.trackers = body,
            "torrent.filesResult" => self.inspector.files = body,
            "torrent.peersResult" => self.inspector.peers = body,
            "torrent.optionsResult" => self.inspector.options = body,
            "torrent.piecesResult" => self.inspector.pieces = body,
            "sites.listResult" | "sites.changed" => {
                self.sites = body["sites"]
                    .as_array_mut()
                    .map(std::mem::take)
                    .unwrap_or_default()
            }
            "job.connectionsResult" => self.inspector.connections = body,
            "job.segmentsResult" => self.inspector.segments = body,
            "speed.historyResult" if body["jobId"].is_null() => {
                self.chart.reply(kind, &body);
                // Keep the full series in the expandable chart. The 48 DIP
                // footer sparkline only needs the most recent minute.
                let interval = body["intervalSeconds"].as_u64().unwrap_or(1).max(1);
                let samples = 60_u64.div_ceil(interval) as usize;
                let down = body["bytesPerSecond"]
                    .as_array()
                    .map_or(&[][..], Vec::as_slice);
                self.history = down
                    .iter()
                    .enumerate()
                    .skip(down.len().saturating_sub(samples))
                    .map(|(i, n)| {
                        (
                            n.as_f64().unwrap_or_default() as f32,
                            body["uploadBytesPerSecond"][i].as_f64().unwrap_or_default() as f32,
                        )
                    })
                    .collect();
            }
            "speed.historyResult" if body["jobId"].as_str() == self.detail_id() => {
                self.inspector.history = body
            }
            "archive.listResult" => {
                if !body["sets"].is_array() || body["ok"] == false {
                    return;
                }
                self.archive.configure(
                    self.managed.remote(),
                    self.settings["notifyOnCompletion"] != false,
                );
                self.archive
                    .package_passwords(&body["packagesWithPassword"]);
                self.inspector.archive_sets = body["sets"].take();
                self.archive.update(
                    self.inspector
                        .archive_sets
                        .as_array()
                        .map(Vec::as_slice)
                        .unwrap_or_default(),
                );
                self.list.extraction.clear();
                for j in &mut self.jobs {
                    if let Some(fields) = j.as_object_mut() {
                        fields.remove("archive");
                    }
                }
                for set in self.inspector.archive_sets.as_array().into_iter().flatten() {
                    for id in set["jobIds"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                    {
                        if let Some(job) = self.jobs.iter_mut().find(|j| j["id"] == id) {
                            job["archive"] = set.clone();
                            self.list
                                .extraction
                                .insert(id.into(), crate::archive::label(set));
                        }
                    }
                }
                self.refresh();
            }
            _ => {}
        }
    }
    fn provider_accounts(&mut self, body: &Value, full: bool) {
        let kind = if full {
            "accounts.snapshot"
        } else {
            "remote.account.result"
        };
        self.info.reply(kind, body);
        if !self.managed.remote() {
            self.updates.reply(kind, body);
        }
        let Some(accounts) = body["accounts"].as_array() else {
            return;
        };
        let current = accounts.iter().find(|a| {
            a["provider"]
                .as_str()
                .is_some_and(|k| k.eq_ignore_ascii_case("torbox"))
        });
        if current.is_none() && (!full || body["ok"] != true) {
            return;
        }
        // A startup read races account-change events on the other pipe.
        // Once an event supplied current state, an older read cannot supersede it.
        if full && self.provider_configured.is_some() {
            return;
        }
        let configured = current.is_some_and(|a| a["hasKey"] == true && a["keyUnreadable"] != true);
        self.screens.intake.set_torrent_account(
            configured
                && current.is_some_and(|a| {
                    a["capabilities"].as_array().is_some_and(|items| {
                        items.iter().any(|k| {
                            k.as_str()
                                .is_some_and(|k| k.eq_ignore_ascii_case("torrents"))
                        })
                    })
                }),
        );
        self.provider_configured = Some(configured);
        if let Some(add) = &mut self.add {
            if full {
                add.set_provider_configured(configured);
            } else {
                add.provider_account_event(configured);
            }
            if add.take_retired_probe() {
                self.retire_probe();
            }
        }
    }
    fn watch_added(&mut self, command: &str, reply: &str, body: &Value) {
        if body["ok"] != true {
            return;
        }
        let rows = match (command, reply) {
            ("remote.add", "remote.addResult") => std::slice::from_ref(body),
            ("remote.container.add", "remote.container.addResult")
                if body["jobsLeftOut"] != true =>
            {
                body["outcomes"]
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or_default()
            }
            _ => return,
        };
        for row in rows {
            if row["ok"] == true
                && row["existing"] != true
                && row["job"]["id"].is_string()
                && self.choice_batch.len() < 257
            {
                self.choice_batch.push(row["job"].clone());
            }
        }
    }
    fn retire_probe(&mut self) {
        self.add_pending.retain(|key| {
            if self
                .pending
                .get(key)
                .is_some_and(|(kind, _)| kind == "file.metadata")
            {
                self.pending.remove(key);
                return false;
            }
            true
        });
    }
    fn add_action(&mut self, id: &str) {
        if id == "add.cancelCheck" || self.add.as_mut().is_some_and(|a| a.take_retired_probe()) {
            self.retire_probe();
        }
        if id == "add.selectExisting" {
            let Some(job) = self
                .add
                .as_ref()
                .and_then(|a| a.existing_id())
                .map(str::to_owned)
            else {
                return;
            };
            if self.jobs.iter().any(|j| j["id"] == job) {
                self.add_action("add.cancel");
                if self.add.is_none() {
                    self.reveal_job(&job);
                }
            }
            return;
        }
        if let Some((sheet, input)) = self
            .add
            .as_ref()
            .and_then(|add| add.handoff(id))
            .map(|(sheet, input)| (sheet, input.to_owned()))
        {
            self.intake(sheet, &input);
            return;
        }
        if id == "add.cancel" {
            if self
                .add
                .as_mut()
                .is_some_and(|add| add.stop_after_current())
            {
                return;
            }
            self.add = None;
            for key in self.add_pending.drain() {
                self.pending.remove(&key);
            }
        } else if let Some((kind, payload)) = self.add.as_mut().and_then(|a| a.action(id)) {
            if let Some(key) = self.send(&kind, payload, kind != "job.add") {
                self.add_pending.insert(key);
            } else if let Some(add) = &mut self.add {
                add.failed(&kind, &self.notice, false);
            }
        }
    }
    pub fn apply(&mut self, update: Update) {
        match update {
            Update::FileIconsReady => {}
            Update::Floating(..) => {}
            Update::ExitResult(ok) if self.lifecycle.exit_pending => {
                self.lifecycle.exit_pending = false;
                if ok {
                    self.lifecycle.exiting = true;
                } else {
                    self.notice =
                        "Could not confirm that Inbound stopped on this PC. Check the tray.".into();
                }
            }
            Update::ExitResult(_) => {}
            Update::LocalHostExiting => self.lifecycle.exiting = true,
            Update::Activate(code, ack) => {
                if !self.lifecycle.exiting {
                    self.receive_activation(code);
                    if let Some(ack) = ack {
                        ack();
                    }
                }
            }
            Update::LocalOptions(epoch, generation, msg) => {
                if epoch == self.managed.epoch {
                    self.local_options_update(generation, *msg);
                }
            }
            Update::Scoped(epoch, update) => {
                if self.managed.epoch == epoch {
                    self.apply(*update);
                }
            }
            Update::Management(epoch, kind, body) => {
                if self.managed.epoch == epoch {
                    self.management_reply(&kind, &body);
                }
            }
            Update::Retire(ack) => {
                self.apply(Update::Offline);
                let _ = ack.send(());
            }
            Update::PairingEnded => {
                self.apply(Update::Offline);
                self.pairing_ended = self.managed.remote();
            }
            Update::Offline => {
                self.disk = Default::default();
                self.pairing_ended = false;
                self.inspector.torrent_controls = None;
                // Keep checkpoint ranges and historical samples, but retire
                // live rows (also used as the fallback "busy" count).
                self.inspector.connections = json!([]);
                self.inspector.peers = json!([]);
                self.screens.provider.disarm_file_choice();
                self.choice_batch.clear();
                self.screens.intake.set_torrent_account(false);
                self.remote_failed();
                self.disconnect_folder();
                if self.managed.remote() {
                    self.unreachable = self.managed.name().to_owned();
                }
                if self.inspector_write.take().is_some() {
                    self.inspector.edit_reply("error", &Value::Null);
                }
                self.limit = None;
                self.meeting = None;
                // A reconnect can precede the completed job event. A target
                // switch, unlike this transport outage, rebuilds Desktop.
                self.disconnect_screens();
                self.cancel_package = None;
                self.cancel_job = None;
                self.archive = Default::default();
                self.archive_pending = None;
                // Only the label and passive restart notice may survive transport loss.
                if self.online && !self.managed.remote() {
                    self.offline_version = self.updates.badge().to_owned();
                }
                self.updates.disconnect();
                self.update_opener = None;
                self.online = false;
                self.browser.update(false, &Value::Null, &[]);
                self.server_notice.disconnect();
                self.disconnected = true;
                self.pressed = None;
                self.removal.clear();
                self.removing = Default::default();
                self.undo = None;
                self.next_pending = None;
                self.next_review = None;
                self.telemetry = Default::default();
                self.overlay.close();
                if let Some(add) = &mut self.add {
                    for (kind, _) in self
                        .add_pending
                        .iter()
                        .filter_map(|id| self.pending.get(id))
                    {
                        add.failed(
                            kind,
                            "Connection lost. Check the download list before trying again.",
                            true,
                        );
                    }
                }
                self.add_pending.clear();
                if !self.pending.is_empty() {
                    self.notice =
                        "Connection lost. Check the result before repeating an action.".into();
                }
                for name in std::mem::take(&mut self.bulk_pending).into_values() {
                    self.bulk_failure(&name, "Outcome unconfirmed. Connection lost.");
                }
                while let Some((_, _, name)) = self.bulk.pop_front() {
                    self.bulk_failure(&name, "Not sent. Connection lost.");
                }
                self.finish_bulk();
                self.pending.clear();
                self.meeting_start = None;
                self.file_reads.clear();
                self.list.invalidate_torrent_reads(None);
            }
            Update::Ready {
                mut hello,
                mut snapshot,
            } => {
                self.pairing_ended = false;
                if !self.managed.remote() {
                    self.managed.local_exit = None;
                    #[cfg(target_os = "macos")]
                    crate::activation::smoke_receipt(
                        "local-ready-smoke",
                        &std::process::id().to_string(),
                    );
                }
                self.managed.bind(&mut hello);
                self.archive.configure(
                    self.managed.remote(),
                    snapshot["settings"]["notifyOnCompletion"] != false,
                );
                self.server_notice
                    .ready(self.managed.current_id(), &hello, &snapshot);
                self.managed.ui.reply("server.hello", &hello);
                if self.disconnected {
                    self.updates = Default::default();
                }
                self.updates.reply("jobs.snapshot", &snapshot);
                self.host_status = snapshot["status"].clone();
                let Some(jobs) = snapshot["jobs"].as_array_mut() else {
                    return;
                };
                self.jobs = std::mem::take(jobs);
                if let Some(add) = &mut self.add {
                    add.reply(
                        "jobs.snapshot",
                        &json!({"jobs":self.jobs,"settings":snapshot["settings"]}),
                    );
                }
                self.hello = hello;
                self.meeting = None;
                self.screens.sites.bind_activity(&self.hello);
                self.startup_transfers = None;
                self.provider_configured = None;
                let may_have_provider = self.supports("remote");
                if let Some(add) = &mut self.add {
                    add.set_provider_configured(may_have_provider);
                    add.set_route_capabilities(&self.hello);
                }
                self.provider.clear();
                self.provider_added = None;
                self.list.provider_selected.clear();
                self.items.clear();
                self.torbox_count = None;
                self.sites.clear();
                self.network = Value::Null;
                self.list.extraction.clear();
                self.inspector.archive_sets = Value::Null;
                self.history.clear();
                self.chart = Default::default();
                self.groups(&snapshot["settings"]["downloadGroups"]);
                if !self.managed.remote() {
                    self.cache_completion_preferences(&snapshot["settings"]);
                }
                self.settings = snapshot["settings"].take();
                self.info
                    .ready(self.managed.remote(), &self.hello, &self.settings);
                self.unreachable.clear();
                self.offline_version.clear();
                self.disconnected = false;
                self.online = true;
                self.disk = Default::default();
                self.measure_footer();
                self.reconnect_options();
                self.refresh();
                if self.client.is_some() {
                    if self.supports("meetingLimit") && !self.managed.remote() {
                        self.send("speed.meeting", json!({}), false);
                    }
                    self.refresh_history();
                    if self.supports("sites") {
                        self.startup_transfers = self.send("sites.transfer.list", json!({}), false);
                    }
                    if self.supports("remote") {
                        self.send("remote.account.get", json!({"refresh":false}), true);
                    }
                    for (cap, kind) in [
                        ("sites", "sites.list"),
                        ("archives", "archive.list"),
                        ("remote", "remote.list"),
                        ("torrents", "torrent.network"),
                    ] {
                        if self.hello["capabilities"]
                            .as_array()
                            .is_some_and(|c| c.iter().any(|v| v == cap))
                        {
                            self.send(kind, json!({}), false);
                        }
                    }
                }
                self.details();
                self.probe_torrent_controls();
                if !self.managed.remote() && std::mem::take(&mut self.reopen_options) {
                    self.command("options");
                }
            }
            Update::Events(events) => {
                let mut membership_changed = false;
                for mut msg in events {
                    let kind = msg["type"].take();
                    let payload = &mut msg["payload"];
                    match kind.as_str() {
                        Some("host.exiting") if !self.managed.remote() => {
                            self.lifecycle.exiting = true
                        }
                        Some("job.event") => {
                            self.graph_refresh = true;
                            self.updates.reply("job.event", payload);
                            self.screen_event("job.event", payload);
                            let job = payload["job"].take();
                            let Some(id) = job["id"].as_str() else {
                                continue;
                            };
                            let pos = self.jobs.iter().position(|j| j["id"] == id);
                            if self.managed.remote() {
                                self.observe_managed_completion(
                                    payload["eventType"].as_str().unwrap_or_default(),
                                    &job,
                                    pos,
                                );
                            } else if crate::local_desktop(&self.hello) {
                                self.finishes.observe(
                                    payload["eventType"].as_str().unwrap_or_default(),
                                    &job,
                                    pos.map(|i| &self.jobs[i]),
                                    &self.settings,
                                );
                            }
                            if job["state"] == "completed"
                                && pos.is_none_or(|i| self.jobs[i]["state"] != "completed")
                            {
                                self.measure_footer();
                            }
                            if payload["eventType"] == "removed" {
                                if let Some(i) = pos {
                                    self.jobs.remove(i);
                                    membership_changed = true;
                                }
                            } else if let Some(i) = pos {
                                if job["torrent"]["hasMetadata"] == true
                                    && self.jobs[i]["torrent"]["hasMetadata"] != true
                                {
                                    self.files_changed(id);
                                }
                                let archive = self.jobs[i]["archive"].take();
                                self.jobs[i] = job;
                                if archive.is_object() {
                                    self.jobs[i]["archive"] = archive;
                                }
                            } else {
                                self.jobs.insert(0, job);
                                membership_changed = true;
                            }
                        }
                        Some("settings.changed") => {
                            if !self.managed.remote() {
                                self.cache_completion_preferences(payload);
                            }
                            if let Some(add) = &mut self.add {
                                add.reply("settings.changed", payload);
                            }
                            if let Some((_, model)) = &mut self.limit {
                                model.reply("settings.changed", payload);
                            }
                            self.screen_event("settings.changed", payload);
                            self.panel_reply("settings.changed", payload);
                            if payload["downloadGroups"].is_array() {
                                self.groups(&payload["downloadGroups"]);
                            }
                            self.settings = payload.take();
                            self.measure_footer();
                        }
                        Some("remote.changed") => {
                            // The slow and event pipes can deliver replies out of
                            // order. No earlier list can supersede this push.
                            self.pending.retain(|_, (kind, _)| kind != "remote.list");
                            if payload["change"] == "account"
                                && payload["account"]["provider"]
                                    .as_str()
                                    .is_none_or(|p| p.eq_ignore_ascii_case("torbox"))
                            {
                                self.screens.intake.account_replaced();
                                self.torbox_count = None;
                                self.items.clear();
                            }
                            if payload["account"].is_object() {
                                let account = json!({"accounts":[payload["account"]]});
                                self.provider_accounts(&account, false);
                                self.server_notice.reply("remote.account.result", &account);
                            }
                            self.screen_event("remote.changed", payload);
                            self.send("remote.list", json!({}), false);
                        }
                        Some("archive.changed") => {
                            self.send("archive.list", json!({}), false);
                        }
                        Some(kind)
                            if kind
                                .strip_suffix("Result")
                                .is_some_and(Self::telemetry_kind) => {}
                        Some(kind) => self.broadcast(kind, payload.take()),
                        None => {}
                    }
                }
                if let Some(add) = &mut self.add {
                    add.update_jobs(&self.jobs);
                }
                if membership_changed {
                    self.retire_row_hits();
                }
                self.refresh();
            }
            Update::Reply(mut msg) => {
                if self.disk.receive(&msg) {
                    return;
                }
                let Some((kind, job)) = msg["replyTo"]
                    .as_str()
                    .and_then(|id| self.take_pending_reply(id))
                else {
                    return;
                };
                if kind == "torrent.options"
                    && job.as_deref() == Some(torrent::PROBE_JOB)
                    && self.torrent_control_reply(&kind, job.as_deref(), &msg)
                {
                    return;
                }
                if msg["payload"]["ok"] == false
                    || matches!(msg["type"].as_str(), Some("error" | "protocol.error"))
                {
                    self.announcements.error();
                }
                if self.torrent_control_reply(&kind, job.as_deref(), &msg) {
                    return;
                }
                if kind == "torrent.files" {
                    let request = msg["replyTo"].as_str().unwrap();
                    if let Some(read) = self.file_reads.remove(request) {
                        if read.edited
                            && let Some(id) = job.as_deref()
                        {
                            self.list.torrent_reply(request, &Value::Null);
                            self.files_changed(id);
                            return;
                        }
                        if read.inline {
                            let body = if msg["type"] == "torrent.filesResult" {
                                &msg["payload"]
                            } else {
                                &Value::Null
                            };
                            self.list.torrent_reply(request, body);
                            if read.reopened
                                && let Some(id) = job.as_deref()
                            {
                                self.list.invalidate_torrent_reads(Some(id));
                                self.refresh_inline_files();
                            }
                        }
                        if !read.inspector || self.list.package.is_some() {
                            return;
                        }
                    }
                }
                if kind == "torrent.setFiles"
                    && let Some(id) = job.as_deref()
                {
                    if msg["type"] == "torrent.actionResult" && msg["payload"]["ok"] == true {
                        self.files_changed(id);
                        return;
                    }
                    // Even a refused edit may have deferred an expansion during the write.
                    self.list.invalidate_torrent_reads(Some(id));
                    self.refresh_inline_files();
                }
                if kind == "speed.meeting" {
                    if msg["type"] == "speed.meetingState" {
                        self.observe_meeting(&msg["payload"]);
                        self.meeting_offer(&msg);
                        if msg["payload"]["ok"] != true {
                            self.notice =
                                "Meeting mode changed. Check the limit before trying again.".into();
                        }
                    } else {
                        self.meeting = None;
                        self.notice =
                            "Could not confirm meeting mode. Reconnect to check the limit.".into();
                    }
                    return;
                }
                if self.archive_response(&msg)
                    || self.folder_reply(&msg)
                    || self.limit_reply(&msg)
                    || self.screen_response(&msg, &kind)
                {
                    return;
                }
                if self.inspector_write.as_deref() == msg["replyTo"].as_str() {
                    self.inspector_write = None;
                    let body = &msg["payload"];
                    self.inspector
                        .edit_reply(msg["type"].as_str().unwrap_or("error"), body);
                    if kind == "archive.setPassword" {
                        self.send("archive.list", json!({}), false);
                    }
                    if body["ok"] != true {
                        self.notice = body["error"]
                            .as_str()
                            .or_else(|| body["message"].as_str())
                            .unwrap_or("Could not confirm the change. Check the current details.")
                            .into();
                    }
                    return;
                }
                if let Some(name) = self.bulk_pending.remove(msg["replyTo"].as_str().unwrap()) {
                    if msg["type"] != "job.actionResult" {
                        self.bulk_failure(&name, "Outcome unconfirmed.");
                    } else if msg["payload"]["ok"] != true {
                        self.bulk_failure(
                            &name,
                            removal::reason(&msg["payload"]).unwrap_or("Action refused."),
                        );
                    }
                    self.pump_bulk();
                    return;
                }
                if self.removal_reply(&msg) || self.telemetry_reply(&kind, job.as_deref(), &mut msg)
                {
                    return;
                }
                if job.is_some()
                    && job.as_deref() != self.detail_id()
                    && (kind.starts_with("torrent.")
                        || matches!(
                            kind.as_str(),
                            "speed.history" | "job.connections" | "job.segments"
                        ))
                {
                    return;
                }
                let body = msg["payload"].take();
                if kind == "sites.transfer.list" {
                    // The open Sites page owns its own correlated reads. Never
                    // replace a newer transfer push with the initial snapshot.
                    if self.startup_transfers.as_deref() == msg["replyTo"].as_str()
                        && msg["type"] == "sites.transfer.listResult"
                        && body["transfers"].is_array()
                        && !self.screens.sites.visible()
                    {
                        self.broadcast("sites.transfer.changed", body);
                    }
                    self.startup_transfers = None;
                    return;
                }
                if kind == "queue.action" {
                    self.order_reply(&msg, &body);
                    if msg["type"] == "settings.result" && body["ok"] == true {
                        let settings = &body["settings"];
                        if settings["revision"].is_u64()
                            && settings["revision"].as_u64() >= self.settings["revision"].as_u64()
                        {
                            self.settings = settings.clone();
                            self.refresh();
                        }
                    } else {
                        self.notice = body["error"]
                            .as_str()
                            .unwrap_or("Queue action not confirmed. Check Queues before retrying.")
                            .into();
                    }
                    return;
                }
                // Screen-owned (possibly provider-specific) requests were
                // consumed above. Startup asks for the full cached catalog.
                if kind == "remote.account.get" && msg["type"] == "remote.account.result" {
                    self.provider_accounts(&body, true);
                    self.server_notice.reply("accounts.snapshot", &body);
                    return;
                }
                if self.managed.remote()
                    && matches!(kind.as_str(), "update.dismiss" | "update.notes")
                {
                    self.server_notice.reply(&kind, &body);
                    return;
                }
                if kind == "host.status"
                    && !self.managed.remote()
                    && msg["type"] == "host.statusResult"
                {
                    self.host_status = body.clone();
                    self.browser
                        .update(self.online, &self.host_status, &self.jobs);
                }
                if kind == "jobs.query" && msg["type"] == "jobs.snapshot" && body["jobs"].is_array()
                {
                    if let Some(add) = &mut self.add {
                        add.reply(
                            "jobs.snapshot",
                            &json!({"jobs":body["jobs"],"settings":self.settings}),
                        );
                    }
                    return;
                }
                if self
                    .add_pending
                    .remove(msg["replyTo"].as_str().unwrap_or_default())
                {
                    self.watch_added(&kind, msg["type"].as_str().unwrap_or_default(), &body);
                    if let Some(add) = &mut self.add {
                        let expected = match kind.as_str() {
                            "job.add" => "job.addResult",
                            "remote.add" => "remote.addResult",
                            "torrent.add" => "torrent.addResult",
                            "remote.classify" => "remote.classifyResult",
                            "settings.get" | "settings.update" => "settings.result",
                            "archive.setPassword" => "archive.actionResult",
                            "file.metadata" => "file.metadataResult",
                            "folders.space" => "folders.spaceResult",
                            "host.pickFolder" => "host.folderPicked",
                            _ => "",
                        };
                        if expected.is_empty()
                            || msg["type"] != expected
                            || (kind == "job.add" && !body["accepted"].is_boolean())
                            || (matches!(kind.as_str(), "remote.add" | "torrent.add")
                                && !body["ok"].is_boolean())
                        {
                            add.failed(
                                &kind,
                                body["message"].as_str().unwrap_or(
                                    "Unconfirmed Host response. Check the download list.",
                                ),
                                true,
                            );
                            if kind == "job.add" {
                                self.send("jobs.query", json!({}), false);
                            }
                            return;
                        }
                        add.reply(&kind, &body);
                        let complete = add.complete();
                        if kind == "settings.update"
                            && body["ok"] == true
                            && body["settings"].is_object()
                            && body["settings"]["revision"].as_u64()
                                >= self.settings["revision"].as_u64()
                        {
                            self.settings = body["settings"].clone();
                            self.refresh();
                        }
                        if complete {
                            self.add_action("add.cancel");
                        } else {
                            self.add_action("add.next");
                        }
                    }
                    return;
                }
                if body["ok"] == false {
                    let reply = msg["type"].as_str().unwrap_or("error");
                    if matches!(reply, "error" | "protocol.error" | "host.actionResult") {
                        if kind.starts_with("archive.") && kind != "archive.list" {
                            self.archive.reply("error", &body);
                        } else if kind.starts_with("update.") {
                            self.updates.reply(&kind, &body);
                        }
                    } else {
                        self.panel_reply(reply, &body);
                    }
                    self.notice = body["error"]
                        .as_str()
                        .or_else(|| body["message"].as_str())
                        .unwrap_or("The Host refused this action.")
                        .to_owned();
                    return;
                }
                if let Some(kind) = msg["type"].as_str() {
                    self.broadcast(kind, body);
                }
            }
        }
    }
    fn target(&self, x: f32, y: f32) -> String {
        self.hits
            .iter()
            .rev()
            .find(|(r, _)| r.contains(x, y))
            .map(|(_, s)| s.clone())
            .unwrap_or_default()
    }
    fn leave_pointer(&mut self) {
        self.hover.clear();
        self.list.hover = None;
        // Captured motion can continue outside the window. Never use the
        // no-pointer sentinel as the previous coordinate for a drag delta.
        if !self
            .pressed
            .as_deref()
            .is_some_and(|key| key.starts_with("list:resize:") || key.starts_with("list:thumb-"))
        {
            self.pointer = (-1., -1.);
        }
    }

    fn focus_container_check(&mut self, key: String) -> bool {
        if self.screens.intake.container_check(&key).is_none()
            || !self.hits.iter().any(|(_, k)| k == &key)
        {
            return false;
        }
        self.key_focus = key;
        self.searching = false;
        self.pressed = None;
        true
    }

    fn header_menu(&mut self, id: &str, x: f32, y: f32) {
        if id == "list:empty"
            || id == "list:header"
            || id == "list:blank"
            || id.starts_with("sort:")
            || id.starts_with("list:resize:")
        {
            self.focus_pointer(id, x, y);
            self.overlay.columns_at(x, y);
        }
    }

    fn shell_file_allowed(&self, job: &Value, open: bool) -> bool {
        self.online
            && !self.managed.remote()
            && crate::local_desktop(&self.hello)
            && job["fileRemovedAfterExtraction"] != true
            && (!open || job["state"] == "completed")
    }

    fn detail_id(&self) -> Option<&str> {
        if let Some(package) = &self.list.package {
            let id = self.inspector.selected_file.as_str();
            (self.list.groups.iter().any(|g| {
                g["id"] == *package
                    && g["jobIds"]
                        .as_array()
                        .is_some_and(|ids| ids.iter().any(|v| v == id))
            }) && self.jobs.iter().any(|j| j["id"] == id))
            .then_some(id)
        } else {
            self.list.focus.as_deref()
        }
    }
    fn submit_inspector(&mut self, request: Option<(String, Value)>) {
        if let Some((kind, body)) = request {
            if self.inspector_write.is_none()
                && self.online
                && let Some(id) = self.send(&kind, body, false)
            {
                self.inspector_write = Some(id);
            } else {
                self.inspector.edit_reply(
                    "error",
                    &json!({"ok":false,"error":"Change not sent. Wait for the Host."}),
                );
            }
        }
    }
    fn activate(&mut self, id: &str, mods: Mods) {
        // Filter chips share navigation commands, but own their pointer and keyboard targets.
        if let Some(key) = id.strip_prefix("chip:") {
            return self.activate(&format!("nav:{key}"), mods);
        }
        if id == "noop" {
            return;
        }
        let id = if id == "overlay:backdrop" {
            "cancel"
        } else {
            id
        };
        if !self.online
            && (matches!(id, "update" | "speed" | "delete" | "delete-completed")
                || (id.starts_with("inspector.") && id != "inspector.close")
                || id.starts_with("refreshUrl:")
                || id.starts_with("password:")
                || id.starts_with("extract:")
                || id.starts_with("archive.details:"))
        {
            return;
        }
        if self.lifecycle.exit_pending {
            return;
        }
        // A late background reply can open another screen's confirmation
        // underneath this one. Only the foreground dialog owns input.
        if self.notice_modal() {
            if (self.server_notice.visible() && id.starts_with("docker."))
                || (self.browser.confirming() && matches!(id, "browser.cancel" | "browser.confirm"))
            {
                self.panel_action(id);
            }
            return;
        }
        if self.options_guard_action(id) {
            return;
        }
        if let Some(rest) = id.strip_prefix("quick:") {
            if let Some((action, key)) = rest.split_once(':') {
                self.quick_row(action, key);
            }
            return;
        }
        if id == "graph:summary" && self.online && self.graph {
            self.graph_summary = !self.graph_summary;
            if !self.graph_summary {
                self.graph_refresh = true;
                self.refresh_history();
            }
            return;
        }
        if self.online && self.graph && self.chart.action(id) {
            return;
        }
        if self.server_action(id) {
            return;
        }
        if !self.overlay.visible() && !matches!(id, "delete" | "cancel") {
            self.list_focus = id.starts_with("row:")
                || id.starts_with("package:")
                || id.starts_with("torrent-file:")
                || id.starts_with("torrent-expand:");
        }
        if mods.ctrl
            && let Some(key) = id.strip_prefix("provider:")
            && self.list.provider.iter().any(|j| j["id"] == key)
        {
            if !self.list.provider_selected.remove(key) {
                self.list.provider_selected.insert(key.into());
            }
            self.list.clear();
            return;
        }
        if id.starts_with("nav:") || id.starts_with("row:") || id.starts_with("package:") {
            self.list.provider_selected.clear();
        }
        if self.screen_action(id) {
            return;
        }
        if self.add.is_some() {
            self.add_action(id);
            return;
        }
        if self.panel_action(id) {
            return;
        }
        if id == "limit" || id.starts_with("limit:") {
            self.set_limit(id);
            return;
        }
        self.file_search = false;
        if id.starts_with("inspector.goal:")
            || matches!(
                id,
                "inspector.filter"
                    | "inspector.limit"
                    | "inspector.uploadLimit"
                    | "inspector.goalValue"
                    | "inspector.password"
                    | "inspector.apply"
                    | "inspector.savePassword"
                    | "inspector.clearPassword"
                    | "inspector.completion"
                    | "inspector.sequential"
            )
        {
            let req = self.inspector.edit_action(id);
            self.file_search = self.inspector.filtering_files();
            self.submit_inspector(req);
            return;
        }
        if self.torrent_action(id) {
            return;
        }
        if id == "confirm.toggleFiles" {
            self.overlay.open(id);
            return;
        }
        if id == "downloadNext" {
            self.download_next();
            return;
        }
        if id == "change.dismiss" {
            // Dismissing a pending cleanup cancels it. Never commit it early.
            self.undo = None;
            return;
        }
        if id == "change.undo" {
            self.finish_offer(true);
            return;
        }
        if let Some(key) = id.strip_prefix("column:") {
            if key == "reset" {
                self.list.reset_columns()
            } else {
                self.list.toggle_column(key)
            }
            return;
        }
        if id == "add" && self.online {
            self.open_add(None);
            return;
        }
        if id.starts_with("queueStart:") || id.starts_with("queueStop:") {
            if let Some(body) = self.toolbar_request(id) {
                self.send("queue.action", body, false);
            } else {
                self.notice = "Queue changed or unavailable. Choose the queue again.".into();
            }
            return;
        }
        if let Some(index) = id.strip_prefix("quickQueue:") {
            let request = self
                .overlay
                .queue_request(index, &self.settings, &self.jobs);
            self.overlay.close();
            if self.can_control_queue()
                && let Some(body) = request
            {
                self.send("queue.action", body, false);
            } else {
                self.notice = "Queue changed or unavailable. Choose the queue again.".into();
            }
            return;
        }
        if matches!(id, "menu" | "palette" | "columns" | "queueMenu") {
            self.overlay.open(id);
            if id == "palette" {
                self.add_next_command();
                self.add_meeting_command();
            }
            if matches!(id, "menu" | "palette" | "queueMenu") && self.can_control_queue() {
                self.overlay.add_queues(&self.settings, &self.jobs);
            }
            return;
        }
        if id == filters::REMOVE_COMPLETED {
            self.remove_strip_selection();
            return;
        }
        if id == "delete-completed" && self.online {
            self.removal = self
                .jobs
                .iter()
                .filter(|j| j["state"] == "completed" && j["id"].is_string())
                .cloned()
                .collect();
            if !self.removal.is_empty() {
                self.overlay.open(id);
            }
            return;
        }
        if matches!(id, "delete" | "inspector.delete") && self.online {
            self.removal = self
                .jobs
                .iter()
                .filter(|j| {
                    j["id"].as_str().is_some_and(|key| {
                        if id == "inspector.delete" && self.list.package.is_none() {
                            self.list.focus.as_deref() == Some(key)
                        } else {
                            self.list.selected.contains(key)
                        }
                    })
                })
                .cloned()
                .collect();
            if !self.removal.is_empty() {
                self.overlay.delete(mods.shift && id == "delete");
            }
            return;
        }
        if matches!(id, "confirm.remove" | "confirm.deleteFiles") && self.overlay.visible() {
            let frozen = std::mem::take(&mut self.removal);
            let completed = self.overlay.completed_only();
            let strip_only = self.overlay.strip_only;
            self.overlay.close();
            if completed {
                self.offer_cleanup(frozen, strip_only);
            } else {
                self.start_removal(frozen, false, id == "confirm.deleteFiles");
            }
            return;
        }
        self.overlay.close();
        self.cancel_package = None;
        self.cancel_job = None;
        self.removal.clear();
        self.searching = id == "search";
        if let Some(key) = id.strip_prefix("nav:") {
            self.active = if key == "waiting" { "waitTB" } else { key }.into();
            self.list.package = None;
            self.list.clear();
            self.list.scroll_y = 0.;
            self.refresh();
        } else if id.starts_with("expand:")
            || id.starts_with("package:")
            || id.starts_with("torrent-expand:")
        {
            let rows = if self.active == "all" && self.query.is_empty() {
                &self.jobs
            } else {
                &self.filtered
            };
            if self.list.activate(id, rows, mods.ctrl, mods.shift) {
                if !id.starts_with("torrent-expand:") {
                    self.details();
                }
                self.refresh_inline_files();
            }
        } else if let Some(key) = id.strip_prefix("inspector.child:") {
            let Some(group) = self.list.package.clone() else {
                return;
            };
            if !self.list.groups.iter().any(|g| {
                g["id"] == group
                    && g["jobIds"]
                        .as_array()
                        .is_some_and(|ids| ids.iter().any(|j| j == key))
            }) {
                return;
            }
            if !self.visible().iter().any(|j| j["id"] == key) {
                self.notice = "Clear the filter to view this package member.".into();
                return;
            }
            let tab = self.inspector.tab;
            self.list.expand_group(&group);
            self.select(key);
            if self.list.focus.as_deref() == Some(key) {
                self.return_group = Some((group, key.into(), tab));
            }
        } else if id == "inspector.back" {
            if let Some((group, key, tab)) = self.return_group.take()
                && self.list.focus.as_deref() == Some(&key)
                && self.list.groups.iter().any(|g| {
                    g["id"] == group
                        && g["jobIds"]
                            .as_array()
                            .is_some_and(|ids| ids.iter().any(|j| j == &key))
                })
            {
                self.command(&format!("package:{group}"));
                self.inspector.tab = tab;
                self.command(&format!("inspector.file:{key}"));
            }
        } else if id.starts_with("inspector.file:") {
            self.inspector.activate(id);
        } else if let Some(key) = id.strip_prefix("fold:") {
            if !self.folded.remove(key) {
                self.folded.insert(key.into());
            }
        } else if let Some(tab) = id.strip_prefix("inspector.tab:") {
            self.inspector.tab = tab.parse().unwrap_or(0);
            self.inspector.scroll = 0.;
        } else {
            match id {
                "retry" if !self.online => {
                    if let Some(client) = &self.client {
                        client.retry();
                    }
                }
                "inspector.stopAll" | "inspector.resumeAll" if self.online => {
                    if let Some(package) = &self.list.package {
                        let action = if id == "inspector.stopAll" {
                            "pause"
                        } else {
                            "resume"
                        };
                        if self.supports("groupMembershipGuard")
                            && let Some(ids) = self
                                .list
                                .groups
                                .iter()
                                .find(|g| g["id"] == *package)
                                .and_then(|g| g["jobIds"].as_array())
                        {
                            self.send(
                                "group.action",
                                json!({"groupId":package,"action":action,"expectedJobIds":ids}),
                                false,
                            );
                        } else {
                            self.notice =
                                "Update the Host to control exactly the reviewed package.".into();
                        }
                    }
                }
                "search" => {}
                "cancel" => {}
                "exit" if !self.pending_write() && !self.browser.running() => {
                    if let Some(notify) = self.managed.notify.clone() {
                        self.lifecycle.exit_pending =
                            crate::ipc::exit_local(move |msg| notify(msg)).is_ok();
                    }
                    self.notice = if self.lifecycle.exit_pending {
                        "Stopping Inbound on this PC…"
                    } else {
                        "Could not reach the local Host."
                    }
                    .into();
                }
                "theme" => {
                    self.dark = !self.dark;
                    if let (Some(f), Some(post)) = (&self.floating, &self.managed.notify) {
                        post(Update::Floating(f.token, crate::floating::Action::Redraw));
                    }
                }
                "material.mica" => self.acrylic = false,
                "material.acrylic" => self.acrylic = true,
                "stop-all" if self.online => {
                    self.send("jobs.pauseAll", json!({}), false);
                }
                "resume" | "stop" if self.online => {
                    let (kind, flag) = if id == "resume" {
                        ("job.resume", "canResume")
                    } else {
                        ("job.pause", "canPause")
                    };
                    let targets: Vec<_> = self
                        .visible()
                        .iter()
                        .filter(|j| {
                            j[flag] == true
                                && j["id"]
                                    .as_str()
                                    .is_some_and(|key| self.list.selected.contains(key))
                        })
                        .map(|j| {
                            (
                                kind,
                                j["id"].clone(),
                                j["fileName"]
                                    .as_str()
                                    .filter(|s| !s.is_empty())
                                    .unwrap_or("Download")
                                    .to_owned(),
                            )
                        })
                        .collect();
                    if !self.bulk_pending.is_empty() {
                        self.notice = "Wait for the current selection to finish.".into();
                        return;
                    }
                    self.bulk.extend(targets);
                    self.pump_bulk();
                }
                "dismiss" => self.notice.clear(),
                "speed" => {
                    self.graph = !self.graph;
                    if self.graph {
                        self.graph_summary = false;
                        self.refresh_history();
                    }
                }
                "rail.toggle" => self.compact = !self.compact,
                "inspector.float" => self.open_mini(),
                "inspector.close" => {
                    self.hide_inspector = true;
                    self.details();
                }
                "inspector.popout" => {
                    self.inspector.expanded = !self.inspector.expanded;
                    self.inspector.scroll = 0.;
                }
                "inspector" => {
                    self.hide_inspector = !self.hide_inspector;
                    self.details();
                }
                "inspector.resume" | "inspector.retry" | "inspector.stop" | "inspector.folder"
                | "open" => {
                    let kind = match id {
                        "inspector.resume" => "job.resume",
                        "inspector.retry" => "job.retry",
                        "inspector.stop" => "job.pause",
                        "inspector.folder" => "job.reveal",
                        _ => "job.open",
                    };
                    if let Some(job) = self.detail_id().map(str::to_owned) {
                        if matches!(id, "open" | "inspector.folder")
                            && !self
                                .jobs
                                .iter()
                                .any(|j| j["id"] == job && self.shell_file_allowed(j, id == "open"))
                        {
                            return;
                        }
                        self.send(kind, json!({"jobId":job}), false);
                    }
                }
                _ => {
                    let jobs = if self.active == "all" && self.query.is_empty() {
                        &self.jobs
                    } else {
                        &self.filtered
                    };
                    if self.list.activate(id, jobs, mods.ctrl, mods.shift) {
                        if id.starts_with("row:") || id.starts_with("torrent-file:") {
                            self.details();
                        }
                    } else if !id.is_empty() && !id.starts_with("sort:") && !id.starts_with("list:")
                    {
                        self.notice = "This action is unavailable in the current view.".into();
                    }
                }
            }
        }
    }
    pub fn draw(&mut self, p: &mut Painter<'_>, bounds: Rect) {
        self.draw_scene(p, bounds, None);
    }

    fn draw_scene(
        &mut self,
        p: &mut Painter<'_>,
        bounds: Rect,
        mut window: Option<&mut Cx<'_, Update>>,
    ) {
        use mdshared_ui::anim::fluent;
        let _materials = crate::feedback::Materials::enter(
            self.contrast.is_none() && window.as_ref().is_some_and(|cx| cx.frosted()),
        );
        let mut anim = window
            .as_deref_mut()
            .filter(|cx| {
                self.contrast.is_none() && !cx.hidden() && cx.window().is_minimized() != Some(true)
            })
            .map(|cx| cx.anim());
        let _modality = self.feedback.scope(self.contrast.is_some());
        self.list.contrast = self.contrast;
        self.list.quick_enabled = self.quick_available();
        self.list.quick_folder = !self.managed.remote() && crate::local_desktop(&self.hello);
        self.list.quick_float = true;
        self.list.archive_actions = self.supports("archives");
        self.cancel_obscured_cleanup();
        let mut hits = Vec::new();
        let mut hit = |r: Rect, action: &str| hits.push((r, action.to_owned()));
        let categories = filters::categories(&self.settings);
        let cats: Vec<_> = categories.iter().map(String::as_str).collect();
        let folded: Vec<_> = self.folded.iter().map(String::as_str).collect();
        let keys = [
            "all",
            "unf",
            "unf:active",
            "unf:queued",
            "unf:failed",
            "completed",
            "tor",
            "tor:seeding",
            "tor:downloading",
            "tor:stopped",
            "tor:active",
            "tor:files",
            "tor:completed",
            "tor:errored",
            "tor:checking",
            "tor:stalled",
            "pwd",
            "attention",
            "fromTB",
            "waitTB",
            "extractions",
        ];
        let cat_keys: Vec<_> = cats.iter().map(|c| format!("cat:{c}")).collect();
        let standalone = self.archive.records(&self.jobs, false).count();
        let mut counts = filters::rail_counts(
            &self.jobs,
            &self.provider,
            &self.settings,
            keys.into_iter().chain(cat_keys.iter().map(String::as_str)),
            standalone,
        );
        let peers: u64 = self
            .jobs
            .iter()
            .filter_map(|j| j["torrent"]["peers"].as_u64())
            .sum();
        let torrent_status = self.network["dhtNodes"]
            .as_u64()
            .map(|n| format!("⇄ {peers} peers · DHT {n} nodes"))
            .unwrap_or_default();
        let down = rate(
            self.jobs
                .iter()
                .filter_map(|j| j["bytesPerSecond"].as_f64())
                .sum(),
        );
        let up = rate(
            self.jobs
                .iter()
                .filter_map(|j| j["torrent"]["uploadRate"].as_f64())
                .sum(),
        );
        let rail_key = self
            .screens
            .sites
            .rail_key()
            .or_else(|| self.screens.provider.visible().then(|| "torbox".into()));
        if let Some(n) = self.torbox_count {
            counts.push(("torbox", n));
        }
        if let Some(queues) = self.settings["queues"].as_array() {
            counts.push(("queues", queues.len()));
        }
        if !self.rail_queues.is_empty() {
            let mut totals = std::collections::HashMap::<i64, usize>::new();
            for j in &self.jobs {
                if j["isQueued"] == true
                    && let Some(id) = j["queueId"].as_i64()
                {
                    *totals.entry(id).or_default() += 1;
                }
            }
            for (id, key, _) in &self.rail_queues {
                counts.push((key, totals.get(id).copied().unwrap_or_default()));
            }
        }
        if !self.sites.is_empty() {
            counts.push(("sites-home", self.sites.len()));
        }
        let details: Vec<_> = self
            .sites
            .iter()
            .map(|site| self.screens.sites.rail_details(site))
            .collect();
        let remotes: Vec<_> = self
            .sites
            .iter()
            .zip(&details)
            .map(|(s, (kind, activity, progress))| shell::Remote {
                id: s["id"].as_str().unwrap_or_default(),
                name: s["name"].as_str().unwrap_or_default(),
                kind,
                activity,
                progress: *progress,
                tone: match s["reach"].as_str() {
                    Some("ok") => shell::Tone::Ok,
                    Some("trouble") => shell::Tone::Warning,
                    _ => shell::Tone::Muted,
                },
            })
            .collect();
        let updater = self.supports("updater");
        let can_limit = self.can_limit();
        let selected = |j: &&Value| {
            j["id"]
                .as_str()
                .is_some_and(|id| self.list.selected.contains(id))
        };
        let one = self.jobs.iter().find(|j| {
            selected(j)
                && self.list.selected.len() == 1
                && j["id"].as_str() == self.list.focus.as_deref()
        });
        let catalog = self.supports("remote")
            && !self.list.selected.is_empty()
            && crate::provider::catalog_job(
                &self.list.selected.iter().cloned().collect::<Vec<_>>(),
                &self.provider,
                &self.list.groups,
            )
            .is_some();
        let job_action = |id: &str| match id {
            "torrent.openJob" => one.is_some_and(crate::intake::opens_as_torrent),
            "catalog.show" => catalog,
            "open" | "inspector.folder" => {
                one.is_some_and(|j| self.shell_file_allowed(j, id == "open"))
            }
            "properties" => one.is_some(),
            "inspector.float" => self.mini_target().is_some(),
            "inspector.retry" => one.is_some_and(|j| j["state"] == "failed"),
            "inspector.refreshUrl" => one.is_some_and(filters::can_refresh_url),
            "delete" => !self.list.selected.is_empty(),
            "resume" | "stop" => self.jobs.iter().filter(selected).any(|j| {
                j[if id == "resume" {
                    "canResume"
                } else {
                    "canPause"
                }] == true
            }),
            _ => false,
        };
        let job_commands = [
            "torrent.openJob",
            "catalog.show",
            "open",
            "inspector.folder",
            "inspector.float",
            "properties",
            "inspector.retry",
            "inspector.refreshUrl",
            "delete",
            "resume",
            "stop",
        ]
        .map(|key| (key, self.online && job_action(key)));
        let limit = self.limit_label();
        let meeting_command = self.meeting_command();
        let remote = self.supports("remote");
        let sites = self.supports("sites");
        let completed = self.online
            && self.undo.is_none()
            && !self.pending_write()
            && self.jobs.iter().any(|j| j["state"] == "completed");
        let pausable = self.online && self.jobs.iter().any(|j| j["canPause"] == true);
        let local_tools =
            self.online && !self.managed.remote() && crate::local_desktop(&self.hello);
        let archive_file = self.online && self.supports("archives");
        let password_selected = archive_file
            && self.overlay.visible()
            && !self.pending_write()
            && self.archive.can_password_selected(
                &self.jobs,
                &self.list.groups,
                self.list.package.as_deref(),
                &self.list.selected,
            );
        let cleanup =
            local_tools && self.hello["hostKind"] == "windows" && self.supports("orphanScanGuard");
        let guarded_move = self.supports("moveSourceGuard");
        let repair = self.browser.can_repair();
        let can_exit = !self.pending_write() && !self.browser.running();
        let queue_control = self.can_control_queue();
        let toolbar_queue = self.toolbar_queue();
        let some = self.online && !self.list.selected.is_empty();
        let can_edit_jobs = some && self.supports("jobs") && !self.pending_write();
        let (selection_actions, can_ungroup, can_rename) =
            if can_edit_jobs && self.overlay.showing_jobs() {
                let jobs = self.visible().iter().filter(selected);
                let actions = self.selection_actions(jobs.clone());
                let membership = crate::job_tools::package_menu_eligibility(
                    "ungroup",
                    &self.hello,
                    jobs,
                    &self.list.groups,
                );
                (actions, membership.is_ok(), membership == Ok(true))
            } else {
                (queue_menu::Actions::default(), false, false)
            };
        let single = some && one.is_some_and(|j| j["torrent"].is_null());
        let can_group = can_edit_jobs
            && (2..=1000).contains(&self.list.selected.len())
            && self.list.selected_row_count() >= 2
            && !self
                .jobs
                .iter()
                .filter(selected)
                .any(|j| !j["torrent"].is_null());
        let can_move = single
            && guarded_move
            && one.is_some_and(|j| {
                j["state"] == "completed" && j["fileRemovedAfterExtraction"] != true
            });
        let can_redownload = single
            && one.is_some_and(|j| {
                matches!(
                    j["state"].as_str(),
                    Some("completed" | "failed" | "cancelled")
                )
            });
        let enabled = |id: &str| {
            matches!(
                id,
                "menu"
                    | "server"
                    | "theme"
                    | "material.mica"
                    | "material.acrylic"
                    | "palette"
                    | "columns"
                    | "inspector"
                    | "search"
                    | "rail.toggle"
            ) || matches!(id, "about" | "browser-ext" | "whats-new")
                || id == "browser.diagnostics" && local_tools
                || id == "browser.repair" && repair
                || id == "options" && self.managed.remote()
                || id == "exit" && can_exit
                || queue_control && (id == "queueMenu" || id.starts_with("quickQueue:"))
                || toolbar_queue.as_ref().is_some_and(|bar| bar.enabled(id))
                || can_limit
                    && (id == "limit"
                        || id.starts_with("limit:")
                            && (!id.starts_with("limit:meeting:")
                                || meeting_command.as_deref() == Some(id)))
                || job_commands.contains(&(id, true))
                || id == "downloadNext" && queue_control
                || local_tools && matches!(id, "export-list" | "import-list")
                || cleanup && id == "clean-orphans"
                || archive_file && id == "archive.file"
                || archive_file && some && id == "archive.selected"
                || password_selected && id == "archive.passwordSelected"
                || can_redownload && id == "redownload"
                || can_move && id == "moveRename"
                || can_group && id == "group"
                || can_ungroup && id == "ungroup"
                || can_rename && id == "renamePackage"
                || can_edit_jobs && id == "changeCategory"
                || some
                    && match id {
                        "priority" => selection_actions.priority,
                        "assignQueue" => selection_actions.assign,
                        "detachQueue" => selection_actions.detach,
                        _ => false,
                    }
                || (id == "delete-completed" && completed)
                || (id == "stop-all" && pausable)
                || (self.online
                    && (matches!(
                        id,
                        "add"
                            | "statistics"
                            | "scheduler"
                            | "queues"
                            | "nav:queues"
                            | "options"
                            | "speed"
                    ) || id == "update" && updater
                        || remote
                            && matches!(
                                id,
                                "nav:torbox" | "torbox" | "torbox-hosters" | "container-import"
                            )
                        || sites
                            && (id.starts_with("nav:remote:")
                                || matches!(
                                    id,
                                    "nav:sites-home"
                                        | "nav:sites-transfers"
                                        | "nav:sites-add"
                                        | "sites-add"
                                        | "sites-transfers"
                                        | "sites-home"
                                        | "remotes"
                                ))))
                || id.starts_with("fold:")
                || id.starts_with("nav:cat:")
                || id.starts_with("nav:queue:")
                || id.starts_with("nav:tor:")
                || id.strip_prefix("nav:").is_some_and(|k| keys.contains(&k))
        };
        let remote_error = !self.online && !self.unreachable.is_empty();
        let offline_status = if remote_error {
            format!("Not connected: {} unreachable", self.unreachable)
        } else if self.disconnected {
            "Not connected: pipe closed — reconnecting".into()
        } else {
            "Connecting…".into()
        };
        let search_layout = std::cell::Cell::new(None);
        let search_focused = self.searching && self.shell_input();
        self.history_bounds = None;
        self.status_bounds =
            (bounds.h >= 74.).then(|| Rect::new(bounds.x, bounds.bottom() - 28., bounds.w, 28.));
        let running_queues: Vec<_> = self.settings["queues"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|q| q["isRunning"] == true && self.online)
            .filter_map(|q| q["id"].as_i64())
            .collect();
        let shell = Shell {
            free_space: self.disk.label(&self.settings, self.managed.remote()),
            running_queues: &running_queues,
            queue: toolbar_queue.as_ref().map(|bar| {
                (
                    bar.label.as_str(),
                    if bar.running {
                        bar.stop.as_str()
                    } else {
                        bar.start.as_str()
                    },
                    bar.running,
                )
            }),
            release_notes: self.online && !self.managed.remote() && !self.updates.has_newer(),
            contrast: self.contrast,
            limit: &limit,
            update: if self.disconnected && !remote_error {
                &self.offline_version
            } else {
                self.updates.badge()
            },
            dark: self.dark,
            active: rail_key.as_deref().unwrap_or(&self.active),
            inspector_open: !self.hide_inspector,
            collapsed: self.compact,
            server: if self.unreachable.is_empty() {
                self.managed.name()
            } else {
                &self.unreachable
            },
            query: self.query.text(),
            search_layout: Some(&search_layout),
            focused: search_focused,
            folded: &folded,
            categories: &cats,
            queues: &self.rail_queues,
            counts: &counts,
            selected: self.list.selected.len(),
            download: if self.online { &down } else { "— MB/s" },
            upload: if self.online { &up } else { "— MB/s" },
            history: &self.history,
            speed_open: self.online && self.graph,
            connection: if self.online {
                "Connected"
            } else {
                &offline_status
            },
            tone: if self.online {
                Tone::Ok
            } else if remote_error {
                Tone::Error
            } else {
                Tone::Warning
            },
            hovered: if self.overlay.visible() {
                ""
            } else {
                &self.hover
            },
            remotes: &remotes,
            torrent_status: &torrent_status,
            remote_status: &if self.online {
                self.screens.sites.footer_status()
            } else {
                String::new()
            },
            enabled: Some(&enabled),
            ..Default::default()
        };
        self.rail.accent_progress = anim
            .as_deref_mut()
            .map(|a| a.value_from(("rail-accent", shell.active), 0_f32, 1., fluent::ENTER));
        self.list.stale_remote = !self.online;
        let show_strip = !self.screens.sites.visible() && !self.screens.provider.visible();
        let strip_jobs = if self.active == "all" && self.query.is_empty() {
            &self.jobs
        } else {
            &self.filtered
        };
        let blocked: Vec<_> = if show_strip && some {
            [
                filters::REMOVE_COMPLETED,
                "stop",
                "resume",
                "archive.passwordSelected",
                "inspector.queue",
                "inspector.folder",
                "inspector.float",
                "inspector.refreshUrl",
                "inspector.retry",
            ]
            .into_iter()
            .filter(|id| !self.strip_enabled(id))
            .collect()
        } else {
            vec![]
        };
        let mut area = shell::draw_with_rail(
            p,
            bounds,
            &shell,
            &mut self.rail,
            &mut hit,
            |p, mut rest, hit| {
                // The expanded chart labels the newest rates as "Now".
                let header = graph::Graph::panel_height(rest, true);
                let expanded = graph::Graph::panel_height(rest, false);
                let target = if !self.online || !self.graph {
                    0.
                } else if self.graph_summary {
                    header
                } else {
                    expanded
                };
                // Animate only explicit open/fold changes. Changing window size
                // starts a fresh track so it cannot leave stale hit regions.
                let height = anim.map_or(target, |a| {
                    a.value(
                        ("speed-drawer", rest.w.to_bits(), rest.h.to_bits()),
                        target,
                        fluent::MOVE,
                    )
                });
                if self.online && height > 0. {
                    self.chart.sync_upload(&self.jobs, self.chart.host_now());
                    let summary = self.graph_summary && height <= header;
                    let full = if summary { header } else { expanded };
                    let bottom = rest.bottom();
                    if height == expanded && !summary {
                        self.history_bounds =
                            Some(Rect::new(rest.x, bottom - height, rest.w, height));
                    }
                    let clip = p.clip(rest);
                    let shifted = Rect {
                        y: rest.y + full - height,
                        ..rest
                    };
                    self.chart
                        .draw(p, shifted, self.dark, summary, &mut |r, id| {
                            if self.graph && r.bottom() <= bottom {
                                hit(r, id)
                            }
                        });
                    p.restore(clip);
                    rest.h -= height;
                }
                if self.disconnected {
                    let state = if self.pairing_ended {
                        "rejected"
                    } else if self.unreachable.is_empty() {
                        "disconnected"
                    } else {
                        "error"
                    };
                    crate::workspace::banner(
                        p,
                        Rect { h: 43., ..rest },
                        state,
                        &self.unreachable,
                        self.dark,
                        hit,
                    );
                    rest.y += 43.;
                    rest.h -= 43.;
                }
                let banner = if self.managed.remote() {
                    self.server_notice.banner(p, rest, self.dark, hit)
                } else {
                    self.browser.draw_hint(p, rest, self.dark, hit)
                };
                rest.y += banner;
                rest.h = (rest.h - banner).max(0.);
                if show_strip {
                    rest = filters::draw_with_options(
                        p,
                        rest,
                        &self.active,
                        strip_jobs,
                        &self.list,
                        self.dark,
                        &filters::DrawOptions {
                            counts: &counts,
                            enabled: Some(&|id| !blocked.contains(&id)),
                            hovered: if self.overlay.visible() {
                                ""
                            } else {
                                &self.hover
                            },
                        },
                        hit,
                    );
                }
                if self.active == "extractions"
                    || self.archive.inline()
                    || self.archive.has_notice()
                {
                    self.archive.bar(p, rest, self.dark, hit)
                } else {
                    rest
                }
            },
        );
        self.query.draw(p, search_layout.get(), search_focused);
        if let Some(cx) = window.as_deref_mut() {
            cx.frost(p, Rect { h: 46., ..bounds });
            cx.frost(p, Rect::new(bounds.x, bounds.bottom() - 28., bounds.w, 28.));
            cx.frost(p, Rect::new(bounds.x, area.y, area.x - bounds.x, area.h));
        }
        self.pane = Rect::default();
        let workspace = area;
        let package = self
            .list
            .package
            .as_ref()
            .and_then(|id| self.list.groups.iter().find(|g| g["id"] == *id));
        if let Some(group) = package {
            self.inspector.jobs = Value::Array(
                self.jobs
                    .iter()
                    .filter(|j| {
                        group["jobIds"]
                            .as_array()
                            .is_some_and(|ids| ids.contains(&j["id"]))
                    })
                    .cloned()
                    .collect(),
            );
        }
        if !self.hide_inspector
            && let Some(job) = package.or_else(|| {
                self.list
                    .focus
                    .as_ref()
                    .and_then(|id| self.jobs.iter().find(|j| j["id"] == *id))
            })
            && let Some(mut pane) = shell::split_inspector(&mut area)
        {
            // The torrent file table needs room for six columns and a useful
            // filename. Never take the list's minimum width to get it.
            if job["torrent"].is_object() {
                let extra = (460. - pane.w).min((area.w - 320.).max(0.));
                area.w -= extra;
                pane.x -= extra;
                pane.w += extra;
            }
            // Single-window v1: give connection details room for all six
            // columns without losing the list, selection or edit draft.
            if self.inspector.expanded {
                let extra = (area.w - 320.).clamp(0., 360.);
                area.w -= extra;
                pane.x -= extra;
                pane.w += extra;
            }
            self.pane = pane;
            self.inspector.float_disabled = self.mini_target().is_none();
            self.inspector.queue_name = job["queueId"]
                .as_i64()
                .filter(|_| job["isQueued"] == true)
                .and_then(|id| self.list.queue_names.get(&id).cloned());
            self.inspector.global_completion = self.settings["showCompletionDialog"].as_bool();
            self.inspector.child_view =
                self.return_group.as_ref().is_some_and(|(group, key, _)| {
                    job["id"] == *key
                        && self.list.groups.iter().any(|g| {
                            g["id"] == *group
                                && g["jobIds"]
                                    .as_array()
                                    .is_some_and(|ids| ids.iter().any(|id| id == key))
                        })
                });
            self.inspector.can_start_seeding =
                self.supports("torrents") && self.settings["torrentsEnabled"] == true;
            if self.inspector.tab == 5 {
                self.inspector.global_goal = inspector::global_goal(&self.settings);
            }
            self.inspector.pointer = Some(self.pointer);
            self.inspector.waiting_note =
                if self.online && package.is_none() && self.supports("settings") {
                    queue_menu::waiting_note(&self.settings, job)
                } else {
                    None
                };
            self.inspector.folder_disabled = if package.is_some() {
                let target = self.detail_id();
                !self
                    .jobs
                    .iter()
                    .any(|j| j["id"].as_str() == target && self.shell_file_allowed(j, false))
            } else {
                !self.shell_file_allowed(job, false)
            };
            if self.online {
                inspector::draw(p, self.pane, &mut self.inspector, job, self.dark, &mut hit);
            } else {
                let mut cached = job.clone();
                hide_live_metrics(&mut cached);
                if let Some(members) = self.inspector.jobs.as_array_mut() {
                    members.iter_mut().for_each(hide_live_metrics);
                }
                inspector::draw(
                    p,
                    self.pane,
                    &mut self.inspector,
                    &cached,
                    self.dark,
                    &mut |r, id| {
                        if id == "inspector.close" {
                            hit(r, id);
                        }
                    },
                );
            }
        }
        let jobs = if self.active == "all" && self.query.is_empty() {
            &self.jobs
        } else {
            &self.filtered
        };
        let records_top = area.y;
        let area = if matches!(self.active.as_str(), "all" | "extractions") {
            if self.key_focus.starts_with("archive.") {
                self.archive
                    .reveal_standalone(&self.key_focus, &self.jobs, self.query.text());
            }
            self.archive
                .standalone(p, area, self.dark, &self.jobs, self.query.text(), &mut hit)
        } else {
            area
        };
        if jobs.is_empty() && self.list.provider.is_empty() {
            let state = if !self.online && !self.disconnected {
                "loading"
            } else if self.active == "waitTB" {
                "no-waiting"
            } else if self.online
                && self.jobs.is_empty()
                && self.query.is_empty()
                && self.active == "all"
            {
                "empty"
            } else {
                "no-matches"
            };
            if area.y == records_top {
                if self.online {
                    hit(area, "list:empty");
                }
                crate::workspace::draw(p, area, state, self.dark, &mut hit);
            }
        } else {
            self.list
                .scrollbar_state(&self.hover, self.pressed.as_deref());
            // The icon column and unused header space also open the chooser.
            hit(
                Rect {
                    h: list::HEADER.min(area.h),
                    ..area
                },
                "list:header",
            );
            list::draw(p, area, &mut self.list, jobs, self.dark, &mut hit);
            if remote_error && self.contrast.is_none() {
                p.fill_a(area, if self.dark { [23; 3] } else { [255; 3] }, 0.5);
            }
        }
        if let Some(offer) = &self.undo {
            offer.draw(
                p,
                area,
                self.dark,
                self.contrast,
                self.searching || self.file_search,
                &mut hit,
            );
        } else if self.notice.is_empty()
            && let Some(added) = &self.provider_added
        {
            let bar = Rect::new(area.x, area.bottom() - 36., area.w, 36.);
            p.fill(bar, [25, 58, 73]);
            p.text(
                Face::Ui,
                13.,
                bar.x + 12.,
                bar.cy(),
                &added.message,
                [255; 3],
                (bar.w - 155.).max(0.),
            );
            for (i, (label, key)) in [
                ("Show", "added.show"),
                ("Back", "added.back"),
                ("×", "added.close"),
            ]
            .into_iter()
            .enumerate()
            {
                let b = Rect::new(
                    bar.right() - 145. + i as f32 * 52.,
                    bar.y,
                    if i == 2 { 40. } else { 50. },
                    36.,
                );
                p.text(
                    Face::Ui,
                    13.,
                    b.x + 4.,
                    b.cy(),
                    label,
                    [166, 219, 255],
                    b.w - 4.,
                );
                hit(b, key);
            }
        } else if !self.notice.is_empty() {
            let width = (area.w - 44.).max(1.);
            let max_lines = ((area.h - 16.) / 20.).clamp(1., 12.) as usize;
            let lines: Vec<_> = self
                .notice
                .lines()
                .take(max_lines)
                .flat_map(|line| crate::updates::wrap(p, line, 13., width))
                .take(max_lines)
                .collect();
            let height = 16. + 20. * lines.len().max(1) as f32;
            let bar = Rect::new(area.x, area.bottom() - height, area.w, height);
            p.fill(bar, [92, 51, 20]);
            for (i, line) in lines.iter().enumerate() {
                p.text(
                    Face::Ui,
                    13.,
                    bar.x + 12.,
                    bar.y + 18. + 20. * i as f32,
                    line,
                    [255; 3],
                    width,
                );
            }
            p.text_right(Face::Ui, 15., bar.right() - 12., bar.cy(), "×", [255; 3]);
            hit(bar, "dismiss");
        }
        let dialog_area = Rect::new(bounds.x, bounds.y + 46., bounds.w, (bounds.h - 74.).max(0.));
        self.updates.motion = None;
        self.screens.provider.set_detail_hidden(self.hide_inspector);
        self.screens
            .draw(p, dialog_area, workspace, self.dark, &mut hits);
        if self.notice_modal()
            || self.info.visible()
            || self.updates.visible()
            || self.archive.visible()
        {
            hits.clear();
            let mut target = |r, id: &str| hits.push((r, id.to_owned()));
            if self.browser.confirming() {
                self.browser
                    .draw_confirmation(p, dialog_area, self.dark, &mut target);
            } else if self.server_notice.visible() {
                self.server_notice
                    .draw(p, dialog_area, self.dark, &mut target);
            } else if self.info.visible() {
                self.info.draw(p, dialog_area, self.dark, &mut target);
            } else if self.updates.visible() {
                self.updates.draw(p, dialog_area, self.dark, &mut target);
            } else {
                p.fill_a(dialog_area, [0; 3], if self.dark { 0.54 } else { 0.28 });
                self.archive.draw(p, dialog_area, self.dark, &mut target);
            }
        } else if let Some(add) = &mut self.add
            && !self.screens.in_intake()
        {
            hits.clear();
            crate::add::draw(p, bounds, add, self.dark, &mut |r, id| {
                hits.push((r, id.into()))
            });
        } else if self.overlay.visible() {
            self.overlay.attach(
                &hits,
                &limit,
                window
                    .as_deref_mut()
                    .filter(|cx| {
                        self.contrast.is_none()
                            && !cx.hidden()
                            && cx.window().is_minimized() != Some(true)
                    })
                    .map(|cx| cx.anim()),
            );
            hits.clear();
            self.overlay.draw(
                p,
                bounds,
                &self.list,
                if self.removal.is_empty() {
                    jobs
                } else {
                    &self.removal
                },
                self.dark,
                &|id| enabled(id) && (!self.screens.options.visible() || id == "server"),
                &mut |r, id| hits.push((r, id.into())),
            );
        }
        if self.managed.ui.visible() {
            let tab = hits.iter().find(|(_, id)| id == "server").map(|(r, _)| *r);
            let title = if self.unreachable.is_empty() {
                self.managed.name()
            } else {
                &self.unreachable
            }
            .to_owned();
            self.managed.ui.attach(tab, title);
            hits.clear();
            self.managed
                .ui
                .draw(p, bounds, self.dark, &mut |r, id| hits.push((r, id.into())));
        }
        self.hits = hits;
        let feedback_anim = window
            .filter(|cx| {
                self.contrast.is_none() && !cx.hidden() && cx.window().is_minimized() != Some(true)
            })
            .map(|cx| cx.anim());
        self.feedback.paint(p, &self.hits, self.dark, feedback_anim);
        self.focus_frame(p);
        if search_focused {
            self.query.draw_menu(p, bounds, self.dark);
        }
    }
}

impl Desktop {
    fn move_selection(&mut self, x: f32, y: f32) {
        let jobs = if self.active == "all" && self.query.is_empty() {
            &self.jobs
        } else {
            &self.filtered
        };
        self.list.update_marquee(x, y, jobs);
    }
    // Keep simple clicks and double-clicks intact. Drag out a completed
    // local file by its name or icon; Ctrl always extends the selection.
    fn start_row_selection(&mut self, x: f32, y: f32) -> bool {
        let Some(id) = self.pressed.as_deref() else {
            return false;
        };
        let (sx, sy) = self.press_origin;
        if !(id.starts_with("row:")
            || id.starts_with("package:")
            || id.starts_with("torrent-file:"))
            || (x - sx).hypot(y - sy) < 6.
            || !self.shell_input()
        {
            return false;
        }
        if !self.press_ctrl
            && self.online
            && !self.managed.remote()
            && let Some(key) = id.strip_prefix("row:")
            && self.list.file_drag_origin(sx)
            && self
                .jobs
                .iter()
                .any(|job| job["id"] == key && can_drag(&self.hello, job))
        {
            return false;
        }
        if !self.list.begin_marquee(sx, sy, self.press_ctrl) {
            return false;
        }
        self.list.provider_selected.clear();
        self.list_focus = true;
        self.searching = false;
        self.pressed = Some("list:blank".into());
        true
    }
}

impl host::App for Desktop {
    fn damage_regions(&self) -> bool {
        true
    }
    type Message = Update;
    fn accessibility(
        &mut self,
        cx: &mut Cx<'_, Update>,
        tree: &mut mdshared_ui::a11y::Tree,
    ) -> mdshared_ui::a11y::accesskit::NodeId {
        let focused = if self.overlay.visible() {
            self.overlay.focused()
        } else if self.screens.intake.container_visible() {
            &self.key_focus
        } else if let Some(add) = &self.add {
            add.focus_id()
        } else if self.searching {
            "search"
        } else {
            &self.key_focus
        };
        let focus = crate::access::build(
            tree,
            cx.scale(),
            &self.hits,
            self.visible(),
            &self.list,
            focused,
            crate::access::View {
                sites: &self.sites,
                options: Some(&self.screens.options),
                links: self.add.as_ref().and_then(|a| a.links_bounds()),
                intake: Some(&self.screens.intake),
                inspector_tab: self.inspector.tab,
                search_enabled: self.shell_input(),
                palette_query: self.overlay.palette_query_bounds(),
            },
        );
        self.announcements.attach(
            tree,
            &self.jobs,
            self.online,
            self.disconnected,
            &self.notice,
        );
        focus
    }
    fn start(&mut self, cx: &mut Cx<'_, Update>) {
        self.contrast = mdshared_ui::platform::system_contrast_colors();
        self.listen(cx);
        #[cfg(windows)]
        {
            let wake = cx.proxy();
            crate::file_icons::start(move || {
                wake.send(Update::FileIconsReady);
            });
        }
        {
            let proxy = cx.proxy();
            self.managed.notify = Some(std::sync::Arc::new(move |u| {
                proxy.send(u);
            }));
            self.connect_selected();
        }
    }
    fn raw(&mut self, cx: &mut Cx<'_, Update>, event: &winit::event::WindowEvent) {
        if matches!(
            event,
            winit::event::WindowEvent::Resized(_) | winit::event::WindowEvent::Focused(_)
        ) && let Some(f) = &mut self.floating
        {
            f.visibility(cx.hidden() || cx.window().is_minimized() == Some(true));
        }
    }
    fn message(&mut self, cx: &mut Cx<'_, Update>, update: Update) {
        if let Update::Floating(token, action) = update {
            self.mini_action(cx, token, action);
            self.sync_mini(cx);
            cx.request_redraw_all();
            return;
        }
        if cx.hidden() || cx.window().is_minimized() == Some(true) {
            self.suspend_graph();
        }
        if matches!(update, Update::Activate(..)) {
            if cx.hidden() {
                cx.show_window();
            }
            if cx.window().is_minimized() == Some(true) {
                cx.restore();
            }
            cx.window().focus_window();
        }
        self.overlay.invalidate_glass();
        self.managed.ui.invalidate_glass();
        let plan = self.frame_plan(&update);
        self.apply(update);
        self.sync_mini(cx);
        if self.lifecycle.exiting {
            self.save_window(cx);
            cx.exit();
            return;
        }
        self.dispatch_activation();
        self.finishes.schedule(cx);
        match plan {
            damage::Frame::Rates(rows, footer) if self.shell_input() && self.notice.is_empty() => {
                cx.request_redraw(rows);
                cx.request_redraw(footer);
            }
            damage::Frame::Spark(_, old)
                if old == self.history && self.shell_input() && self.notice.is_empty() =>
            {
                self.chart.cancel_scroll();
                self.schedule_history(cx);
            }
            damage::Frame::Unchanged if self.shell_input() && self.notice.is_empty() => {}
            damage::Frame::Spark(r, _) | damage::Frame::Region(r)
                if self.shell_input() && self.notice.is_empty() =>
            {
                cx.request_redraw(r)
            }
            _ => cx.request_redraw_all(),
        }
    }
    fn timer_fired(&mut self, cx: &mut Cx<'_, Update>, name: &str) {
        if name == undo::TIMER {
            if self
                .undo
                .as_ref()
                .is_some_and(|o| o.until <= std::time::Instant::now())
            {
                self.expire_offer(cx.hidden(), cx.window().is_minimized());
            }
            cx.request_redraw_all();
            return;
        }
        if name == "desktop.news" {
            cx.request_redraw_all();
            return;
        }
        if name == telemetry::TIMER {
            self.refresh_telemetry(cx);
            return;
        }
        if name == "desktop.dpi" {
            // Do not fight the Windows sizing loop while dragging over the seam.
            #[cfg(windows)]
            #[link(name = "user32")]
            unsafe extern "system" {
                fn GetAsyncKeyState(key: i32) -> i16;
            }
            // SAFETY: VK_LBUTTON has no pointer parameters. Only inspect the
            // down bit during a pending monitor transition.
            #[cfg(windows)]
            if unsafe { GetAsyncKeyState(1) } < 0 {
                cx.timer_at(
                    name,
                    std::time::Instant::now() + std::time::Duration::from_millis(150),
                );
                return;
            }
            self.rescaling = false;
            // Windows can preserve the physical size on a cross-monitor drag,
            // leaving the client smaller than its logical minimum.
            let window = cx.window();
            if !window.is_maximized() && window.is_minimized() != Some(true) {
                let size = window.inner_size();
                let mut target = size;
                let (w, h) = self.stable_size.unwrap_or_else(|| cx.size());
                target.width = (w.max(700.) * cx.scale()).round() as u32;
                target.height = (h.max(560.) * cx.scale()).round() as u32;
                if let Some(m) = window.current_monitor() {
                    target.width = target.width.min(m.size().width);
                    target.height = target.height.min(
                        m.size()
                            .height
                            .saturating_sub((48. * cx.scale()) as u32)
                            .max(1),
                    );
                }
                if target != size {
                    let _ = window.request_inner_size(target);
                }
            }
            cx.request_redraw_all();
            return;
        }
        if name == "update.frame" {
            if self.updates.visible()
                && !cx.hidden()
                && cx.window().is_minimized() != Some(true)
                && let Some(area) = self.updates.motion
            {
                cx.request_redraw(area);
            }
            return;
        }
        if name == "history.frame" {
            if self.animate_history(cx) {
                // mdshared unions this with damage from input and data.
                // Redraw everything while the drawer itself is moving.
                if let Some(panel) = self.history_bounds {
                    cx.request_redraw(panel.inset(-2.));
                } else {
                    cx.request_redraw_all();
                }
            } else {
                self.chart.cancel_scroll();
            }
            return;
        }
        if name == "history.refresh" {
            self.graph_timer = false;
            if cx.hidden() || cx.window().is_minimized() == Some(true) {
                self.suspend_graph();
            } else if self.history_due() {
                self.refresh_history();
            }
        }
        if name == "list.marquee" && self.pressed.as_deref() == Some("list:blank") {
            let jobs = if self.active == "all" && self.query.is_empty() {
                &self.jobs
            } else {
                &self.filtered
            };
            if self.list.tick_marquee(jobs) {
                cx.request_redraw_all();
            }
            cx.timer_at(
                name,
                std::time::Instant::now() + std::time::Duration::from_millis(30),
            );
            return;
        }
        self.managed.ui.timer(cx, name);
        if name == "browser.repair" {
            self.repair_timer = false;
            if let Some(result) = self.browser.poll() {
                self.notice = result.map(str::to_owned).unwrap_or_else(|e| e);
                if self.online && !self.managed.remote() {
                    self.send("host.status", json!({}), false);
                }
            } else if self.browser.running() {
                self.repair_timer = true;
                cx.timer_at(
                    name,
                    std::time::Instant::now() + std::time::Duration::from_millis(150),
                );
            }
            cx.request_redraw_all();
        }
        if name == "finish-burst" {
            self.finishes.settle(&self.jobs, &self.list.groups);
            cx.request_redraw_all();
        }
        self.screens.timer(cx, name);
        if let Some(message) = self.screens.sites.take_recycle_notice() {
            self.notice = message.into();
            cx.request_redraw_all();
        }
        if name == "sites.retry" {
            self.screen_action("sites.retryTick");
        }
        if name == "options.firewall" {
            self.firewall_tick(cx);
        }
        if name == "sites.oauth" {
            self.screen_action("sites.next");
        }
        self.inspector.edit_timer(cx, name);
        self.archive.timer(cx, name);
        if name == "statistics" {
            self.stats_timer = false;
            self.schedule_stats(cx, true);
        }
        if name == "connecting" && !self.online && !self.disconnected {
            cx.request_redraw_all();
        }
        if let Some(add) = &mut self.add {
            add.timer(cx, name);
        }
        if self.overlay.visible() {
            self.overlay.timer(cx, name);
        }
        if self.searching && self.shell_input() {
            self.query.timer(cx, name);
        }
    }
    fn draw(&mut self, cx: &mut Cx<'_, Update>, p: &mut Painter<'_>, _: Rect) {
        if let Some(offer) = &self.undo {
            cx.timer_at(undo::TIMER, offer.until);
        } else {
            cx.cancel_timer(undo::TIMER);
        }
        if self.finish_window_close(cx) {
            return;
        }
        self.dispatch_activation();
        let (w, h) = cx.size();
        if !self.rescaling && !cx.maximized() && w >= 700. && h >= 560. {
            self.stable_size = Some((w, h));
        }
        use mdshared_ui::{appearance::Scheme, chrome};
        let mut pal = if let Some(colors) = &self.contrast {
            mdshared_ui::tokens::Tokens::high_contrast_with(Some(colors), self.dark).palette
        } else {
            if self.dark {
                Scheme::Dark
            } else {
                Scheme::Light
            }
            .palette()
        };
        cx.set_dark(self.dark);
        if self.contrast.is_none() {
            pal.title = if self.dark { [32; 3] } else { [247, 248, 250] };
            pal.pane = pal.title;
            pal.bar = pal.title;
        }
        use mdshared_app::backdrop::Backdrop;
        cx.set_backdrop(
            if self.acrylic {
                Backdrop::Acrylic
            } else {
                Backdrop::Mica
            },
            &pal,
        );
        let top = chrome::win_button_rect(w, 0).h;
        self.show_next_finish();
        self.finishes.schedule(cx);
        if self.add.is_none() && !self.screens.intake.visible() && !self.choice_batch.is_empty() {
            let batch = std::mem::take(&mut self.choice_batch);
            if batch.len() <= 256 {
                self.screens.provider.arm_file_choice(&batch);
            }
        }
        let blocked = !self.shell_input() || self.screens.covers_inspector();
        if let Some(route) =
            self.screens
                .provider
                .take_file_choice(&self.provider, cx.focused(), blocked)
        {
            self.command(&route);
        }
        self.show_news(cx);
        self.draw_scene(p, Rect::new(0., top, w, h - top), Some(cx));
        self.refresh_telemetry(cx);
        self.screens.schedule_local(cx);
        if self.browser.running() && !self.repair_timer {
            self.repair_timer = true;
            cx.timer_at(
                "browser.repair",
                std::time::Instant::now() + std::time::Duration::from_millis(150),
            );
        }
        let now = std::time::Instant::now();
        if self.updates.motion.is_some() && !cx.hidden() && cx.window().is_minimized() != Some(true)
        {
            cx.timer_at("update.frame", now + std::time::Duration::from_millis(50));
        } else {
            cx.cancel_timer("update.frame");
        }
        if self.animate_history(cx)
            && let Some(at) = self.chart.next_frame(now)
        {
            // A progress-only draw may cross a pending graph deadline.
            // Leave that timer in place until we actually paint the plot.
            if !self.chart.skipped_plot {
                cx.timer_at("history.frame", at);
            }
        } else {
            cx.cancel_timer("history.frame");
            self.chart.cancel_scroll();
        }
        if self.resume_history(now) {
            self.refresh_history();
        }
        self.schedule_history(cx);
        self.schedule_stats(cx, false);
        if !self.online && !self.disconnected {
            cx.timer_at(
                "connecting",
                std::time::Instant::now() + std::time::Duration::from_millis(80),
            );
        }
        cx.set_ime_focus(
            self.managed
                .ui
                .caret()
                .or_else(|| self.overlay.caret())
                .or_else(|| self.screens.caret())
                .or_else(|| self.add.as_ref().and_then(|a| a.caret()))
                .or_else(|| self.archive.caret())
                .or_else(|| self.search_caret())
                .or_else(|| {
                    self.inspector_editable()
                        .then(|| self.inspector.edit_caret())
                        .flatten()
                }),
        );
        let title = Rect::new(0., 0., w, top);
        p.fill(title, mdshared_ui::frost::key_colour(&pal));
        #[cfg(target_os = "macos")]
        mac_title::draw(p, title, cx.title(), pal.text);
        #[cfg(not(target_os = "macos"))]
        {
            use chrome::WinButton;
            p.text(Face::Ui, 12., 12., top / 2., cx.title(), pal.text, w - 156.);
            for (i, (kind, id)) in [
                (WinButton::Close, "window.close"),
                (WinButton::Max, "window.max"),
                (WinButton::Min, "window.min"),
            ]
            .into_iter()
            .enumerate()
            {
                let rect = chrome::win_button_rect(w, i);
                chrome::draw_win_button(
                    p,
                    &pal,
                    kind,
                    rect,
                    cx.maximized(),
                    self.hover == id,
                    self.pressed.as_deref() == Some(id),
                );
                self.hits.push((rect, id.into()));
            }
        }
        cx.frost(p, title);
    }
    fn event(&mut self, cx: &mut Cx<'_, Update>, event: Event) {
        use mdshared_ui::cursor::Cursor;
        match &event {
            Event::PointerMove { x, y } | Event::Release { x, y, .. } => {
                let held = matches!(event, Event::PointerMove { .. })
                    && self
                        .pressed
                        .as_deref()
                        .is_some_and(|id| id.starts_with("list:resize:"));
                cx.set_cursor(
                    if self.shell_input()
                        && (held || self.target(*x, *y).starts_with("list:resize:"))
                    {
                        Cursor::ResizeEw
                    } else {
                        Cursor::Default
                    },
                );
            }
            Event::PointerLeave | Event::PressLost { .. } | Event::Focus(false) => {
                cx.set_cursor(Cursor::Default)
            }
            _ => {}
        }
        if self.priority_input_with(&event, |node| cx.accessibility_accepts(node)) {
            cx.request_redraw_all();
            return;
        }
        if self.feedback.event(&event, &self.hits) {
            cx.request_redraw_all();
        }
        if matches!(
            event,
            Event::PointerLeave | Event::Focus(false) | Event::Scale(_)
        ) {
            if matches!(event, Event::PointerLeave) {
                self.leave_pointer();
            } else {
                self.hover.clear();
                self.list.hover = None;
                self.pointer = (-1., -1.);
            }
        }
        if matches!(event, Event::Resize { .. } | Event::Focus(false))
            && cx.window().is_minimized() == Some(true)
        {
            self.cancel_hidden_cleanup();
            self.suspend_graph();
        }
        if matches!(
            event,
            Event::Key(_) | Event::Press { .. } | Event::Focus(false)
        ) {
            self.screens.provider.disarm_file_choice();
        }
        if matches!(event, Event::Scale(_)) {
            self.rescaling = true;
            cx.timer_at(
                "desktop.dpi",
                std::time::Instant::now() + std::time::Duration::from_millis(150),
            );
        }
        match &event {
            Event::Theme { dark } => {
                self.dark = self.lifecycle.local_theme.unwrap_or(*dark);
                self.sync_mini(cx);
                cx.request_redraw_all();
                return;
            }
            Event::Contrast(_) => {
                self.contrast = mdshared_ui::platform::system_contrast_colors();
                self.sync_mini(cx);
                cx.request_redraw_all();
                return;
            }
            Event::Press {
                x,
                y,
                button: Button::Left,
                ..
            } if self.shell_input()
                && cx.mods().shift
                && self.key_focus.starts_with("provider:")
                && self.target(*x, *y).starts_with("provider:") => {}
            Event::Press { .. } if self.shell_input() => self.key_focus.clear(),
            _ => {}
        }
        if let Event::Action(request) = &event {
            use mdshared_ui::a11y::{
                self,
                accesskit::{Action, ActionData},
            };
            if !cx.accessibility_accepts(request.target_node) {
                return;
            }
            let edit = match (&request.action, &request.data) {
                (Action::Focus, _) => Some(None),
                (Action::SetValue, Some(ActionData::Value(value))) => Some(Some(value.as_ref())),
                _ => None,
            };
            let edited = edit.is_some_and(|value| {
                if request.target_node == a11y::id("add.links")
                    && !self.overlay.visible()
                    && !self.screens.in_intake()
                    && self.hits.iter().any(|(_, key)| key == "add.cancel")
                    && let Some(add) = self.add.as_mut()
                    && add.accessible_links(cx, value)
                {
                    if add.take_retired_probe() {
                        self.retire_probe();
                    }
                    true
                } else if request.target_node == a11y::id("search")
                    && self.shell_input()
                    && self.hits.iter().any(|(_, key)| key == "search")
                {
                    self.set_shell_focus("search");
                    self.searching = true;
                    self.pressed = None;
                    if let Some(value) = value {
                        self.search(value);
                    }
                    true
                } else {
                    request.target_node == a11y::id("palette.query")
                        && self.overlay.edit_palette_query(value)
                }
            });
            if edited {
                if edit.is_some_and(|value| value.is_some()) {
                    cx.cancel_ime_composition();
                }
                cx.request_redraw_all();
            } else if request.action == Action::Focus
                && let Some(key) = crate::access::action(&self.hits, request.target_node)
                && self.focus_container_check(key)
            {
                cx.cancel_ime_composition();
                cx.set_ime_focus(None);
                cx.request_redraw_all();
            } else if request.action == Action::Click
                && let Some(id) = crate::access::action(&self.hits, request.target_node)
            {
                match id.as_str() {
                    "window.close" => self.close_window(cx),
                    "window.max" => cx.toggle_maximize(),
                    "window.min" => {
                        self.suspend_graph();
                        self.hide_telemetry();
                        self.cancel_hidden_cleanup();
                        cx.minimize();
                    }
                    _ => self.activate(&id, Mods::default()),
                }
                cx.request_redraw_all();
            }
            return;
        }
        if self.key_focus.starts_with("intake.") {
            if self
                .screens
                .intake
                .container_check(&self.key_focus)
                .is_none()
                || !self.hits.iter().any(|(_, key)| key == &self.key_focus)
                || matches!(event, Event::Press { .. } | Event::Focus(false))
            {
                self.key_focus.clear();
            } else if let Event::Key(k) = &event {
                if matches!(k.name, Some(KeyName::Space | KeyName::Enter))
                    && !k.mods.ctrl
                    && !k.mods.alt
                {
                    if !k.repeat {
                        self.screen_action(&self.key_focus.clone());
                        cx.request_redraw_all();
                    }
                    return;
                }
                self.key_focus.clear();
            }
        }
        if self.managed.ui.visible() {
            let before = self.managed.ui.focus_id().to_owned();
            let handled = self.managed.ui.event(cx, &event);
            self.feedback
                .navigation(&event, before != self.managed.ui.focus_id());
            if let Some(action) = self.managed.ui.take_action() {
                self.command(&action);
                cx.request_redraw_all();
                return;
            }
            if handled
                || matches!(
                    event,
                    Event::Key(_) | Event::Text(_) | Event::Wheel { .. } | Event::FileDropped(_)
                )
            {
                return;
            }
        }
        if !self.managed.ui.visible() && self.panel_event(cx, &event) {
            return;
        }
        if !self.managed.ui.visible() && self.screen_input(cx, &event) {
            return;
        }
        if let Event::FilesDropped(drop) = &event {
            if self.online
                && !self.managed.ui.visible()
                && !self.notice_modal()
                && !self.info.visible()
                && !self.archive.visible()
                && !self.archive.inline()
                && !self.updates.visible()
                && !self.overlay.visible()
                && self.add.is_none()
                && !self.screens.covers_inspector()
            {
                let files = drop
                    .paths
                    .iter()
                    .map(|p| p.to_str())
                    .collect::<Option<Vec<_>>>();
                if let Some(inputs) = files
                    && !inputs.is_empty()
                    && inputs.len() <= 100
                    && inputs.iter().all(|s| {
                        crate::intake::route(s) == Some("torrent-add") && !s.contains(['\n', '\r'])
                    })
                {
                    self.intake("torrent-add", &inputs.join("\n"));
                } else if let [path] = drop.paths.as_slice()
                    && let Some(input) = path.to_str()
                    && crate::intake::route(input) == Some("container-import")
                {
                    self.intake("container-import", input);
                } else {
                    self.notice =
                        "Drop up to 100 torrent files or one link container at a time.".into();
                }
                cx.request_redraw_all();
            }
            return;
        }
        // A press outside the focused editor must blur it before another field
        // takes the event. In particular, let the inspector release its IME first.
        let search_first = self.searching;
        if search_first && self.search_event(cx, &event) {
            return;
        }
        let editing =
            self.online && self.inspector_editable() && self.inspector.edit_event(cx, &event);
        self.file_search =
            self.online && self.inspector_editable() && self.inspector.filtering_files();
        if self.file_search {
            self.list_focus = false;
            self.key_focus = "inspector.filter".into();
        }
        if editing {
            let req = self.inspector.take_request();
            self.submit_inspector(req);
            cx.request_redraw_all();
            return;
        }
        if !search_first && self.search_event(cx, &event) {
            return;
        }
        if !self.managed.ui.visible()
            && let Some(add) = &mut self.add
            && !self.screens.in_intake()
        {
            if add.event(cx, &event) {
                let action = add.take_action();
                if add.take_retired_probe() {
                    self.retire_probe();
                }
                if let Some(action) = action {
                    self.add_action(&action);
                    cx.request_redraw_all();
                }
                return;
            }
            match &event {
                Event::Wake(_) => {
                    self.add_action("add.next");
                    cx.request_redraw_all();
                    return;
                }
                Event::Key(k) if k.name == Some(KeyName::Escape) => {
                    self.add_action("add.cancel");
                    cx.request_redraw_all();
                    return;
                }
                Event::Key(_) | Event::Wheel { .. } => return,
                _ => {}
            }
        } else if self.overlay.visible() {
            if self.overlay.input(cx, &event) {
                return;
            }
            let before = self.overlay.focused().to_owned();
            if let Some(action) = self.overlay.event(&event) {
                self.activate(&action, cx.mods());
            }
            self.feedback
                .navigation(&event, before != self.overlay.focused());
            if matches!(
                event,
                Event::Key(_) | Event::Wheel { .. } | Event::Text(_) | Event::PointerMove { .. }
            ) {
                cx.request_redraw_all();
            }
            if matches!(event, Event::Key(_) | Event::Wheel { .. } | Event::Text(_)) {
                return;
            }
        }
        match event {
            Event::FileDropped(path)
                if self.online && self.add.is_none() && !self.overlay.visible() =>
            {
                if let Some(input) = path.to_str()
                    && let Some(id) = crate::intake::route(input)
                {
                    self.intake(id, input);
                } else {
                    self.notice = "Drop a torrent or link container file.".into();
                }
            }
            Event::CloseRequested => self.close_window(cx),
            Event::PointerMove { x, y } => {
                let id = self.target(x, y);
                let (px, py) = self.pointer;
                self.pointer = (x, y);
                if self.pressed.as_deref() == Some("inspector:thumb") {
                    if self.shell_input() && self.pane.h > 0. {
                        self.inspector.drag_scrollbar(y - self.press_origin.1);
                        cx.request_redraw_all();
                    }
                    return;
                }
                if self.pane.contains(px, py) && !self.pane.contains(x, y) {
                    cx.request_redraw_all();
                }
                if self.shell_input()
                    && let Some((_, card)) = &self.inspector.history_card
                    && (card.contains(x, y) || card.contains(px, py))
                {
                    cx.request_redraw(card.inset(-2.));
                }
                if self.online && self.graph && self.chart.pointer(x, y) {
                    cx.request_redraw_all();
                }
                if self.start_row_selection(x, y) {
                    cx.timer_at(
                        "list.marquee",
                        std::time::Instant::now() + std::time::Duration::from_millis(30),
                    );
                }
                if self.pressed.as_deref() == Some("list:blank") {
                    self.move_selection(x, y);
                    cx.request_redraw_all();
                    return;
                }
                #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
                if (x - self.press_origin.0).hypot(y - self.press_origin.1) >= 6.
                    && !self.press_ctrl
                    && self.shell_input()
                    && !self.managed.remote()
                    && self.list.file_drag_origin(self.press_origin.0)
                    && let Some(key) = self.pressed.as_deref().and_then(|s| s.strip_prefix("row:"))
                    && let Some(job) = self.jobs.iter().find(|j| j["id"] == key)
                    && self.online
                    && can_drag(&self.hello, job)
                    && let Some(path) = job["finalFilePath"].as_str()
                {
                    #[cfg(target_os = "linux")]
                    let key = key.to_owned();
                    self.pressed = None;
                    // winit does not expose the Wayland pointer serial required
                    // by start_drag. The Host tile gets its own real gesture.
                    #[cfg(target_os = "linux")]
                    {
                        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
                        if matches!(
                            cx.window().window_handle().map(|h| h.as_raw()),
                            Ok(RawWindowHandle::Wayland(_))
                        ) {
                            self.send("job.drag", json!({"jobId":key}), true);
                            cx.request_redraw_all();
                            return;
                        }
                    }
                    if !crate::drag::begin(cx.window(), path) {
                        self.notice = "Could not start the file drag.".into();
                    }
                    cx.request_redraw_all();
                    return;
                }
                if !self
                    .pressed
                    .as_ref()
                    .is_some_and(|a| self.list.drag_thumb(a, x - px, y - py))
                    && id == self.hover
                {
                    return;
                }
                self.list.hover = id
                    .strip_prefix("row:")
                    .or_else(|| {
                        (id.starts_with("torrent-file:") || id.starts_with("quick:"))
                            .then_some(id.as_str())
                    })
                    .map(str::to_owned);
                self.hover = id;
            }
            Event::Press {
                button: Button::Right,
                x,
                y,
                ..
            } if self.shell_input() => {
                self.pressed = None;
                let id = self.target(x, y);
                if !self.online {
                    self.header_menu(&id, x, y);
                } else if let Some(key) = id.strip_prefix("provider:") {
                    if !self.list.provider_selected.contains(key) {
                        self.select_shell_row(&id, Mods::default());
                    } else {
                        self.set_shell_focus(&id);
                    }
                    self.waiting_action("menu");
                } else if focus::row(&id) {
                    if id
                        .strip_prefix("row:")
                        .is_some_and(|key| self.list.selected.contains(key))
                    {
                        self.set_shell_focus(&id);
                    } else {
                        self.select_shell_row(&id, Mods::default());
                    }
                    if !self.list.selected.is_empty() {
                        self.overlay.jobs(x, y);
                        self.add_next_command();
                    }
                } else {
                    self.header_menu(&id, x, y);
                }
            }
            Event::Press {
                x,
                y,
                button: Button::Left,
                clicks,
            } => {
                self.press_origin = (x, y);
                self.press_ctrl = cx.mods().ctrl;
                self.pointer = (x, y);
                let id = self.target(x, y);
                if self.shell_input() {
                    self.lifecycle.header.clear();
                    if self.press_inspector_scroll(x, y) {
                        cx.request_redraw_all();
                        return;
                    }
                    if clicks == 2 && focus::row(&id) && cx.mods() == Mods::default() {
                        self.pressed = None;
                        self.select_shell_row(&id, Mods::default());
                        self.primary_row();
                        cx.request_redraw_all();
                        return;
                    }
                    if !focus::row(&id) {
                        self.focus_pointer(&id, x, y);
                    }
                }
                if id.starts_with("list:resize:") || id.starts_with("sort:") {
                    self.lifecycle.header = id.clone();
                    self.searching = false;
                    self.list_focus = false;
                    if clicks == 2 && id.starts_with("list:resize:") {
                        self.list.reset_column(&id);
                        self.pressed = None;
                        cx.request_redraw_all();
                        return;
                    }
                }
                if id == "list:blank" && self.list.begin_marquee(x, y, cx.mods().ctrl) {
                    self.list_focus = true;
                    self.searching = false;
                    cx.timer_at(
                        "list.marquee",
                        std::time::Instant::now() + std::time::Duration::from_millis(30),
                    );
                }
                if id.is_empty() && y < 46. {
                    if clicks == 2 {
                        cx.title_double_click()
                    } else {
                        cx.drag_window()
                    }
                } else {
                    self.pressed = Some(id);
                }
            }
            Event::Release {
                x,
                y,
                button: Button::Left,
            } => {
                let id = self.target(x, y);
                if self.pressed.as_deref() == Some("list:blank") {
                    self.move_selection(x, y);
                }
                if self.list.end_marquee() {
                    self.pressed = None;
                    self.list.provider_selected.clear();
                    self.sync_row_focus();
                    self.details();
                    cx.request_redraw_all();
                    return;
                }
                if self.pressed.take().as_ref() == Some(&id) {
                    match id.as_str() {
                        "window.close" => self.close_window(cx),
                        "window.max" => cx.toggle_maximize(),
                        "window.min" => {
                            self.suspend_graph();
                            self.hide_telemetry();
                            self.cancel_hidden_cleanup();
                            cx.minimize();
                        }
                        _ if focus::row(&id) && self.shell_input() => {
                            self.select_shell_row(&id, cx.mods())
                        }
                        _ => self.activate(&id, cx.mods()),
                    }
                }
            }
            Event::Focus(false)
            | Event::Scale(_)
            | Event::PressLost {
                button: Button::Left,
            } => {
                self.list.end_marquee();
                self.pressed = None;
            }
            Event::Wheel { dx, dy, .. } => {
                if self.pressed.as_deref() == Some("list:blank") {
                    self.list.scroll(-dx, -dy);
                    self.move_selection(self.pointer.0, self.pointer.1);
                    cx.request_redraw_all();
                    return;
                }
                if self.rail.wheel(self.pointer, dy) {
                    cx.request_redraw_all();
                    return;
                }
                if self.pane.contains(self.pointer.0, self.pointer.1) {
                    self.inspector.scroll =
                        (self.inspector.scroll - dy).clamp(0., self.inspector.max_scroll.max(0.));
                } else {
                    self.list.scroll(-dx, -dy);
                }
            }
            Event::Key(key) => {
                if !self.shell_input() {
                    return;
                }
                if let Some(name) = key.name.clone()
                    && self.focus_key(name, key.mods, key.repeat)
                {
                    cx.request_redraw_all();
                    return;
                }
                let jobs = if self.active == "all" && self.query.is_empty() {
                    &self.jobs
                } else {
                    &self.filtered
                };
                match key.name {
                    Some(KeyName::Char('z'))
                        if key.mods.ctrl
                            && !key.mods.shift
                            && !self.file_search
                            && !self.searching
                            && !key.repeat
                            && self.undo.is_some() =>
                    {
                        self.finish_offer(true)
                    }
                    Some(KeyName::Char('v')) if key.mods.ctrl && !self.searching => {
                        if let Some(text) = mdshared_ui::platform::clipboard_text() {
                            self.prefill(&text);
                        }
                    }
                    Some(KeyName::Char(',')) if key.mods.ctrl => self.command("options"),
                    Some(KeyName::Char('t')) if key.mods.ctrl => self.command("torbox"),
                    Some(KeyName::Char('n')) if key.mods.ctrl => self.activate("add", key.mods),
                    Some(KeyName::Char('k')) if key.mods.ctrl => self.activate("palette", key.mods),
                    Some(KeyName::Delete)
                        if !key.repeat
                            && self.list_focus
                            && self.lifecycle.header.is_empty()
                            && self.list.provider_selected.is_empty()
                            && !self.searching
                            && !key.mods.ctrl
                            && !key.mods.alt =>
                    {
                        self.activate("delete", key.mods)
                    }
                    Some(KeyName::Escape) if self.inspector.expanded => {
                        self.inspector.expanded = false;
                    }
                    Some(KeyName::Escape) if self.shell_input() => {
                        self.searching = false;
                        self.search("");
                    }
                    _ if self.searching => {}
                    Some(KeyName::Char('p'))
                        if !key.repeat
                            && !key.mods.ctrl
                            && !key.mods.alt
                            && !key.mods.shift
                            && self.shell_input()
                            && self.list_focus =>
                    {
                        self.open_mini()
                    }
                    Some(KeyName::Char('a'))
                        if key.mods.ctrl
                            && !key.mods.alt
                            && !key.mods.shift
                            && (self.list_focus || self.key_focus.is_empty())
                            && !self.key_focus.starts_with("provider:") =>
                    {
                        self.list.provider_selected.clear();
                        self.list.select_all(jobs);
                        self.sync_row_focus();
                    }
                    Some(KeyName::Left | KeyName::Right)
                        if self.list_focus && !key.mods.ctrl && !key.mods.shift && !key.repeat =>
                    {
                        if self
                            .list
                            .torrent_arrow(jobs, key.name == Some(KeyName::Right))
                        {
                            self.sync_row_focus();
                            self.refresh_inline_files();
                        }
                    }
                    Some(KeyName::Up | KeyName::Down)
                        if self.list_focus || self.key_focus.is_empty() =>
                    {
                        self.list.provider_selected.clear();
                        self.list.move_focus(
                            jobs,
                            if key.name == Some(KeyName::Up) { -1 } else { 1 },
                            key.mods.shift,
                        );
                        self.sync_row_focus();
                        self.details();
                    }
                    Some(KeyName::Space)
                        if !key.repeat
                            && self.list_focus
                            && !key.mods.ctrl
                            && !key.mods.alt
                            && !key.mods.shift =>
                    {
                        self.row_space()
                    }
                    Some(KeyName::Enter)
                        if !key.repeat && self.list_focus && !key.mods.ctrl && !key.mods.alt =>
                    {
                        self.primary_row();
                    }
                    _ => return,
                }
            }
            _ => return,
        }
        cx.request_redraw_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_change_retires_older_snapshot_before_either_view_consumes_it() {
        let mut ui = Desktop::default();
        let new_job = json!({"id":"fresh","provider":"torbox","state":"queued"});
        ui.apply(Update::Ready {
            hello: json!({}),
            snapshot: json!({"jobs":[],"settings":{}}),
        });
        let list = |id: &str, jobs: Value| {
            Update::Reply(json!({
                "type":"remote.listResult","replyTo":id,"payload":{"ok":true,"jobs":jobs}
            }))
        };
        ui.pending
            .insert("old".into(), ("remote.list".into(), None));
        ui.apply(Update::Events(vec![
            json!({"type":"remote.changed","payload":{
                "change":"added","job":new_job
            }}),
        ]));
        ui.pending
            .insert("fresh".into(), ("remote.list".into(), None));
        ui.apply(list("fresh", json!([new_job])));
        ui.apply(list("old", json!([])));
        assert_eq!(ui.provider, vec![new_job]);
    }

    #[test]
    fn captured_grip_keeps_previous_position_on_leave() {
        let mut ui = Desktop {
            pointer: (928., 93.),
            pressed: Some("list:resize:size".into()),
            ..Default::default()
        };
        ui.leave_pointer();
        assert_eq!(ui.pointer, (928., 93.));
        ui.pressed = None;
        ui.leave_pointer();
        assert_eq!(ui.pointer, (-1., -1.));
    }

    #[test]
    fn column_context_menu_opens_at_headers_grips_and_blank_space() {
        let mut ui = Desktop::default();
        ui.apply(Update::Ready {
            hello: json!({"hostKind":"windows"}),
            snapshot: json!({"jobs":[{"id":"one","state":"paused","fileName":"test"}],"settings":{}}),
        });
        let mut gfx = mdshared_ui::gfx::Gfx::new();
        let mut image = mdshared_text::Bitmap::new(1400, 900);
        let mut draw = |ui: &mut Desktop| {
            ui.draw(
                &mut Painter::new(&mut image, &mut gfx, 1.),
                Rect::new(0., 0., 1400., 900.),
            )
        };
        draw(&mut ui);
        assert!(!ui.hits.iter().any(|(_, id)| id == "columns"));
        for id in ["sort:name", "list:resize:name", "list:header", "list:blank"] {
            ui.header_menu(id, 350., 120.);
            draw(&mut ui);
            let first = ui
                .hits
                .iter()
                .find(|(_, key)| key == "column:size")
                .unwrap()
                .0;
            assert!(
                (350.0..400.).contains(&first.x) && first.y >= 120.,
                "{first:?}"
            );
            ui.command("cancel");
        }
        ui.command("nav:completed");
        draw(&mut ui);
        let empty = ui
            .hits
            .iter()
            .find(|(_, key)| key == "list:empty")
            .unwrap()
            .0;
        let point = (empty.x + 10., empty.y + 10.);
        let id = ui.target(point.0, point.1);
        assert_eq!(id, "list:empty");
        ui.header_menu(&id, point.0, point.1);
        draw(&mut ui);
        assert!(ui.hits.iter().any(|(_, id)| id == "column:size"));
        ui.command("cancel");
        ui.command("nav:all");
        ui.overlay.jobs(350., 120.);
        draw(&mut ui);
        assert!(ui.hits.iter().any(|(_, id)| id == "columns"));
    }

    #[test]
    fn rail_and_filter_hover_change_only_the_pointed_control() {
        let mut ui = Desktop::default();
        ui.apply(Update::Ready {
            hello: json!({"hostKind":"windows"}),
            snapshot: json!({"jobs":[],"settings":{}}),
        });
        ui.command("nav:completed");
        let mut gfx = mdshared_ui::gfx::Gfx::new();
        let mut render = |ui: &mut Desktop| {
            let mut image = mdshared_text::Bitmap::new(1600, 1000);
            ui.draw(
                &mut Painter::new(&mut image, &mut gfx, 1.),
                Rect::new(0., 0., 1600., 1000.),
            );
            image.pixels
        };
        let rest = render(&mut ui);
        for key in ["unf:active", "unf:queued", "all"] {
            let targets: Vec<_> = ui
                .hits
                .iter()
                .filter(|(_, id)| {
                    id.split_once(':')
                        .is_some_and(|(kind, value)| matches!(kind, "nav" | "chip") && value == key)
                })
                .cloned()
                .collect();
            assert_eq!(targets.len(), 2, "{key}");
            for (rect, id) in &targets {
                ui.hover = id.clone();
                ui.feedback.event(
                    &Event::PointerMove {
                        x: rect.x + 5.,
                        y: rect.cy(),
                    },
                    &ui.hits,
                );
                let hot = render(&mut ui);
                for (other, _) in &targets {
                    let changed =
                        (other.y.ceil() as usize..other.bottom().floor() as usize).any(|y| {
                            let span = (y * 1600 + other.x.ceil() as usize) * 4
                                ..(y * 1600 + other.right().floor() as usize) * 4;
                            hot[span.clone()] != rest[span]
                        });
                    assert_eq!(
                        changed,
                        other.x == rect.x,
                        "hover {id} at {rect:?} affected {other:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn drag_from_download_cells_selects_rows_but_preserves_name_drag_and_clicks() {
        let mut ui = Desktop::default();
        ui.apply(Update::Ready {
            hello: json!({"hostKind":"windows","capabilities":["fileDrag"]}),
            snapshot: json!({"jobs":(0..12).map(|i|json!({"id":i.to_string(),"fileName":format!("Test{i}.bin"),"state":"completed","finalFilePath":"C:/Test.bin"})).collect::<Vec<_>>(),"settings":{}}),
        });
        let mut gfx = mdshared_ui::gfx::Gfx::new();
        let mut image = mdshared_text::Bitmap::new(2100, 1080);
        let bounds = Rect::new(0., 0., 1400., 720.);
        for dense in [false, true] {
            ui.list.dense = dense;
            ui.list.clear();
            ui.draw(&mut Painter::new(&mut image, &mut gfx, 1.5), bounds);
            let cell = |id: &str| ui.hits.iter().find(|(_, k)| k == id).unwrap().0;
            let (name, status) = (cell("sort:name").cx(), cell("sort:status").cx());
            let rows: Vec<_> = ui
                .hits
                .iter()
                .filter(|(_, id)| id.starts_with("row:"))
                .cloned()
                .collect();
            let start = rows[1].0.cy();
            let end = rows[7].0.cy();
            ui.pressed = Some(ui.target(name, start));
            assert_eq!(ui.pressed.as_ref(), Some(&rows[1].1));
            ui.press_origin = (name, start);
            ui.press_ctrl = false;
            assert!(!ui.start_row_selection(name, end));
            ui.press_origin = (status, start);
            assert!(!ui.start_row_selection(status + 3., start));
            assert!(ui.start_row_selection(status + 55., end));
            ui.list.update_marquee(status + 55., end, &ui.jobs);
            assert_eq!(ui.list.selected.len(), 7);
            for (_, id) in &rows[1..8] {
                assert!(ui.list.selected.contains(&id[4..]));
            }
            ui.list.end_marquee();
            ui.pressed = Some(rows[10].1.clone());
            ui.press_origin = (name, rows[10].0.cy());
            ui.press_ctrl = true;
            assert!(ui.start_row_selection(status, rows[9].0.cy()));
            ui.list.update_marquee(status, rows[9].0.cy(), &ui.jobs);
            assert_eq!(ui.list.selected.len(), 9);
            ui.list.end_marquee();
        }
    }
    #[test]
    fn local_theme_tracks_settings_and_ignores_remote_themes() {
        let mut ui = Desktop::default();
        ui.apply(Update::Ready {
            hello: json!({}),
            snapshot: json!({"settings":{"theme":"Dark"},"jobs":[]}),
        });
        assert!(ui.dark);
        let push = |theme: &str| {
            Update::Events(vec![
                json!({"type":"settings.changed","payload":{"theme":theme}}),
            ])
        };
        ui.apply(push("Light"));
        assert!(!ui.dark);
        ui.managed_seed_for_test();
        ui.activate_host(Some("unavailable"));
        ui.apply(push("Dark"));
        assert!(!ui.dark);
    }
    #[test]
    fn stationary_drag_tracks_wheel_scroll() {
        let mut ui = Desktop::default();
        ui.apply(Update::Ready {
            hello: json!({}),
            snapshot: json!({"jobs":(0..40).map(|i|json!({"id":i.to_string(),"fileName":format!("Test{i}.bin")})).collect::<Vec<_>>(),"settings":{}}),
        });
        let mut gfx = mdshared_ui::gfx::Gfx::new();
        let mut image = mdshared_text::Bitmap::new(1200, 720);
        ui.draw(
            &mut Painter::new(&mut image, &mut gfx, 1.),
            Rect::new(0., 0., 1200., 720.),
        );
        let start = ui
            .hits
            .iter()
            .find(|(_, k)| k.starts_with("row:"))
            .unwrap()
            .0;
        let y = start.cy() + list::ROW * 2.;
        assert!(ui.list.begin_marquee(start.cx(), start.cy(), false));
        ui.move_selection(start.cx(), y);
        assert_eq!(ui.list.selected.len(), 3);
        ui.list.scroll(0., list::ROW * 2.);
        ui.move_selection(start.cx(), y);
        assert_eq!(ui.list.selected.len(), 5);
    }

    #[test]
    fn graph_damage_at_fractional_dpi_matches_full_scene() {
        let mut ui = Desktop::default();
        ui.apply(Update::Ready {
            hello: json!({}),
            snapshot: json!({"jobs":[],"settings":{}}),
        });
        ui.command("speed");
        ui.command("graph:60");
        let mut gfx = mdshared_ui::gfx::Gfx::new();
        let mut image = mdshared_text::Bitmap::new(1500, 1080);
        let bounds = Rect::new(0., 0., 1000., 720.);
        ui.draw(&mut Painter::new(&mut image, &mut gfx, 1.5), bounds);
        let damage = ui.history_bounds.unwrap().inset(-2.);
        let old = image.pixels.clone();
        assert!(ui.chart.reply(
            "speed.historyResult",
            &json!({
                "start":"2026-12-15T12:00:00Z","intervalSeconds":10,
                "bytesPerSecond":[128,256,128,256,384,512,512]
            })
        ));
        let mut p = Painter::new(&mut image, &mut gfx, 1.5);
        p.clip(damage);
        ui.draw(&mut p, bounds);
        assert!(image.pixels != old);
        let mut full = mdshared_text::Bitmap::new(1500, 1080);
        ui.draw(&mut Painter::new(&mut full, &mut gfx, 1.5), bounds);
        assert_eq!(
            image
                .pixels
                .iter()
                .zip(&full.pixels)
                .filter(|(a, b)| a != b)
                .count(),
            0
        );
    }

    #[test]
    fn graph_summary_keeps_periods_and_gives_back_list_space() {
        let mut ui = Desktop::default();
        ui.apply(Update::Ready {
            hello: json!({}),
            snapshot: json!({"jobs":[],"settings":{}}),
        });
        let mut bitmap = mdshared_text::Bitmap::new(1000, 720);
        let mut gfx = mdshared_ui::gfx::Gfx::new();
        let mut draw = |ui: &mut Desktop| {
            ui.draw(
                &mut Painter::new(&mut bitmap, &mut gfx, 1.),
                Rect::new(0., 0., 1000., 720.),
            );
            ui.hits
                .iter()
                .find(|(_, id)| id == "graph:300")
                .map(|(r, _)| r.y)
        };
        ui.command("speed");
        let expanded = draw(&mut ui).unwrap();
        let toggle = ui
            .hits
            .iter()
            .find(|(_, id)| id == "graph:summary")
            .unwrap()
            .0;
        assert_eq!(ui.target(toggle.cx(), toggle.cy()), "graph:summary");
        ui.command("graph:summary");
        assert!(draw(&mut ui).unwrap() > expanded + 50.);
        assert!(ui.history_bounds.is_none());
        assert!(!ui.history_due());
        ui.command("graph:300");
        ui.command("graph:summary");
        assert!(
            ui.history_due(),
            "expansion requests fresh history even at idle"
        );
        assert_eq!(draw(&mut ui), Some(expanded));
        ui.command("speed");
        assert_eq!(draw(&mut ui), None);
    }
    #[test]
    fn bulk_disconnect_keeps_confirmed_failures_and_never_replays() {
        let mut ui = Desktop {
            online: true,
            ..Default::default()
        };
        ui.bulk_failure("busy.bin", "Queue stopped.");
        ui.pending
            .insert("sent".into(), ("job.pause".into(), Some("2".into())));
        ui.bulk_pending.insert("sent".into(), "sent.bin".into());
        ui.bulk
            .push_back(("job.pause", json!("3"), "waiting.bin".into()));
        ui.apply(Update::Offline);
        ui.apply(Update::Ready {
            hello: json!({}),
            snapshot: json!({"jobs":[],"settings":{}}),
        });
        assert!(ui.notice.contains("busy.bin: Queue stopped."));
        assert!(ui.notice.contains("sent.bin: Outcome unconfirmed."));
        assert!(ui.notice.contains("waiting.bin: Not sent."));
        assert!(ui.notice.starts_with("3 actions"));
        assert!(ui.bulk.is_empty() && ui.bulk_pending.is_empty() && ui.pending.is_empty());
    }

    #[test]
    fn bulk_unconfirmed_unsent_and_refused_keep_the_correct_names() {
        let mut ui = Desktop {
            online: true,
            ..Default::default()
        };
        for id in ["unexpected", "busy"] {
            ui.pending
                .insert(id.into(), ("job.resume".into(), Some(id.into())));
            ui.bulk_pending.insert(id.into(), format!("{id}.zip"));
        }
        ui.apply(Update::Reply(
            json!({"type":"host.actionResult","replyTo":"unexpected","payload":{"ok":true}}),
        ));
        ui.apply(Update::Reply(json!({"type":"job.actionResult","replyTo":"busy","payload":{"ok":false,"error":"Queue stopped."}})));
        assert!(ui.notice.contains("unexpected.zip: Outcome unconfirmed."));
        assert!(ui.notice.contains("busy.zip: Queue stopped."));
        ui.bulk
            .push_back(("job.resume", json!("offline"), "offline.zip".into()));
        ui.pump_bulk();
        assert!(ui.notice.contains("offline.zip: Not sent."));
        assert!(!ui.notice.contains("busy.zip"));
        assert!(ui.bulk_pending.is_empty());
    }

    #[test]
    fn bulk_replies_count_refusals_once_even_out_of_order() {
        let mut ui = Desktop {
            online: true,
            ..Default::default()
        };
        for id in ["one", "two", "three"] {
            ui.pending
                .insert(id.into(), ("job.pause".into(), Some(id.into())));
            ui.bulk_pending.insert(id.into(), format!("{id}.bin"));
        }
        let reply = |id: &str, ok: bool| {
            Update::Reply(json!({"type":"job.actionResult","replyTo":id,"payload":{"ok":ok}}))
        };
        ui.apply(reply("two", false));
        ui.apply(reply("two", false));
        ui.apply(reply("one", true));
        assert_eq!(ui.refused, 1);
        assert_eq!(ui.bulk_pending.len(), 1);
        ui.apply(reply("three", true));
        assert!(
            ui.notice.starts_with("1 action was refused"),
            "{}",
            ui.notice
        );
        assert!(ui.bulk_pending.is_empty());
        assert!(ui.notice.contains("two.bin"));
        assert!(!ui.notice.contains("one.bin"));
        assert!(ui.bulk_details.is_empty());
        assert_eq!(ui.refused, 0);
    }

    #[test]
    fn remote_activity_before_opening_sites_uses_the_latest_snapshot() {
        let mut ui = Desktop::default();
        for pushed in [false, true] {
            ui.apply(Update::Ready {
                hello: json!({"capabilities":["sites"]}),
                snapshot: json!({"jobs":[],"settings":{}}),
            });
            assert!(ui.screens.sites.footer_status().is_empty());
            ui.pending
                .insert("boot".into(), ("sites.transfer.list".into(), None));
            ui.startup_transfers = Some("boot".into());
            assert!(!ui.pending_write());
            if pushed {
                ui.broadcast(
                    "sites.transfer.changed",
                    json!({"transfers":[{"state":"failed"}]}),
                );
            }
            ui.apply(Update::Reply(json!({"type":"sites.transfer.listResult","replyTo":"boot",
                "payload":{"transfers":[{"state":"waiting"},{"state":"paused","waitsForSchedule":true}]}})));
            assert_eq!(
                ui.screens.sites.footer_status(),
                if pushed {
                    "Remote files · 1 failed"
                } else {
                    "Remote files · 2 waiting"
                }
            );
            ui.apply(Update::Offline);
        }
    }
    #[cfg(windows)]
    #[test]
    fn disconnected_rows_drop_action_targets_but_keep_selection() {
        let mut ui = Desktop::default();
        ui.apply(Update::Ready {
            hello: json!({}),
            snapshot: json!({"jobs":[{"id":"failed","state":"failed","fileName":"a.zip",
                "failure":{"kind":"expiredUrl"}}],"settings":{}}),
        });
        let mut bitmap = mdshared_text::Bitmap::new(1600, 1000);
        let mut gfx = mdshared_ui::gfx::Gfx::new();
        for online in [true, false] {
            if !online {
                ui.apply(Update::Offline);
            }
            ui.draw(
                &mut Painter::new(&mut bitmap, &mut gfx, 1.),
                Rect::new(0., 0., 1600., 1000.),
            );
            let has = |target: &str| ui.hits.iter().any(|(_, id)| id == target);
            assert!(has("row:failed"));
            assert_eq!(has("refreshUrl:failed"), online);
        }
    }

    #[test]
    fn close_inspector_is_idempotent_and_preserves_selection() {
        let mut ui = Desktop::default();
        ui.list.selected.insert("a".into());
        ui.command("inspector.close");
        ui.command("inspector.close");
        assert!(ui.hide_inspector);
        assert!(ui.list.selected.contains("a"));
        ui.command("inspector");
        assert!(!ui.hide_inspector);
    }

    #[test]
    fn inspector_scroll_press_retires_list_delete_focus() {
        for thumb in [true, false] {
            let mut d = Desktop::default();
            d.set_shell_focus("row:previous");
            d.pane = Rect::new(200., 0., 400., 400.);
            d.inspector.scroll_view = d.pane;
            d.inspector.max_scroll = 1200.;
            let (track, handle) = d.inspector.scrollbar().unwrap();
            let y = if thumb {
                handle.cy()
            } else {
                track.bottom() - 5.
            };
            assert!(d.press_inspector_scroll(track.cx(), y));
            assert!(!d.list_focus);
            assert_eq!(d.key_focus, "inspector.tab:0");
            assert_eq!(d.pressed.is_some(), thumb);
            assert_eq!(d.inspector.scroll > 0., !thumb);
        }
    }
    #[test]
    fn inline_reads_share_inspector_request_and_do_not_follow_focus() {
        for inspector_first in [true, false] {
            let mut ui = Desktop::default();
            ui.apply(Update::Ready {
                hello: json!({"capabilities":["torrents"]}),
                snapshot: json!({"jobs":[
                    {"id":"t","torrent":{"hasMetadata":true,"fileCount":2}},
                    {"id":"other","torrent":{"hasMetadata":true,"fileCount":2}}
                ]}),
            });
            ui.select("t");
            ui.command("torrent-expand:t");
            assert_eq!(ui.list.torrent_reads(&ui.jobs), ["t"]);
            ui.pending
                .insert("read".into(), ("torrent.files".into(), Some("t".into())));
            ui.request_files("t", !inspector_first);
            ui.request_files("t", inspector_first);
            assert_eq!(ui.pending.len(), 1);
            assert!(ui.file_reads["read"].inline && ui.file_reads["read"].inspector);
            if inspector_first {
                ui.select("other");
            }
            ui.apply(Update::Reply(json!({
                "type":"torrent.filesResult","replyTo":"read",
                "payload":{"ok":true,"files":[{"index":4,"path":"four"}]}
            })));
            assert!(ui.file_reads.is_empty());
            assert_eq!(ui.inspector.files["ok"] == true, !inspector_first);
            ui.command("torrent-file:t:4");
            assert_eq!(ui.list.focused_torrent_file(), Some("t"));
            assert!(ui.list_focus);
            ui.open_torrent_files();
            assert_eq!(ui.inspector.tab, 1);
            ui.apply(Update::Offline);
            assert_eq!(ui.list.torrent_reads(&ui.jobs), ["t"]);
        }
    }
    #[test]
    fn file_choice_before_read_reply_discards_pre_edit_snapshot() {
        let mut ui = Desktop::default();
        ui.apply(Update::Ready {
            hello: json!({"capabilities":["torrents"]}),
            snapshot: json!({"jobs":[{"id":"t","torrent":{"hasMetadata":true,"fileCount":2}}]}),
        });
        ui.select("t");
        ui.command("torrent-expand:t");
        assert_eq!(ui.list.torrent_reads(&ui.jobs), ["t"]);
        ui.pending
            .insert("read".into(), ("torrent.files".into(), Some("t".into())));
        ui.request_files("t", true);
        ui.request_files("t", false);
        ui.pending
            .insert("edit".into(), ("torrent.setFiles".into(), Some("t".into())));
        ui.apply(Update::Reply(json!({
            "type":"torrent.actionResult","replyTo":"edit","payload":{"ok":true}
        })));
        ui.apply(Update::Reply(json!({
            "type":"torrent.filesResult","replyTo":"read",
            "payload":{"ok":true,"files":[{"index":4,"wanted":false}]}
        })));
        assert!(ui.inspector.files.is_null());
        assert_eq!(ui.list.torrent_reads(&ui.jobs), ["t"]);
    }

    #[test]
    fn drag_refuses_missing_capability_torrent_and_reused_archive_path() {
        let hello = json!({"hostKind":"windows","capabilities":["fileDrag"]});
        let mut job = json!({"state":"completed","finalFilePath":"C:\\downloads\\data.zip"});
        assert!(can_drag(&hello, &job));
        for host in ["windows", "linux"] {
            let mut local = json!({"hostKind":host,"capabilities":["fileDrag"]});
            assert_eq!(can_drag(&local, &job), host == "windows" || cfg!(unix));
            local["managed"] = json!(true);
            assert!(!can_drag(&local, &job));
        }
        assert!(!can_drag(
            &json!({"hostKind":"server","capabilities":["fileDrag"]}),
            &job
        ));
        assert!(!can_drag(&json!({"hostKind":"windows"}), &job));
        job["torrent"] = json!({});
        assert!(!can_drag(&hello, &job));
        job["torrent"] = Value::Null;
        job["fileRemovedAfterExtraction"] = json!(true);
        assert!(!can_drag(&hello, &job));
    }
    #[test]
    fn snapshot_reconnect_keeps_rows_until_ready_but_cancels_confirmation() {
        let mut ui = Desktop::default();
        ui.apply(Update::Ready {
            hello: json!({}),
            snapshot: json!({"jobs":[{"id":"a"},{"id":"b"}]}),
        });
        ui.select("a");
        ui.activate(
            "row:b",
            Mods {
                ctrl: true,
                ..Default::default()
            },
        );
        ui.activate("inspector.delete", Mods::default());
        assert_eq!(ui.removal, vec![json!({"id":"b"})]);
        ui.apply(Update::Offline);
        assert!(!ui.overlay.visible() && ui.removal.is_empty());
        assert_eq!(ui.visible().len(), 2);
        ui.apply(Update::Ready {
            hello: json!({}),
            snapshot: json!({"jobs":[{"id":"c"}]}),
        });
        assert_eq!(ui.visible(), &[json!({"id":"c"})]);
        assert!(ui.list.focus.is_none() && ui.list.selected.is_empty());
    }
    #[test]
    fn changed_target_invalidates_confirmed_file_deletion() {
        let mut ui = Desktop::default();
        ui.apply(Update::Ready {
            hello: json!({}),
            snapshot: json!({"jobs":[{"id":"a","finalFilePath":"old"}]}),
        });
        ui.select("a");
        ui.activate("delete", Mods::default());
        ui.apply(Update::Events(vec![
            json!({"type":"job.event","payload":{"job":{"id":"a","finalFilePath":"new"}}}),
        ]));
        ui.activate("confirm.deleteFiles", Mods::default());
        assert!(ui.notice.contains("Selection changed"));
        assert!(ui.removal.is_empty());
    }
}
