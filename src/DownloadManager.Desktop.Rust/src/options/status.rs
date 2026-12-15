//! Web UI and Remote files have no revision token. Compare a fresh read with
//! the last Host response, never with the editable copy rendered by the form.
use super::{Command, Options, Value, json, text};

const WEB_FIELDS: [&str; 3] = ["enabled", "port", "alsoReachableAs"];
const MAX_WEB_NAMES: usize = 16;

// Uri.CheckHostName also treats abbreviated, octal and hex IPv4 forms as
// addresses. The final component fills the remaining bytes (e.g. 127.1).
fn ipv4_name(name: &str) -> bool {
    let mut parts = name.split('.').peekable();
    let mut bytes = 4;
    while let Some(part) = parts.next() {
        let (digits, radix) = if let Some(hex) = part.strip_prefix("0x") {
            (hex, 16)
        } else if part.starts_with('0') {
            (part, 8)
        } else {
            (part, 10)
        };
        let Ok(value) = u32::from_str_radix(digits, radix) else {
            return false;
        };
        if parts.peek().is_none() {
            return value.leading_zeros() >= (4 - bytes) * 8;
        }
        if bytes == 1 || value > 255 {
            return false;
        }
        bytes -= 1;
    }
    false
}

fn valid_web_name(name: &str) -> bool {
    name.encode_utf16().count() <= 253
        && !ipv4_name(name)
        && name.split(['.', '。', '．', '｡']).all(|label| {
            (1..=63).contains(&label.encode_utf16().count())
                && !label.starts_with(['-', '_'])
                && label
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_') || c >= '\u{a0}')
        })
}

impl Options {
    pub(super) fn select_web(&mut self) {
        let page = self
            .pages()
            .iter()
            .position(|name| name.starts_with("Web UI"))
            .unwrap();
        if self.page != page {
            self.select_page(page);
        }
    }

    pub(super) fn unsaved_password(&self) -> bool {
        !self.secret("$secret.password").is_empty() || !self.secret("$secret.again").is_empty()
    }

    pub(super) fn web_dirty(&self) -> bool {
        let saved = &self.extra["statusBaseline"]["web"];
        saved.is_object() && WEB_FIELDS.iter().any(|&k| saved[k] != self.extra["web"][k])
    }

