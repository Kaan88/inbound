use super::*;

impl Desktop {
    pub(super) fn notice_modal(&self) -> bool {
        self.browser.confirming() || self.server_notice.visible()
    }
    pub(super) fn inspector_editable(&self) -> bool {
        !self.hide_inspector
            && !self.managed.ui.visible()
            && !self.screens.covers_inspector()
            && !self.overlay.visible()
            && self.add.is_none()
            && !self.info.visible()
            && !self.notice_modal()
            && !self.archive.visible()
            && !self.archive.inline()
            && !self.updates.visible()
            && self.pane.w > 0.
    }
    pub(super) fn supports(&self, capability: &str) -> bool {
        self.hello["capabilities"]
            .as_array()
            .is_some_and(|caps| caps.iter().any(|cap| cap == capability))
    }
    pub(super) fn panel_reply(&mut self, kind: &str, body: &Value) {
        if matches!(
            kind,
            "update.latest" | "update.notice" | "settings.changed" | "remote.account.result"
        ) {
            self.server_notice.reply(kind, body);
        }
        if self.info.visible() {
            self.info.reply(kind, body);
        }
        if kind.starts_with("update.")
            || matches!(kind, "settings.changed" | "remote.account.result")
        {
            self.updates.reply(kind, body);
        }
        if self.client.is_none() && (kind.starts_with("archive.") || kind == "folders.browseResult")
        {
            self.archive.reply(kind, body);
        }
    }
    pub(super) fn archive_response(&mut self, msg: &Value) -> bool {
        if self.archive_pending.is_none()
            || self.archive_pending.as_deref() != msg["replyTo"].as_str()
        {
            return false;
        }
        self.archive_pending = None;
        let kind = match msg["type"].as_str() {
            Some(
                k @ ("archive.extractResult" | "archive.actionResult" | "folders.browseResult"),
            ) => k,
            _ => "error",
        };
        self.archive.reply(kind, &msg["payload"]);
        if kind.starts_with("archive.") {
            self.send("archive.list", json!({}), false);
        }
        let req = self.archive.next_request();
        self.request_panel(req);
        true
    }
    fn request_panel(&mut self, request: Option<(String, Value)>) {
        let Some((kind, payload)) = request else {
            return;
        };
        // Offscreen clients receive replies via broadcast; no transport is attached.
        if self.client.is_none() {
            return;
        }
        let archive = kind.starts_with("archive.") || kind == "folders.browse";
        let sent = self.send(
            &kind,
            payload,
            kind == "update.download" || kind == "folders.browse",
        );
        if archive {
            self.archive_pending = sent.clone();
        }
        if sent.is_none() {
            let body = json!({"ok":false,"error":"Command not sent. Check the Host connection."});
            if kind.starts_with("update.") {
                self.server_notice.reply(&kind, &body);
                self.updates.reply(&kind, &body);
            } else if archive {
                self.archive.reply("error", &body);
            } else {
                self.info.reply("error", &body);
            }
        }
    }
    pub(super) fn panel_action(&mut self, id: &str) -> bool {
        if id == "inspector.cancel" {
            if !self.supports("stopUnfinished") {
                self.notice =
                    "Update the Host to cancel safely. Stop keeps the partial file.".into();
            } else if self.online
                && self.list.package.is_none()
                && let Some(job) = self
                    .jobs
                    .iter()
                    .find(|j| j["id"].as_str() == self.detail_id() && j["canCancel"] == true)
            {
                self.cancel_job = Some(job.clone());
                self.overlay.open(if job["torrent"].is_object() {
                    "cancel-torrent"
                } else {
                    "cancel-job"
                });
            }
            return true;
        }
        if id == "confirm.cancelJob" {
            let Some(job) = self.cancel_job.take() else {
                return true;
            };
            let focused = self.overlay.visible()
                && self.list.package.is_none()
                && job["id"]
                    .as_str()
                    .is_some_and(|key| Some(key) == self.detail_id());
            self.overlay.close();
            if self.online
                && focused
                && self.supports("stopUnfinished")
                && self.jobs.iter().any(|j| {
                    j["canCancel"] == true
                        && j["torrent"].is_object() == job["torrent"].is_object()
                        && ["id", "fileName", "finalFilePath", "createdAt"]
                            .iter()
                            .all(|&k| job[k] == j[k])
                })
            {
                self.send(
                    "job.cancel",
                    json!({"jobId":job["id"],"deleteFile":true,"onlyIfUnfinished":true}),
                    false,
                );
            } else {
                self.notice = "The download changed. Review it before cancelling.".into();
            }
            return true;
        }
        if id == "inspector.cancelPackage" && self.online {
            if let Some(package) = self
                .list
                .package
                .as_ref()
                .and_then(|key| self.list.groups.iter().find(|g| g["id"] == *key))
            {
                self.cancel_package = Some(package.clone());
                self.overlay.open("cancel-package");
            }
            return true;
        }
        if id == "confirm.cancelPackage" {
            let Some(package) = self.cancel_package.take() else {
                return true;
            };
            self.overlay.close();
            if !self.online || !self.list.groups.contains(&package) || !self.bulk_pending.is_empty()
            {
                self.notice = "Package changed or busy. Review its files before cancelling.".into();
                return true;
            }
            if let Some(ids) = package["jobIds"].as_array() {
                if self.supports("groupMembershipGuard") {
                    self.send(
                        "group.action",
                        json!({"action":"cancel","groupId":package["id"],"expectedJobIds":ids}),
                        false,
                    );
                    return true;
                }
                self.notice =
                    "Update the Host to cancel exactly the reviewed package and preserve Resume."
                        .into();
            }
            return true;
        }
        let command = match id {
            "browser.dismiss" => {
                self.browser.dismiss();
                self.save_view();
                None
            }
            "browser.repair" => {
                if let Err(e) = self.browser.ask() {
                    self.notice = e.into();
                }
                None
            }
            "browser.cancel" => {
                self.browser.cancel();
                None
            }
            "browser.confirm" => {
                self.notice = self
                    .browser
                    .confirm()
                    .map(|()| "Repairing browser integration…".to_owned())
                    .unwrap_or_else(|e| e);
                None
            }
            "browser.diagnostics" if !self.managed.remote() => {
                if let Err(e) = self.browser.diagnostics() {
                    self.notice = e.into();
                }
                None
            }
            "info.notices" if crate::info::browser::open_notices() => None,
            _ if id.starts_with("docker.") => self.server_notice.action(id),
            "about" | "browser-ext" | "whats-new" | "statistics" => {
                self.statistics = id == "statistics";
                let request = self.info.open(id, &self.hello, &self.jobs);
                self.info.reply("settings.changed", &self.settings);
                request
            }
            "update" if self.online => self.updates.open(&self.hello),
            _ if id.starts_with("update.") => self.updates.action(id),
            _ if id.starts_with("info.") => self.info.action(id),
            "archive.selected" if self.online && self.supports("archives") => self
                .archive
                .extract_selected(&self.jobs, &self.list.selected),
            _ if id.starts_with("archive.") => self.archive.action(id),
            _ if id.starts_with("password:") => {
                if let Some(set) = self
                    .jobs
                    .iter()
                    .find(|j| j["id"] == &id[9..])
                    .and_then(|j| j["archive"]["id"].as_str())
                {
                    self.archive.action(&format!("archive.inline:{set}"))
                } else {
                    self.notice = "Refresh the archive list before entering a password.".into();
                    None
                }
            }
            _ if id.starts_with("extract:") => self
                .archive
                .action(&format!("archive.extract:{}", &id[8..])),
            _ => return false,
        };
        self.overlay.close();
        if let Some(folder) = self.archive.take_folder()
            && !self.managed.remote()
        {
            let path = std::path::Path::new(&folder);
            if !path.is_absolute()
                || folder.starts_with(['\\', '/'])
                || !path.is_dir()
                || std::process::Command::new("explorer.exe")
                    .arg(path)
                    .spawn()
                    .is_err()
            {
                self.notice = "Could not open the extraction folder.".into();
            }
        }
        self.request_panel(command);
        true
    }
    pub(super) fn panel_event(&mut self, cx: &mut Cx<'_, Update>, event: &Event) -> bool {
        if self.notice_modal() {
            match event {
                Event::Key(k) if matches!(k.name, Some(KeyName::Enter | KeyName::Escape)) => self
                    .command(if self.browser.confirming() {
                        "browser.cancel"
                    } else {
                        "docker.close"
                    }),
                Event::Wheel { dy, .. } if self.server_notice.visible() => {
                    self.command(if *dy > 0. { "docker.up" } else { "docker.down" })
                }
                Event::Key(_)
                | Event::Wheel { .. }
                | Event::Text(_)
                | Event::FilesDropped(_)
                | Event::FileDropped(_) => {}
                _ => return false,
            }
            cx.request_redraw_all();
            return true;
        }
        if self.add.is_some() || self.overlay.visible() {
            return false;
        }
        if !self.info.visible() && !self.updates.visible() && self.archive.event(cx, event) {
            if let Some(action) = self.archive.take_action() {
                self.command(action);
            }
            cx.request_redraw_all();
            return true;
        }
        if !self.info.visible() && !self.updates.visible() && !self.archive.visible() {
            return false;
        }
        match event {
            Event::Key(k) if k.name == Some(KeyName::Escape) => {
                self.command(if self.info.visible() {
                    "info.close"
                } else if self.updates.visible() {
                    "update.close"
                } else {
                    "archive.close"
                });
            }
            Event::Wheel { dy, .. } if self.info.visible() => self.info.scroll(*dy),
            Event::Wheel { dy, .. } if self.updates.visible() => {
                self.command(if *dy > 0. { "update.up" } else { "update.down" })
            }
            Event::Key(_)
            | Event::Text(_)
            | Event::Wheel { .. }
            | Event::FileDropped(_)
            | Event::FilesDropped(_) => {}
            _ => return false,
        }
        cx.request_redraw_all();
        true
    }
}

