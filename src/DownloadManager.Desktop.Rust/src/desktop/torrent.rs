use super::*;

pub(super) const PROBE_JOB: &str = "00000000-0000-0000-0000-000000000000";

const OLDER_HOST: &str = "This server doesn't have that yet. Update Inbound there to use it.";
const UNCONFIRMED_CONTROLS: &str = "Torrent controls haven't been confirmed by the Host.";

fn controls_unavailable(controls: Option<bool>) -> Option<&'static str> {
    match controls {
        Some(true) => None,
        Some(false) => Some(OLDER_HOST),
        None => Some(UNCONFIRMED_CONTROLS),
    }
}

fn start_files_payload(mut body: Value, controls: Option<bool>) -> Value {
    if controls != Some(true)
        && let Some(obj) = body.as_object_mut()
    {
        obj.remove("priorities");
    }
    body
}

// Older Hosts accept T1 fileIndexes without T3 priorities. Preserve hidden files
// under the active filter and reject deselecting every file.
fn wanted_indexes(
    rows: &[Value],
    filter: &str,
    command: &str,
) -> Result<Option<Vec<u64>>, &'static str> {
    let filter = filter.to_lowercase();
    let mut indexes = Vec::new();
    let mut changed = false;
    for row in rows {
        let index = row["index"].as_u64().ok_or("Reload the file list.")?;
        let old = inspector::priority(row) != "skip";
        let visible = row["path"]
            .as_str()
            .unwrap_or_default()
            .to_lowercase()
            .contains(&filter);
        let new = if !visible {
            old
        } else if command == "selectAll" {
            true
        } else if command == "selectNone" {
            false
        } else if command == format!("wanted:{index}") {
            !old
        } else {
            old
        };
        if new != old {
            changed = true;
        }
        if new {
            indexes.push(index);
        }
    }
    if indexes.is_empty() {
        return Err("Keep at least one file selected in this torrent.");
    }
    Ok(changed.then_some(indexes))
}

// The Host applies sparse priority edits. Never replace unshown files from a
// filtered view or discard a user's existing high/low settings on Select all.
fn changes(rows: &[Value], filter: &str, command: &str) -> Result<Vec<Value>, &'static str> {
    let mut changes = Vec::new();
    let filter = filter.to_lowercase();
    let mut wanted = 0;
    for row in rows {
        let index = row["index"].as_u64().ok_or("Reload the file list.")?;
        let old = inspector::priority(row);
        let visible = row["path"]
            .as_str()
            .unwrap_or_default()
            .to_lowercase()
            .contains(&filter);
        let new = if !visible {
            old
        } else if command == "selectAll" && old == "skip" {
            "normal"
        } else if command == "selectNone" {
            "skip"
        } else if command == format!("wanted:{index}") {
            if old == "skip" { "normal" } else { "skip" }
        } else if command == format!("priority:{index}") {
            match old {
                "normal" => "high",
                "high" => "low",
                _ => "normal",
            }
        } else {
            old
        };
        if new != "skip" {
            wanted += 1;
        }
        if old != new {
            changes.push(json!({"index":index,"priority":new}));
        }
    }
    if wanted == 0 {
        return Err("Keep at least one file selected in this torrent.");
    }
    Ok(changes)
}

impl Desktop {
    fn torrent_controls(&self) -> Option<bool> {
        if self.supports("torrents") {
            self.inspector.torrent_controls
        } else {
            Some(false)
        }
    }

    pub(super) fn probe_torrent_controls(&mut self) {
        self.inspector.torrent_controls = None;
        if !self.supports("torrents") {
            self.inspector.torrent_controls = Some(false);
        } else if self.online && self.client.is_some() {
            self.send("torrent.options", json!({"jobId":PROBE_JOB}), false);
        }
    }