    pub(super) fn web_problem(&self) -> Option<&'static str> {
        if self.unsaved_password() {
            return Some("Select Set password or empty both Web UI password boxes.");
        }
        if !self.web_dirty() {
            return None;
        }
        if self.local_offline
            || (self.managed && self.local.is_none())
            || (!self.managed && self.server_offline)
        {
            return Some("This PC is disconnected. Reconnect before saving.");
        }
        if self.checked("$web.enabled") && !self.checked("$web.hasPassword") {
            return Some("Set a password before enabling the Web UI.");
        }
        if let Some(names) = self.get("$web.alsoReachableAs").as_array() {
            if names.len() > MAX_WEB_NAMES {
                return Some("Use at most 16 Web UI names.");
            }
            for name in names {
                let s = name.as_str().unwrap_or_default();
                if !valid_web_name(s) {
                    return Some(
                        "Enter computer names such as nas.local, without an address, protocol or port.",
                    );
                }
            }
        }
        None
    }

    pub(super) fn start_web_save(&mut self) -> Option<Command> {
        self.select_web();
        if let Some(problem) = self.web_problem() {
            self.notice = problem.into();
            self.web_save_failed();
            return None;
        }
        self.notice.clear();
        let command = self.preflight_status("webSave");
        self.saving_web = command.is_some();
        if !self.saving_web {
            self.web_save_failed();
        }
        command
    }

    pub(super) fn web_save_failed(&mut self) {
        self.saving_web = false;
        if self.notice.is_empty() {
            self.notice = "Could not verify changes. Review and try again.".into();
        }
        self.notice = format!("Web UI: {}", self.notice);
        self.partial_notice();
    }

    pub(super) fn finish_web_save(&mut self, request: &str, body: &Value) {
        if request != "webui.set"
            || !self.firewall.web_verified
            || self.web_dirty()
            || body["state"] == "failed"
            || body["error"].as_str().is_some_and(|e| !e.is_empty())
        {
            if body["state"] == "failed" && self.notice.is_empty() {
                self.notice = "The listener failed to start. Check the port and try again.".into();
            }
            self.web_save_failed();
            return;
        }
        self.saving_web = false;
        if body["state"] == "starting" || self.extraction_failure.is_some() {
            self.saved_targets.push("Web UI".into());
            self.notice = if body["state"] == "starting" {
                "Still starting. Check again to verify the listener.".into()
            } else {
                String::new()
            };
            self.partial_notice();
        } else if self.dense_rows != self.saved_density {
            self.saved_leg("Web UI".into());
        } else if self.close_after_save {
            *self = Self::default();
        } else {
            self.saved_targets.clear();
            self.notice = "Settings saved.".into();
        }
    }

    pub(super) fn automatic_rclone(&self) -> bool {
        let sites = &self.extra["statusBaseline"]["sites"];
        self.status_page() == Some("sites.get")
            && sites["enabled"] == true
            && sites["rcloneInstalling"] != true
            && sites["rcloneSource"] != "own"
            && text(&sites["ownRclonePath"]).trim().is_empty()
            && self.display("$sites.ownRclonePath").trim().is_empty()
    }

    pub(super) fn can_download_rclone(&self) -> bool {
        let sites = &self.extra["statusBaseline"]["sites"];
        self.automatic_rclone()
            && (sites["rclone"] == "missing"
                || (sites["rcloneSource"].is_null()
                    && sites["rcloneVersion"].is_null()
                    && sites["rcloneInstalled"].is_null()))
    }

    pub(super) fn can_check_rclone(&self) -> bool {
        self.automatic_rclone() && !self.can_download_rclone()
    }

    pub(super) fn can_update_rclone(&self) -> bool {
        let update = &self.extra["statusBaseline"]["sites"]["rcloneUpdate"];
        self.can_check_rclone()
            && matches!(update["state"].as_str(), Some("ready" | "needsAsk"))
            && update["version"].as_str().is_some_and(|v| !v.is_empty())
    }

    fn status_page(&self) -> Option<&'static str> {
        if !self.visible
            || (self.managed && (!self.local_page() || self.local.is_none() || self.local_offline))
        {
            return None;
        }
        match self.pages()[self.page] {
            "Web UI" | "Web UI on this PC" => Some("webui.get"),
            "Remote files" if self.has("sites") => Some("sites.get"),
            "Remote files on this PC" => Some("sites.get"),
            _ => None,
        }
    }

    /// Call on a fresh local transport after retiring its old request IDs.
    /// In particular a successful GET on a lost connection is not permission
    /// to replay a write on the new one.
    pub fn status_reconnected(&mut self) {
        self.firewall.reset_consent();
        self.firewall.web_verified = false;
        if !self.visible {
            return;
        }
        if self.pending.starts_with("webui.") || self.pending.starts_with("sites.") {
            self.pending.clear();
            self.followup = None;
            if self.saving_web {
                self.notice = "Connection changed. Check the settings and try again.".into();
                self.web_save_failed();
            }
        }
        self.editors.remove("$secret.password");
        self.editors.remove("$secret.again");
        if let Some(web) = self.extra["web"].as_object_mut() {
            web.remove("keepPairedBrowsers");
        }
        self.cancel_status_write();
        self.extra["statusRefresh"] = json!(self.status_page().is_some());
    }

    pub(super) fn refresh_status(&mut self) -> Option<Command> {
        let get = self.status_page()?;
        if self.busy() {
            return None;
        }
        self.extra["statusRefresh"] = Value::Null;
        self.request(get, json!({}))
    }

    pub(super) fn preflight_status(&mut self, op: &str) -> Option<Command> {
        let get = self.status_page()?;
        let section = match (get, op) {
            ("webui.get", "webSave") => {
                if self.invalid.contains_key("$web.port") {
                    self.notice = "Use a port between 1024 and 65535.".into();
                    return None;
                }
                "web"
            }
            ("sites.get", "sitesTransfers") if self.invalid.contains_key("$sites.maxTransfers") => {
                self.notice = "Choose between 1 and 10 transfers.".into();
                return None;
            }
            ("sites.get", "sitesToggle" | "sitesAuto" | "sitesPath" | "sitesTransfers") => "sites",
            _ => return None,
        };
        if self.busy() {
            return None;
        }
        if self.extra["statusBaseline"][section].is_object() {
            self.extra["statusIntent"] = json!(op);
        }
        self.request(get, json!({}))
    }

    pub(super) fn cancel_status_write(&mut self) {
        self.extra["statusIntent"] = Value::Null;
        self.extra["statusWrite"] = Value::Null;
        self.extra["statusReview"] = Value::Null;
    }

    // The live baseline advances even while a draft is dirty. Keep conflicts
    // separate from it, and bind review to the exact action and values shown.
    // Each click gets a new preflight; only the last reviewed click may write.
    fn review_conflicts(&mut self, section: &str, op: &str) -> bool {
        let fields: &[&str] = match op {
            "webSave" => &WEB_FIELDS,
            "sitesPath" => &["ownRclonePath"],
            "sitesTransfers" => &["maxTransfers"],
            _ => &[],
        };
        let prior = self.extra["statusReview"].take();
        let host = &self.extra["statusBaseline"][section];
        let draft = &self.extra[section];
        let mut prompts = Vec::new();
        for &field in fields {
            if self.extra["statusConflicts"][section][field] != true || host[field] == draft[field]
            {
                continue;
            }
            prompts.push(host_change(field, &host[field]));
        }
        if prompts.is_empty() {
            return false;
        }
        let scope = json!({"op":op,"host":host,"draft":draft});
        let index = if prior["scope"] == scope {
            prior["next"].as_u64().unwrap_or(0) as usize
        } else {
            0
        };
        let Some(prompt) = prompts.get(index) else {
            return false;
        };
        let next = if index + 1 == prompts.len() {
            "overwrite"
        } else {
            "review next"
        };
        self.notice = format!("Repeat to {next}. {prompt}");
        self.extra["statusReview"] = json!({"scope":scope,"next":index+1});
        true
    }

    /// `pending` already names the local write so the UI stays busy until
    /// dispatch. Drain once, through the same connection-aware path as GET.
    pub(super) fn take_status_request(&mut self) -> Option<Command> {
        if self.extra["statusRefresh"] == true && !self.busy() && self.pending_action.is_none() {
            self.extra["statusRefresh"] = Value::Null;
            return self.refresh_status();
        }
        if !self.visible || self.extra["statusWrite"].is_null() {
            return None;
        }
        let body = self.extra["statusWrite"].take();
        if !matches!(
            (self.status_page(), self.pending.as_str()),
            (Some("webui.get"), "webui.set") | (Some("sites.get"), "sites.setEnabled")
        ) {
            self.pending.clear();
            self.notice = "Connection changed. Check the settings and try again.".into();
            if self.saving_web {
                self.web_save_failed();
            }
            return None;
        }
        Some((self.pending.clone(), body))
    }

    pub(crate) fn local_status_push(&mut self, kind: &str, body: &Value) {
        if !self.visible || (self.managed && self.local.is_none()) {
            return;
        }
        let (section, get, incoming) = match kind {
            "webui.changed" => ("web", "webui.get", body),
            "sites.changed" => ("sites", "sites.get", &body["status"]),
            _ => return,
        };
        if !incoming["enabled"].is_boolean() || incoming == &self.extra["statusBaseline"][section] {
            return;
        }
        // A push can invalidate a preflight, never acknowledge it. Re-read
        // after the outstanding reply in case that reply predates this push.
        if self.pending.starts_with(kind.split_once('.').unwrap().0) {
            self.extra["statusIntent"] = Value::Null;
            self.extra["statusReview"] = Value::Null;
            // A staged write has no outstanding reply to wait for.
            if !self.extra["statusWrite"].is_null() {
                self.extra["statusWrite"] = Value::Null;
                self.pending.clear();
            }
            self.extra["statusRefresh"] = json!(self.status_page() == Some(get));
            self.notice = "Host status changed. Review the refreshed settings.".into();
            if self.saving_web && self.pending.is_empty() {
                self.web_save_failed();
            }
            return;
        }
        let intent = self.extra["statusIntent"].take();
        self.accept_status(kind, body);
        self.extra["statusIntent"] = intent;
    }

    pub(super) fn accept_status(&mut self, request: &str, body: &Value) {
        let web = request.starts_with("webui.");
        if web {
            self.firewall.web_verified = false;
        }
        let section = if web { "web" } else { "sites" };
        let incoming = if web {
            body
        } else {
            body.get("status").unwrap_or(body)
        };
        let intent = self.extra["statusIntent"].take();
        if intent.is_null() {
            self.extra["statusReview"] = Value::Null;
        }
        if !incoming["enabled"].is_boolean()
            || (web
                && !incoming["port"]
                    .as_u64()
                    .is_some_and(|p| (1024..=65535).contains(&p)))
        {
            self.extra["statusReview"] = Value::Null;
            self.notice = "Could not verify the Host settings. Refresh and try again.".into();
            return;
        }
        let previous = &self.extra["statusBaseline"][section];
        let changed = previous.is_object() && previous != incoming;
        if web && changed {
            self.firewall.reset_consent();
        }
        let mut draft = incoming.clone();
        let mut conflicts = self.extra["statusConflicts"][section].clone();
        let fields: &[&str] = if web {
            &WEB_FIELDS
        } else {
            &["ownRclonePath", "maxTransfers"]
        };
        if !web && incoming["enabled"] != true {
            self.invalid.remove("$sites.maxTransfers");
            self.editors.remove("$sites.maxTransfers");
        }
        let mut retained = false;
        let mut collision = None;
        for &field in fields {
            let key = format!("${section}.{field}");
            let value = &self.extra[section][field];
            // Invalid input may exist only in the editor. A successful write
            // acknowledges a field only when its value actually came back.
            let invalid = self.invalid.contains_key(&key);
            let edited = previous.is_object() && value != &previous[field];
            let accepted = matches!(request, "webui.set" | "sites.setEnabled")
                && (value == &incoming[field]
                    || (field == "ownRclonePath" && value == "" && incoming[field].is_null()));
            if invalid || (edited && !accepted) {
                draft[field] = value.clone();
                retained = true;
                if !invalid && value == &incoming[field] {
                    conflicts[field] = Value::Null;
                } else if previous.is_object() && previous[field] != incoming[field] {
                    conflicts[field] = json!(true);
                    collision.get_or_insert(field);
                }
            } else {
                conflicts[field] = Value::Null;
                if accepted || value != &incoming[field] {
                    self.editors.remove(&key);
                }
            }
        }
        if web {
            self.firewall.web_verified = true;
            self.extra["runningPort"] = incoming["port"].clone();
            if request == "webui.setPassword" {
                self.editors.remove("$secret.password");
                self.editors.remove("$secret.again");
            } else if self.checked("$web.keepPairedBrowsers") {
                draft["keepPairedBrowsers"] = json!(true);
            }
        }
        self.extra["statusBaseline"][section] = incoming.clone();
        self.extra["statusConflicts"][section] = conflicts;
        self.extra[section] = draft;
        if !web && (incoming["enabled"] != true || incoming["rclone"] == "running") {
            self.rclone_deferred = false;
            self.rclone_retry = false;
        }
        let error = body["error"]
            .as_str()
            .or_else(|| incoming["error"].as_str())
            .unwrap_or("");
        if let Some(field) = collision
            && intent.is_null()
            && self.status_page() == Some(if web { "webui.get" } else { "sites.get" })
            && error.is_empty()
        {
            let change = host_change(field, &incoming[field]);
            self.notice = format!("{change}. Your edit is kept for review.");
            return;
        }
        if changed
            && (!intent.is_null() || (retained && matches!(request, "webui.get" | "sites.get")))
        {
            self.extra["statusReview"] = Value::Null;
            if let Some(op) = intent.as_str()
                && self.status_page() == Some(request)
                && error.is_empty()
                && self.review_conflicts(section, op)
            {
                return;
            }
            self.notice =
                "Host settings changed. Review the refreshed settings before retrying.".into();
            return;
        }
        if !error.is_empty() {
            self.notice = error.into();
            // A valid status can describe a failed listener or missing rclone.
            // Let the user correct that path/port; a failed envelope, however,
            // cannot authorize a write.
            if body.get("status").is_some() && body["error"].is_string() {
                return;
            }
        }
        let Some(op) = intent.as_str() else { return };
        if self.status_page() != Some(request) || body["ok"] == false {
            return;
        }
        if self.review_conflicts(section, op) {
            return;
        }
        let enabled = incoming["enabled"] == true;
        let (kind, payload) = match (request, op) {
            ("webui.get", "webSave") => {
                let draft = &self.extra["web"];
                if draft["enabled"] == true && incoming["hasPassword"] != true {
                    self.notice = "Set a password before enabling the Web UI.".into();
                    return;
                }
                let mut patch = json!({});
                for key in WEB_FIELDS {
                    if draft[key] != incoming[key] {
                        patch[key] = draft[key].clone();
                    }
                }
                if patch == json!({}) {
                    return;
                }
                self.notice.clear();
                ("webui.set", patch)
            }
            ("sites.get", "sitesToggle") => (
                "sites.setEnabled",
                json!({"enabled": !enabled,"expectedEnabled":enabled}),
            ),
            ("sites.get", "sitesAuto" | "sitesPath" | "sitesTransfers")
                if enabled && incoming["rcloneInstalling"] != true =>
            {
                let mut payload = json!({"enabled":enabled,"expectedEnabled":enabled});
                if op == "sitesTransfers" {
                    let Some(n) = self.extra["sites"]["maxTransfers"]
                        .as_u64()
                        .filter(|n| (1..=10).contains(n))
                    else {
                        return;
                    };
                    payload["maxTransfers"] = json!(n);
                } else if op == "sitesPath" {
                    payload["ownRclonePath"] = json!(text(&self.extra["sites"]["ownRclonePath"]));
                } else if let Some(auto) = incoming["autoUpdateRclone"].as_bool() {
                    payload["autoUpdateRclone"] = json!(!auto);
                } else {
                    self.notice = "Could not verify automatic update settings.".into();
                    return;
                }
                ("sites.setEnabled", payload)
            }
            _ => return,
        };
        self.pending = kind.into();
        self.extra["statusWrite"] = payload;
    }
}

