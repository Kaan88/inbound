//! Local job IDs are scoped to DownloadGroupDto.jobIds. Neither a remote job
//! ID nor a catalog item ID identifies a local download.
use super::{Value, list, text};
use std::collections::HashMap;

struct File {
    state: String,
    total: u64,
    received: u64,
}

#[derive(Default)]
pub(super) struct Local {
    files: HashMap<String, File>,
    groups: HashMap<String, Vec<String>>,
}

pub(super) struct Progress {
    pub status: String,
    pub tag: String,
    pub completed: bool,
    pub failed: bool,
}

impl Local {
    pub fn groups(&mut self, groups: &Value) {
        let Some(groups) = groups.as_array() else {
            return;
        };
        self.groups = groups
            .iter()
            .filter_map(|g| {
                let package = g["id"].as_str().filter(|s| !s.is_empty())?;
                let members = list(g, "jobIds")
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect();
                Some((package.to_owned(), members))
            })
            .collect();
    }

    pub fn snapshot(&mut self, body: &Value) {
        if let Some(jobs) = body["jobs"].as_array() {
            self.files.clear();
            for job in jobs {
                self.update(job, false)
            }
        }
    }

    pub fn update(&mut self, job: &Value, removed: bool) {
        let id = text(job, "id");
        if id.is_empty() {
            return;
        }
        if removed {
            self.files.remove(id);
            return;
        }
        self.files.insert(
            id.into(),
            File {
                state: text(job, "state").into(),
                total: job["totalBytes"].as_u64().unwrap_or_default(),
                received: job["receivedBytes"].as_u64().unwrap_or_default(),
            },
        );
    }

    pub fn progress(&self, job: &Value) -> Option<Progress> {
        if job["state"] != "localStarted" {
            return None;
        }
        let ids = self.groups.get(text(job, "packageId"))?;
        let (mut count, mut completed, mut failed, mut paused, mut active) = (0, 0, 0, 0, false);
        let (mut received, mut total) = (0u128, 0u128);
        for file in ids.iter().filter_map(|id| self.files.get(id)) {
            count += 1;
            match file.state.as_str() {
                "completed" => completed += 1,
                "failed" => failed += 1,
                "paused" => paused += 1,
                "connecting" | "downloading" | "verifying" | "assembling" | "retryWaiting" => {
                    active = true
                }
                _ => {}
            }
            total += u128::from(file.total);
            received += u128::from(if file.state == "completed" {
                file.total
            } else {
                file.received.min(file.total)
            });
        }
        if count == 0 {
            return None;
        }
        let done = completed == count;
        let status = if done {
            "Completed".into()
        } else if failed > 0 {
            format!("{failed} of {count} local downloads failed")
        } else if active && count > 1 {
            format!("Downloading locally, {completed} of {count} done")
        } else if active {
            "Downloading locally".into()
        } else if paused == count - completed {
            "Stopped locally".into()
        } else {
            "Waiting to download locally".into()
        };
        let tag = if done {
            "On list · done".into()
        } else if let Some(percent) = (received * 100).checked_div(total) {
            format!("On list · {}%", percent.min(99))
        } else {
            "On list".into()
        };
        Some(Progress {
            status,
            tag,
            completed: done,
            failed: failed > 0,
        })
    }
}