#[test]
fn foreground_notice_can_close_without_dismissing_an_underlying_modal() {
    let mut ui = Desktop::default();
    ui.apply(Update::Ready {
        hello: json!({"hostKind":"windows"}),
        snapshot: json!({"jobs":[],"settings":{}}),
    });
    ui.command("options");
    assert!(ui.screens.covers_inspector());
    ui.server_notice.ready(
        Some("fixture"),
        &json!({"hostKind":"server"}),
        &json!({"status":{"hostVersion":"0.9.3","latestVersion":"0.10.0"}}),
    );
    ui.server_notice.action("docker.how");
    assert!(ui.notice_modal());
    ui.command("options.cancel");
    assert!(ui.screens.covers_inspector());
    ui.command("docker.close");
    assert!(!ui.notice_modal());
    assert!(ui.screens.covers_inspector());
    ui.command("options.cancel");
    assert!(!ui.screens.covers_inspector());
}

#[test]
fn cancellation_of_a_finished_job_is_refused_after_confirmation() {
    let mut ui = Desktop::default();
    ui.apply(Update::Ready {
        hello: json!({"capabilities":["stopUnfinished"]}),
        snapshot: json!({"jobs":[{"id":"job","fileName":"a","canCancel":true}]}),
    });
    ui.select("job");
    ui.command("inspector.cancel");
    assert_eq!(ui.overlay.focused(), "cancel");
    ui.jobs[0]["canCancel"] = json!(false);
    ui.command("confirm.cancelJob");
    assert!(ui.cancel_job.is_none());
    assert!(ui.notice.contains("changed"));
}