    // Called only for matched replyTo requests, before telemetry or edit
    // dispatch. A missing-job optionsResult proves support even with ok:false.
    pub(super) fn torrent_control_reply(
        &mut self,
        kind: &str,
        job: Option<&str>,
        msg: &Value,
    ) -> bool {
        let body = &msg["payload"];
        let error = [body["error"].as_str(), body["message"].as_str()]
            .into_iter()
            .flatten()
            .map(str::trim)
            .find(|s| !s.is_empty());
        if kind == "torrent.options" && job == Some(PROBE_JOB) {
            if self.online && self.supports("torrents") {
                self.inspector.torrent_controls = if msg["type"] == "torrent.optionsResult" {
                    Some(true)
                } else if error.is_some_and(|s| s.starts_with("Unknown message type")) {
                    Some(false)
                } else {
                    None
                };
            }
            return true;
        }
        let action = match kind {
            "torrent.recheck" => "check",
            "torrent.announce" => "announce",
            _ => return false,
        };
        if !self.online || job.is_none() || job != self.detail_id() {
            return true;
        }
        let name = self
            .jobs
            .iter()
            .find(|j| j["id"].as_str() == job)
            .and_then(|j| j["fileName"].as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("Torrent");
        self.notice = if msg["type"] == "torrent.actionResult" && body["ok"] == true {
            if action == "check" {
                format!("{name}: checking its files.")
            } else {
                format!("{name}: asking the trackers for peers.")
            }
        } else {
            self.announcements.error();
            let reason = error.map_or(String::new(), |s| format!(" {s}"));
            format!("{name}: the {action} didn't start.{reason}")
        };
        true
    }

    pub(super) fn torrent_action(&mut self, id: &str) -> bool {
        let Some(command) = id.strip_prefix("inspector.") else {
            return false;
        };
        let Some(key) = self.detail_id().map(str::to_owned) else {
            return false;
        };
        let Some(job) = self
            .jobs
            .iter()
            .find(|j| j["id"] == key)
            .filter(|j| j["torrent"].is_object())
        else {
            return false;
        };
        let torrent = &job["torrent"];
        match command {
            _ if command.starts_with("sort:") || command.starts_with("choice:") => {
                if (command == "sort:Priority" || command.starts_with("choice:priority:"))
                    && let Some(reason) = controls_unavailable(self.torrent_controls())
                {
                    self.notice = reason.into();
                    return true;
                }
                self.inspector.activate(id);
            }
            "startFiles" if self.online => {
                if !self.supports("torrents") {
                    self.notice = OLDER_HOST.into();
                    return true;
                }
                if !self
                    .pending
                    .values()
                    .any(|(kind, id)| kind == "torrent.setFiles" && id.as_ref() == Some(&key))
                    && let Some(body) = self
                        .jobs
                        .iter()
                        .find(|j| j["id"] == key)
                        .and_then(|j| self.inspector.start_files(j))
                {
                    let body = start_files_payload(body, self.torrent_controls());
                    self.send("torrent.setFiles", body, false);
                }
            }
            "startSeeding"
                if self.online
                    && self.supports("torrents")
                    && self.settings["torrentsEnabled"] == true
                    && torrent["seeding"] != true
                    && torrent["repairing"] != true
                    && torrent["seedGoal"] != "never"
                    && self.jobs.iter().any(|j| {
                        j["id"] == key
                            && j["state"] == "completed"
                            && j["fileRemovedAfterExtraction"] != true
                    }) =>
            {
                self.send("torrent.seed", json!({"jobId":key,"on":true}), false);
            }
            "copyHash" | "magnet" => {
                let hash = torrent["infoHash"]
                    .as_str()
                    .or_else(|| self.inspector.detail["infoHash"].as_str())
                    .unwrap_or_default();
                if !matches!(hash.len(), 40 | 64) || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
                    self.notice = "The torrent hash isn't available yet.".into();
                } else {
                    let text = match (command, hash.len()) {
                        ("magnet", 40) => format!("magnet:?xt=urn:btih:{hash}"),
                        ("magnet", _) => format!("magnet:?xt=urn:btmh:1220{hash}"),
                        _ => hash.to_string(),
                    };
                    self.notice = if mdshared_ui::platform::set_clipboard_text(&text) {
                        "Copied to clipboard."
                    } else {
                        "Could not write to the clipboard."
                    }
                    .into();
                }
            }
            "stopSeeding" if self.online => {
                self.send("torrent.seed", json!({"jobId":key,"on":false}), false);
            }
            "recheck" | "announce" => {
                let controls = self.torrent_controls();
                let kind = format!("torrent.{command}");
                if !self.online {
                    self.notice = "Reconnect to the Host to control this torrent.".into();
                } else if let Some(reason) = inspector::control_reason(job, command, controls) {
                    self.notice = reason.into();
                } else if self
                    .pending
                    .values()
                    .any(|(k, id)| k == &kind && id.as_ref() == Some(&key))
                {
                    self.notice = "Waiting for the Host to respond.".into();
                } else {
                    self.send(&kind, json!({"jobId":key}), false);
                }
            }
            _ if self.online
                && (matches!(command, "selectAll" | "selectNone")
                    || command.starts_with("wanted:")
                    || command.starts_with("priority:")) =>
            {
                let controls = self.torrent_controls();
                if command.starts_with("priority:")
                    && let Some(reason) = controls_unavailable(controls)
                {
                    self.notice = reason.into();
                    return true;
                }
                if !self.supports("torrents") {
                    self.notice = OLDER_HOST.into();
                    return true;
                }
                if torrent["awaitingFileChoice"] == true
                    || matches!(
                        job["state"].as_str(),
                        Some("completed" | "cancelled" | "verifying")
                    )
                {
                    self.notice = "Review the current torrent file selection first.".into();
                    return true;
                }
                if self.pending.values().any(|(kind, job)| {
                    matches!(kind.as_str(), "torrent.setFiles" | "torrent.files")
                        && job.as_ref() == Some(&key)
                }) {
                    self.notice = "Wait for the refreshed file list.".into();
                    return true;
                }
                let rows = self.inspector.files["files"]
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or_default();
                if controls == Some(true) {
                    match changes(rows, &self.inspector.filter, command) {
                        Err(message) => self.notice = message.into(),
                        Ok(edits) if !edits.is_empty() => {
                            self.send(
                                "torrent.setFiles",
                                json!({"jobId":key,"priorities":edits}),
                                false,
                            );
                        }
                        _ => {}
                    }
                } else {
                    match wanted_indexes(rows, &self.inspector.filter, command) {
                        Err(message) => self.notice = message.into(),
                        Ok(Some(indexes)) => {
                            self.send(
                                "torrent.setFiles",
                                json!({"jobId":key,"fileIndexes":indexes}),
                                false,
                            );
                        }
                        _ => {}
                    }
                }
            }
            _ => return false,
        }
        true
    }
}

