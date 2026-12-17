//! Firewall changes are local Windows operations. The Host only reads rules.
use super::{Command, Form, Options, json};
use std::thread::JoinHandle;

const WEB_RULE: &str = "Inbound Download Manager web UI";
#[cfg(any(test, windows))]
const TORRENT_RULE: &str = "Inbound Download Manager torrents";
const BRIDGE: &str = "DownloadManager.Server.exe";
#[cfg(any(test, windows))]
const WORKER: &str = "inbound-torrent.exe";

#[derive(Clone, PartialEq, Eq)]
enum Change {
    Web {
        bridge: String,
        port: u16,
        public: bool,
    },
    Torrents {
        remove: bool,
    },
}

#[cfg_attr(not(windows), allow(dead_code))]
enum Outcome {
    Conflict,
    Applied,
    Declined,
    Failed,
    TimedOut,
}

#[derive(Default)]
pub(super) struct Firewall {
    review: Option<Change>,
    pub(super) web_verified: bool,
    running: Option<(Change, JoinHandle<Outcome>)>,
}

impl Firewall {
    pub(super) fn reset_pending(&self) -> bool {
        self.review.is_some()
    }
    pub(super) fn reset_consent(&mut self) -> bool {
        self.review.take().is_some()
    }
}

impl Options {
    fn firewall_change(&self, op: &str) -> Option<Change> {
        if !self.visible || self.local_offline || (!self.managed && self.server_offline) {
            return None;
        }
        match (self.pages()[self.page], op) {
            ("Web UI" | "Web UI on this PC", "private" | "public")
                if self.firewall.web_verified && (!self.managed || self.local.is_some()) =>
            {
                let web = &self.extra["statusBaseline"]["web"];
                let port = u16::try_from(web["port"].as_u64()?).ok()?;
                if port < 1024
                    || web["ruleName"] != WEB_RULE
                    || self.invalid.contains_key("$web.port")
                    || self.get("$web.port") != &web["port"]
                {
                    return None;
                }
                let bridge = web["bridgePath"].as_str()?.to_owned();
                if !bridge
                    .rsplit(['\\', '/'])
                    .next()?
                    .eq_ignore_ascii_case(BRIDGE)
                {
                    return None;
                }
                Some(Change::Web {
                    bridge,
                    port,
                    public: op == "public",
                })
            }
            ("Torrents", "allow" | "remove")
                if !self.managed
                    && self.allowed("torrentsEnabled")
                    && self.checked("torrentsEnabled") =>
            {
                Some(Change::Torrents {
                    remove: op == "remove",
                })
            }
            _ => None,
        }
    }

    fn confirm_firewall(&mut self) -> Option<Change> {
        let reviewed = self.firewall.review.take()?;
        let op = match reviewed {
            Change::Web { public: true, .. } => "public",
            Change::Web { .. } => "private",
            Change::Torrents { remove: true } => "remove",
            Change::Torrents { .. } => "allow",
        };
        (self.firewall_change(op).as_ref() == Some(&reviewed)).then_some(reviewed)
    }

    pub(super) fn firewall_action(&mut self, op: &str) {
        if !cfg!(windows) {
            return;
        }
        match op {
            "decline" => {
                self.firewall.reset_consent();
                self.notice = "Windows Firewall wasn't changed.".into();
            }
            "confirm" => {
                let Some(change) = self.confirm_firewall() else {
                    self.notice = "Review the current firewall settings first.".into();
                    return;
                };
                #[cfg(all(windows, not(test)))]
                {
                    let task = change.clone();
                    match std::thread::Builder::new().spawn(move || windows::run(task)) {
                        Ok(handle) => self.firewall.running = Some((change, handle)),
                        Err(_) => {
                            self.notice = "Couldn't start the Windows permission request.".into()
                        }
                    }
                }
                #[cfg(any(not(windows), test))]
                let _ = change;
            }
            _ => self.firewall.review = self.firewall_change(op),
        }
    }

    pub(crate) fn firewall_running(&self) -> bool {
        self.firewall.running.is_some()
    }

    /// Poll from the shell timer; dispatch a returned recheck through Options.
    pub(crate) fn poll_firewall(&mut self) -> Option<Command> {
        if !self.firewall.running.as_ref()?.1.is_finished() {
            return None;
        }
        let (change, task) = self.firewall.running.take()?;
        self.firewall_result(change, task.join().unwrap_or(Outcome::Failed))
    }

    fn firewall_result(&mut self, change: Change, outcome: Outcome) -> Option<Command> {
        self.notice = match outcome {
            Outcome::Conflict => "Another inbound rule exists for this program. Nothing changed. Review it in Windows Firewall.",
            Outcome::Declined => "Windows declined permission. The firewall wasn't changed.",
            Outcome::TimedOut => "Windows hasn't answered yet. Check the rule before trying again.",
            Outcome::Failed => {
                "Couldn't change Windows Firewall. Check the installed app and firewall rules."
            }
            Outcome::Applied => match change {
                Change::Web { .. } => {
                    if self.visible
                        && !self.local_offline
                        && (!self.managed && !self.server_offline
                            || self.managed && self.local.is_some() && self.local_page())
                    {
                        return self.request("webui.recheck", json!({}));
                    }
                    "Rule added. Reconnect to this PC and check Windows Firewall again."
                }
                Change::Torrents { remove: true } => "Removed Inbound's torrent firewall rules.",
                Change::Torrents { remove: false } => {
                    "Added torrent firewall rules for TCP and UDP."
                }
            },
        }
        .into();
        None
    }
}

