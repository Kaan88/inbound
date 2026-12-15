//! Linked-folder sync uses the saved pair, independent of the two browsing panes.
//! Keep the timing and schedule snapshot in the dialog, never in the plan DTO.
use super::*;

// SitePaths.Normalize uses UTF-16 length and treats backslashes as name characters.
fn remote_folder(path: &str) -> Option<String> {
    if path.encode_utf16().count() > 4096 || path.chars().any(char::is_control) {
        return None;
    }
    let mut normalized = String::new();
    for part in path.split('/').filter(|part| !part.is_empty()) {
        if matches!(part, "." | "..") {
            return None;
        }
        normalized.push('/');
        normalized.push_str(part);
    }
    if normalized.is_empty() {
        normalized.push('/');
    }
    Some(normalized)
}

fn pair(site: &Value, direction: &str) -> Option<Value> {
    let remote = remote_folder(text(site, "remoteFolder"))?;
    let local = Path::new(text(site, "localFolder").trim());
    if !local.is_absolute() {
        return None;
    }
    // Like Path.GetFullPath, absolute uses GetFullPathNameW on Windows. The
    // download destination need not exist, and junctions must not be resolved.
    let local = std::path::absolute(local).ok()?;
    let local = local.to_str()?;
    Some(json!({
        "siteId":site["id"], "direction":direction,
        "expectedAuthorizationRevision":text(site,"authorizationRevision"),
        "remoteFolder":remote, "localFolder":local
    }))
}

fn route(request: &Value) -> String {
    let local = text(request, "localFolder");
    let remote = text(request, "remoteFolder");
    if request["direction"] == "upload" {
        format!("Upload: {local} → remote {remote}")
    } else {
        format!("Download: remote {remote} → {local}")
    }
}

fn diff(plan: &Value, request: &Value) -> Option<Vec<String>> {
    if plan["ok"] != true
        || ["direction", "remoteFolder", "localFolder"]
            .iter()
            .any(|&key| plan[key] != request[key])
        || !["count", "bytes", "same", "newerThere"]
            .iter()
            .all(|&key| plan[key].as_i64().is_some_and(|n| n >= 0))
    {
        return None;
    }
    let count = plan["count"].as_u64()?;
    let files = plan["files"].as_array()?;
    if files.len() as u64 != count.min(2000) {
        return None;
    }
    let mut lines = vec![format!(
        "{count} to copy · {} known · {} unchanged · {} newer at destination (skipped)",
        size(num(plan, "bytes")),
        plan["same"],
        plan["newerThere"]
    )];
    let mut total = 0_i64;
    for file in files {
        let action = match text(file, "reason") {
            "new" => "New",
            "changed" => "Replace",
            _ => return None,
        };
        let path = text(file, "path");
        if !path.split('/').all(leaf) || path.chars().any(char::is_control) {
            return None;
        }
        let bytes = file["size"].as_i64()?;
        total = total.checked_add(bytes.max(0))?;
        let label = if bytes < 0 {
            "Unknown size".into()
        } else {
            size(bytes)
        };
        lines.push(format!("{action} · {label} · {path}"));
    }
    let omitted = count - files.len() as u64;
    if total > num(plan, "bytes") || (omitted == 0 && total != num(plan, "bytes")) {
        return None;
    }
    if omitted > 0 {
        lines.push(format!(
            "{omitted} more files are included but not listed by the Host. They may replace existing files."
        ));
    }
    Some(lines)
}

impl Sites {
    pub(super) fn open_linked_sync(&mut self) {
        self.reset_dialog();
        if !self.enabled() || !self.local_allowed() || self.id().is_empty() {
            self.notice = "Linked sync requires a remote on this PC.".into();
            return;
        }
        let saved = &self.site["scheduledSync"];
        if text(&self.site, "localFolder").trim().is_empty() && saved.is_null() {
            self.notice = "Choose a linked folder under Edit remote first.".into();
            return;
        }
        let direction = if saved["direction"] == "upload" {
            "upload"
        } else {
            "download"
        };
        self.target = json!({
            "linkedSync":true, "identity":identity(&self.site), "saved":saved,
            "direction":direction, "when":"now"
        });
        self.dialog = Dialog::Sync;
    }

    pub(super) fn linked_sync(&self) -> bool {
        self.target["linkedSync"] == true
    }

