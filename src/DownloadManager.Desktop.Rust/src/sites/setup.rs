//! Test/save sequencing and making room for an address opened once.
use super::*;
use sha2::{Digest, Sha256};

#[derive(Default)]
pub(super) struct Setup {
    test: Option<Test>,
    pub(super) remove_passphrase: bool,
    room: Option<Room>,
}

struct Test {
    salt: uuid::Uuid,
    digest: [u8; 32],
    save: bool,
    passed: Option<bool>,
}

impl Test {
    // Do not keep another copy of credentials while testing. Rebuilding also
    // catches a key file replaced on disk without a field edit.
    fn digest(salt: uuid::Uuid, site: &Value) -> [u8; 32] {
        let mut h = Sha256::new();
        h.update(salt.as_bytes());
        serde_json::to_writer(&mut h, site).expect("serializing a JSON value");
        h.finalize().into()
    }

    fn matches(&self, site: &Value) -> bool {
        Self::digest(self.salt, site) == self.digest
    }
}

enum Room {
    Check,
    Approved(Value),
    Closing(String),
}

impl Sites {
    pub(super) fn draft_changed(&mut self) {
        self.setup.test = None;
    }

    pub(super) fn save_anyway(&self) -> bool {
        self.setup
            .test
            .as_ref()
            .is_some_and(|t| t.passed == Some(false))
    }

    pub(super) fn can_remove_passphrase(&self) -> bool {
        self.editing && self.site["hasKeyPassphrase"] == true && self.value("authMethod") == "key"
    }

    pub(super) fn switch_ftp_port(&mut self, implicit: bool) {
        match (implicit, self.value("port").trim()) {
            (true, "21") => self.set_field("port", "990"),
            (false, "990") => self.set_field("port", "21"),
            _ => {}
        }
    }

    pub(super) fn submit_setup(&mut self, action: &str, keys: Value) {
        if self.dialog != Dialog::Form {
            return;
        }
        let mut site = match self.draft() {
            Ok(site) => site,
            Err(e) => {
                self.draft_changed();
                self.notice = e.into();
                return;
            }
        };
        if self.setup.remove_passphrase && self.can_remove_passphrase() {
            site["keyPassphrase"] = json!("");
        }
        let previous = self.setup.test.take().filter(|t| t.matches(&site));
        let browser =
            has(&self.kind, "signIn") || rows(&self.kind, "fields").iter().any(|v| v == "signIn");
        let save = match action {
            "finish" => {
                if previous.is_some_and(|t| t.save && t.passed == Some(true)) {
                    self.push("sites.save", site);
                } else {
                    self.notice = "The form or key file changed. Test again before saving.".into();
                }
                return;
            }
            "saveAnyway" => {
                if previous.is_some_and(|t| t.passed == Some(false)) {
                    self.push("sites.save", site);
                } else {
                    self.notice = "The form changed. Test again before saving.".into();
                }
                return;
            }
            "save" => {
                if previous.as_ref().is_some_and(|t| t.passed == Some(false)) {
                    self.setup.test = previous;
                    self.notice = "Test failed. Choose Save anyway to continue.".into();
                    return;
                }
                if browser || previous.is_some_and(|t| t.passed == Some(true)) {
                    self.push("sites.save", site);
                    return;
                }
                true
            }
            "test" => false,
            // "Test only" on the SSH review never authorizes a write.
            "retest" if previous.is_some() => false,
            _ => {
                self.notice = "The form changed. Test again before reviewing keys.".into();
                return;
            }
        };
        let salt = uuid::Uuid::new_v4();
        self.setup.test = Some(Test {
            salt,
            digest: Test::digest(salt, &site),
            save,
            passed: None,
        });
        self.notice = "Testing connection…".into();
        self.push("sites.testDraft", json!({"site":site,"hostKeys":keys}));
    }

    pub(super) fn setup_action(&mut self, id: &str) -> bool {
        match (&self.dialog, id) {
            (Dialog::None, "test") if !self.id().is_empty() && self.site["unsaved"] != true => {
                self.push("sites.test", json!({"id":self.id()}));
                self.notice = "Testing connection…".into();
            }
            (Dialog::Form, "test" | "save" | "saveAnyway") => self.submit_setup(id, json!([])),
            (Dialog::Form, "keyFile")
                if self.local_allowed() && self.value("authMethod") == "key" =>
            {
                let files =
                    mdshared_ui::platform::pick_files(None, "Private key", &["pem", "ppk", "key"]);
                match files.as_slice() {
                    [] => {}
                    [file] if file.to_str().is_some() => {
                        self.set_field("key", &file.to_string_lossy());
                        self.draft_changed();
                    }
                    _ => self.notice = "Choose one local private key file.".into(),
                }
            }
            (Dialog::Form, "removePassphrase") if self.can_remove_passphrase() => {
                self.setup.remove_passphrase ^= true;
                self.set_field("keyPassphrase", "");
                self.draft_changed();
            }
            (Dialog::Address, "submit")
                if !self.value("address").trim().is_empty() && self.at_limit() =>
            {
                self.setup.room = Some(Room::Check);
                self.push("sites.transfer.list", json!({}));
            }
            (Dialog::Confirm, "confirm")
                if self.confirm.as_ref().is_some_and(|c| c.cmd.0 == "makeRoom") =>
            {
                if self.page == self.last_page {
                    let binding = self.confirm.take().unwrap().cmd.1;
                    self.dialog = Dialog::Address;
                    self.page = 0;
                    if self.idle_once(&binding) {
                        self.setup.room = Some(Room::Approved(binding));
                        self.push("sites.transfer.list", json!({}));
                    } else {
                        self.notice = "The remote changed or is busy. Try opening again.".into();
                    }
                }
            }
            _ => return false,
        }
        true
    }