fn host_change(field: &str, value: &Value) -> String {
    let label = match field {
        "enabled" => "Web UI switch",
        "port" => "port",
        "alsoReachableAs" => "names",
        "ownRclonePath" => "rclone path",
        _ => "transfer limit",
    };
    let mut shown = text(value);
    if shown.is_empty() {
        shown = if field == "ownRclonePath" {
            "automatic"
        } else {
            "(empty)"
        }
        .into();
    }
    format!("Host {label} changed to {shown}")
}

#[cfg(test)]
mod tests {
    use super::super::Editor;
    use super::*;

    fn hello() -> Value {
        json!({"capabilities":["settings","settingsCompareAndSwap","sites","remote"]})
    }
    fn web() -> Value {
        json!({"enabled":true,"state":"running","port":8080,"hasPassword":true,"alsoReachableAs":["nas"]})
    }
    fn sites() -> Value {
        json!({"enabled":true,"autoUpdateRclone":true,"ownRclonePath":"C:/old.exe","rclone":"running"})
    }
    fn open(page: usize) -> Options {
        let mut o = Options::default();
        o.open(&hello(), &json!({"revision":1}), false);
        let get = o.action(&format!("options.page:{page}")).unwrap();
        if page == 11 {
            assert_eq!(get.0, "webui.get");
            o.reply("webui.status", &web());
        } else {
            assert_eq!(get.0, "sites.get");
            o.reply("sites.status", &sites());
        }
        o
    }

