use super::*;

// Only buttons drawn by the foreground panel may receive keyboard focus.
// In particular, a banner underneath a dialog is not part of its tab order.
fn panel_buttons<'a>(close: &str, hits: &'a [(Rect, String)]) -> Vec<&'a str> {
    let mut buttons = Vec::new();
    for (r, id) in hits {
        let id = id.as_str();
        let button = match close {
            "browser.cancel" => matches!(id, "browser.cancel" | "browser.confirm"),
            "docker.close" => matches!(
                id,
                "docker.close" | "docker.compose" | "docker.run" | "docker.notes" | "docker.skip"
            ),
            "info.close" => matches!(
                id,
                "info.close"
                    | "info.back"
                    | "info.notices"
                    | "info.chrome"
                    | "info.edge"
                    | "info.firefox"
                    | "info.elsewhere"
                    | "info.releases"
            ),
            "update.close" => matches!(
                id,
                "update.close"
                    | "update.cancel"
                    | "update.later"
                    | "update.notes"
                    | "update.check"
                    | "update.download"
                    | "update.install"
                    | "update.installAnyway"
            ),
            _ => false,
        };
        if button && r.w > 0. && r.h > 0. && !buttons.contains(&id) {
            buttons.push(id);
        }
    }
    // Installing has no close button, even if a notes link is still drawn.
    let Some(cancel) = buttons.iter().position(|id| *id == close) else {
        return Vec::new();
    };
    let safe = buttons
        .iter()
        .position(|id| matches!(*id, "info.back" | "update.cancel" | "update.later"))
        .unwrap_or(cancel);
    buttons[..=safe].rotate_right(1);
    buttons
}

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
        if self.info.visible() || kind == "settings.changed" {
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
        if self.archive.refreshing_retries() {
            let body = &msg["payload"];
            let kind = msg["type"].as_str().unwrap_or("error");
            self.archive.reply(kind, body);
            if kind == "archive.listResult" && body["sets"].is_array() && body["ok"] != false {
                self.broadcast(kind, body.clone());
                let req = self.archive.next_request();
                self.request_panel(req);
            }
            return true;
        }
        let kind = msg["type"]
            .as_str()
            .filter(|k| {
                matches!(
                    *k,
                    "archive.extractResult" | "archive.actionResult" | "folders.browseResult"
                )
            })
            .unwrap_or("error");
        self.archive.reply(kind, &msg["payload"]);
        if kind == "archive.extractResult"
            && msg["payload"]["ok"] == true
            && msg["payload"]["sets"].as_array().is_some_and(|sets| {
                sets.iter().any(|s| {
                    s["jobIds"]
                        .as_array()
                        .is_some_and(|ids| !self.jobs.iter().any(|j| ids.contains(&j["id"])))
                })
            })
        {
            self.active = "extractions".into();
            self.list.clear();
            self.list.scroll_y = 0.;
            self.refresh();
        }
        if let Some(req) = self.archive.refresh_before_retry() {
            self.request_panel(Some(req));
        } else if kind.starts_with("archive.") {
            self.send("archive.list", json!({}), false);
        }
        true
    }
    pub(super) fn request_panel(&mut self, request: Option<(String, Value)>) {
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
        let update_was_visible = self.updates.visible();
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
            "update-progress" if self.online && !self.managed.remote() => {
                self.updates.open_progress(&self.hello);
                None
            }
            _ if id.starts_with("update.") => self.updates.action(id),
            _ if id.starts_with("info.") => self.info.action(id),
            "archive.passwordSelected"
                if self.online && self.supports("archives") && !self.pending_write() =>
            {
                self.archive.password_selected(
                    &self.jobs,
                    &self.list.groups,
                    self.list.package.as_deref(),
                    &self.list.selected,
                );
                None
            }
            "archive.selected" if self.online && self.supports("archives") => self
                .archive
                .extract_selected(&self.jobs, &self.list.selected),
            "archive.confirmSelection" if self.online && self.supports("archives") => self
                .archive
                .confirm_selection(&self.jobs, &self.list.selected),
            _ if id.starts_with("archive.") => {
                self.archive.action_with_groups(id, &self.list.groups)
            }
            _ if (id.starts_with("password:") || id.starts_with("extract:"))
                && (!self.online || !self.supports("archives")) =>
            {
                return true;
            }
            _ if id.starts_with("password:") => {
                if let Some(set) = self
                    .jobs
                    .iter()
                    .find(|j| j["id"] == id[9..])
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
        if !update_was_visible && self.updates.visible() {
            self.update_opener = Some(std::mem::take(&mut self.key_focus));
        } else {
            self.key_focus.clear();
        }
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
    fn panel_scroll(&mut self, close: &str, dy: f32, steps: usize) {
        self.key_focus.clear();
        let action = match close {
            "info.close" => return self.info.scroll(dy * steps as f32),
            "docker.close" if dy > 0. => "docker.up",
            "docker.close" => "docker.down",
            "update.close" if dy > 0. => "update.up",
            "update.close" => "update.down",
            _ => return,
        };
        for _ in 0..steps {
            self.command(action);
        }
    }

    fn panel_key(&mut self, close: &str, key: &KeyName, shift: bool, repeat: bool) {
        match key {
            KeyName::Up | KeyName::PageUp => {
                self.panel_scroll(close, 64., if *key == KeyName::Up { 1 } else { 5 });
            }
            KeyName::Down | KeyName::PageDown => {
                self.panel_scroll(close, -64., if *key == KeyName::Down { 1 } else { 5 });
            }
            KeyName::Escape if !repeat => self.command(close),
            KeyName::Tab => {
                let buttons = panel_buttons(close, &self.hits);
                if buttons.is_empty() {
                    self.key_focus.clear();
                    return;
                }
                let n = buttons.len();
                let next = match buttons.iter().position(|id| *id == self.key_focus) {
                    Some(i) if shift => (i + n - 1) % n,
                    Some(i) => (i + 1) % n,
                    None => 0,
                };
                self.key_focus = buttons[next].into();
            }
            KeyName::Enter | KeyName::Space if !repeat && !shift => {
                let buttons = panel_buttons(close, &self.hits);
                let focus = std::mem::take(&mut self.key_focus);
                if buttons.contains(&focus.as_str()) {
                    self.command(&focus);
                } else if focus.is_empty()
                    && *key == KeyName::Enter
                    && let Some(default) = buttons.first().map(|id| id.to_string())
                {
                    self.command(&default);
                }
            }
            _ => {}
        }
    }

    pub(super) fn panel_event(&mut self, cx: &mut Cx<'_, Update>, event: &Event) -> bool {
        if !self.notice_modal() && (self.add.is_some() || self.overlay.visible()) {
            return false;
        }
        let close = if self.browser.confirming() {
            "browser.cancel"
        } else if self.server_notice.visible() {
            "docker.close"
        } else if self.info.visible() {
            if self.info.scrollbar_event(event) {
                self.pressed = None;
                cx.request_redraw_all();
                return true;
            }
            "info.close"
        } else if self.updates.visible() {
            "update.close"
        } else if self.archive.event(cx, event) {
            if let Some(action) = self.archive.take_action() {
                self.command(action);
            }
            cx.request_redraw_all();
            return true;
        } else if self.archive.visible() {
            "archive.close"
        } else {
            return false;
        };
        match event {
            Event::Key(k) if close == "archive.close" => {
                if k.name == Some(KeyName::Escape) {
                    self.command(close);
                }
            }
            Event::Key(k) if !k.mods.ctrl && !k.mods.alt => {
                if let Some(key) = &k.name {
                    self.panel_key(close, key, k.mods.shift, k.repeat);
                }
            }
            Event::Wheel { dy, .. } if close != "archive.close" => self.panel_scroll(close, *dy, 1),
            Event::Key(_)
            | Event::Wheel { .. }
            | Event::Text(_)
            | Event::FileDropped(_)
            | Event::FilesDropped(_) => {}
            _ => return false,
        }
        cx.request_redraw_all();
        true
    }
}

#[test]
fn repair_tab_defaults_to_cancel_and_skips_backdrop_and_hidden_panel() {
    let mut ui = Desktop {
        hits: [
            "browser.cancel",
            "browser.body",
            "browser.confirm",
            "browser.cancel",
            "docker.skip",
        ]
        .map(|id| (Rect::new(0., 0., 80., 28.), id.into()))
        .into(),
        ..Default::default()
    };
    for (reverse, expected) in [
        (false, "browser.cancel"),
        (true, "browser.confirm"),
        (false, "browser.cancel"),
    ] {
        ui.panel_key("browser.cancel", &KeyName::Tab, reverse, false);
        assert_eq!(ui.key_focus, expected);
    }
}

#[test]
fn info_keys_ignore_repeat_and_stale_links_then_scroll_and_close() {
    let mut ui = Desktop::default();
    ui.panel_action("about");
    ui.hits = ["info.close", "info.body", "info.notices", "info.close"]
        .map(|id| (Rect::new(0., 0., 80., 28.), id.into()))
        .into();
    ui.panel_key("info.close", &KeyName::Tab, false, false);
    ui.panel_key("info.close", &KeyName::Enter, false, true);
    assert!(ui.info.visible());
    ui.panel_key("info.close", &KeyName::Tab, false, false);
    assert_eq!(ui.key_focus, "info.notices");
    ui.hits.retain(|(_, id)| id != "info.notices");
    ui.panel_key("info.close", &KeyName::Enter, false, false);
    assert!(ui.info.visible() && ui.key_focus.is_empty());
    ui.panel_key("info.close", &KeyName::Tab, false, false);
    ui.panel_key("info.close", &KeyName::PageDown, false, false);
    assert!(ui.key_focus.is_empty());
    ui.panel_key("info.close", &KeyName::Enter, false, false);
    assert!(!ui.info.visible());
}

#[test]
fn update_badge_press_then_escape_does_not_restore_list_delete_focus() {
    let mut ui = Desktop {
        online: true,
        hello: json!({"hostKind":"windows","hostVersion":"0.9.3","capabilities":["updater"]}),
        ..Default::default()
    };
    ui.set_shell_focus("row:previous");
    let badge = Rect::new(810., 566., 80., 24.);
    let shell = vec![
        (badge, "update".to_string()),
        (Rect::new(200., 120., 400., 31.), "row:previous".to_string()),
    ];
    ui.hits = shell.clone();
    ui.key_focus.clear();
    let id = ui.target(badge.cx(), badge.cy());
    ui.focus_pointer(&id, badge.cx(), badge.cy());
    ui.command(&id);
    assert!(ui.updates.visible());
    ui.panel_key("update.close", &KeyName::Escape, false, false);
    ui.hits = shell;
    ui.restore_shell_focus();
    assert_eq!(ui.key_focus, "update");
    assert!(!ui.list_focus);
}

#[test]
fn update_escape_restores_only_the_opener_present_on_the_next_shell_frame() {
    for (opener, expected) in [("menu", "menu"), ("row:gone", ""), ("update.close", "")] {
        let mut ui = Desktop {
            online: true,
            hello: json!({"hostKind":"windows","hostVersion":"0.9.3","capabilities":["updater"]}),
            ..Default::default()
        };
        ui.set_shell_focus(opener);
        ui.command("update");
        assert!(ui.updates.visible());
        let rect = Rect::new(0., 0., 80., 28.);
        ui.hits = vec![(rect, "update.close".into())];
        ui.panel_key("update.close", &KeyName::Tab, false, false);
        assert_eq!(ui.key_focus, "update.close");
        ui.panel_key("update.close", &KeyName::Escape, false, false);
        assert!(!ui.updates.visible());
        assert!(ui.key_focus.is_empty());

        ui.hits = vec![(rect, "menu".into()), (rect, "row:other".into())];
        ui.list.focus = Some("other".into());
        ui.restore_shell_focus();
        assert_eq!(ui.key_focus, expected);
        assert!(ui.update_opener.is_none());
    }
}

#[test]
fn update_install_requires_explicit_focus_and_blocks_escape_while_installing() {
    let mut ui = Desktop::default();
    ui.updates
        .open(&json!({"hostKind":"windows","hostVersion":"0.9.3","capabilities":["updater"]}));
    ui.updates.reply("update.checkResult", &json!({"ok":true,"status":"updateAvailable",
        "installedVersion":"0.9.3.0","availableVersion":"v0.9.4","size":1048576,"sha256":"ab".repeat(32)}));
    assert!(ui.updates.action("update.download").is_some());
    ui.updates.reply(
        "update.downloadResult",
        &json!({"ok":true,"size":1048576,"sha256":"AB".repeat(32)}),
    );
    ui.hits = ["update.close", "update.later", "update.install"]
        .map(|id| (Rect::new(0., 0., 80., 28.), id.into()))
        .into();
    ui.panel_key("update.close", &KeyName::Tab, false, false);
    assert_eq!(ui.key_focus, "update.later");
    ui.panel_key("update.close", &KeyName::Tab, true, false);
    assert_eq!(ui.key_focus, "update.install");
    ui.panel_key("update.close", &KeyName::Enter, false, false);
    ui.hits.clear();
    ui.panel_key("update.close", &KeyName::Escape, false, false);
    assert!(ui.updates.visible() && ui.key_focus.is_empty());
    assert!(ui.updates.action("update.install").is_none());
    ui.updates
        .reply("update.installResult", &json!({"ok":true}));
    ui.apply(Update::Offline);
    assert!(ui.updates.visible());
    assert!(ui.updates.action("update.install").is_none());
    assert!(ui.updates.action("update.download").is_none());
    ui.apply(Update::Ready {
        hello: json!({}),
        snapshot: json!({"jobs":[]}),
    });
    assert!(!ui.updates.visible());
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
