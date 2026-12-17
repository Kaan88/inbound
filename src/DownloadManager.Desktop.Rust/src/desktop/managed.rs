use super::*;
use std::sync::Arc;

#[derive(Default)]
pub(super) struct Managed {
    pub(super) epoch: u64,
    pub(super) local_exit: Option<tokio::sync::oneshot::Sender<()>>,
    pub(super) notify: Option<Arc<dyn Fn(Update) + Send + Sync>>,
    pub(super) ui: crate::servers::Servers,
    pub(super) entries: Vec<Value>,
    list_checked: bool,
    selected: Option<Value>,
    pending: Option<String>,
    repair: Option<Repair>,
    picker: Option<String>,
    browsing: Option<String>,
}

struct Repair {
    id: String,
    require_password: bool,
}

fn stamp(body: &mut Value, row: &Value) {
    body["expectedAddress"] = row["address"].clone();
    body["expectedPairing"] = row["pairing"].clone();
}

impl Managed {
    pub(super) fn current_id(&self) -> Option<&str> {
        self.selected.as_ref()?.get("id")?.as_str()
    }
    pub(super) fn remote(&self) -> bool {
        self.selected.is_some()
    }
    pub(super) fn name(&self) -> &str {
        self.selected
            .as_ref()
            .and_then(|s| s["name"].as_str())
            .unwrap_or("This PC")
    }
    pub(super) fn bind(&self, hello: &mut Value) {
        let Some(row) = &self.selected else { return };
        hello["serverName"] = row["name"].clone();
        hello["serverUrl"] = row["address"].clone();
        hello["managed"] = json!(true);
        // Never let another machine advertise local OS permissions.
        if let Some(caps) = hello["capabilities"].as_array_mut() {
            caps.retain(|v| !matches!(v.as_str(), Some("fileDrag" | "folderPicker" | "updater")));
        }
    }
}