    #[test]
    fn staged_web_switch_and_fields_are_cancellable_and_only_ok_closes_after_ack() {
        let mut o = open(11);
        assert!(o.action("options.webToggle").is_none());
        assert!(o.dirty() && !o.busy());
        o.action("options.webToggle");
        assert!(!o.dirty());
        o.edit("$web.port", "9090");
        o.force_cancel();
        assert!(!o.visible() && o.take_request().is_none());

        let mut o = open(11);
        o.action("options.webToggle");
        o.edit("$web.port", "9090");
        o.edit("$web.alsoReachableAs", "desk, Desk; lab.local");
        o.action("options.page:0");
        assert_eq!(o.action("options.ok").unwrap().0, "webui.get");
        o.reply("webui.status", &web());
        let patch = json!({"enabled":false,"port":9090,"alsoReachableAs":["desk","lab.local"]});
        assert_eq!(
            o.take_request().unwrap(),
            ("webui.set".into(), patch.clone())
        );
        assert!(o.visible() && o.busy());
        o.reply("webui.status", &patch);
        assert!(!o.visible());
    }

    #[test]
    fn password_is_immediate_and_required_before_enabling_or_saving() {
        let mut o = open(11);
        let mut host = web();
        host["enabled"] = json!(false);
        host["hasPassword"] = json!(false);
        o.local_status_push("webui.changed", &host);
        o.action("options.webToggle");
        assert!(!o.dirty() && !o.checked("$web.enabled"));
        for key in ["$secret.password", "$secret.again"] {
            o.editors
                .insert(key.into(), Editor::new("test-only", true, false));
        }
        assert!(o.dirty() && o.action("options.ok").is_none() && o.visible());
        o.edit("$web.port", "8181");
        assert_eq!(o.action("options.password").unwrap().0, "webui.setPassword");
        host["hasPassword"] = json!(true);
        o.reply("webui.status", &host);
        assert!(!o.unsaved_password() && o.web_dirty());
        o.action("options.webToggle");
        assert!(o.checked("$web.enabled") && !o.busy());
        o.edit("$web.alsoReachableAs", "http://bad");
        assert!(o.action("options.apply").is_none() && !o.busy());
    }