#[test]
fn probe_is_scoped_to_empty_job_and_rejections_explain_the_action() {
    let mut ui = Desktop {
        online: true,
        hello: json!({"capabilities":["torrents"]}),
        jobs: vec![json!({"id":"a","fileName":"Example","state":"paused","torrent":{}})],
        ..Default::default()
    };
    ui.list.focus = Some("a".into());
    let result = json!({"type":"torrent.optionsResult","payload":{"ok":false}});
    assert!(!ui.torrent_control_reply("torrent.options", Some("a"), &result));
    assert_eq!(ui.inspector.torrent_controls, None);
    let old =
        json!({"type":"error","payload":{"message":"Unknown message type 'torrent.options'."}});
    assert!(ui.torrent_control_reply("torrent.options", Some(PROBE_JOB), &old));
    assert_eq!(ui.inspector.torrent_controls, Some(false));
    assert!(ui.torrent_control_reply("torrent.options", Some(PROBE_JOB), &result));
    assert_eq!(ui.inspector.torrent_controls, Some(true));
    assert!(ui.torrent_action("inspector.announce"));
    assert!(ui.notice.contains("isn't running"));
    let failed = json!({"type":"torrent.actionResult","payload":{"ok":false,"error":"Tracker unavailable."}});
    assert!(ui.torrent_control_reply("torrent.announce", Some("a"), &failed));
    assert_eq!(
        ui.notice,
        "Example: the announce didn't start. Tracker unavailable."
    );
}