    pub(super) fn sync_summary(&self) -> [String; 2] {
        let saved = &self.target["saved"];
        [
            if let Some(request) = pair(&self.site, text(&self.target, "direction")) {
                route(&request)
            } else {
                "Check the linked folders under Edit remote.".into()
            },
            if saved.is_null() {
                "Schedules must have Remote files transfers turned on.".into()
            } else {
                format!("Scheduled: {}", route(saved))
            },
        ]
    }

    pub(super) fn sync_buttons(&self) -> [Vec<(&'static str, &'static str, bool)>; 3] {
        let upload = self.target["direction"] == "upload";
        let when = text(&self.target, "when");
        let mut timing = vec![
            ("now", "Start now", when == "now"),
            ("nextStart", "Next schedule", when == "nextStart"),
        ];
        if self.site["unsaved"] != true {
            timing.push(("every", "Every schedule", when == "every"));
        }
        let mut actions = vec![];
        if !text(&self.site, "localFolder").trim().is_empty() {
            actions.push(("plan", "Review changes", true));
        }
        if !self.target["saved"].is_null() {
            actions.push(("stopSync", "Stop scheduled sync…", false));
        }
        [
            vec![
                ("download", "Download", !upload),
                ("upload", "Upload", upload),
            ],
            timing,
            actions,
        ]
    }

    fn sync_current(&mut self) -> bool {
        if self.enabled()
            && self.local_allowed()
            && self.target["identity"] == identity(&self.site)
            && self.target["saved"] == self.site["scheduledSync"]
        {
            return true;
        }
        self.reset_dialog();
        self.notice = "The remote or its schedule changed. Review sync again.".into();
        false
    }

    // Call before generic confirmation. Leave paging and final dispatch to dialog_action.
    pub(super) fn linked_sync_action(&mut self, id: &str) -> bool {
        if !self.linked_sync() {
            return false;
        }
        if !self.sync_current() {
            return true;
        }
        if self.dialog != Dialog::Sync {
            return false;
        }
        if !self.sync_buttons().iter().flatten().any(|b| b.0 == id) {
            return true;
        }
        match id {
            "download" | "upload" => self.target["direction"] = json!(id),
            "now" | "nextStart" | "every" => self.target["when"] = json!(id),
            "plan" => match pair(&self.site, text(&self.target, "direction")) {
                Some(request) => self.push("sites.sync.plan", request),
                None => self.notice = "Check the linked folders under Edit remote.".into(),
            },
            "stopSync" => self.ask(
                "Stop scheduled sync?",
                vec![
                    endpoint(&self.site),
                    route(&self.target["saved"]),
                    "This removes the recurring sync. Existing transfers are not cancelled.".into(),
                ],
                "Stop sync",
                "sites.sync.schedule",
                json!({"siteId":self.id(),"enabled":false,"expectedAuthorizationRevision":text(&self.site,"authorizationRevision")}),
            ),
            _ => {}
        }
        true
    }

