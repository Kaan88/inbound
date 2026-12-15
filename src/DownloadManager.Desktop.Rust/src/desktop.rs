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
    online: bool,
    hello: Value,
    settings: Value,
    jobs: Vec<Value>,
    filtered: Vec<Value>,
    list: List,
    inspector: Inspector,
    hide_inspector: bool,
    active: String,
    query: String,
    searching: bool,
    folded: HashSet<String>,
    compact: bool,
    graph: bool,
    history: Vec<(f32, f32)>,
    hits: Vec<(Rect, String)>,
    hover: String,
    pressed: Option<String>,
    pointer: (f32, f32),
    pane: Rect,
    pending: HashMap<String, (String, Option<String>)>,
    notice: String,
    overlay: crate::overlay::Overlay,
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
            self.list.reconcile(&self.filtered);
        }
    }
    fn send(&mut self, kind: &str, payload: Value, slow: bool) -> Option<String> {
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
            if let Some(id) = self.send(kind, json!({"jobId":job}), false) {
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
        if !matches!(self.active.as_str(), "all" | "unf" | "waiting") {
            return;
        }
        let query = self.query.to_lowercase();
        for row in &self.provider {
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
        let archive_sets = self.inspector.archive_sets.take();
        self.inspector = Inspector {
            archive_sets,
            ..Default::default()
        };
        if !self.online || self.hide_inspector || self.client.is_none() {
            return;
        }
        if let Some(id) = self.list.focus.clone() {
            let torrent = self
                .jobs
                .iter()
                .any(|j| j["id"] == id && j["torrent"].is_object());
            let requests = if torrent {
                &["speed.history", "torrent.trackers", "torrent.pieces"]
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
    pub fn broadcast(&mut self, kind: &str, mut body: Value) {
        match kind {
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
            "torrent.trackersResult" => self.inspector.trackers = body,
            "torrent.filesResult" => self.inspector.files = body,
            "torrent.peersResult" => self.inspector.peers = body,
            "torrent.optionsResult" => self.inspector.options = body,
            "torrent.piecesResult" => self.inspector.pieces = body,
            "sites.listResult" => {
                self.sites = body["sites"]
                    .as_array_mut()
                    .map(std::mem::take)
                    .unwrap_or_default()
            }
            "job.connectionsResult" => self.inspector.connections = body,
            "job.segmentsResult" => self.inspector.segments = body,
            "speed.historyResult" if body["jobId"].is_null() => {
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
            "speed.historyResult" if body["jobId"].as_str() == self.list.focus.as_deref() => {
                self.inspector.history = body
            }
            "archive.listResult" => {
                self.inspector.archive_sets = body["sets"].take();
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
                            self.list.extraction.insert(
                                id.into(),
                                set["state"].as_str().unwrap_or_default().into(),
                            );
                        }
                    }
                }
                self.refresh();
            }
            _ => {}
        }
    }
    fn add_action(&mut self, id: &str) {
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
                    "job.add" | "file.metadata" | "host.pickFolder" | "jobs.query"
                )
            });
        } else if let Some((kind, payload)) = self.add.as_mut().and_then(|a| a.action(id)) {
            self.send(&kind, payload, kind != "job.add");
        }
    }
    pub fn apply(&mut self, update: Update) {
        match update {
            Update::Offline => {
                self.online = false;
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
                hello,
                mut snapshot,
            } => {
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
                self.settings = snapshot["settings"].take();
                self.online = true;
                self.refresh();
                if self.client.is_some() {
                    self.send("speed.history", json!({}), false);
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
                        Some("job.event") => {
                            let job = payload["job"].take();
                            let Some(id) = job["id"].as_str() else {
                                continue;
                            };
                            let pos = self.jobs.iter().position(|j| j["id"] == id);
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
                        Some("settings.changed") => self.settings = payload.take(),
                        Some("remote.changed") => {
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
                if self.bulk_pending.remove(msg["replyTo"].as_str().unwrap()) {
                    if msg["payload"]["ok"] != true {
                        self.refused += 1;
                    }
                    self.pump_bulk();
                    return;
                }
                if job.is_some()
                    && job != self.list.focus
                    && (kind.starts_with("torrent.")
                        || matches!(
                            kind.as_str(),
                            "speed.history" | "job.connections" | "job.segments"
                        ))
                {
                    return;
                }
                let body = msg["payload"].take();
                if kind == "jobs.query" && msg["type"] == "jobs.snapshot" && body["jobs"].is_array()
                {
                    if let Some(add) = &mut self.add {
                        add.reply("jobs.snapshot", &json!({"jobs":body["jobs"]}));
                    }
                    return;
                }
                if matches!(
                    kind.as_str(),
                    "job.add" | "file.metadata" | "host.pickFolder"
                ) {
                    if let Some(add) = &mut self.add {
                        let expected = match kind.as_str() {
                            "job.add" => "job.addResult",
                            "file.metadata" => "file.metadataResult",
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
                            self.add = None;
                        } else {
                            self.add_action("add.next");
                        }
                    }
                    return;
                }
                if body["ok"] == false {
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
    fn activate(&mut self, id: &str, mods: Mods) {
        if self.add.is_some() {
            self.add_action(id);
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
        if matches!(id, "delete" | "inspector.delete") && self.online {
            self.removal = self
                .jobs
                .iter()
                .filter(|j| {
                    j["id"].as_str().is_some_and(|key| {
                        if id == "inspector.delete" {
                            self.list.focus.as_deref() == Some(key)
                        } else {
                            self.list.selected.contains(key)
                        }
                    })
                })
                .cloned()
                .collect();
            if !self.removal.is_empty() {
                self.overlay.open("delete");
            }
            return;
        }
        if matches!(id, "confirm.remove" | "confirm.deleteFiles") && self.overlay.visible() {
            let frozen = std::mem::take(&mut self.removal);
            self.overlay.close();
            if !self.online
                || frozen.is_empty()
                || !frozen.iter().all(|old| {
                    self.jobs.iter().any(|j| {
                        j["id"] == old["id"]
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
                json!({"jobId":ids[0],"jobIds":ids,"deleteFile":id=="confirm.deleteFiles"}),
                false,
            );
            return;
        }
        self.overlay.close();
        self.removal.clear();
        self.searching = id == "search";
        if let Some(key) = id.strip_prefix("nav:") {
            self.active = key.into();
            self.list.clear();
            self.list.scroll_y = 0.;
            self.refresh();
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
                "search" => {}
                "cancel" => {}
                "theme" => self.dark = !self.dark,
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
                "speed" => self.graph = !self.graph,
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
                    if let Some(job) = &self.list.focus {
                        self.send(kind, json!({"jobId":job}), false);
                    }
                }
                _ => {
                    let jobs = if self.active == "all" && self.query.is_empty() {
                        &self.jobs
                    } else {
                        &self.filtered
                    };
                    if self.list.activate(id, jobs, mods.ctrl, mods.shift) && id.starts_with("row:")
                    {
                        self.details();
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
        ];
        let cat_keys: Vec<_> = cats.iter().map(|c| format!("cat:{c}")).collect();
        let counts: Vec<_> = keys
            .iter()
            .copied()
            .chain(cat_keys.iter().map(String::as_str))
            .map(|k| {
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
                .filter_map(|j| j["torrent"]["uploadBytesPerSecond"].as_f64())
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
        let enabled = |id: &str| {
            matches!(
                id,
                "menu"
                    | "theme"
                    | "palette"
                    | "columns"
                    | "inspector"
                    | "search"
                    | "speed"
                    | "rail.toggle"
            ) || (id == "add" && self.online)
                || id.starts_with("fold:")
                || id.starts_with("nav:cat:")
                || id.starts_with("nav:tor:")
                || id.strip_prefix("nav:").is_some_and(|k| keys.contains(&k))
        };
        let shell = Shell {
            dark: self.dark,
            active: &self.active,
            inspector_open: !self.hide_inspector,
            collapsed: self.compact,
            server: "This PC",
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
        let mut area = shell::draw(p, bounds, &shell, &mut hit);
        self.pane = Rect::default();
        if !self.hide_inspector
            && area.w >= 740.
            && let Some(id) = &self.list.focus
            && let Some(job) = self.jobs.iter().find(|j| j["id"] == *id)
        {
            self.pane = Rect::new(area.right() - 420., area.y, 420., area.h);
            area.w -= 420.;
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
        list::draw(p, area, &mut self.list, jobs, self.dark, &mut hit);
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
        if let Some(add) = &mut self.add {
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
        #[cfg(windows)]
        if let Ok(path) = crate::ipc::local_pipe() {
            let proxy = cx.proxy();
            self.client = Some(Client::connect(path, move |u| {
                proxy.send(u);
            }));
        } else {
            self.notice = "Could not determine the local Host identity.".into();
        }
    }
    fn message(&mut self, cx: &mut Cx<'_, Update>, update: Update) {
        self.apply(update);
        cx.request_redraw_all();
    }
    fn timer_fired(&mut self, cx: &mut Cx<'_, Update>, name: &str) {
        if let Some(add) = &mut self.add {
            add.timer(cx, name);
        }
        if self.overlay.visible() {
            self.overlay.timer(cx, name);
        }
    }
    fn draw(&mut self, cx: &mut Cx<'_, Update>, p: &mut Painter<'_>, _: Rect) {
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
        self.draw(p, Rect::new(0., top, w, h - top));
        cx.set_ime_focus(
            self.add
                .as_ref()
                .and_then(|a| a.caret())
                .or_else(|| self.overlay.caret()),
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
                    "window.close" => cx.exit(),
                    "window.max" => cx.toggle_maximize(),
                    "window.min" => cx.minimize(),
                    _ => self.activate(&id, Mods::default()),
                }
                cx.request_redraw_all();
            }
            return;
        }
        if let Some(add) = &mut self.add {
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
            Event::CloseRequested => cx.exit(),
            Event::PointerMove { x, y } => {
                let id = self.target(x, y);
                let (px, py) = self.pointer;
                self.pointer = (x, y);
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
                x,
                y,
                button: Button::Left,
                clicks,
            } => {
                self.press_origin = (x, y);
                self.pointer = (x, y);
                let id = self.target(x, y);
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
                if self.pressed.take().as_ref() == Some(&id) {
                    match id.as_str() {
                        "window.close" => cx.exit(),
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
            } => self.pressed = None,
            Event::Wheel { dx, dy, .. } => {
                if self.pane.contains(self.pointer.0, self.pointer.1) {
                    self.inspector.scroll =
                        (self.inspector.scroll - dy).clamp(0., self.inspector.max_scroll.max(0.));
                } else {
                    self.list.scroll(-dx, -dy);
                }
            }
            Event::Key(key) => {
                let jobs = if self.active == "all" && self.query.is_empty() {
                    &self.jobs
                } else {
                    &self.filtered
                };
                match key.name {
                    Some(KeyName::Char('n')) if key.mods.ctrl => self.activate("add", key.mods),
                    Some(KeyName::Char('k')) if key.mods.ctrl => self.activate("palette", key.mods),
                    Some(KeyName::Delete) if !key.repeat && !self.searching => {
                        self.activate("delete", key.mods)
                    }
                    Some(KeyName::F(10)) if key.mods.shift => self.activate("columns", key.mods),
                    Some(KeyName::Char('f')) if key.mods.ctrl => self.searching = true,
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
                    Some(KeyName::Char('a')) if key.mods.ctrl => self.list.select_all(jobs),
                    Some(KeyName::Up | KeyName::Down) => {
                        self.list.move_focus(
                            jobs,
                            if key.name == Some(KeyName::Up) { -1 } else { 1 },
                            key.mods.shift,
                        );
                        self.details();
                    }
                    Some(KeyName::Enter) if !key.repeat => self.activate("open", key.mods),
                    _ => return,
                }
            }
            _ => return,
        }
        cx.request_redraw_all();
    }
}
