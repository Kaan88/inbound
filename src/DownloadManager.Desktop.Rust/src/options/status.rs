//! Web UI and Remote files have no revision token. Compare a fresh read with
//! the last Host response, never with the editable copy rendered by the form.
use super::{Command, Options, Value, json, text};

impl Options {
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
            ("webui.get", "webSave" | "webToggle") => {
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
            "webSave" | "webToggle" => &["port", "alsoReachableAs"],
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
            &["port", "alsoReachableAs"]
        } else {
            &["ownRclonePath", "maxTransfers"]
        };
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
            ("webui.get", "webSave" | "webToggle") => {
                let draft = &self.extra["web"];
                if op == "webToggle" && !enabled && incoming["hasPassword"] != true {
                    self.notice = "Set a password before enabling the Web UI.".into();
                    return;
                }
                let mut patch = json!({});
                if op == "webToggle" {
                    patch["enabled"] = json!(!enabled);
                }
                for key in ["port", "alsoReachableAs"] {
                    if draft[key] != incoming[key] {
                        patch[key] = draft[key].clone();
                    }
                }
                if patch == json!({}) {
                    return;
                }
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
        json!({"capabilities":["settings","settingsCompareAndSwap","sites"]})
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
            assert_eq!(o.action("options.webSave").unwrap().0, "webui.get");
            o.reply("webui.status", &host);
            assert!(o.take_request().is_none() && !o.busy());
            assert!(o.notice.contains(expected), "{}", o.notice);
        }
        host["port"] = json!(9091);
        o.local_status_push("webui.changed", &host);
        o.action("options.webSave");
        o.reply("webui.status", &host);
        assert!(o.take_request().is_none() && o.notice.contains("9091"));
        // Matching the Host resolves just the names conflict. The new draft
        // needs its own review and webToggle cannot consume webSave consent.
        o.edit("$web.alsoReachableAs", "other, lab");
        for op in ["options.webSave", "options.webToggle"] {
            o.action(op);
            o.reply("webui.status", &host);
            assert!(o.take_request().is_none() && o.notice.contains("9091"));
        }
        o.action("options.webToggle");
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
        o.action("options.webSave");
        o.reply("webui.status", &web());
        let mut host = web();
        host["port"] = json!(8181);
        o.local_status_push("webui.changed", &host);
        assert_eq!(o.take_request().unwrap().0, "webui.get");
        o.reply("webui.status", &host);
        assert!(o.take_request().is_none());
        o.action("options.webSave");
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
        o.action("options.webSave");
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
        assert!(o.action("options.webSave").is_none());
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
        o.action("options.webSave");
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
                "webToggle",
                json!({"enabled":false,"port":8181,"alsoReachableAs":["draft"]}),
            ),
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
            let id = format!("options.{op}");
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
        assert_eq!(o.action("options.webSave").unwrap().0, "webui.get");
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
