use super::*;

// Package completion suppression lasts for one Host command. Never split
// a reviewed selection, even if the local package snapshot looks current.
const LIMIT: usize = 4096;

pub(super) fn reason(body: &Value) -> Option<&str> {
    ["error", "message"]
        .into_iter()
        .filter_map(|key| body[key].as_str())
        .map(str::trim)
        .find(|s| !s.is_empty())
}

#[derive(Default)]
pub(super) struct Plan {
    pending: Option<String>,
}

fn request(
    rows: &[Value],
    jobs: &[Value],
    completed: bool,
    files: bool,
) -> Result<Value, &'static str> {
    const CHANGED: &str = "Selection changed. Review it before deleting.";
    const LARGE: &str = "Selection too large. Choose fewer files (maximum 4,096 per removal).";
    if rows.len() > LIMIT {
        return Err(LARGE);
    }
    let current: std::collections::HashMap<_, _> = jobs
        .iter()
        .filter_map(|j| Some((j["id"].as_str()?, j)))
        .collect();
    let mut seen = HashSet::new();
    let mut ids = vec![];
    let mut reviewed = vec![];
    for old in rows {
        let id = old["id"].as_str().ok_or(CHANGED)?;
        let j = current.get(id).ok_or(CHANGED)?;
        if !seen.insert(id)
            || (completed && j["state"] != "completed")
            || j["finalFilePath"] != old["finalFilePath"]
            || j["fileName"] != old["fileName"]
        {
            return Err(CHANGED);
        }
        ids.push(id);
        reviewed.push(
            json!({"jobId":id,"fileName":old["fileName"],"finalFilePath":old["finalFilePath"]}),
        );
    }
    let body = json!({"jobId":ids.first().ok_or(CHANGED)?,"jobIds":ids,"deleteFile":files && !completed,
        "expectedJobs":reviewed,"completedOnly":completed});
    // Leave room for the envelope inside the 8 MiB pipe frame.
    if serde_json::to_vec(&body).map_err(|_| LARGE)?.len() > 7 * 1024 * 1024 {
        return Err(LARGE);
    }
    Ok(body)
}

impl Desktop {
    pub(super) fn start_removal(&mut self, rows: Vec<Value>, completed: bool, files: bool) {
        if self.removing.pending.is_some() {
            self.notice = "A removal is still in progress.".into();
        } else {
            match request(&rows, &self.jobs, completed, files) {
                Err(reason) => self.notice = reason.into(),
                Ok(_) if !self.online || !self.supports("removeSelectionGuard") => {
                    self.notice =
                        "Connect to a Host that can verify the reviewed selection.".into();
                }
                Ok(body) => {
                    self.removing.pending = self.send("job.remove", body, false);
                    if self.removing.pending.is_none() {
                        self.notice =
                            "Check the connection and review the selection before deleting.".into();
                    }
                }
            }
        }
    }

    pub(super) fn removal_reply(&mut self, msg: &Value) -> bool {
        let Some(id) = self.removing.pending.as_deref() else {
            return false;
        };
        if msg["replyTo"] != id {
            return false;
        }
        self.removing.pending = None;
        if msg["type"] != "job.actionResult" || msg["payload"]["ok"] != true {
            self.notice = reason(&msg["payload"])
                .unwrap_or("Removal may be incomplete. Check the list before trying again.")
                .into();
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completed_removal_uses_one_review_and_never_deletes_files() {
        let mut jobs: Vec<_> = (0..1001)
            .map(|i| json!({"id":i.to_string(),"state":"completed"}))
            .collect();
        let rows = jobs.clone();
        jobs.push(json!({"id":"new","state":"completed"}));
        let payload = request(&rows, &jobs, true, true).unwrap();
        assert_eq!(payload["jobIds"].as_array().unwrap().len(), 1001);
        assert_eq!(payload["expectedJobs"][1000]["jobId"], "1000");
        assert_eq!(payload["deleteFile"], false);
        jobs[1000]["state"] = json!("downloading");
        assert!(request(&rows, &jobs, true, true).is_err());
        jobs[1000]["state"] = json!("completed");
        jobs[1000]["finalFilePath"] = json!("replaced");
        assert!(request(&rows, &jobs, true, true).is_err());
    }

    #[test]
    fn oversized_selection_is_not_split() {
        let rows: Vec<_> = (0..4097).map(|i| json!({"id":i.to_string()})).collect();
        assert!(request(&rows, &rows, false, true).is_err());
    }

    #[test]
    fn guarded_partial_failure_keeps_the_host_stopping_point_once() {
        let mut ui = Desktop::default();
        ui.removing.pending = Some("selection".into());
        ui.pending
            .insert("selection".into(), ("job.remove".into(), None));
        let text = "Removal stopped after 1 of 3. blocked.bin: File busy.";
        ui.apply(Update::Reply(
            json!({"replyTo":"selection","type":"job.actionResult",
            "payload":{"ok":false,"error":"  ","message":text}}),
        ));
        assert_eq!(ui.notice, text);
        assert!(ui.removing.pending.is_none() && ui.pending.is_empty());
        ui.apply(Update::Reply(
            json!({"replyTo":"selection","type":"job.actionResult",
            "payload":{"ok":false,"error":"duplicate"}}),
        ));
        assert_eq!(ui.notice, text);
    }

    #[test]
    fn unrelated_or_uncertain_reply_never_replays_removal() {
        let mut ui = Desktop::default();
        ui.removing.pending = Some("expected".into());
        assert!(!ui.removal_reply(&json!({"replyTo":"other","payload":{"ok":true}})));
        assert!(ui.removal_reply(
            &json!({"replyTo":"expected","type":"host.actionResult","payload":{"ok":true}})
        ));
        assert!(ui.removing.pending.is_none());
        assert!(ui.notice.contains("incomplete"));
    }
}