    fn at_limit(&self) -> bool {
        self.sites
            .iter()
            .filter(|s| s["unsaved"] == true)
            .map(|s| text(s, "id"))
            .filter(|id| !id.is_empty())
            .collect::<BTreeSet<_>>()
            .len()
            >= 8
    }

    fn idle_once(&self, binding: &Value) -> bool {
        let id = text(binding, "id");
        !id.is_empty()
            && id != self.id()
            && self.sites.iter().any(|s| {
                s["unsaved"] == true
                    && s["id"] == id
                    && name(s) == name(binding)
                    && identity(s) == binding["identity"]
            })
            && !self.transfers.iter().any(|t| {
                !matches!(text(t, "state"), "done" | "failed" | "canceled")
                    && (t["siteId"] == id
                        || t["targetSiteId"] == id
                        || t["destinationSiteId"] == id)
            })
    }

    fn open_address(&mut self) {
        let address = self.value("address").trim();
        if !address.is_empty() {
            self.push("sites.openOnce", json!({"address":address}));
        }
    }

    // Called after correlation and disabled/obsolete checks, before generic error handling.
    pub(super) fn setup_reply(&mut self, k: &str, kind: &str, req: &Value, body: &Value) -> bool {
        if k == "sites.testDraft" {
            let Some(mut test) = self.setup.test.take() else {
                return true;
            };
            if self.dialog != Dialog::Form
                || kind != "sites.result"
                || !body["ok"].is_boolean()
                || body["cancelled"] == true
            {
                self.notice = "Test did not finish. Try again.".into();
                return true;
            }
            test.passed = body["ok"].as_bool();
            let save = test.save && body["ok"] == true;
            self.setup.test = Some(test);
            if save {
                self.notice.clear();
                self.submit_setup("finish", json!([]));
                return true;
            }
            // Reuse the shell's success message and draft_failure trust flow.
            return false;
        }
        if k == "sites.test" {
            if kind == "sites.result" && req["id"] == self.id() && body["ok"] == true {
                self.notice = body["message"].as_str().unwrap_or("Connected.").into();
                return true;
            }
            if kind == "sites.result" && req["id"] == self.id() && body["ok"] == false {
                return false;
            }
            self.notice = "Could not verify this remote. Try again.".into();
            return true;
        }
        let Some(room) = self.setup.room.take() else {
            return false;
        };
        if self.dialog != Dialog::Address {
            return true;
        }
        if let Room::Closing(id) = room {
            if k == "sites.close" && kind == "sites.result" && req["id"] == id && body["ok"] == true
            {
                self.sites.retain(|s| s["id"] != id);
                self.open_address();
            } else {
                self.notice = "Could not close the address. Refresh and try again.".into();
            }
            return true;
        }
        if k != "sites.transfer.list"
            || kind != "sites.transfer.listResult"
            || !body["transfers"].is_array()
            || body["ok"] == false
        {
            self.notice = "Could not check active transfers. Close an address first.".into();
            return true;
        }
        self.update_transfers(body);
        if !self.at_limit() {
            self.open_address();
        } else if let Room::Approved(binding) = room {
            if self.idle_once(&binding) {
                let id = text(&binding, "id");
                self.setup.room = Some(Room::Closing(id.into()));
                self.push("sites.close", json!({"id":id}));
            } else {
                self.notice = "The remote changed or is busy. Try opening again.".into();
            }
        } else if let Some((site, binding)) = self
            .sites
            .iter()
            .filter(|s| s["unsaved"] == true)
            .map(|s| {
                (
                    s,
                    json!({"id":s["id"],"name":name(s),"identity":identity(s)}),
                )
            })
            .find(|(_, binding)| self.idle_once(binding))
        {
            self.ask(
                "Close an address to make room?",
                vec![
                    "Eight addresses are open. This one has no active transfers:".into(),
                    endpoint(site),
                    "Closing forgets its credentials and cancels any newly started transfers."
                        .into(),
                ],
                "Close and open",
                "makeRoom",
                binding,
            );
        } else {
            self.notice = "All eight addresses are in use. Close one first.".into();
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form() -> Sites {
        let mut s = Sites {
            visible: true,
            hello: json!({"capabilities":["sites"]}),
            ..Sites::default()
        };
        s.start_form(json!({"kind":"ftp","fields":["host","port","password"],"defaultPort":21}));
        s.set_field("host", "example.test");
        s
    }

    #[test]
    fn save_requires_a_matching_test_or_explicit_override() {
        let mut s = form();
        assert_eq!(s.action("sites.save").unwrap().0, "sites.testDraft");
        s.reply("sites.result", &json!({"ok":false,"message":"Offline"}));
        assert!(s.save_anyway());
        assert!(s.action("sites.save").is_none());
        s.set_field("password", "changed");
        assert!(s.action("sites.saveAnyway").is_none());
        assert_eq!(s.action("sites.save").unwrap().0, "sites.testDraft");
        s.reply("sites.result", &json!({"ok":false}));
        assert_eq!(s.action("sites.saveAnyway").unwrap().0, "sites.save");
    }

    #[test]
    fn auto_test_saves_once_and_manual_test_never_writes() {
        for action in ["sites.test", "sites.save"] {
            let mut s = form();
            let (_, req) = s.action(action).unwrap();
            s.reply("sites.result", &json!({"ok":true,"itemCount":0}));
            if action == "sites.test" {
                assert!(s.next_command().is_none());
                continue;
            }
            assert_eq!(
                s.next_command(),
                Some(("sites.save".into(), req["site"].clone()))
            );
        }
    }

    #[test]
    fn saved_test_uses_only_id_and_preserves_listing() {
        let mut s = form();
        s.reset_dialog();
        s.site = json!({"id":"saved"});
        s.remote.ready = true;
        assert_eq!(
            s.action("sites.test"),
            Some(("sites.test".into(), json!({"id":"saved"})))
        );
        s.reply("sites.result", &json!({"ok":false,"message":"Offline"}));
        assert!(s.remote.ready);
        assert_eq!(s.notice, "Offline");
    }

    #[test]
    fn only_explicit_removal_sends_empty_passphrase() {
        let mut s = form();
        s.editing = true;
        s.site = json!({"id":"ssh","authMethod":"key","hasKeyPassphrase":true});
        s.start_form(json!({"kind":"sftp","fields":["password","key"]}));
        let (_, test) = s.action("sites.test").unwrap();
        assert!(test["site"]["keyPassphrase"].is_null());
        s.reply("sites.result", &json!({"ok":true}));
        s.action("sites.removePassphrase");
        let (cmd, test) = s.action("sites.save").unwrap();
        assert_eq!(cmd, "sites.testDraft");
        assert_eq!(test["site"]["keyPassphrase"], "");
    }

    #[test]
    fn custom_ports_survive_tls_changes() {
        let mut s = form();
        s.switch_ftp_port(true);
        assert_eq!(s.value("port"), "990");
        s.switch_ftp_port(false);
        assert_eq!(s.value("port"), "21");
        s.set_field("port", "2021");
        for implicit in [true, false] {
            s.switch_ftp_port(implicit);
            assert_eq!(s.value("port"), "2021");
        }
    }

    #[test]
    fn room_requires_confirmed_idle_target_and_successful_close() {
        for busy in [true, false] {
            let mut s = form();
            s.hello["capabilities"]
                .as_array_mut()
                .unwrap()
                .push(json!("sitesReviewGuard"));
            s.sites = (0..8)
                .map(|i| json!({"unsaved":true,"id":i.to_string(),"revision":format!("{i:032x}")}))
                .collect();
            s.single(Dialog::Address, "address", "Address", "sftp://example.test");
            assert_eq!(s.action("sites.submit").unwrap().0, "sites.transfer.list");
            let mut list =
                json!({"transfers":[{"siteId":"0","targetSiteId":"1","state":"paused"}]});
            s.reply("sites.transfer.listResult", &list);
            assert!(s.next_command().is_none());
            assert_eq!(s.confirm.as_ref().unwrap().cmd.1["id"], "2");
            s.last_page = 0;
            assert_eq!(s.action("sites.confirm").unwrap().0, "sites.transfer.list");
            if busy {
                list["transfers"][0]["siteId"] = json!("2");
            }
            s.reply("sites.transfer.listResult", &list);
            if busy {
                assert!(s.next_command().is_none());
            } else {
                assert_eq!(
                    s.next_command(),
                    Some((
                        "sites.close".into(),
                        json!({"id":"2","expectedRevision":format!("{:032x}",2)})
                    ))
                );
                s.reply("sites.result", &json!({"ok":true}));
                assert_eq!(s.next_command().unwrap().0, "sites.openOnce");
            }
        }
    }
}