    #[test]
    fn web_names_use_host_canonical_form_and_limit_before_save_and_ack() {
        let mut o = open(11);
        o.edit("$web.alsoReachableAs", "NAS., Nas..; .");
        assert!(!o.dirty());
        for invalid in [
            "127.1",
            "0x7f000001",
            "10.0.0.1",
            "host:8080",
            "bad%name",
            "-bad",
            "bad..name",
        ] {
            o.edit("$web.alsoReachableAs", invalid);
            assert!(o.web_problem().is_some(), "{invalid}");
        }
        let names = (0..16)
            .map(|n| format!("PC{n}.Lan."))
            .collect::<Vec<_>>()
            .join(", ");
        o.edit("$web.alsoReachableAs", &format!("{names}, extra"));
        assert!(o.action("options.ok").is_none() && o.notice.contains("16"));
        o.edit("$web.alsoReachableAs", &format!("{names}, pc0.LAN"));
        assert_eq!(o.action("options.ok").unwrap().0, "webui.get");
        o.reply("webui.status", &web());
        let mut host = web();
        let clean = (0..16).map(|n| format!("pc{n}.lan")).collect::<Vec<_>>();
        assert_eq!(
            o.take_request().unwrap().1,
            json!({"alsoReachableAs":clean})
        );
        host["alsoReachableAs"] = json!(clean);
        o.reply("webui.status", &host);
        assert!(!o.visible() && !o.dirty());
    }

    #[test]
    fn archive_action_failure_unlocks_read_and_continues_web_after_failed_write() {
        let mut o = open(11);
        let failure = json!({"ok":false,"error":"Could not save extraction"});
        o.request("archive.settings.get", json!({}));
        o.correlated(false, "archive.actionResult", &failure);
        assert!(!o.busy() && o.archive_saved.is_null());
        o.request("archive.settings.get", json!({}));
        o.correlated(
            false,
            "archive.settings.result",
            &json!({"ok":true,"settings":{"autoExtract":false}}),
        );
        o.action("options.toggle:$archive.autoExtract");
        o.edit("$web.port", "9090");
        assert_eq!(o.action("options.ok").unwrap().0, "archive.settings.set");
        o.correlated(false, "archive.actionResult", &failure);
        assert_eq!(o.take_request().unwrap().0, "webui.get");
        o.correlated(false, "webui.status", &web());
        assert_eq!(o.take_request().unwrap().1, json!({"port":9090}));
        let mut host = web();
        host["port"] = json!(9090);
        o.correlated(false, "webui.status", &host);
        assert!(o.visible() && o.dirty() && !o.busy() && !o.web_dirty());
        assert!(
            o.notice.contains("Could not save extraction") && o.notice.contains("Saved: Web UI")
        );
        assert_eq!(
            o.action("options.apply").unwrap().1,
            json!({"autoExtract":true})
        );
    }

    #[test]
    fn managed_extraction_failure_stops_both_pc_writes_and_retry_skips_saved_server_settings() {
        let mut o = Options::default();
        let server = json!({"revision":31,"useCategoryFolders":true});
        let pc = json!({"revision":9,"launchAtStartup":false});
        let h = json!({"hostKind":"server","serverName":"NAS","capabilities":["settings","settingsCompareAndSwap","archives"]});
        o.open(&h, &server, true);
        o.attach_local(&hello(), &pc);
        o.action("options.toggle:useCategoryFolders");
        o.action("options.page:4");
        o.correlated(
            false,
            "archive.settings.result",
            &json!({"ok":true,"settings":{"autoExtract":false}}),
        );
        o.action("options.toggle:$archive.autoExtract");
        o.action("options.page:5");
        o.correlated(true, "webui.status", &web());
        o.edit("$web.port", "9090");
        o.action("options.page:0");
        o.action("options.toggle:launchAtStartup");
        assert_eq!(o.action("options.ok").unwrap().0, "settings.get");
        assert!(!o.command_is_local());
        o.correlated(
            false,
            "settings.result",
            &json!({"ok":true,"settings":server}),
        );
        assert_eq!(o.take_request().unwrap().0, "settings.update");
        o.correlated(
            false,
            "settings.result",
            &json!({"ok":true,"settings":{"revision":32,"useCategoryFolders":false}}),
        );
        assert_eq!(o.take_request().unwrap().0, "archive.settings.set");
        assert!(!o.command_is_local());
        o.correlated(
            false,
            "archive.actionResult",
            &json!({"ok":false,"error":"Access denied"}),
        );
        assert!(o.take_request().is_none() && o.visible() && !o.busy());
        assert!(
            o.notice.contains("Saved: NAS")
                && o.notice.contains("Access denied")
                && o.notice.contains("This PC")
        );
        assert!(o.local.as_ref().unwrap().dirty() && o.web_dirty() && !o.model.dirty());
        assert_eq!(o.action("options.ok").unwrap().0, "archive.settings.set");
        assert!(!o.command_is_local());
        let ack = json!({"ok":true,"settings":{"autoExtract":true}});
        o.correlated(true, "archive.settings.result", &ack);
        assert!(o.busy() && o.take_request().is_none());
        o.correlated(false, "archive.settings.result", &ack);
        assert_eq!(o.take_request().unwrap().0, "settings.get");
        assert!(o.command_is_local());
        o.correlated(true, "settings.result", &json!({"ok":true,"settings":pc}));
        assert_eq!(o.take_request().unwrap().0, "settings.update");
        o.correlated(
            true,
            "settings.result",
            &json!({"ok":true,"settings":{"revision":10,"launchAtStartup":true}}),
        );
        assert_eq!(o.take_request().unwrap().0, "webui.get");
        assert!(o.command_is_local());
        o.correlated(true, "webui.status", &web());
        assert_eq!(o.take_request().unwrap().1, json!({"port":9090}));
        let mut host = web();
        host["port"] = json!(9090);
        o.correlated(true, "webui.status", &host);
        assert!(!o.visible());
    }