#[test]
fn membership_events_win_over_late_action_replies_and_old_hosts_do_not_cancel() {
    let mut ui = Desktop::default();
    let group = json!({"id":"p","jobIds":["a","b"]});
    ui.apply(Update::Ready{hello:json!({"capabilities":["stopUnfinished"]}),snapshot:json!({"jobs":[{"id":"a"},{"id":"b"},{"id":"c"}],"settings":{"downloadGroups":[group]}})});
    ui.command("package:p");
    ui.command("inspector.cancelPackage");
    ui.command("confirm.cancelPackage");
    assert!(ui.notice.contains("Update the Host"));
    let changed = json!({"id":"p","jobIds":["a","b","c"]});
    ui.broadcast("groups.changed", json!([changed]));
    ui.broadcast("group.actionResult", json!({"groups":[group],"ok":true}));
    assert_eq!(ui.list.groups, [changed]);
}

#[test]
fn package_details_returns_to_the_reviewed_child() {
    let mut ui = Desktop::default();
    ui.apply(Update::Ready{hello:json!({}),snapshot:json!({"jobs":[{"id":"a"},{"id":"b"}],"settings":{"downloadGroups":[{"id":"p","jobIds":["a","b"]}]}})});
    ui.command("package:p");
    ui.command("inspector.child:b");
    assert_eq!(ui.list.focus.as_deref(), Some("b"));
    assert!(ui.list.package.is_none());
    ui.command("inspector.back");
    assert_eq!(ui.list.package.as_deref(), Some("p"));
    assert_eq!(ui.inspector.selected_file, "b");
}

#[test]
fn cancellation_does_not_expand_when_a_new_member_arrives() {
    let mut ui = Desktop::default();
    let group = json!({"id":"package","jobIds":["a","b"]});
    ui.apply(Update::Ready{hello:json!({}),snapshot:json!({"jobs":[{"id":"a"},{"id":"b"},{"id":"c"}],"settings":{"downloadGroups":[group]}})});
    ui.command("package:package");
    ui.command("inspector.cancelPackage");
    assert!(ui.cancel_package.is_some());
    ui.broadcast(
        "groups.changed",
        json!([{"id":"package","jobIds":["a","b","c"]}]),
    );
    ui.command("confirm.cancelPackage");
    assert!(ui.notice.contains("Package changed"));
    assert!(ui.bulk_pending.is_empty() && ui.bulk.is_empty());
}