#[test]
fn filtered_priorities_preserve_hidden_files_and_reject_empty_torrent() {
    let rows = [
        json!({"index":8,"path":"a.txt","wanted":true,"priority":"high"}),
        json!({"index":2,"path":"b.mp4","wanted":false}),
    ];
    assert!(changes(&rows, "txt", "selectNone").is_err());
    assert_eq!(
        changes(&rows, "MP4", "selectAll").unwrap(),
        [json!({"index":2,"priority":"normal"})]
    );
    assert!(changes(&rows, "mp4", "wanted:8").unwrap().is_empty());
    assert_eq!(
        changes(&rows, "", "priority:8").unwrap(),
        [json!({"index":8,"priority":"low"})]
    );
}

#[test]
fn older_and_unconfirmed_hosts_gate_priority_dispatch_and_use_file_indexes() {
    let mut ui = Desktop {
        online: true,
        hello: json!({"capabilities":["torrents"]}),
        jobs: vec![json!({
            "id": "a",
            "fileName": "Example",
            "state": "downloading",
            "torrent": {"hasMetadata": true}
        })],
        ..Default::default()
    };
    ui.list.focus = Some("a".into());
    ui.inspector.tab = 1;
    ui.inspector.files = json!({"files":[
        {"index":8,"path":"a.txt","wanted":true,"priority":"high"},
        {"index":2,"path":"b.mp4","wanted":false}
    ]});

    // Unconfirmed probe blocks priority mutations and Priority sort.
    assert!(ui.torrent_action("inspector.priority:8"));
    assert_eq!(ui.notice, UNCONFIRMED_CONTROLS);
    assert!(ui.torrent_action("inspector.choice:priority:8"));
    assert_eq!(ui.notice, UNCONFIRMED_CONTROLS);
    assert!(ui.torrent_action("inspector.sort:Priority"));
    assert_eq!(ui.notice, UNCONFIRMED_CONTROLS);

    // Older Host blocks priority mutations and Priority sort with OlderHost copy.
    ui.inspector.torrent_controls = Some(false);
    assert!(ui.torrent_action("inspector.priority:8"));
    assert_eq!(ui.notice, OLDER_HOST);
    assert!(ui.torrent_action("inspector.choice:priority:8"));
    assert_eq!(ui.notice, OLDER_HOST);
    assert!(ui.torrent_action("inspector.sort:Priority"));
    assert_eq!(ui.notice, OLDER_HOST);

    // T1 file selection still computes fileIndexes while preserving hidden files.
    let rows = ui.inspector.files["files"].as_array().unwrap();
    assert!(wanted_indexes(rows, "txt", "selectNone").is_err());
    assert_eq!(
        wanted_indexes(rows, "MP4", "selectAll").unwrap(),
        Some(vec![8, 2])
    );
    assert_eq!(wanted_indexes(rows, "mp4", "wanted:8").unwrap(), None);
    assert_eq!(
        wanted_indexes(rows, "", "wanted:2").unwrap(),
        Some(vec![8, 2])
    );

    // startFiles keeps priorities only when T3 controls are confirmed.
    let raw = json!({"jobId":"a","fileIndexes":[8],"priorities":[{"index":8,"priority":"high"}]});
    assert_eq!(start_files_payload(raw.clone(), Some(true)), raw);
    assert_eq!(
        start_files_payload(raw.clone(), Some(false)),
        json!({"jobId":"a","fileIndexes":[8]})
    );
    assert_eq!(
        start_files_payload(raw, None),
        json!({"jobId":"a","fileIndexes":[8]})
    );

    // Without torrents capability, startFiles and wanted edits are also gated.
    ui.hello = json!({"capabilities":[]});
    assert!(ui.torrent_action("inspector.startFiles"));
    assert_eq!(ui.notice, OLDER_HOST);
    assert!(ui.torrent_action("inspector.wanted:2"));
    assert_eq!(ui.notice, OLDER_HOST);
}