    #[test]
    fn managed_extraction_alone_gates_web_and_reports_success_if_local_save_fails() {
        let mut o = Options::default();
        let h = json!({"hostKind":"server","serverName":"NAS","capabilities":["archives"]});
        o.open(&h, &json!({"revision":1}), true);
        o.attach_local(&hello(), &json!({"revision":2}));
        o.action("options.page:5");
        o.correlated(true, "webui.status", &web());
        o.edit("$web.port", "8181");
        o.archive_saved = json!({"autoExtract":false});
        o.extra["archive"] = json!({"autoExtract":true});
        for failure in [
            json!({"ok":false,"error":"denied"}),
            json!({"settings":{"autoExtract":true}}),
        ] {
            assert_eq!(o.action("options.apply").unwrap().0, "archive.settings.set");
            o.correlated(false, "archive.settings.result", &failure);
            assert!(o.take_request().is_none() && !o.busy() && o.web_dirty());
        }
        assert_eq!(o.action("options.apply").unwrap().0, "archive.settings.set");
        o.correlated(
            false,
            "archive.settings.result",
            &json!({"ok":true,"settings":{"autoExtract":true}}),
        );
        assert_eq!(o.take_request().unwrap().0, "webui.get");
        o.correlated(true, "error", &json!({"error":"offline"}));
        assert!(o.visible() && o.web_dirty() && o.extra["archive"] == o.archive_saved);
        assert!(o.notice.contains("Saved: NAS Extraction") && o.notice.contains("offline"));
    }

    #[test]
    fn extraction_and_web_attempt_both_and_only_failed_drafts_remain() {
        for (archive_ok, web_ok) in [(false, false), (true, false), (false, true), (true, true)] {
            let mut o = open(11);
            o.archive_saved = json!({"autoExtract":false});
            o.extra["archive"] = json!({"autoExtract":true});
            o.edit("$web.port", "8181");
            assert_eq!(o.action("options.ok").unwrap().0, "archive.settings.set");
            o.correlated(
                false,
                "archive.settings.result",
                &json!({
                    "ok":archive_ok,"error":"archive refused","settings":{"autoExtract":true}
                }),
            );
            assert_eq!(o.take_request().unwrap().0, "webui.get");
            o.correlated(false, "webui.status", &web());
            assert_eq!(o.take_request().unwrap().1, json!({"port":8181}));
            let mut host = web();
            if web_ok {
                host["port"] = json!(8181);
            } else {
                host["error"] = json!("web refused");
            }
            o.correlated(false, "webui.status", &host);
            assert_eq!(o.visible(), !archive_ok || !web_ok);
            assert_eq!(o.web_dirty(), !web_ok);
            assert_eq!(o.extra["archive"] != o.archive_saved, !archive_ok);
            assert_eq!(o.notice.contains("archive refused"), !archive_ok);
            assert_eq!(o.notice.contains("web refused"), !web_ok);
            assert!(!o.busy() && o.take_request().is_none());
        }
    }

    #[test]
    fn missing_rclone_is_opt_in_retryable_and_never_replaces_custom_path() {
        let mut o = open(12);
        let mut host = json!({"enabled":true,"rclone":"missing"});
        o.local_status_push("sites.changed", &json!({"status":host}));
        assert!(o.can_download_rclone() && o.take_request().is_none());
        assert!(o.action("options.sitesLater").is_none() && o.rclone_deferred);
        for _ in 0..2 {
            assert_eq!(
                o.action("options.sitesDownload").unwrap(),
                ("sites.rclone.install".into(), json!({"version":null}))
            );
            o.reply("error", &json!({"error":"offline"}));
            assert!(o.rclone_retry && o.can_download_rclone() && !o.rclone_deferred);
        }
        for (field, value) in [
            ("enabled", json!(false)),
            ("rcloneInstalling", json!(true)),
            ("ownRclonePath", json!("C:/mine.exe")),
        ] {
            let old = host[field].clone();
            host[field] = value;
            o.local_status_push("sites.changed", &json!({"status":host}));
            assert!(o.action("options.sitesDownload").is_none());
            host[field] = old;
        }
    }

    #[test]
    fn only_correlated_key_success_validates_once_on_the_same_host() {
        for managed in [false, true] {
            let mut o = Options::default();
            o.open(&hello(), &json!({"revision":1}), managed);
            o.editors
                .insert("$secret.api".into(), Editor::new("typed", true, false));
            o.action("options.saveKey");
            let ok = json!({"ok":true,"accounts":[{"provider":"torbox","hasKey":true}]});
            o.reply("remote.account.result", &ok);
            if managed {
                o.correlated(true, "remote.account.result", &ok);
            }
            assert!(o.dirty() && o.take_request().is_none());
            o.correlated(
                false,
                "remote.account.result",
                &json!({"ok":false,"error":"not stored"}),
            );
            assert!(o.dirty() && !o.busy() && o.take_request().is_none());
            o.action("options.saveKey");
            o.correlated(false, "remote.account.result", &ok);
            assert_eq!(o.command_is_local(), !managed);
            assert_eq!(
                o.take_request().unwrap(),
                (
                    "remote.account.validate".into(),
                    json!({"provider":"torbox"})
                )
            );
            assert!(o.take_request().is_none() && !o.dirty());
            o.correlated(
                false,
                "remote.account.result",
                &json!({"ok":false,"error":"network"}),
            );
            assert!(o.notice.contains("Key saved") && o.notice.contains("network"));
            assert!(o.extra["account"]["hasKey"] == true && !o.busy());
        }
    }

