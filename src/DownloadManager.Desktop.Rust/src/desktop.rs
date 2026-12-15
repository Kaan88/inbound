mod completion;
mod graph;
mod lifecycle;
mod limit;
mod managed;
mod panels;
mod screens;
mod torrent;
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
pub struct Desktop {
    pub dark: bool,
    client: Option<Client>,
    managed: managed::Managed,
    lifecycle: lifecycle::Lifecycle,
    online: bool,
    disconnected: bool,
    unreachable: String,
    hello: Value,
    settings: Value,
    host_status: Value,
    limit: Option<(String, crate::settings_model::SettingsModel)>,
    jobs: Vec<Value>,
    filtered: Vec<Value>,
    list: List,
    inspector: Inspector,
    inspector_write: Option<String>,
    hide_inspector: bool,
    active: String,
    query: String,
    searching: bool,
    list_focus: bool,
    file_search: bool,
    folded: HashSet<String>,
    compact: bool,
    graph: bool,
    chart: graph::Graph,
    graph_refresh: bool,
    graph_timer: bool,
    history: Vec<(f32, f32)>,
    hits: Vec<(Rect, String)>,
    hover: String,
    pressed: Option<String>,
    pointer: (f32, f32),
    pane: Rect,
    pending: HashMap<String, (String, Option<String>)>,
    notice: String,
    overlay: crate::overlay::Overlay,
    archive: crate::archive::Archive,
    info: crate::info::Info,
    screens: screens::Screens,
    finishes: completion::Burst,
    updates: crate::updates::Updates,
    statistics: bool,
    stats_timer: bool,
    cancel_package: Option<Value>,
    removal: Vec<Value>,
    add: Option<crate::add::Add>,
    sites: Vec<Value>,
    network: Value,
    items: Vec<Value>,
    provider: Vec<Value>,
    bulk: std::collections::VecDeque<(&'static str, Value)>,
    bulk_pending: HashSet<String>,
    refused: usize,
    press_origin: (f32, f32),
}

fn can_drag(hello: &Value, job: &Value) -> bool {
    hello["hostKind"] == "windows"
        && hello["capabilities"]
            .as_array()
            .is_some_and(|caps| caps.iter().any(|v| v == "fileDrag"))
        && job["state"] == "completed"
        && job["torrent"].is_null()
        && job["fileRemovedAfterExtraction"] != true
        && job["finalFilePath"].as_str().is_some_and(|s| !s.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn drag_refuses_missing_capability_torrent_and_reused_archive_path() {
        let hello = json!({"hostKind":"windows","capabilities":["fileDrag"]});
        let mut job = json!({"state":"completed","finalFilePath":"C:\\downloads\\data.zip"});
        assert!(can_drag(&hello, &job));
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
        if self.active.is_empty() {
            self.active = "all".into();
        }
        self.refresh_provider();
        self.list.show_extraction = self.active == "extractions";
        self.list.torrents = self.active.starts_with("tor:") || self.active == "tor";
        if self.active == "all" && self.query.is_empty() {
            self.filtered.clear();
            self.list.reconcile(&self.jobs);
        } else {
            let key = filters::resolve_key(&self.settings, &self.active);
            self.filtered = self
                .jobs
                .iter()
                .filter(|j| filters::matches(j, &key, &self.query))
                .cloned()
                .collect();
            self.list.reconcile_filtered(&self.jobs, &self.filtered);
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
            if let Some(add) = &mut self.add {
                add.failed(kind, &self.notice, false);
            }
            None
        }
    }
    fn pump_bulk(&mut self) {
        while self.bulk_pending.len() < 8
            && let Some((kind, job)) = self.bulk.pop_front()
        {
            let payload = if kind == "job.cancel" {
                json!({"jobId":job,"onlyIfUnfinished":true,"deleteFile":false})
            } else {
                json!({"jobId":job})
            };
            if let Some(id) = self.send(kind, payload, false) {
                self.bulk_pending.insert(id);
            } else {
                self.refused += 1 + self.bulk.len();
                self.bulk.clear();
            }
        }
        if self.bulk_pending.is_empty() && self.refused != 0 {
            self.notice = format!(
                "{} actions were refused or not sent. Check the affected downloads.",
                self.refused
            );
            self.refused = 0;
        }
    }
    fn refresh_provider(&mut self) {
        self.list.provider.clear();
        if !matches!(self.active.as_str(), "all" | "waitTB") {
            return;
        }
        let query = self.query.to_lowercase();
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
        self.file_search = false;
        let archive_sets = self.inspector.archive_sets.take();
        self.inspector = Inspector {
            archive_sets,
            ..Default::default()
        };
        if let Some(group) = self
            .list
            .package
            .as_ref()
            .and_then(|id| self.list.groups.iter().find(|g| g["id"] == *id))
        {
            if let Some(id) = group["jobIds"][0].as_str() {
                self.inspector.selected_file = id.to_owned();
                if self.online && !self.hide_inspector && self.client.is_some() {
                    self.send("speed.history", json!({"jobId":id}), false);
                }
            }
            return;
        }
        if self.list.package.is_some()
            || !self.online
            || self.hide_inspector
            || self.client.is_none()
        {
            return;
        }
        if let Some(id) = self.list.focus.clone() {
            let torrent = self
                .jobs
                .iter()
                .any(|j| j["id"] == id && j["torrent"].is_object());
            let requests: &[&str] = if torrent {
                &[
                    "speed.history",
                    "torrent.trackers",
                    "torrent.pieces",
                    "torrent.details",
                ]
            } else {
                &["speed.history", "job.connections", "job.segments"]
            };
            for &kind in requests {
                self.send(kind, json!({"jobId":id}), false);
            }
        }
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
        self.command("add");
        if let Some(add) = &mut self.add {
            add.set_links(text);
        }
    }
    pub fn search(&mut self, text: &str) {
        self.query = text.to_owned();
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
    }
    pub fn broadcast(&mut self, kind: &str, mut body: Value) {
        if kind == "extensions.seen" && !self.managed.remote() && body["seen"].is_object() {
            if !self.host_status.is_object() {
                self.host_status = json!({});
            }
            self.host_status["extensionsSeen"] = body["seen"].clone();
        }
        self.screen_event(kind, &body);
        self.panel_reply(kind, &body);
        match kind {
            "groups.changed" => self.groups(&body),
            "group.actionResult" => {
                if body["groups"].is_array() {
                    self.groups(&body["groups"]);
                }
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
                self.history = body["bytesPerSecond"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .enumerate()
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
                self.archive.configure(
                    self.managed.remote(),
                    self.settings["notifyOnCompletion"] != false,
                );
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
                                .insert(id.into(), crate::archive::label(set).into());
                        }
                    }
                }
                self.refresh();
            }
            _ => {}
        }
    }
    fn add_action(&mut self, id: &str) {
        if id == "add.cancelCheck" {
            self.pending.retain(|_, (kind, _)| kind != "file.metadata");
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
        if matches!(id, "add.torrent" | "add.container")
            && let Some(add) = &self.add
        {
            let text = add.input_text();
            self.intake(
                if id == "add.torrent" {
                    "torrent-add"
                } else {
                    "container-import"
                },
                &text,
            );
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
            self.pending.retain(|_, (kind, _)| {
                !matches!(
                    kind.as_str(),
                    "job.add"
                        | "file.metadata"
                        | "host.pickFolder"
                        | "jobs.query"
                        | "folders.space"
                )
            });
        } else if let Some((kind, payload)) = self.add.as_mut().and_then(|a| a.action(id)) {
            self.send(&kind, payload, kind != "job.add");
        }
    }
    pub fn apply(&mut self, update: Update) {
        match update {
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
            Update::Offline => {
                self.remote_failed();
                self.disconnect_folder();
                if self.managed.remote() {
                    self.unreachable = self.managed.name().to_owned();
                }
                if self.inspector_write.take().is_some() {
                    self.inspector.edit_reply("error", &Value::Null);
                }
                self.limit = None;
                self.finishes = Default::default();
                self.disconnect_screens();
                self.cancel_package = None;
                self.archive = Default::default();
                self.updates = Default::default();
                self.online = false;
                self.disconnected = true;
                self.pressed = None;
                self.removal.clear();
                self.overlay.close();
                if let Some(add) = &mut self.add {
                    for (kind, _) in self.pending.values() {
                        add.failed(
                            kind,
                            "Connection lost. Check the download list before trying again.",
                            true,
                        );
                    }
                }
                self.bulk.clear();
                self.bulk_pending.clear();
                self.refused = 0;
                if !self.pending.is_empty() {
                    self.notice =
                        "Connection lost. Check the result before repeating an action.".into();
                }
                self.pending.clear();
            }
            Update::Ready {
                mut hello,
                mut snapshot,
            } => {
                self.managed.bind(&mut hello);
                self.managed.ui.reply("server.hello", &hello);
                self.updates.reply("jobs.snapshot", &snapshot);
                self.host_status = snapshot["status"].clone();
                let Some(jobs) = snapshot["jobs"].as_array_mut() else {
                    return;
                };
                self.jobs = std::mem::take(jobs);
                if let Some(add) = &mut self.add {
                    add.reply("jobs.snapshot", &json!({"jobs":self.jobs}));
                }
                self.hello = hello;
                self.provider.clear();
                self.items.clear();
                self.sites.clear();
                self.network = Value::Null;
                self.list.extraction.clear();
                self.inspector.archive_sets = Value::Null;
                self.history.clear();
                self.chart = Default::default();
                self.groups(&snapshot["settings"]["downloadGroups"]);
                self.settings = snapshot["settings"].take();
                self.unreachable.clear();
                self.disconnected = false;
                self.online = true;
                self.reconnect_options();
                self.refresh();
                if self.client.is_some() {
                    self.refresh_history();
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
            }
            Update::Events(events) => {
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
                            if !self.managed.remote() && self.hello["hostKind"] == "windows" {
                                self.finishes.observe(
                                    payload["eventType"].as_str().unwrap_or_default(),
                                    &job,
                                    pos.map(|i| &self.jobs[i]),
                                    &self.settings,
                                );
                            }
                            if payload["eventType"] == "removed" {
                                if let Some(i) = pos {
                                    self.jobs.remove(i);
                                }
                            } else if let Some(i) = pos {
                                let archive = self.jobs[i]["archive"].take();
                                self.jobs[i] = job;
                                if archive.is_object() {
                                    self.jobs[i]["archive"] = archive;
                                }
                            } else {
                                self.jobs.insert(0, job);
                            }
                        }
                        Some("settings.changed") => {
                            if let Some((_, model)) = &mut self.limit {
                                model.reply("settings.changed", payload);
                            }
                            self.screen_event("settings.changed", payload);
                            self.panel_reply("settings.changed", payload);
                            if payload["downloadGroups"].is_array() {
                                self.groups(&payload["downloadGroups"]);
                            }
                            self.settings = payload.take();
                        }
                        Some("remote.changed") => {
                            self.screen_event("remote.changed", payload);
                            self.send("remote.list", json!({}), false);
                        }
                        Some("archive.changed") => {
                            self.send("archive.list", json!({}), false);
                        }
                        Some(kind) => self.broadcast(kind, payload.take()),
                        None => {}
                    }
                }
                if let Some(add) = &mut self.add {
                    add.update_jobs(&self.jobs);
                }
                self.refresh();
            }
            Update::Reply(mut msg) => {
                let Some((kind, job)) = msg["replyTo"]
                    .as_str()
                    .and_then(|id| self.pending.remove(id))
                else {
                    return;
                };
                if self.folder_reply(&msg)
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
                if self.bulk_pending.remove(msg["replyTo"].as_str().unwrap()) {
                    if msg["payload"]["ok"] != true {
                        self.refused += 1;
                    }
                    self.pump_bulk();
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
                if kind == "torrent.setFiles"
                    && msg["type"] == "torrent.actionResult"
                    && body["ok"] == true
                {
                    self.send("torrent.files", json!({"jobId":job}), false);
                    return;
                }
                if kind == "jobs.query" && msg["type"] == "jobs.snapshot" && body["jobs"].is_array()
                {
                    if let Some(add) = &mut self.add {
                        add.reply("jobs.snapshot", &json!({"jobs":body["jobs"]}));
                    }
                    return;
                }
                if matches!(
                    kind.as_str(),
                    "job.add" | "file.metadata" | "host.pickFolder" | "folders.space"
                ) {
                    if let Some(add) = &mut self.add {
                        let expected = match kind.as_str() {
                            "job.add" => "job.addResult",
                            "file.metadata" => "file.metadataResult",
                            "folders.space" => "folders.spaceResult",
                            _ => "host.folderPicked",
                        };
                        if msg["type"] != expected
                            || (kind == "job.add" && !body["accepted"].is_boolean())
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
                        if add.complete() {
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
    fn detail_id(&self) -> Option<&str> {
        if self.list.package.is_some() {
            Some(&self.inspector.selected_file)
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
        if self.graph && self.chart.action(id) {
            return;
        }
        if self.server_action(id) {
            return;
        }
        if !self.overlay.visible() && !matches!(id, "delete" | "cancel") {
            self.list_focus = id.starts_with("row:") || id.starts_with("package:");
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
        self.file_search = id == "inspector.filter";
        if id.starts_with("inspector.goal:")
            || matches!(
                id,
                "inspector.limit"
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
            self.submit_inspector(req);
            return;
        }
        if self.file_search || self.torrent_action(id) {
            return;
        }
        if id == "confirm.toggleFiles" {
            self.overlay.open(id);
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
            let mut add = crate::add::Add::default();
            if self.managed.remote() {
                add.set_managed(self.managed.name());
            }
            add.reply(
                "jobs.snapshot",
                &json!({"jobs":self.jobs,"settings":self.settings}),
            );
            if let Some(link) = self.overlay.pasted_link() {
                add.set_links(link);
            }
            self.overlay.close();
            self.add = Some(add);
            return;
        }
        if matches!(id, "menu" | "palette" | "columns") {
            self.overlay.open(id);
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
            self.overlay.close();
            if !self.online
                || frozen.is_empty()
                || !frozen.iter().all(|old| {
                    self.jobs.iter().any(|j| {
                        j["id"] == old["id"]
                            && (!completed || j["state"] == "completed")
                            && j["finalFilePath"] == old["finalFilePath"]
                            && j["fileName"] == old["fileName"]
                    })
                })
            {
                self.notice = "Selection changed. Review it before deleting.".into();
                return;
            }
            let ids: Vec<_> = frozen.iter().map(|j| &j["id"]).collect();
            self.send(
                "job.remove",
                json!({"jobId":ids[0],"jobIds":ids,"deleteFile":!completed&&id=="confirm.deleteFiles"}),
                false,
            );
            return;
        }
        self.overlay.close();
        self.cancel_package = None;
        self.removal.clear();
        self.searching = id == "search";
        if let Some(key) = id.strip_prefix("nav:") {
            self.active = if key == "waiting" { "waitTB" } else { key }.into();
            self.list.package = None;
            self.list.clear();
            self.list.scroll_y = 0.;
            self.refresh();
        } else if id.starts_with("expand:") || id.starts_with("package:") {
            let rows = if self.active == "all" && self.query.is_empty() {
                &self.jobs
            } else {
                &self.filtered
            };
            if self.list.activate(id, rows, mods.ctrl, mods.shift) {
                self.details();
            }
        } else if id.starts_with("inspector.file:") {
            self.inspector.activate(id);
            if self.client.is_some() && self.online && self.list.package.is_some() {
                self.send(
                    "speed.history",
                    json!({"jobId":self.inspector.selected_file}),
                    false,
                );
            }
        } else if let Some(key) = id.strip_prefix("fold:") {
            if !self.folded.remove(key) {
                self.folded.insert(key.into());
            }
        } else if let Some(tab) = id.strip_prefix("inspector.tab:") {
            self.inspector.tab = tab.parse().unwrap_or(0);
            self.inspector.scroll = 0.;
            if let Some(key) = self.list.focus.clone()
                && self
                    .jobs
                    .iter()
                    .any(|j| j["id"] == key && j["torrent"].is_object())
            {
                let kinds = [
                    "speed.history",
                    "torrent.files",
                    "torrent.peers",
                    "torrent.trackers",
                    "torrent.pieces",
                    "torrent.options",
                ];
                if let Some(kind) = kinds.get(self.inspector.tab) {
                    self.send(kind, json!({"jobId":key}), false);
                }
            }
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
                        self.send(
                            "group.action",
                            json!({"groupId":package,"action":action}),
                            false,
                        );
                    }
                }
                "search" => {}
                "cancel" => {}
                "theme" => self.dark = !self.dark,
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
                        .map(|j| j["id"].clone())
                        .collect();
                    if !self.bulk_pending.is_empty() {
                        self.notice = "Wait for the current selection to finish.".into();
                        return;
                    }
                    self.bulk.extend(targets.into_iter().map(|j| (kind, j)));
                    self.pump_bulk();
                }
                "dismiss" => self.notice.clear(),
                "speed" => {
                    self.graph = !self.graph;
                    if self.graph {
                        self.refresh_history();
                    }
                }
                "rail.toggle" => self.compact = !self.compact,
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
                        if id.starts_with("row:") {
                            self.details();
                        }
                    } else if !id.is_empty() && !id.starts_with("sort:") && !id.starts_with("list:")
                    {
                        self.notice = "This action is unavailable in the feasibility build.".into();
                    }
                }
            }
        }
    }
    pub fn draw(&mut self, p: &mut Painter<'_>, bounds: Rect) {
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
            "tor:checking",
            "tor:stalled",
            "pwd",
            "waitTB",
            "extractions",
        ];
        let cat_keys: Vec<_> = cats.iter().map(|c| format!("cat:{c}")).collect();
        let counts: Vec<_> = keys
            .iter()
            .copied()
            .chain(cat_keys.iter().map(String::as_str))
            .map(|k| {
                if k == "waitTB" {
                    return (
                        k,
                        self.provider
                            .iter()
                            .filter(|row| filters::matches(row, k, ""))
                            .count(),
                    );
                }
                let key = filters::resolve_key(&self.settings, k);
                (
                    k,
                    self.jobs
                        .iter()
                        .filter(|j| filters::matches(j, &key, ""))
                        .count(),
                )
            })
            .collect();
        let peers: u64 = self
            .jobs
            .iter()
            .filter_map(|j| j["torrent"]["peers"].as_u64())
            .sum();
        let torrent_status = self.network["dhtNodes"]
            .as_u64()
            .map(|n| format!("{peers} peers · DHT {n} nodes"))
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
        let remotes: Vec<_> = self
            .sites
            .iter()
            .map(|s| shell::Remote {
                id: s["id"].as_str().unwrap_or_default(),
                name: s["name"].as_str().unwrap_or_default(),
                kind: s["kind"].as_str().unwrap_or_default(),
                ..Default::default()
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
        let job_action = |id: &str| match id {
            "open" => one.is_some_and(|j| {
                j["state"] == "completed" && j["fileRemovedAfterExtraction"] != true
            }),
            "inspector.folder" | "properties" => one.is_some(),
            "inspector.retry" => one.is_some_and(|j| j["state"] == "failed"),
            "inspector.refreshUrl" => one.is_some_and(|j| {
                j["torrent"].is_null() && j["isRemote"] != true && j["remoteSource"].is_null()
            }),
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
            "open",
            "inspector.folder",
            "properties",
            "inspector.retry",
            "inspector.refreshUrl",
            "delete",
            "resume",
            "stop",
        ]
        .map(|key| (key, self.online && job_action(key)));
        let limit = limit::label(&self.settings);
        let remote = self.supports("remote");
        let sites = self.supports("sites");
        let completed = self.online && self.jobs.iter().any(|j| j["state"] == "completed");
        let pausable = self.online && self.jobs.iter().any(|j| j["canPause"] == true);
        let local_tools =
            self.online && !self.managed.remote() && self.hello["hostKind"] == "windows";
        let archive_file = local_tools && self.supports("archives");
        let cleanup = local_tools && self.supports("orphanScanGuard");
        let guarded_move = self.supports("moveSourceGuard");
        let some = self.online && !self.list.selected.is_empty();
        let single = some && one.is_some();
        let enabled = |id: &str| {
            matches!(
                id,
                "menu"
                    | "server"
                    | "theme"
                    | "palette"
                    | "columns"
                    | "inspector"
                    | "search"
                    | "speed"
                    | "rail.toggle"
            ) || matches!(id, "about" | "browser-ext" | "whats-new")
                || can_limit && (id == "limit" || id.starts_with("limit:"))
                || job_commands.contains(&(id, true))
                || local_tools && matches!(id, "export-list" | "import-list")
                || cleanup && id == "clean-orphans"
                || archive_file && id == "archive.file"
                || single && (id == "redownload" || id == "moveRename" && guarded_move)
                || some
                    && matches!(
                        id,
                        "group"
                            | "ungroup"
                            | "renamePackage"
                            | "changeCategory"
                            | "priority"
                            | "assignQueue"
                            | "detachQueue"
                    )
                || (id == "delete-completed" && completed)
                || (id == "stop-all" && pausable)
                || (self.online
                    && (matches!(
                        id,
                        "add" | "statistics" | "scheduler" | "queues" | "nav:queues" | "options"
                    ) || id == "update" && updater
                        || remote
                            && matches!(
                                id,
                                "nav:torbox" | "torbox" | "torbox-hosters" | "container-import"
                            )
                        || sites
                            && (id.starts_with("nav:remote:")
                                || matches!(id, "nav:sites-home" | "remotes"))))
                || id.starts_with("fold:")
                || id.starts_with("nav:cat:")
                || id.starts_with("nav:tor:")
                || id.strip_prefix("nav:").is_some_and(|k| keys.contains(&k))
        };
        let shell = Shell {
            limit: &limit,
            update: self.updates.badge(),
            dark: self.dark,
            active: &self.active,
            inspector_open: !self.hide_inspector,
            collapsed: self.compact,
            server: if self.unreachable.is_empty() {
                self.managed.name()
            } else {
                &self.unreachable
            },
            query: &self.query,
            focused: self.searching,
            folded: &folded,
            categories: &cats,
            counts: &counts,
            selected: self.list.selected.len(),
            download: &down,
            upload: &up,
            history: &self.history,
            speed_open: self.graph,
            connection: if self.online {
                "Connected"
            } else {
                "Reconnecting…"
            },
            tone: if self.online { Tone::Ok } else { Tone::Warning },
            hovered: &self.hover,
            remotes: &remotes,
            torrent_status: &torrent_status,
            enabled: Some(&enabled),
            ..Default::default()
        };
        let mut area = shell::draw_with_banners(p, bounds, &shell, &mut hit, |p, mut rest, hit| {
            if self.graph {
                rest = self.chart.draw(p, rest, self.dark, hit);
            }
            if self.disconnected {
                let state = if self.unreachable.is_empty() {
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
            if self.active == "extractions" || self.archive.inline() {
                self.archive.bar(p, rest, self.dark, hit)
            } else {
                rest
            }
        });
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
            && area.w >= 740.
            && let Some(job) = package.or_else(|| {
                self.list
                    .focus
                    .as_ref()
                    .and_then(|id| self.jobs.iter().find(|j| j["id"] == *id))
            })
        {
            self.pane = Rect::new(area.right() - 420., area.y, 420., area.h);
            area.w -= 420.;
            self.inspector.global_completion = self.settings["showCompletionDialog"].as_bool();
            inspector::draw(p, self.pane, &mut self.inspector, job, self.dark, &mut hit);
        }
        let area = filters::draw_with_counts(
            p,
            area,
            &self.active,
            self.visible(),
            &self.list,
            self.dark,
            &counts,
            &mut hit,
        );
        let jobs = if self.active == "all" && self.query.is_empty() {
            &self.jobs
        } else {
            &self.filtered
        };
        let area = if matches!(self.active.as_str(), "all" | "extractions") {
            self.archive
                .standalone(p, area, self.dark, &self.jobs, &self.query, &mut hit)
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
            crate::workspace::draw(p, area, state, self.dark, &mut hit);
        } else {
            list::draw(p, area, &mut self.list, jobs, self.dark, &mut hit);
        }
        if !self.notice.is_empty() {
            let bar = Rect::new(area.x, area.bottom() - 36., area.w, 36.);
            p.fill(bar, [92, 51, 20]);
            p.text(
                Face::Ui,
                13.,
                bar.x + 12.,
                bar.cy(),
                &self.notice,
                [255; 3],
                bar.w - 44.,
            );
            p.text_right(Face::Ui, 15., bar.right() - 12., bar.cy(), "×", [255; 3]);
            hit(bar, "dismiss");
        }
        let dialog_area = Rect::new(bounds.x, bounds.y + 46., bounds.w, (bounds.h - 74.).max(0.));
        self.screens
            .draw(p, dialog_area, workspace, self.dark, &mut hits);
        if self.info.visible() || self.updates.visible() || self.archive.visible() {
            hits.clear();
            let mut target = |r, id: &str| hits.push((r, id.to_owned()));
            if self.info.visible() {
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
                &enabled,
                &mut |r, id| hits.push((r, id.into())),
            );
        }
        if self.managed.ui.visible() {
            hits.clear();
            self.managed
                .ui
                .draw(p, bounds, self.dark, &mut |r, id| hits.push((r, id.into())));
        }
        self.hits = hits;
    }
}

impl host::App for Desktop {
    type Message = Update;
    fn accessibility(
        &mut self,
        cx: &mut Cx<'_, Update>,
        tree: &mut mdshared_ui::a11y::Tree,
    ) -> mdshared_ui::a11y::accesskit::NodeId {
        let focused = if self.overlay.visible() {
            self.overlay.focused()
        } else if let Some(add) = &self.add {
            add.focus_id()
        } else if self.searching {
            "search"
        } else {
            ""
        };
        crate::access::build(
            tree,
            cx.scale(),
            &self.hits,
            self.visible(),
            &self.list,
            focused,
            self.inspector.tab,
        )
    }
    fn start(&mut self, cx: &mut Cx<'_, Update>) {
        self.listen(cx);
        #[cfg(windows)]
        {
            let proxy = cx.proxy();
            self.managed.notify = Some(std::sync::Arc::new(move |u| {
                proxy.send(u);
            }));
            self.connect_selected();
        }
    }
    fn message(&mut self, cx: &mut Cx<'_, Update>, update: Update) {
        if matches!(update, Update::Activate(..)) {
            if cx.hidden() {
                cx.show_window();
            }
            if cx.window().is_minimized() == Some(true) {
                cx.restore();
            }
            cx.window().focus_window();
        }
        self.apply(update);
        if self.lifecycle.exiting {
            self.save_view();
            cx.exit();
            return;
        }
        self.dispatch_activation();
        self.finishes.schedule(cx);
        cx.request_redraw_all();
    }
    fn timer_fired(&mut self, cx: &mut Cx<'_, Update>, name: &str) {
        if name == "history.refresh" {
            self.graph_timer = false;
            if !cx.hidden() && self.graph_refresh {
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
        if name == "finish-burst" {
            self.finishes.settle(&self.jobs, &self.list.groups);
            cx.request_redraw_all();
        }
        self.screens.timer(cx, name);
        self.inspector.edit_timer(cx, name);
        self.archive.timer(cx, name);
        if name == "statistics" && self.statistics && self.info.visible() && self.online {
            if !self.pending.values().any(|(k, _)| k == "statistics.get") {
                self.command("info.refresh");
            }
            cx.timer_at(
                name,
                std::time::Instant::now() + std::time::Duration::from_secs(2),
            );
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
    }
    fn draw(&mut self, cx: &mut Cx<'_, Update>, p: &mut Painter<'_>, _: Rect) {
        self.dispatch_activation();
        let (w, h) = cx.size();
        use mdshared_ui::{
            appearance::Scheme,
            chrome::{self, WinButton},
        };
        let pal = if self.dark {
            Scheme::Dark
        } else {
            Scheme::Light
        }
        .palette();
        cx.set_dark(self.dark);
        cx.set_backdrop(mdshared_app::backdrop::Backdrop::Mica, &pal);
        let top = chrome::win_button_rect(w, 0).h;
        self.show_next_finish();
        self.draw(p, Rect::new(0., top, w, h - top));
        self.screens.schedule_local(cx);
        if self.graph_refresh && !self.graph_timer && self.online && !cx.hidden() {
            self.graph_timer = true;
            cx.timer_at(
                "history.refresh",
                std::time::Instant::now() + std::time::Duration::from_secs(1),
            );
        }
        if self.statistics && self.info.visible() && self.online && !self.stats_timer {
            cx.timer_at(
                "statistics",
                std::time::Instant::now() + std::time::Duration::from_secs(2),
            );
            self.stats_timer = true;
        } else if !self.statistics || !self.info.visible() || !self.online {
            self.stats_timer = false;
        }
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
                .or_else(|| self.screens.caret())
                .or_else(|| self.add.as_ref().and_then(|a| a.caret()))
                .or_else(|| self.overlay.caret())
                .or_else(|| self.archive.caret())
                .or_else(|| {
                    self.inspector_editable()
                        .then(|| self.inspector.edit_caret())
                        .flatten()
                }),
        );
        let title = Rect::new(0., 0., w, top);
        p.fill(title, mdshared_ui::frost::key_colour(&pal));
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
        cx.frost(p, title);
    }
    fn event(&mut self, cx: &mut Cx<'_, Update>, event: Event) {
        if let Event::Action(request) = &event {
            if request.action == mdshared_ui::a11y::accesskit::Action::Click
                && cx.accessibility_accepts(request.target_node)
                && let Some(id) = crate::access::action(&self.hits, request.target_node)
            {
                match id.as_str() {
                    "window.close" => self.close_window(cx),
                    "window.max" => cx.toggle_maximize(),
                    "window.min" => cx.minimize(),
                    _ => self.activate(&id, Mods::default()),
                }
                cx.request_redraw_all();
            }
            return;
        }
        if self.managed.ui.visible() {
            let handled = self.managed.ui.event(cx, &event);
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
        if self.inspector_editable() && self.inspector.edit_event(cx, &event) {
            let req = self.inspector.take_request();
            self.submit_inspector(req);
            cx.request_redraw_all();
            return;
        }
        if !self.managed.ui.visible()
            && let Some(add) = &mut self.add
            && !self.screens.in_intake()
        {
            if add.event(cx, &event) {
                if let Some(action) = add.take_action() {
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
            if let Some(action) = self.overlay.event(&event) {
                self.activate(&action, cx.mods());
            }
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
                if self.graph && self.chart.pointer(x, y) {
                    cx.request_redraw_all();
                }
                if self.pressed.as_deref() == Some("list:blank") {
                    let jobs = if self.active == "all" && self.query.is_empty() {
                        &self.jobs
                    } else {
                        &self.filtered
                    };
                    self.list.update_marquee(x, y, jobs);
                    cx.request_redraw_all();
                    return;
                }
                #[cfg(windows)]
                if (x - self.press_origin.0).hypot(y - self.press_origin.1) > 5.
                    && let Some(key) = self.pressed.as_deref().and_then(|s| s.strip_prefix("row:"))
                    && let Some(job) = self.jobs.iter().find(|j| j["id"] == key)
                    && self.online
                    && can_drag(&self.hello, job)
                    && let Some(path) = job["finalFilePath"].as_str()
                {
                    self.pressed = None;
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
                self.list.hover = id.strip_prefix("row:").map(str::to_owned);
                self.hover = id;
            }
            Event::Press {
                button: Button::Right,
                x,
                y,
                ..
            } if !self.overlay.visible()
                && self.online
                && self.add.is_none()
                && !self.screens.covers_inspector()
                && !self.info.visible()
                && !self.archive.visible()
                && !self.updates.visible() =>
            {
                self.pressed = None;
                let id = self.target(x, y);
                if let Some(key) = id.strip_prefix("row:") {
                    if !self.list.selected.contains(key) {
                        self.command(&id);
                    }
                    if self.list.selected.contains(key) {
                        self.list_focus = true;
                        self.searching = false;
                        self.overlay.jobs(x, y);
                    }
                } else if id.starts_with("sort:") {
                    self.command("columns");
                }
            }
            Event::Press {
                x,
                y,
                button: Button::Left,
                clicks,
            } => {
                self.press_origin = (x, y);
                self.pointer = (x, y);
                let id = self.target(x, y);
                self.lifecycle.header.clear();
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
                if self.list.end_marquee() {
                    self.pressed = None;
                    self.details();
                    cx.request_redraw_all();
                    return;
                }
                if self.pressed.take().as_ref() == Some(&id) {
                    match id.as_str() {
                        "window.close" => self.close_window(cx),
                        "window.max" => cx.toggle_maximize(),
                        "window.min" => cx.minimize(),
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
                if self.pane.contains(self.pointer.0, self.pointer.1) {
                    self.inspector.scroll =
                        (self.inspector.scroll - dy).clamp(0., self.inspector.max_scroll.max(0.));
                } else {
                    self.list.scroll(-dx, -dy);
                }
            }
            Event::Key(key) => {
                if key.mods.shift
                    && !self.lifecycle.header.is_empty()
                    && !self.searching
                    && !self.file_search
                {
                    let delta = match key.name {
                        Some(KeyName::Left) => Some(-1),
                        Some(KeyName::Right) => Some(1),
                        Some(KeyName::Home) => Some(0),
                        _ => None,
                    };
                    if let Some(delta) = delta
                        && self.list.resize_key(&self.lifecycle.header, delta)
                    {
                        cx.request_redraw_all();
                        return;
                    }
                }
                if self.file_search {
                    match key.name {
                        Some(KeyName::Escape | KeyName::Enter) => self.file_search = false,
                        Some(KeyName::Backspace) => {
                            self.inspector.filter.pop();
                        }
                        _ => {
                            if let Some(text) = key.text {
                                self.inspector
                                    .filter
                                    .extend(text.chars().filter(|c| !c.is_control()));
                            }
                        }
                    }
                    self.inspector.scroll = 0.;
                    cx.request_redraw_all();
                    return;
                }
                let jobs = if self.active == "all" && self.query.is_empty() {
                    &self.jobs
                } else {
                    &self.filtered
                };
                match key.name {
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
                            && !self.searching
                            && !key.mods.ctrl
                            && !key.mods.alt =>
                    {
                        self.activate("delete", key.mods)
                    }
                    Some(KeyName::F(10))
                        if key.mods.shift
                            && self.list_focus
                            && !self.searching
                            && !self.list.selected.is_empty() =>
                    {
                        if let Some(id) = self.list.focus.as_ref()
                            && let Some((rect, _)) = self
                                .hits
                                .iter()
                                .find(|(_, key)| key.strip_prefix("row:") == Some(id.as_str()))
                        {
                            self.overlay.jobs(rect.x + 40., rect.bottom());
                        }
                    }
                    Some(KeyName::F(10)) if key.mods.shift && !self.searching => {
                        self.activate("columns", key.mods)
                    }
                    Some(KeyName::Char('f')) if key.mods.ctrl => {
                        self.searching = true;
                        self.list_focus = false;
                    }
                    Some(KeyName::F(3)) if !self.query.is_empty() && !jobs.is_empty() => {
                        self.searching = false;
                        self.list_focus = true;
                        self.list
                            .move_focus(jobs, if key.mods.shift { -1 } else { 1 }, false);
                        self.details();
                    }
                    Some(KeyName::Escape) => {
                        self.query.clear();
                        self.searching = false;
                        self.refresh();
                    }
                    Some(KeyName::Enter) if self.searching => self.searching = false,
                    _ if self.searching => {
                        if key.name == Some(KeyName::Backspace) {
                            self.query.pop();
                        } else if let Some(text) = key.text {
                            self.query.extend(text.chars().filter(|c| !c.is_control()));
                        }
                        self.refresh();
                    }
                    Some(KeyName::Char('a')) if key.mods.ctrl => {
                        self.list_focus = true;
                        self.list.select_all(jobs)
                    }
                    Some(KeyName::Up | KeyName::Down) => {
                        self.list_focus = true;
                        self.list.move_focus(
                            jobs,
                            if key.name == Some(KeyName::Up) { -1 } else { 1 },
                            key.mods.shift,
                        );
                        self.details();
                    }
                    Some(KeyName::Enter) if !key.repeat && self.list_focus => {
                        self.activate("open", key.mods)
                    }
                    _ => return,
                }
            }
            _ => return,
        }
        cx.request_redraw_all();
    }
}