    pub(super) fn review_linked_sync(&mut self, kind: &str, mut request: Value, plan: &Value) {
        if self.dialog != Dialog::Sync || !self.linked_sync() || !self.sync_current() {
            return;
        }
        let direction = text(&self.target, "direction");
        let Some(mut changes) = diff(plan, &request).filter(|_| {
            kind == "sites.sync.planResult"
                && pair(&self.site, direction).as_ref() == Some(&request)
        }) else {
            self.notice = "Incomplete or mismatched sync plan. Review the folders again.".into();
            return;
        };
        let mut lines = vec![endpoint(&self.site), route(&request)];
        let (command, label) = match text(&self.target, "when") {
            "every" if self.site["unsaved"] != true => {
                if !self.target["saved"].is_null() {
                    lines.push(format!(
                        "Replaces scheduled sync: {}",
                        route(&self.target["saved"])
                    ));
                }
                lines.push(
                    "Recheck and sync at each schedule start with Remote files transfers on."
                        .into(),
                );
                request["enabled"] = json!(true);
                ("sites.sync.schedule", "Schedule sync")
            }
            "now" | "nextStart" => {
                if plan["count"] == 0 {
                    lines.append(&mut changes);
                    lines.push("Nothing to copy in this direction.".into());
                    self.ask("No changes to copy", lines, "", "", Value::Null);
                    return;
                }
                let wait = self.target["when"] == "nextStart";
                request["waitForSchedule"] = json!(wait);
                let timing = if wait {
                    "Prepare now and wait for the next schedule with Remote files transfers on."
                } else {
                    "Start now."
                };
                lines.push(timing.into());
                (
                    "sites.sync.run",
                    if wait { "Queue sync" } else { "Run sync" },
                )
            }
            _ => return,
        };
        lines.append(&mut changes);
        lines.push("The Host recalculates the list when preparing each batch. Other files may change after this preview.".into());
        let destination = if direction == "upload" {
            "the remote"
        } else {
            "this PC"
        };
        lines.push(format!("Changed files on {destination} will be replaced without another prompt. Nothing is deleted."));
        self.ask("Review linked folder sync", lines, label, command, request);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn linked() -> Sites {
        let mut s = Sites {
            hello: json!({"hostKind":"windows","capabilities":["sites","folderPicker"]}),
            site: json!({"id":"a","remoteFolder":"/archive/","localFolder":"C:\\Mirror",
                "scheduledSync":{"direction":"upload","localFolder":"C:\\Old","remoteFolder":"/old"}}),
            ..Sites::default()
        };
        s.open_linked_sync();
        s
    }

    fn preview(s: &mut Sites, when: &str, direction: &str) -> (Value, Value) {
        for action in [when, direction, "plan"] {
            assert!(s.linked_sync_action(action));
        }
        let (kind, req) = s.queue.pop_front().unwrap();
        assert_eq!(kind, "sites.sync.plan");
        assert_eq!(
            req,
            json!({"siteId":"a","localFolder":"C:\\Mirror","remoteFolder":"/archive","direction":direction,"expectedAuthorizationRevision":""})
        );
        let plan = json!({"ok":true,"direction":direction,"localFolder":"C:\\Mirror","remoteFolder":"/archive",
            "count":2,"bytes":9,"same":5,"newerThere":1,"files":[
                {"path":"a/b","size":4,"reason":"new"},{"path":"c","size":5,"reason":"changed"}]});
        (req, plan)
    }

    #[test]
    fn remote_rules_match_site_paths() {
        for (raw, expected) in [
            ("", "/"),
            ("///", "/"),
            ("archive", "/archive"),
            ("/archive//sub/", "/archive/sub"),
            (r"a\b/ c ", r"/a\b/ c "),
        ] {
            assert_eq!(remote_folder(raw).as_deref(), Some(expected));
        }
        for raw in ["a/./b", "../archive", "a/\nb"] {
            assert!(remote_folder(raw).is_none());
        }
        assert!(remote_folder(&"📁".repeat(2048)).is_some());
        assert!(remote_folder(&"📁".repeat(2049)).is_none());
    }

    #[test]
    fn normalized_pair_is_used_for_plan_review_and_dispatch() {
        for (raw, expected, timing) in [
            ("archive", "/archive", "now"),
            ("/archive//sub/", "/archive/sub", "every"),
        ] {
            let mut s = linked();
            s.site["remoteFolder"] = json!(raw);
            s.site["localFolder"] = json!(" C:/Mirror/./old/../New ");
            s.open_linked_sync();
            s.linked_sync_action(timing);
            s.linked_sync_action("plan");
            let (_, request) = s.queue.pop_front().unwrap();
            assert_eq!(request["remoteFolder"], expected);
            assert_eq!(request["localFolder"], r"C:\Mirror\New");
            let plan = json!({"ok":true,"direction":"upload","remoteFolder":expected,
                "localFolder":r"C:\Mirror\New","same":0,"newerThere":0,"bytes":1,
                "count":1,"files":[{"path":"file","size":1,"reason":"new"}]});
            for (key, other) in [("remoteFolder", "/other"), ("localFolder", r"C:\Other")] {
                let mut mismatch = plan.clone();
                mismatch[key] = json!(other);
                s.review_linked_sync("sites.sync.planResult", request.clone(), &mismatch);
                assert!(s.confirm.is_none() && s.queue.is_empty());
            }
            s.review_linked_sync("sites.sync.planResult", request, &plan);
            let review = s.confirm.unwrap();
            assert_eq!(review.cmd.1["remoteFolder"], expected);
            assert_eq!(review.cmd.1["localFolder"], r"C:\Mirror\New");
        }
    }

    #[test]
    fn invalid_linked_paths_do_not_queue_a_plan() {
        for (key, invalid) in [("remoteFolder", "a/../b"), ("localFolder", "C:relative")] {
            let mut s = linked();
            s.site[key] = json!(invalid);
            s.open_linked_sync();
            s.linked_sync_action("plan");
            assert!(s.queue.is_empty() && s.confirm.is_none());
        }
    }

    #[test]
    fn directional_review_precedes_one_shot_or_repeating_command() {
        for (when, direction) in [
            ("now", "download"),
            ("nextStart", "upload"),
            ("every", "download"),
        ] {
            let mut s = linked();
            let (mut req, plan) = preview(&mut s, when, direction);
            s.review_linked_sync("sites.sync.planResult", req.clone(), &plan);
            let review = s.confirm.as_ref().unwrap();
            let lines = review.lines.join("\n");
            assert!(lines.contains("New · 4 B · a/b") && lines.contains("Replace · 5 B · c"));
            assert!(lines.contains("1 newer") && lines.contains("without another prompt"));
            assert!(s.queue.is_empty());
            if when == "every" {
                assert!(lines.contains("C:\\Old"));
                req["enabled"] = json!(true);
                assert_eq!(review.cmd.0, "sites.sync.schedule");
            } else {
                req["waitForSchedule"] = json!(when == "nextStart");
                assert_eq!(review.cmd.0, "sites.sync.run");
            }
            assert_eq!(review.cmd.1, req);
        }
    }

    #[test]
    fn mismatched_or_incomplete_plan_never_arms_confirmation() {
        for key in [
            "direction",
            "localFolder",
            "remoteFolder",
            "files",
            "count",
            "bytes",
            "ok",
        ] {
            let mut s = linked();
            let (req, mut plan) = preview(&mut s, "now", "upload");
            plan[key] = Value::Null;
            s.review_linked_sync("sites.sync.planResult", req, &plan);
            assert!(s.confirm.is_none() && s.queue.is_empty());
        }
    }

    #[test]
    fn empty_diff_can_schedule_but_not_run() {
        for when in ["now", "every"] {
            let mut s = linked();
            let (req, mut plan) = preview(&mut s, when, "download");
            plan["files"] = json!([]);
            plan["count"] = json!(0);
            plan["bytes"] = json!(0);
            s.review_linked_sync("sites.sync.planResult", req, &plan);
            assert_eq!(s.dialog == Dialog::Confirm, when == "every");
            assert!(s.queue.is_empty());
        }
    }

    #[test]
    fn capped_plan_discloses_unlisted_replacements() {
        let mut s = linked();
        let (req, mut plan) = preview(&mut s, "now", "upload");
        plan["count"] = json!(2012);
        plan["bytes"] = json!(2012);
        plan["files"] = Value::Array(
            (0..2000)
                .map(|i| json!({"path":format!("file{i}"), "size":1, "reason":"changed"}))
                .collect(),
        );
        assert!(
            diff(&plan, &req)
                .unwrap()
                .last()
                .unwrap()
                .contains("12 more files")
        );
    }

    #[test]
    fn unsaved_and_managed_remotes_cannot_arm_recurrence() {
        let mut s = linked();
        s.site["unsaved"] = json!(true);
        s.site["scheduledSync"] = Value::Null;
        s.open_linked_sync();
        assert!(s.linked_sync_action("every"));
        assert_eq!(s.target["when"], "now");
        s.hello["managed"] = json!(true);
        s.open_linked_sync();
        assert!(!s.modal() && s.queue.is_empty());
    }

    #[test]
    fn stop_is_reviewed_and_invalidated_by_a_changed_schedule() {
        let mut s = linked();
        assert!(s.linked_sync_action("stopSync"));
        assert_eq!(
            s.confirm.as_ref().unwrap().cmd,
            (
                "sites.sync.schedule".into(),
                json!({"siteId":"a","enabled":false,"expectedAuthorizationRevision":""})
            )
        );
        s.site["scheduledSync"]["remoteFolder"] = json!("/other");
        assert!(s.linked_sync_action("confirm"));
        assert!(s.queue.is_empty() && s.confirm.is_none());
    }
}