impl Form<'_, '_> {
    pub(super) fn firewall_controls(&mut self, web: bool) {
        if !cfg!(windows) {
            return;
        }
        if let Some(change) = &self.state.firewall.review {
            let message = match change {
                Change::Web { port, public, .. } => format!(
                    "Add a local-subnet rule for Web UI TCP port {port} on {}?",
                    if *public { "Private and Public networks" } else { "Private networks" }),
                Change::Torrents { remove: false } =>
                    "Allow incoming TCP and UDP connections to the torrent engine on Private and Public networks?".into(),
                Change::Torrents { remove: true } =>
                    "Remove Inbound's incoming firewall rules for the torrent engine?".into(),
            };
            self.hint(&message);
            self.hint("Only rules created by this desktop are changed. Other active inbound rules for this program stop the change.");
            self.hint("Windows will ask for permission. Cancel in Options won't undo the change.");
            self.actions(&[
                ("firewall:confirm", "Ask Windows", true),
                ("firewall:decline", "No, keep current rules", true),
            ]);
        } else if web {
            let ready = self.state.firewall_change("private").is_some();
            if !ready {
                self.hint("Save port changes first. The local Host must report the installed Web UI program and rule.");
            }
            self.actions(&[
                ("firewall:private", "Allow on Private networks", ready),
                (
                    "firewall:public",
                    "Allow on Private and Public networks",
                    ready,
                ),
            ]);
        } else if self.state.has("torrents") {
            let ready = self.state.firewall_change("allow").is_some();
            self.actions(&[
                (
                    "firewall:allow",
                    "Allow incoming connections (Windows Firewall)",
                    ready,
                ),
                ("firewall:remove", "Remove firewall rules", ready),
            ]);
        }
    }
}

#[cfg(any(windows, test))]
mod windows;

#[cfg(test)]
mod tests {
    use super::*;

    fn open(managed: bool) -> Options {
        let mut o = Options::default();
        let h = json!({"capabilities":["settings","settingsCompareAndSwap","torrents"]});
        let s = json!({"revision":1,"torrentsEnabled":true});
        o.open(&h, &s, managed);
        if managed {
            o.attach_local(&h, &s);
        }
        o
    }

    fn status(port: u16) -> serde_json::Value {
        json!({"port":port,"enabled":true,"firewall":"missing","ruleName":WEB_RULE,
               "bridgePath":"C:\\Inbound\\DownloadManager.Server.exe"})
    }

    #[test]
    fn conflicting_rules_are_reported_without_claiming_effective_access() {
        let mut o = open(false);
        assert!(
            o.firewall_result(Change::Torrents { remove: true }, Outcome::Conflict)
                .is_none()
        );
        assert!(o.notice.contains("Nothing changed"));
    }

    #[test]
    fn failed_recheck_never_authorizes_a_previous_rule() {
        let mut o = open(false);
        o.action("options.page:11");
        o.correlated(true, "webui.status", &status(8080));
        o.firewall.review = o.firewall_change("private");
        assert!(o.firewall.review.is_some());
        o.request("webui.recheck", json!({}));
        assert!(o.confirm_firewall().is_none());
        o.correlated(true, "error", &json!({"ok":false}));
        assert!(o.firewall_change("private").is_none());
    }

    #[test]
    fn web_consent_expires_on_status_changes_and_rechecks_only_local_host() {
        for managed in [true, false] {
            let mut o = open(managed);
            o.action(if managed {
                "options.page:5"
            } else {
                "options.page:11"
            });
            o.correlated(true, "webui.status", &status(8080));
            assert!(o.confirm_firewall().is_none());
            o.firewall.review = o.firewall_change("public");
            assert!(o.firewall.review.is_some());
            o.local_status_push("webui.changed", &status(8181));
            assert!(o.confirm_firewall().is_none());
            o.edit("$web.port", "8888");
            assert!(o.firewall_change("private").is_none());
            o.edit("$web.port", "8181");
            o.firewall.review = o.firewall_change("private");
            let change = o.confirm_firewall().unwrap();
            assert!(matches!(
                change,
                Change::Web {
                    port: 8181,
                    public: false,
                    ..
                }
            ));
            assert!(o.confirm_firewall().is_none());
            assert!(
                o.firewall_result(change.clone(), Outcome::Declined)
                    .is_none()
            );
            assert!(o.notice.contains("wasn't changed"));
            assert!(o.take_request().is_none());
            assert_eq!(
                o.firewall_result(change, Outcome::Applied).unwrap().0,
                "webui.recheck"
            );
            assert!(o.command_is_local());
        }
    }

    #[test]
    fn torrent_consent_is_local_enabled_only_and_cannot_be_replayed() {
        let o = open(true);
        assert!(o.firewall_change("allow").is_none());
        let mut o = open(false);
        o.show_torrents();
        o.firewall.review = o.firewall_change("allow");
        assert!(o.firewall.review.is_some());
        o.action("options.cancel");
        assert!(o.visible() && o.confirm_firewall().is_none());
        o.firewall.review = o.firewall_change("remove");
        let change = o.confirm_firewall().unwrap();
        assert!(o.firewall_result(change, Outcome::TimedOut).is_none());
        assert!(o.confirm_firewall().is_none());
        o.action("options.toggle:torrentsEnabled");
        assert!(o.firewall_change("allow").is_none());
    }
}
