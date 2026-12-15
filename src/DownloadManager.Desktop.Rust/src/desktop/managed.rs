use super::*;
use std::sync::Arc;

#[derive(Default)]
pub(super) struct Managed {
    pub(super) epoch: u64,
    pub(super) notify: Option<Arc<dyn Fn(Update) + Send + Sync>>,
    pub(super) ui: crate::servers::Servers,
    entries: Vec<Value>,
    list_checked: bool,
    selected: Option<Value>,
    pending: Option<String>,
    picker: Option<String>,
    browsing: Option<String>,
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
        if self.managed.browsing.as_deref() != msg["replyTo"].as_str() {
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
        #[cfg(windows)]
        if let Some(notify) = self.managed.notify.clone() {
            let epoch = self.managed.epoch;
            let mut target = Value::Null;
            let path = if let Some(row) = &self.managed.selected {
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
        self.save_view();
        self.lifecycle.header.clear();
        let mut managed = std::mem::take(&mut self.managed);
        managed.epoch += 1;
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
        self.restore_view();
        self.connect_selected();
    }
    pub(super) fn server_action(&mut self, id: &str) -> bool {
        if !self.managed.ui.visible() {
            let number = id
                .strip_prefix("server.number:")
                .and_then(|n| n.parse::<usize>().ok())
                .filter(|n| (1..=9).contains(n));
            if number.is_none()
                && !matches!(id, "server" | "servers-list" | "edit-server" | "local")
            {
                return false;
            }
            if self.add.is_some()
                || self.screens.covers_inspector()
                || self.archive.visible()
                || self.archive.inline()
                || self.info.visible()
                || self.notice_modal()
                || self.updates.visible()
                || self.limit.is_some()
                || self.inspector_write.is_some()
                || !self.bulk_pending.is_empty()
                || self.pending_write()
                || !self.removal.is_empty()
                || self.cancel_package.is_some()
            {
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
            self.managed.ui.open(if id == "server" {
                "servers-switch"
            } else {
                "servers-list"
            });
            self.manage("server.list".into(), json!({}));
            return true;
        }
        if self.managed.pending.is_some() {
            return true;
        }
        let Some((kind, mut body)) = self.managed.ui.action(id) else {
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
        if !body["id"].is_null() && row.is_none() {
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
        #[cfg(windows)]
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
        if let Some(entries) = body["servers"].as_array() {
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
    }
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
}