    #[test]
    fn web_conflicts_each_need_review_and_a_new_host_value_invalidates_consent() {
        let mut o = open(11);
        o.edit("$web.port", "9000");
        o.edit("$web.alsoReachableAs", "draft");
        let mut host = web();
        host["port"] = json!(9090);
        host["alsoReachableAs"] = json!(["other", "lab"]);
        o.local_status_push("webui.changed", &host);
        assert!(o.notice.contains("9090"));
        // The push has already advanced the baseline. Even an identical
        // successful GET cannot silently overwrite either changed field.
        for expected in ["9090", "other lab"] {
            assert_eq!(o.action("options.apply").unwrap().0, "webui.get");
            o.reply("webui.status", &host);
            assert!(o.take_request().is_none() && !o.busy());
            assert!(o.notice.contains(expected), "{}", o.notice);
        }
        host["port"] = json!(9091);
        o.local_status_push("webui.changed", &host);
        o.action("options.apply");
        o.reply("webui.status", &host);
        assert!(o.take_request().is_none() && o.notice.contains("9091"));
        // Matching the Host resolves just the names conflict. The new draft
        // needs its own review, as does a subsequent switch change.
        o.edit("$web.alsoReachableAs", "other, lab");
        for toggle in [false, true] {
            if toggle {
                assert!(o.action("options.webToggle").is_none());
            }
            o.action("options.apply");
            o.reply("webui.status", &host);
            assert!(o.take_request().is_none() && o.notice.contains("9091"));
        }
        o.action("options.apply");
        o.reply("webui.status", &host);
        assert_eq!(
            o.take_request().unwrap().1,
            json!({"port":9000,"enabled":false})
        );
    }

    #[test]
    fn sites_conflicts_survive_other_writes_and_only_authorize_the_reviewed_field() {
        let mut o = open(12);
        o.edit("$sites.ownRclonePath", "C:/draft.exe");
        o.edit("$sites.maxTransfers", "7");
        let mut host = sites();
        host["ownRclonePath"] = json!("C:/other.exe");
        host["maxTransfers"] = json!(5);
        o.local_status_push("sites.changed", &json!({"status":host}));
        o.action("options.sitesAuto");
        o.reply("sites.status", &host);
        assert_eq!(
            o.take_request().unwrap().1,
            json!({"enabled":true,"expectedEnabled":true,"autoUpdateRclone":false})
        );
        host["autoUpdateRclone"] = json!(false);
        o.reply("sites.status", &host);
        for (op, field, expected, draft) in [
            (
                "options.sitesPath",
                "ownRclonePath",
                "C:/other.exe",
                json!("C:/draft.exe"),
            ),
            ("options.sitesTransfers", "maxTransfers", "5", json!(7)),
        ] {
            assert_eq!(o.action(op).unwrap().0, "sites.get");
            o.reply("sites.status", &host);
            assert!(o.take_request().is_none() && !o.busy());
            assert!(o.notice.contains(expected), "{}", o.notice);
            assert_eq!(o.action(op).unwrap().0, "sites.get");
            o.reply("sites.status", &host);
            let mut patch = json!({"enabled":true,"expectedEnabled":true});
            patch[field] = draft.clone();
            assert_eq!(o.take_request().unwrap().1, patch);
            host[field] = draft;
            o.reply("sites.status", &host);
            assert_ne!(o.extra["statusConflicts"]["sites"][field], true);
        }
    }

    #[test]
    fn matching_push_between_verification_and_dispatch_cancels_staged_write() {
        let mut o = open(11);
        o.edit("$web.port", "9000");
        o.action("options.apply");
        o.reply("webui.status", &web());
        let mut host = web();
        host["port"] = json!(8181);
        o.local_status_push("webui.changed", &host);
        assert_eq!(o.take_request().unwrap().0, "webui.get");
        o.reply("webui.status", &host);
        assert!(o.take_request().is_none());
        o.action("options.apply");
        o.reply("webui.status", &host);
        assert!(o.take_request().is_none() && o.notice.contains("8181"));
    }

    #[test]
    fn local_push_preserves_drafts_and_invalidates_only_matching_preflight() {
        let mut o = open(11);
        o.edit("$web.port", "9090");
        let mut changed = web();
        changed["enabled"] = json!(false);
        o.local_status_push("webui.changed", &changed);
        assert_eq!(o.get("$web.port"), 9090);
        assert_eq!(o.get("$web.enabled"), false);
        o.action("options.apply");
        o.local_status_push("sites.changed", &json!({"status":sites()}));
        assert!(o.busy());
        o.reply("webui.status", &changed);
        assert_eq!(o.take_request().unwrap().1, json!({"port":9090}));
        let mut s = open(12);
        s.action("options.sitesToggle");
        let mut disabled = sites();
        disabled["enabled"] = json!(false);
        s.local_status_push("sites.changed", &json!({"status":disabled}));
        assert!(s.busy() && s.take_request().is_none());
        s.reply("sites.status", &sites());
        assert_eq!(s.take_request().unwrap().0, "sites.get");
        s.reply("sites.status", &disabled);
        assert!(s.take_request().is_none());
        assert_eq!(s.get("$sites.enabled"), false);
    }