impl Desktop {
    #[cfg(test)]
    pub(super) fn managed_seed_for_test(&mut self) {
        self.managed.entries = vec![json!({"id":"unavailable","name":"Offline fixture"})];
    }
    pub(super) fn activate_host(&mut self, id: Option<&str>) -> bool {
        if self.managed.pending.is_some() {
            return true;
        }
        if let Some(id) = id {
            if let Some(row) = self.managed.entries.iter().find(|r| r["id"] == id) {
                self.switch(Some(row.clone()));
            } else if !self.managed.list_checked {
                self.manage("server.list".into(), json!({}));
            } else {
                return false;
            }
        } else {
            self.switch(None);
        }
        true
    }
    pub(super) fn pick_managed(&mut self) -> Option<String> {
        if !self.supports("folders") || self.managed.ui.visible() || !self.online {
            self.notice = "Enter a folder on the selected server.".into();
            if let Some(add) = &mut self.add {
                add.failed("host.pickFolder", "", false);
            }
            return None;
        }
        let id = uuid::Uuid::new_v4().simple().to_string();
        self.managed.ui.open("server-folder");
        self.managed.picker = Some(id.clone());
        self.pending
            .insert(id.clone(), ("host.pickFolder".into(), None));
        if let Some(action) = self.managed.ui.take_action() {
            self.server_action(&action);
        }
        Some(id)
    }
    pub(super) fn folder_reply(&mut self, msg: &Value) -> bool {
        if self.managed.browsing.is_none()
            || self.managed.browsing.as_deref() != msg["replyTo"].as_str()
        {
            return false;
        }
        self.managed.browsing = None;
        self.managed.ui.reply(
            if msg["type"] == "folders.browseResult" {
                "folders.browseResult"
            } else {
                "error"
            },
            &msg["payload"],
        );
        self.finish_folder();
        true
    }
    fn finish_folder(&mut self) {
        if !self.managed.ui.visible()
            && let Some(id) = self.managed.picker.take()
        {
            if let Some(read) = self.managed.browsing.take() {
                self.pending.remove(&read);
            }
            let path = self.managed.ui.take_folder();
            self.apply(Update::Reply(json!({"type":"host.folderPicked","replyTo":id,"payload":{"ok":path.is_some(),"cancelled":path.is_none(),"path":path}})));
        }
    }
    pub(super) fn disconnect_folder(&mut self) {
        if self.managed.picker.take().is_some() {
            self.managed.browsing = None;
            self.managed.ui = Default::default();
            self.managed.ui.load(
                &self.managed.entries,
                self.managed
                    .selected
                    .as_ref()
                    .and_then(|s| s["id"].as_str()),
            );
        }
    }
    pub(super) fn connect_selected(&mut self) {
        if let Some(notify) = self.managed.notify.clone() {
            let epoch = self.managed.epoch;
            let mut target = Value::Null;
            let path = if let Some(row) = &self.managed.selected {
                if self.managed.local_exit.is_none()
                    && let Ok(local) = crate::ipc::local_pipe()
                {
                    self.managed.local_exit =
                        Some(crate::ipc::watch_local_exit(local, notify.clone()));
                }
                target = json!({"id":row["id"]});
                stamp(&mut target, row);
                None
            } else if let Ok(path) = crate::ipc::local_pipe() {
                Some(path)
            } else {
                self.notice = "Could not determine the local Host identity.".into();
                return;
            };
            self.client = Some(Client::connect_target(path, target, move |u| {
                notify(Update::Scoped(epoch, Box::new(u)))
            }));
        }
    }
    fn switch(&mut self, row: Option<Value>) {
        self.hide_telemetry();
        self.save_view();
        self.lifecycle.header.clear();
        let mut managed = std::mem::take(&mut self.managed);
        managed.epoch += 1;
        managed.repair = None;
        managed.selected = row;
        managed.ui = Default::default();
        managed.ui.load(
            &managed.entries,
            managed.selected.as_ref().and_then(|s| s["id"].as_str()),
        );
        // Dispose the previous queues and every host-specific draft, selection,
        // confirmation and pending response together, before starting the new reader.
        self.browser.update(false, &Value::Null, &[]);
        self.server_notice.disconnect();
        self.screens.sites.leave_host();
        let sites = std::mem::take(&mut self.screens.sites);
        *self = Self {
            browser: std::mem::take(&mut self.browser),
            server_notice: std::mem::take(&mut self.server_notice),
            lifecycle: std::mem::take(&mut self.lifecycle),
            dark: self.dark,
            contrast: self.contrast,
            compact: self.compact,
            managed,
            ..Self::default()
        };
        self.screens.sites = sites;
        self.info.set_managed(self.managed.remote());
        self.restore_view();
        self.connect_selected();
    }
    fn server_switch_blocked(&self) -> bool {
        self.screens.covers_inspector() || self.server_switch_blocked_except_options()
    }
    pub(super) fn server_switch_blocked_except_options(&self) -> bool {
        self.managed.pending.is_some()
            || self.managed.ui.dirty()
            || self.add.is_some()
            || self.screens.intake.visible()
            || self.archive.visible()
            || self.archive.inline()
            || self.info.visible()
            || self.notice_modal()
            || self.updates.visible()
            || self.limit.is_some()
            || self.inspector_write.is_some()
            || self.inspector.edit_caret().is_some()
            || !self.bulk_pending.is_empty()
            || self.pending_write()
            || !self.removal.is_empty()
            || self.cancel_package.is_some()
            || self.cancel_job.is_some()
    }
    pub(super) fn server_action(&mut self, id: &str) -> bool {
        if !self.managed.ui.visible() {
            let number = id
                .strip_prefix("server.number:")
                .and_then(|n| n.parse::<usize>().ok())
                .filter(|n| (1..=9).contains(n));
            if number.is_none()
                && !matches!(
                    id,
                    "server" | "servers-list" | "edit-server" | "pair-again" | "local"
                )
            {
                return false;
            }
            if self.defer_options_switch(id) {
                return true;
            }
            if self.server_switch_blocked() {
                self.notice = "Finish the current action before switching servers.".into();
                return true;
            }
            self.overlay.close();
            if let Some(n) = number {
                if let Some(entry) = self.managed.entries.get(n - 1).cloned() {
                    self.switch(Some(entry));
                } else {
                    self.notice = "No saved server at that number.".into();
                }
                return true;
            }
            if id == "local" {
                self.switch(None);
                return true;
            }
            if matches!(id, "edit-server" | "pair-again") {
                let Some(target) = self
                    .managed
                    .current_id()
                    .filter(|_| !self.online && self.disconnected)
                else {
                    return true;
                };
                let repair = Repair {
                    id: target.to_owned(),
                    require_password: id == "pair-again" || self.pairing_ended,
                };
                // Retire the remote reader before requesting a fresh pairing stamp.
                self.switch(None);
                self.managed.repair = Some(repair);
                self.managed.ui.loading_repair();
            } else {
                self.managed.ui.open(if id == "server" {
                    "servers-switch"
                } else {
                    "servers-list"
                });
            }
            self.manage("server.list".into(), json!({}));
            return true;
        }
        if self.managed.pending.is_some() {
            return true;
        }
        let Some((kind, mut body)) = self.managed.ui.action(id) else {
            if !self.managed.ui.visible() {
                self.managed.repair = None;
            }
            self.finish_folder();
            return true;
        };
        if matches!(kind.as_str(), "folders.browse" | "folders.create")
            && self.managed.picker.is_some()
        {
            self.managed.browsing = self.send(&kind, body, true);
            if self.managed.browsing.is_none() {
                self.managed.ui.reply("error", &Value::Null);
            }
            return true;
        }
        let row = self
            .managed
            .entries
            .iter()
            .find(|s| s["id"] == body["id"])
            .cloned();
        if (!body["id"].is_null() && row.is_none())
            || (kind == "server.switch" && self.server_switch_blocked())
        {
            self.managed.ui.reply("error", &Value::Null);
        } else if kind == "server.switch" {
            self.switch(row);
        } else if matches!(
            kind.as_str(),
            "server.test" | "server.save" | "server.remove"
        ) {
            if let Some(entry) = row {
                if self
                    .managed
                    .selected
                    .as_ref()
                    .is_some_and(|s| s["id"] == entry["id"])
                {
                    self.managed.ui.reply("error", &Value::Null);
                    self.notice =
                        "Switch to This PC before editing or removing the active server.".into();
                    return true;
                }
                stamp(&mut body, &entry);
            }
            self.manage(kind, body);
        }
        true
    }
    fn manage(&mut self, kind: String, body: Value) {
        if let Some(notify) = self.managed.notify.clone() {
            self.managed.pending = Some(kind.clone());
            let epoch = self.managed.epoch;
            crate::ipc::bridge::manage(kind, body, move |k, b| {
                notify(Update::Management(epoch, k, b))
            });
        }
    }
    pub(super) fn management_reply(&mut self, kind: &str, body: &Value) {
        if self.managed.pending.as_deref() != Some(kind) {
            return;
        }
        self.managed.pending = None;
        self.managed.list_checked = true;
        if body["ok"] == true
            && let Some(entries) = body["servers"].as_array()
        {
            self.managed.entries = entries.clone();
            self.managed.ui.load(
                entries,
                self.managed
                    .selected
                    .as_ref()
                    .and_then(|s| s["id"].as_str()),
            );
        }
        if kind == "server.list" && body["ok"] != true {
            self.notice = "Could not load saved servers. Check the installed Host version.".into();
        }
        self.managed.ui.reply(kind, body);
        let Some(repair) = &self.managed.repair else {
            return;
        };
        if kind == "server.list" {
            if body["ok"] != true
                || !body["servers"].is_array()
                || !self
                    .managed
                    .ui
                    .open_repair(&repair.id, repair.require_password)
            {
                self.managed.repair = None;
                self.managed.ui.action("server.cancel");
                self.notice = "Could not reload that server. Check Servers on This PC.".into();
            }
        } else if kind == "server.save" && body["ok"] == true {
            // Only a matching successful save may switch, using its new address and stamp.
            let row = body["servers"].as_array().and_then(|rows| {
                rows.iter().find(|r| {
                    r["id"] == repair.id
                        && body["id"] == repair.id
                        && r["address"].is_string()
                        && r["pairing"].is_string()
                })
            });
            self.managed.repair = None;
            if let Some(row) = row
                && !self.server_switch_blocked()
            {
                self.switch(Some(row.clone()));
                if body["unpaired"] == false {
                    self.notice =
                        "Revoke the previous pairing under Sign-in and browsers on the old server."
                            .into();
                }
            } else {
                self.notice = "Saved. Select the server in Servers to reconnect.".into();
            }
        }
    }
}

