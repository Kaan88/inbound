use super::*;

// The Host applies sparse priority edits. Never replace unshown files from a
// filtered view or discard a user's existing high/low settings on Select all.
fn changes(rows: &[Value], filter: &str, command: &str) -> Result<Vec<Value>, &'static str> {
    let mut changes = Vec::new();
    let filter = filter.to_lowercase();
    let mut wanted = 0;
    for row in rows {
        let index = row["index"].as_u64().ok_or("Reload the file list.")?;
        let old = if row["wanted"] == true {
            row["priority"].as_str().unwrap_or("normal")
        } else {
            "skip"
        };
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
    pub(super) fn torrent_action(&mut self, id: &str) -> bool {
        let Some(command) = id.strip_prefix("inspector.") else {
            return false;
        };
        let Some(key) = self.list.focus.clone() else {
            return false;
        };
        let Some(torrent) = self
            .jobs
            .iter()
            .find(|j| j["id"] == key)
            .map(|j| &j["torrent"])
            .filter(|t| t.is_object())
        else {
            return false;
        };
        match command {
            _ if command.starts_with("sort:") || command.starts_with("choice:") => {
                self.inspector.activate(id);
            }
            "startFiles" if self.online => {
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
            "recheck" | "announce" | "stopSeeding" if self.online => {
                if command == "stopSeeding" {
                    self.send("torrent.seed", json!({"jobId":key,"on":false}), false);
                } else {
                    self.send(&format!("torrent.{command}"), json!({"jobId":key}), false);
                }
            }
            _ if self.online
                && (matches!(command, "selectAll" | "selectNone")
                    || command.starts_with("wanted:")
                    || command.starts_with("priority:")) =>
            {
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
            }
            _ => return false,
        }
        true
    }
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