    #[test]
    fn reentry_refreshes_clean_values_but_keeps_invalid_input_and_names() {
        let mut o = open(11);
        o.edit("$web.port", "bad");
        o.editors
            .insert("$web.port".into(), Editor::new("bad", false, false));
        o.edit("$web.alsoReachableAs", "mybox, lab");
        o.action("options.page:0");
        assert_eq!(o.action("options.page:11").unwrap().0, "webui.get");
        let mut fresh = web();
        fresh["port"] = json!(9090);
        fresh["enabled"] = json!(false);
        o.reply("webui.status", &fresh);
        assert_eq!(o.extra["runningPort"], 9090);
        assert_eq!(o.get("$web.enabled"), false);
        assert!(o.invalid.contains_key("$web.port"));
        assert_eq!(o.editors["$web.port"].field.text(), "bad");
        assert_eq!(o.get("$web.alsoReachableAs"), &json!(["mybox", "lab"]));
        assert!(o.action("options.apply").is_none());
    }

    #[test]
    fn recheck_merges_clean_port_without_resetting_draft_names() {
        let mut o = open(11);
        o.editors
            .insert("$web.port".into(), Editor::new("8080", false, false));
        o.edit("$web.alsoReachableAs", "draft");
        assert_eq!(o.action("options.webCheck").unwrap().0, "webui.recheck");
        let mut fresh = web();
        fresh["port"] = json!(8081);
        o.reply("webui.status", &fresh);
        assert_eq!(o.get("$web.port"), 8081);
        assert!(!o.editors.contains_key("$web.port"));
        assert_eq!(o.get("$web.alsoReachableAs"), &json!(["draft"]));
        o.action("options.apply");
        fresh["alsoReachableAs"] = json!(["other"]);
        o.reply("webui.status", &fresh);
        assert!(o.take_request().is_none());
        assert_eq!(o.get("$web.alsoReachableAs"), &json!(["draft"]));
    }

    #[test]
    fn each_write_requires_an_unchanged_read_and_drains_once() {
        for (op, expected) in [
            ("webSave", json!({"port":8181,"alsoReachableAs":["draft"]})),
            (
                "sitesToggle",
                json!({"enabled":false,"expectedEnabled":true}),
            ),
            (
                "sitesTransfers",
                json!({"enabled":true,"expectedEnabled":true,"maxTransfers":7}),
            ),
            (
                "sitesAuto",
                json!({"enabled":true,"expectedEnabled":true,"autoUpdateRclone":false}),
            ),
            (
                "sitesPath",
                json!({"enabled":true,"expectedEnabled":true,"ownRclonePath":"C:/new.exe"}),
            ),
        ] {
            let is_web = op.starts_with("web");
            let mut o = open(if is_web { 11 } else { 12 });
            let (get, reply, set, body) = if is_web {
                o.edit("$web.port", "8181");
                o.edit("$web.alsoReachableAs", "draft");
                ("webui.get", "webui.status", "webui.set", web())
            } else {
                o.edit("$sites.ownRclonePath", "C:/new.exe");
                o.edit("$sites.maxTransfers", "7");
                ("sites.get", "sites.status", "sites.setEnabled", sites())
            };
            let id = if is_web {
                "options.apply".to_owned()
            } else {
                format!("options.{op}")
            };
            assert_eq!(o.action(&id).unwrap().0, get);
            o.reply("sites.changed", &json!({"status":sites()}));
            assert!(o.take_request().is_none() && o.busy());
            let mut changed = body.clone();
            changed["enabled"] = json!(false);
            o.reply(reply, &changed);
            assert!(o.take_request().is_none() && !o.busy());
            assert!(o.notice.contains("changed"));
            assert_eq!(
                o.action(if is_web {
                    "options.page:11"
                } else {
                    "options.page:12"
                })
                .unwrap()
                .0,
                get
            );
            o.reply(reply, &body);
            assert_eq!(o.action(&id).unwrap().0, get);
            o.reply(reply, &body);
            assert!(o.busy() && o.command_is_local());
            assert_eq!(o.take_request().unwrap(), (set.to_owned(), expected));
            assert!(o.take_request().is_none());
        }
    }

    #[test]
    fn unrelated_refresh_and_failed_preflight_do_not_drop_or_replay_edits() {
        let mut o = open(12);
        o.edit("$sites.ownRclonePath", "C:/draft.exe");
        o.action("options.sitesCheck");
        o.reply("sites.status", &json!({"status":sites()}));
        assert_eq!(o.action("options.sitesPath").unwrap().0, "sites.get");
        o.reply("error", &json!({"error":"offline"}));
        assert!(!o.busy());
        o.action("options.page:12");
        o.reply("sites.status", &sites());
        assert_eq!(o.get("$sites.ownRclonePath"), "C:/draft.exe");
        assert!(o.take_request().is_none());
    }

    #[test]
    fn local_reconnect_drops_staged_write_and_never_targets_selected_server() {
        let mut o = Options::default();
        let settings = json!({"revision":1});
        o.open(
            &json!({"hostKind":"server","serverName":"nas"}),
            &settings,
            true,
        );
        assert!(o.action("options.page:5").is_none());
        o.attach_local(&hello(), &settings);
        assert_eq!(o.take_request().unwrap().0, "webui.get");
        assert!(o.command_is_local());
        o.reply("webui.status", &web());
        o.edit("$web.port", "9000");
        assert_eq!(o.action("options.apply").unwrap().0, "webui.get");
        o.reply("webui.status", &web());
        o.disconnect_local();
        o.attach_local(&hello(), &settings);
        assert_eq!(o.take_request().unwrap().0, "webui.get");
        assert!(o.command_is_local());
        o.reply("webui.status", &web());
        assert_eq!(o.get("$web.port"), 9000);
        assert!(o.take_request().is_none());
        o.action("options.page:2");
        o.status_reconnected();
        assert!(o.take_request().is_none());
    }
}