#[test]
fn offline_repair_tracks_identity_across_refresh_and_reconnects_only_after_save() {
    let mut d = Desktop::default();
    let id = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let target = json!({"id":id,"name":"Home","address":"https://old.invalid/","pairing":"old"});
    let other = json!({"id":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","name":"Home","address":"https://other.invalid/","pairing":"other"});
    d.switch(Some(target.clone()));
    d.apply(Update::Offline);
    d.pending
        .insert("write".into(), ("settings.update".into(), None));
    assert!(d.server_action("edit-server"));
    assert_eq!(d.managed.current_id(), Some(id));
    d.pending.clear();
    assert!(d.server_action("edit-server"));
    assert!(!d.managed.remote());
    d.managed.pending = Some("server.list".into());
    d.management_reply("server.list", &json!({"ok":true,"servers":[other,target]}));
    let (_, request) = d.managed.ui.action("server.save").unwrap();
    assert_eq!(request["id"], id);
    assert_eq!(request["address"], target["address"]);
    d.managed.pending = Some("server.save".into());
    d.management_reply("server.save", &json!({"ok":false}));
    assert!(!d.managed.remote() && d.managed.ui.visible());
    assert!(d.managed.ui.action("server.save").is_some());
    d.managed.pending = Some("server.save".into());
    let saved = json!({"id":id,"name":"Home","address":"https://fixed.invalid/","pairing":"new"});
    d.management_reply(
        "server.save",
        &json!({"ok":true,"id":id,"servers":[other,saved]}),
    );
    assert_eq!(d.managed.selected, Some(saved));
    assert!(!d.managed.ui.visible());
}

#[test]
fn expired_pairing_cannot_silently_keep_credentials_or_retarget_a_missing_server() {
    let id = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let row = json!({"id":id,"name":"Home","address":"https://old.invalid/","pairing":"old"});
    for present in [true, false] {
        let mut d = Desktop::default();
        d.switch(Some(row.clone()));
        d.apply(Update::PairingEnded);
        d.server_action("pair-again");
        d.managed.pending = Some("server.list".into());
        let entries = if present { vec![row.clone()] } else { vec![] };
        d.management_reply("server.list", &json!({"ok":true,"servers":entries}));
        assert_eq!(d.managed.ui.visible(), present);
        assert!(d.managed.ui.action("server.save").is_none());
        if present {
            d.server_action("server.cancel");
        }
        assert!(d.managed.repair.is_none() && !d.managed.remote());
    }
}

#[test]
fn cancel_folder_browse_retires_both_requests_and_ignores_late_results() {
    let mut d = Desktop::default();
    let row = json!({"id":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","address":"https://home.invalid/","capabilities":["folders"]});
    d.managed.entries.push(row.clone());
    d.switch(Some(row));
    d.managed.ui.open("server-folder");
    assert!(d.managed.ui.action("server.roots").is_some());
    d.managed.picker = Some("picker".into());
    d.managed.browsing = Some("read".into());
    d.pending
        .insert("picker".into(), ("host.pickFolder".into(), None));
    d.pending
        .insert("read".into(), ("folders.browse".into(), None));
    d.server_action("server.cancel");
    assert!(d.pending.is_empty());
    assert!(d.managed.picker.is_none() && d.managed.browsing.is_none());
    assert!(!d.managed.ui.visible());
    d.managed.browsing = Some("next".into());
    assert!(!d.folder_reply(&json!({"replyTo":"read","type":"folders.browseResult","payload":{"ok":true,"path":"/stale"}})));
    assert_eq!(d.managed.browsing.as_deref(), Some("next"));
}

#[test]
fn shell_file_actions_require_a_local_host_and_a_retained_file() {
    let mut ui = Desktop {
        online: true,
        hello: json!({"hostKind":"windows"}),
        ..Default::default()
    };
    let mut job = json!({"state":"downloading"});
    assert!(ui.shell_file_allowed(&job, false));
    assert!(!ui.shell_file_allowed(&job, true));
    job["state"] = json!("completed");
    assert!(ui.shell_file_allowed(&job, true));
    job["fileRemovedAfterExtraction"] = json!(true);
    assert!(!ui.shell_file_allowed(&job, false));
    job["fileRemovedAfterExtraction"] = json!(false);
    ui.managed.selected = Some(json!({"id":"remote"}));
    assert!(!ui.shell_file_allowed(&job, true));
    assert!(!ui.shell_file_allowed(&job, false));
}

#[test]
fn old_connection_cannot_replace_jobs_or_reenable_local_permissions() {
    let mut d = Desktop::default();
    let first = d.managed.epoch;
    d.switch(Some(
        json!({"id":"b","name":"B","address":"https://b.invalid/"}),
    ));
    let ready = |id: &str| Update::Ready {
        hello: json!({"hostKind":"windows","capabilities":["fileDrag","updater","folderPicker","jobs"],"serverName":"fake"}),
        snapshot: json!({"jobs":[{"id":id}]}),
    };
    d.apply(Update::Scoped(first + 1, Box::new(ready("new"))));
    d.apply(Update::Scoped(first, Box::new(ready("stale"))));
    d.apply(Update::Scoped(first, Box::new(Update::Offline)));
    assert!(d.online);
    assert_eq!(d.jobs[0]["id"], "new");
    assert_eq!(d.hello["serverName"], "B");
    assert_eq!(d.hello["capabilities"], json!(["jobs"]));
    d.apply(Update::Events(vec![json!({"type":"host.exiting"})]));
    assert!(!d.lifecycle.exiting);
    d.apply(Update::LocalHostExiting);
    assert!(d.lifecycle.exiting);
}
