//! Browser sign-in belongs to the local Host. A managed Host's loopback is
//! another machine; never start its listener just to obtain paste instructions.
use super::*;
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_millis(1500);
const FRAME: Duration = Duration::from_millis(80);
const LIFETIME: Duration = Duration::from_secs(600);

#[derive(Default)]
pub(in crate::sites) enum OAuth {
    #[default]
    Idle,
    Starting {
        id: String,
        start: Instant,
        dismissed: bool,
        seen: bool,
        launcher: Option<fn(&str) -> bool>,
    },
    Waiting {
        id: String,
        session: Option<String>,
        start: Instant,
        poll: Instant,
        frame: Instant,
        address: String,
    },
    Pasting {
        observed: Option<String>,
        dismissed: bool,
    },
    Testing,
}

fn hex_id(value: &Value) -> Option<&str> {
    value
        .as_str()
        .filter(|v| v.len() == 32 && v.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn loopback(url: &str) -> bool {
    url.strip_prefix("http://127.0.0.1:53682/auth?state=")
        .is_some_and(|state| {
            (1..=512).contains(&state.len())
                && state
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        })
}

// Reconstruct exactly SitesCommands.SignIn's authorizeCommand. Neither a
// supplied command nor a command containing shell syntax is ever executed.
fn instructions(site: &Value, supplied: &Value) -> Option<String> {
    let kind = text(site, "kind");
    if !matches!(kind, "drive" | "onedrive" | "dropbox") {
        return None;
    }
    let mut command = format!("rclone authorize \"{kind}\"");
    if !site["clientId"].is_null() {
        let id = site["clientId"].as_str()?;
        if !(1..=256).contains(&id.len())
            || !id.as_bytes()[0].is_ascii_alphanumeric()
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
        {
            return None;
        }
        command.push_str(&format!(" \"{id}\" \"<your client secret>\""));
    }
    (supplied.is_null() || supplied.as_str() == Some(command.as_str())).then_some(command)
}

impl Sites {
    // Keep the current screen generation alive until a dismissed start
    // returns and its compensating cancel can be dispatched.
    pub fn oauth_closing(&self) -> bool {
        matches!(
            self.oauth,
            OAuth::Starting {
                dismissed: true,
                ..
            }
        ) || self.queue.iter().any(|(k, _)| k == "sites.signInCancel")
    }

    fn browser_allowed(&self) -> bool {
        !self.managed() && self.hello["hostKind"] == "windows"
    }

    /// The shell supplies this only for a correlated local Host response.
    /// No shell, no browser: offscreen renders must inject their own fake.
    pub fn set_oauth_launcher(&mut self, launch: fn(&str) -> bool) {
        if let OAuth::Starting {
            launcher,
            dismissed: false,
            ..
        } = &mut self.oauth
        {
            *launcher = Some(launch);
        }
    }

    pub(in crate::sites) fn oauth_prompt(&mut self) {
        if self.site["signingIn"] == true || self.id().is_empty() {
            self.notice = "A sign-in is already in progress. Finish or stop it first.".into();
            return;
        }
        self.oauth_prompt_after_cancel();
    }

    pub(in crate::sites) fn oauth_action(&mut self, action: &str) {
        if self.dialog != Dialog::SignIn || self.pending.is_some() {
            return;
        }
        if action == "oauthPaste" && matches!(self.oauth, OAuth::Waiting { .. }) {
            self.oauth_dismiss();
            self.oauth_prompt_after_cancel();
            return;
        }
        if !matches!(self.oauth, OAuth::Idle)
            || !has(&self.site, "signIn")
            || self.site["signingIn"] == true
            || self.id().is_empty()
        {
            return;
        }
        let id = self.id().to_owned();
        match action {
            "oauthBrowser" if self.browser_allowed() => {
                self.fields.clear();
                self.oauth = OAuth::Starting {
                    id: id.clone(),
                    start: Instant::now(),
                    dismissed: false,
                    seen: false,
                    launcher: None,
                };
                self.push("sites.signIn", json!({"id":id}));
            }
            "submit" => {
                let token = self.value("token").trim();
                if token.is_empty() || token.len() > 32768 {
                    self.notice = "Paste the token printed by rclone authorize.".into();
                    return;
                }
                let body = json!({"id":id,"token":token});
                self.fields.clear();
                self.oauth = OAuth::Pasting {
                    observed: None,
                    dismissed: false,
                };
                self.push("sites.signIn", body);
            }
            _ => {}
        }
    }

    fn oauth_prompt_after_cancel(&mut self) {
        self.single(Dialog::SignIn, "token", "Authorization token", "");
        self.notice.clear();
    }

    fn cancel_session(&mut self, id: &str, session: Option<&str>) {
        // Older Hosts only support cancelling by remote id, which could
        // stop another window's replacement listener. Let those expire.
        if let Some(session) = session
            && self.browser_allowed()
            && id == self.id()
        {
            self.push("sites.signInCancel", json!({"id":id,"sessionId":session}));
        }
    }

    // Called before generic cancellation can mark the start reply obsolete.
    // A late successful start still needs closing; a failed one grants no lease.
    pub fn oauth_dismiss(&mut self) {
        let previous = std::mem::take(&mut self.oauth);
        self.reset_dialog();
        self.notice.clear();
        match previous {
            OAuth::Starting {
                id, start, seen, ..
            } => {
                self.oauth = OAuth::Starting {
                    id,
                    start,
                    dismissed: true,
                    seen,
                    launcher: None,
                };
            }
            OAuth::Waiting { id, session, .. } => {
                if let Some((kind, _)) = &mut self.pending
                    && kind == "sites.list"
                {
                    *kind = "obsolete".into();
                }
                self.cancel_session(&id, session.as_deref());
            }
            OAuth::Pasting { observed, .. } => {
                self.oauth = OAuth::Pasting {
                    observed,
                    dismissed: true,
                };
            }
            OAuth::Testing => self.queue.retain(|(k, _)| k != "sites.test"),
            _ => {}
        }
    }

    // Never carry paths, selections, reviews or queued work across accounts.
    // Preserve the correlated OAuth request, including a dismissed paste
    // whose success can still arrive after its dialog has closed.
    fn clear_authorized_panes(&mut self) {
        let oauth = std::mem::take(&mut self.oauth);
        let signing_in = self.dialog == Dialog::SignIn;
        self.reset_dialog();
        self.oauth = oauth;
        if signing_in {
            self.dialog = Dialog::SignIn;
        }
        self.queue.clear();
        self.opening = None;
        self.activity = Default::default();
        self.reset_navigation();
        self.drops = Default::default();
        self.second = Default::default();
        self.remote = Pane::default();
        self.local = Pane::default();
        self.local_rx = None;
        self.cancel_local_follow();
        self.apply_pane_choice();
    }

    // Called by update_list before its generic changed-endpoint handling.
    // Only the revision may change. A different endpoint still tears down
    // the dialog and invalidates the pending request in the normal way.
    pub(in crate::sites) fn oauth_revision_changed(&mut self, current: &Value) -> bool {
        if !matches!(
            self.oauth,
            OAuth::Starting { .. } | OAuth::Waiting { .. } | OAuth::Pasting { .. }
        ) || self.id().is_empty()
            || self.site["authorizationRevision"] == current["authorizationRevision"]
            || current["signedIn"] != true
        {
            return false;
        }
        let Some(revision) = hex_id(&current["authorizationRevision"]) else {
            return false;
        };
        let mut expected = self.site.clone();
        expected["authorizationRevision"] = json!(revision);
        if valid_revision(current) {
            expected["revision"] = current["revision"].clone();
        }
        if identity(&expected) != identity(current) {
            return false;
        }
        if let OAuth::Pasting { observed, .. } = &mut self.oauth {
            *observed = Some(revision.to_owned());
        }
        // A poll started before this push can still contain the old account.
        if let Some((kind, _)) = &mut self.pending
            && kind == "sites.list"
        {
            *kind = "obsolete".into();
        }
        self.site = current.clone();
        self.clear_authorized_panes();
        true
    }

    fn accept_pasted_site(&mut self, site: &Value, observed: Option<&str>) -> bool {
        if self.id().is_empty() || site["id"] != self.id() || site["signedIn"] != true {
            return false;
        }
        let revision = hex_id(&site["authorizationRevision"]);
        if (valid_revision(&self.site) && !valid_revision(site))
            || (observed.is_some() && self.site["revision"] != site["revision"])
        {
            return false;
        }
        if observed.is_some() && observed != revision
            || revision.is_none()
                && (!site["authorizationRevision"].is_null()
                    || !self.site["authorizationRevision"].is_null())
        {
            return false;
        }
        let id = self.id().to_owned();
        for item in
            std::iter::once(&mut self.site).chain(self.sites.iter_mut().filter(|v| v["id"] == id))
        {
            item["signedIn"] = json!(true);
            if valid_revision(site) {
                item["revision"] = site["revision"].clone();
            }
            if let Some(revision) = revision {
                item["authorizationRevision"] = json!(revision);
            }
        }
        true
    }

    // A terminal push revokes ownership immediately, even if a list request
    // is still on the wire. Never cancel a later sign-in for the same site.
    pub(in crate::sites) fn oauth_changed(&mut self) {
        if let OAuth::Starting { seen, .. } = &mut self.oauth
            && self.site["signingIn"] == true
        {
            *seen = true;
        }
        if self.site["signingIn"] != false {
            return;
        }
        match self.oauth {
            OAuth::Starting { seen: true, .. } => {
                // The listener can exit before the start response arrives.
                if let Some((kind, _)) = &mut self.pending
                    && kind == "sites.signIn"
                {
                    *kind = "obsolete".into();
                }
            }
            OAuth::Waiting { .. } => {
                if let Some((kind, _)) = &mut self.pending
                    && kind == "sites.list"
                {
                    *kind = "obsolete".into();
                }
            }
            _ => return,
        }
        self.oauth = OAuth::Idle;
        if self.dialog != Dialog::SignIn {
            return;
        }
        if self.site["signedIn"] == true {
            self.oauth_test();
        } else {
            self.oauth_prompt_after_cancel();
            self.notice = "Sign-in ended without access. Retry or paste a token.".into();
        }
    }

    pub fn oauth_deadline(&self) -> Option<Instant> {
        if self.pending.is_none()
            && self.queue.front().is_some_and(|(k, _)| {
                k == "sites.signInCancel"
                    || k == "sites.test" && matches!(self.oauth, OAuth::Testing)
            })
        {
            return Some(Instant::now());
        }
        match &self.oauth {
            OAuth::Waiting {
                start, poll, frame, ..
            } => {
                let next = if self.pending.is_none() {
                    (*poll).min(*frame)
                } else {
                    *frame
                };
                Some(next.min(*start + LIFETIME))
            }
            _ => None,
        }
    }

    pub fn oauth_tick(&mut self, now: Instant) {
        let OAuth::Waiting {
            start, poll, frame, ..
        } = &mut self.oauth
        else {
            return;
        };
        if now >= *frame {
            *frame = now + FRAME;
        }
        if now >= *start + LIFETIME {
            self.oauth_dismiss();
            self.oauth_prompt_after_cancel();
            self.notice = "Sign-in expired. Start again or paste a token.".into();
        } else if now >= *poll && self.pending.is_none() && self.queue.is_empty() {
            *poll = now + POLL;
            self.push("sites.list", json!({}));
        }
    }

    fn oauth_test(&mut self) {
        self.clear_authorized_panes();
        self.oauth = OAuth::Testing;
        self.push("sites.test", json!({"id":self.id()}));
    }

    pub(in crate::sites) fn oauth_reply(
        &mut self,
        request: &str,
        kind: &str,
        body: &Value,
    ) -> bool {
        let launcher = match &mut self.oauth {
            OAuth::Starting { launcher, .. } if request == "sites.signIn" => launcher.take(),
            _ => None,
        };
        self.oauth_result(request, kind, body, Instant::now(), |url| {
            launcher.is_some_and(|open| open(url))
        })
    }

    fn oauth_result(
        &mut self,
        request: &str,
        kind: &str,
        body: &Value,
        now: Instant,
        launch: impl FnOnce(&str) -> bool,
    ) -> bool {
        let ok = kind == "sites.signInResult" && body["ok"] == true;
        match request {
            "sites.signIn" => match std::mem::take(&mut self.oauth) {
                OAuth::Starting {
                    id,
                    start,
                    dismissed,
                    ..
                } => {
                    if id != self.id() || !self.browser_allowed() {
                        return true;
                    }
                    if !ok {
                        if !dismissed {
                            self.oauth_prompt_after_cancel();
                            self.notice =
                                "Browser sign-in could not start. Retry or paste a token.".into();
                        }
                        return true;
                    }
                    let url = text(body, "url");
                    let session = hex_id(&body["sessionId"]);
                    // Only this one correlated transition may consume the URL.
                    // Its display copy lives only until we leave Waiting.
                    if !dismissed
                        && self.dialog == Dialog::SignIn
                        && now < start + LIFETIME
                        && loopback(url)
                        && launch(url)
                    {
                        self.oauth = OAuth::Waiting {
                            id,
                            session: session.map(str::to_owned),
                            start,
                            poll: now + POLL,
                            frame: now + FRAME,
                            address: url.to_owned(),
                        };
                    } else {
                        self.cancel_session(&id, session);
                        if !dismissed {
                            self.oauth_prompt_after_cancel();
                            self.notice =
                                "Could not open sign-in safely. Retry or paste a token.".into();
                        }
                    }
                }
                OAuth::Pasting {
                    observed,
                    dismissed,
                } => {
                    let accepted = ok
                        && body["url"].is_null()
                        && self.accept_pasted_site(&body["site"], observed.as_deref());
                    if accepted && !dismissed {
                        self.oauth_test();
                    } else if ok {
                        self.clear_authorized_panes();
                        self.reset_dialog();
                        self.notice =
                            "Authorization changed. Refresh the remote before continuing.".into();
                    } else if !dismissed {
                        self.oauth_prompt_after_cancel();
                        self.notice =
                            if instructions(&self.site, &body["authorizeCommand"]).is_some() {
                                "Token not accepted. Run the command again and paste a fresh token."
                            } else {
                                "Sign-in failed. Check the remote’s app settings."
                            }
                            .into();
                    }
                }
                other => self.oauth = other,
            },
            "sites.list" if matches!(self.oauth, OAuth::Waiting { .. }) => {
                if kind != "sites.listResult" || !body["sites"].is_array() || body["ok"] == false {
                    self.notice = "Could not check sign-in. Retrying…".into();
                    return true;
                }
                self.update_list(body);
                if self.dialog != Dialog::SignIn || self.id().is_empty() {
                    self.oauth = OAuth::Idle;
                } else {
                    self.notice.clear();
                    self.oauth_changed();
                }
            }
            "sites.test" if matches!(self.oauth, OAuth::Testing) => {
                self.oauth = OAuth::Idle;
                if kind == "sites.result" && body["ok"] == true {
                    self.reset_dialog();
                    self.notice = "Signed in. Connection tested.".into();
                    self.refresh();
                } else {
                    self.oauth_prompt_after_cancel();
                    self.notice = "Connection test failed. Check access and sign in again.".into();
                }
            }
            "sites.signInCancel" => {
                // An ACK can be for an already replaced session. Only a
                // fresh list/push may clear the current listener's flag.
                if kind != "sites.result" || body["ok"] != true {
                    self.notice =
                        "Could not stop sign-in. Check the remote before retrying.".into();
                }
            }
            _ => return false,
        }
        true
    }
}

impl Ui<'_, '_> {
    fn oauth_waiting(&mut self, s: &Sites, b: Rect, address: &str, elapsed: Duration) {
        let pal = self.pal;
        let w = b.w.min(580.);
        let panel = self.review_panel(
            b,
            w,
            b.h.min(286.),
            &format!("Signing in to {}", name(&s.site)),
        );
        let x = panel.x + 19.;
        let y = panel.y;
        let width = w - 38.;
        let accent = if pal.dark {
            [74, 163, 240]
        } else {
            [31, 111, 197]
        };
        let phase = (elapsed.as_secs_f32().fract() - 0.375) * std::f32::consts::TAU;
        self.p.ring(x + 14., y + 89., 12.5, 3., pal.line, 1.);
        self.p.arc(
            x + 14.,
            y + 89.,
            12.5,
            3.,
            phase,
            phase + std::f32::consts::FRAC_PI_2,
            accent,
            1.,
        );
        let message = format!(
            "Sign in to {} in the browser window that opened, and allow access. This closes by itself when it is done.",
            name(&s.site)
        );
        let hint = "The browser must be on this PC: it hands the answer to 127.0.0.1. Signing in from another computer? Choose \"Paste a token\".";
        for (left, top, size, value, ink) in [
            (40., 81., 13., message.as_str(), pal.text),
            (
                0.,
                189.,
                12.,
                if s.notice.is_empty() { hint } else { &s.notice },
                pal.muted,
            ),
        ] {
            let mut line = String::new();
            let mut cy = y + top;
            for word in value.split_whitespace() {
                let next = if line.is_empty() {
                    word.to_owned()
                } else {
                    format!("{line} {word}")
                };
                if !line.is_empty() && self.p.measure(Face::Ui, size, &next) > width - left {
                    self.p
                        .text(Face::Ui, size, x + left, cy, &line, ink, width - left);
                    cy += 17.;
                    line = word.to_owned();
                    if cy > y + top + 17. {
                        break;
                    }
                } else {
                    line = next;
                }
            }
            if cy <= y + top + 17. {
                self.p
                    .text(Face::Ui, size, x + left, cy, &line, ink, width - left);
            }
        }
        self.p.text(
            Face::Ui,
            12.,
            x,
            y + 127.,
            "Sign-in address",
            pal.muted,
            width,
        );
        let field = r(x, y + 138., width, 30.);
        self.p.frame(field, 5., pal.field, pal.line);
        self.p.text(
            Face::Ui,
            13.,
            x + 11.,
            field.cy(),
            address,
            pal.text,
            width - 22.,
        );

        // Reuse the review footer's focused Cancel, with a wider paste action.
        let paste = r(panel.right() - 211., panel.bottom() - 43., 119., 30.);
        self.p
            .rbox(paste, 6., if self.active { accent } else { pal.field });
        let ink = if !self.active {
            pal.muted
        } else if pal.dark {
            [11, 26, 36]
        } else {
            [255; 3]
        };
        self.p
            .text_center(Face::Semibold, 12.5, paste, "Paste a token…", ink);
        self.hit(paste, "oauthPaste");
        self.active = false;
        self.review_footer(s, panel, "oauthPaste", "");
        self.active = true;
        self.hit(
            r(panel.right() - 84., panel.bottom() - 43., 65., 30.),
            "cancel",
        );
    }

    pub(super) fn oauth_dialog(&mut self, s: &mut Sites, b: Rect) {
        if let OAuth::Waiting {
            address,
            frame,
            start,
            ..
        } = &s.oauth
        {
            return self.oauth_waiting(
                s,
                b,
                address,
                (*frame - FRAME).saturating_duration_since(*start),
            );
        }
        let idle = matches!(s.oauth, OAuth::Idle);
        let w = b.w.min(620.);
        let h = b.h.min(if idle { 414. } else { 245. });
        let panel = self.review_panel(b, w, h, &format!("Sign in to {}", name(&s.site)));
        let x = panel.x + 19.;
        let y = panel.y + 66.;
        let bottom = panel.bottom();
        let width = w - 38.;
        let pal = self.pal;
        let line = |top| r(x, top, width, 22.);
        self.label(line(y), &format!("Host: {}", s.machine()), pal.muted);
        if idle {
            self.label(
                line(y + 24.),
                "On a computer with a browser and rclone, run:",
                pal.text,
            );
            let command = instructions(&s.site, &Value::Null).unwrap_or_else(|| {
                "Check the provider and client ID in the remote settings.".into()
            });
            let area = r(x, y + 50., width, h - 320.);
            self.p.frame(area, 5., pal.field, pal.line);
            let lines = self.wrap(&[command], Face::Mono, width - 20.);
            self.review_rows(s, area.inset(7.), &lines, Face::Mono, pal.text);
            if !s.site["clientId"].is_null() {
                self.label(
                    line(bottom - 202.),
                    "Replace <your client secret> with your app secret.",
                    pal.muted,
                );
            }
            self.label(
                line(bottom - 176.),
                "Paste only the token between ---> and <---End paste:",
                pal.text,
            );
            if let Some(e) = s.fields.first_mut() {
                s.caret = self.editor(e, r(x, bottom - 151., width, 32.), true);
            }
            self.label(
                line(bottom - 115.),
                "The token gives this Host access to your account.",
                pal.muted,
            );
        } else {
            let state = match &s.oauth {
                OAuth::Starting { .. } => "Starting browser sign-in…",
                OAuth::Testing => "Testing the connection…",
                _ => "Submitting the token…",
            };
            self.label(line(y + 29.), state, pal.text);
        }
        self.label(line(bottom - 86.), &s.notice, pal.warn);
        let button = |left, width| r(left, bottom - 43., width, 30.);
        if idle {
            if s.browser_allowed() {
                self.btn(button(x, 164.), "oauthBrowser", "Open browser", true);
            }
            self.btn(
                button(panel.right() - 253., 128.),
                "submit",
                "Use token",
                !s.browser_allowed(),
            );
        }
        self.active = true;
        self.btn(button(panel.right() - 112., 93.), "cancel", "Cancel", false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const SESSION: &str = "0123456789abcdef0123456789abcdef";
    const REVISION: &str = "11111111111111112222222222222222";

    fn cancel() -> Command {
        (
            "sites.signInCancel".into(),
            json!({"id":"a","sessionId":SESSION}),
        )
    }

    fn setup(managed: bool) -> Sites {
        let mut s = Sites {
            visible: true,
            hello: json!({"managed":managed,"hostKind":"windows","capabilities":["sites"]}),
            site: json!({"id":"a","kind":"drive","capabilities":["signIn"]}),
            ..Sites::default()
        };
        s.oauth_prompt();
        s
    }

    fn start(s: &mut Sites) {
        s.oauth_action("oauthBrowser");
        assert_eq!(s.next_command().unwrap().1, json!({"id":"a"}));
        s.pending.take();
    }

    fn success() -> Value {
        json!({"ok":true,"sessionId":SESSION,"url":"http://127.0.0.1:53682/auth?state=a_B-0"})
    }

    #[test]
    fn only_the_rclone_endpoint_is_launchable() {
        assert!(loopback(text(&success(), "url")));
        for invalid in [
            "",
            "x&next=https://evil",
            "x#fragment",
            "x%20",
            "a\r\n",
            "x/",
            "é",
        ] {
            assert!(!loopback(&format!(
                "http://127.0.0.1:53682/auth?state={invalid}"
            )));
        }
        for host in [
            "localhost:53682",
            "127.0.0.1:80",
            "127.0.0.1:53682@evil",
            "[::1]:53682",
        ] {
            assert!(!loopback(&format!("http://{host}/auth?state=ok")));
        }
    }

    #[test]
    fn managed_windows_never_launches_or_replays_commands() {
        let mut s = setup(true);
        s.oauth_action("oauthBrowser");
        assert!(s.next_command().is_none());
        s.set_field("token", "secret");
        s.oauth_action("submit");
        assert_eq!(s.next_command().unwrap().1["token"], "secret");
        assert!(s.pending.as_ref().unwrap().1.is_null());
        assert!(s.fields.is_empty());
        s.oauth_result(
            "sites.signIn",
            "sites.signInResult",
            &success(),
            Instant::now(),
            |_| panic!(),
        );
        assert_eq!(
            instructions(&s.site, &Value::Null).unwrap(),
            "rclone authorize \"drive\""
        );
        assert!(instructions(&s.site, &json!("rclone authorize \"drive\" & evil")).is_none());
        s.site["clientId"] = json!("123.apps.googleusercontent.com");
        assert!(
            instructions(&s.site, &Value::Null)
                .unwrap()
                .contains("<your client secret>")
        );
        s.site["clientId"] = json!("$(evil)");
        assert!(instructions(&s.site, &Value::Null).is_none());
    }

    #[test]
    fn no_shell_hook_declines_launch_and_releases_the_listener() {
        let mut s = setup(false);
        assert!(s.action("sites.oauthBrowser").is_some());
        s.reply("sites.signInResult", &success());
        assert_eq!(s.next_command(), Some(cancel()));
        assert!(matches!(s.oauth, OAuth::Idle));
    }

    #[test]
    fn dismissed_start_cancels_only_a_confirmed_lease() {
        for ok in [false, true] {
            let mut s = setup(false);
            start(&mut s);
            s.oauth_dismiss();
            s.oauth_result(
                "sites.signIn",
                "sites.signInResult",
                &json!({"ok":ok,"sessionId":SESSION}),
                Instant::now(),
                |_| panic!(),
            );
            assert_eq!(s.next_command(), ok.then(cancel));
        }
    }

    #[test]
    fn single_launch_failed_poll_then_completion_tests_before_browse() {
        let mut s = setup(false);
        start(&mut s);
        let now = Instant::now();
        s.oauth_result(
            "sites.signIn",
            "sites.signInResult",
            &success(),
            now,
            |_| true,
        );
        s.oauth_result(
            "sites.signIn",
            "sites.signInResult",
            &success(),
            now,
            |_| panic!(),
        );
        s.oauth_tick(now + POLL);
        assert_eq!(s.next_command().unwrap().0, "sites.list");
        s.reply("error", &Value::Null);
        s.oauth_tick(now + POLL * 2);
        assert_eq!(s.next_command().unwrap().0, "sites.list");
        let mut site = s.site.clone();
        site["signingIn"] = json!(false);
        site["signedIn"] = json!(true);
        s.reply("sites.listResult", &json!({"sites":[site]}));
        assert_eq!(s.next_command().unwrap().0, "sites.test");
        s.reply("sites.result", &json!({"ok":true}));
        assert!(!s.modal());
        assert_eq!(s.next_command().unwrap().0, "sites.browse");
    }

    #[test]
    fn expiry_consumes_ownership_and_allows_a_fresh_attempt() {
        let mut s = setup(false);
        start(&mut s);
        let now = Instant::now();
        s.oauth_result(
            "sites.signIn",
            "sites.signInResult",
            &success(),
            now,
            |_| true,
        );
        s.oauth_tick(now + LIFETIME);
        assert_eq!(s.next_command(), Some(cancel()));
        s.reply("sites.result", &json!({"ok":true}));
        assert!(s.oauth_deadline().is_none());
        start(&mut s);
    }

    #[test]
    fn terminal_push_revokes_cancel_even_if_another_attempt_starts() {
        let mut s = setup(false);
        start(&mut s);
        s.oauth_result(
            "sites.signIn",
            "sites.signInResult",
            &success(),
            Instant::now(),
            |_| true,
        );
        s.site["signingIn"] = json!(false);
        s.oauth_changed();
        s.site["signingIn"] = json!(true);
        s.oauth_dismiss();
        assert!(s.next_command().is_none());
    }

    #[test]
    fn absent_or_malformed_sessions_never_cancel_by_remote_id() {
        for session in [
            Value::Null,
            json!(""),
            json!("123"),
            json!("z".repeat(32)),
            json!(17),
        ] {
            for dismissed in [false, true] {
                let mut s = setup(false);
                start(&mut s);
                if dismissed {
                    s.oauth_dismiss();
                }
                let mut reply = success();
                if session.is_null() {
                    reply.as_object_mut().unwrap().remove("sessionId");
                } else {
                    reply["sessionId"] = session.clone();
                }
                s.oauth_result(
                    "sites.signIn",
                    "sites.signInResult",
                    &reply,
                    Instant::now(),
                    |_| true,
                );
                s.oauth_dismiss();
                assert!(s.next_command().is_none());
            }
        }
    }

    #[test]
    fn stale_cancel_ack_does_not_clear_a_replacement_listener() {
        let mut s = setup(false);
        start(&mut s);
        s.oauth_result(
            "sites.signIn",
            "sites.signInResult",
            &success(),
            Instant::now(),
            |_| true,
        );
        assert_eq!(s.action("sites.cancel"), Some(cancel()));
        let mut replacement = s.site.clone();
        replacement["signingIn"] = json!(true);
        s.reply("sites.changed", &json!({"sites":[replacement]}));
        s.reply("sites.result", &json!({"ok":true}));
        assert_eq!(s.site["signingIn"], true);
        assert!(s.action("sites.stopSignIn").is_none());
    }

    #[test]
    fn pasted_revision_invalidates_both_panes_and_review_before_testing() {
        let mut s = setup(true);
        s.sites.push(s.site.clone());
        s.set_field("token", "fixture");
        assert_eq!(s.action("sites.submit").unwrap().0, "sites.signIn");
        s.second.site = json!({"id":"b"});
        s.local.ready = true;
        s.remote.ready = true;
        s.remote.path = "/private".into();
        s.remote.items.push(json!({"name":"old"}));
        s.local.picked.insert(0);
        s.ask(
            "Old review",
            vec![],
            "Delete",
            "sites.delete",
            json!({"id":"a"}),
        );
        s.dialog = Dialog::SignIn;
        s.push("sites.delete", json!({"id":"a"}));
        s.reply(
            "sites.signInResult",
            &json!({"ok":true,"site":{
                "id":"a","signedIn":true,"authorizationRevision":REVISION,
                "revision":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
            }}),
        );
        assert_eq!(s.site["authorizationRevision"], REVISION);
        assert_eq!(s.sites[0]["authorizationRevision"], REVISION);
        assert_eq!(s.site["revision"], "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
        assert_eq!(s.sites[0]["revision"], s.site["revision"]);
        assert!(!s.local.ready && !s.remote.ready && !s.has_second());
        assert!(s.remote.items.is_empty() && s.local.picked.is_empty());
        assert!(s.confirm.is_none());
        assert_eq!(s.next_command().unwrap().0, "sites.test");
        s.reply("sites.result", &json!({"ok":true}));
        let (k, body) = s.next_command().unwrap();
        assert_eq!(k, "sites.browse");
        assert_eq!(body["path"], "");
    }

    #[test]
    fn browser_revision_push_beats_a_stale_in_flight_poll() {
        let mut s = setup(false);
        start(&mut s);
        let now = Instant::now();
        s.oauth_result(
            "sites.signIn",
            "sites.signInResult",
            &success(),
            now,
            |_| true,
        );
        s.oauth_tick(now + POLL);
        assert_eq!(s.next_command().unwrap().0, "sites.list");
        let old = s.site.clone();
        let mut current = old.clone();
        current["authorizationRevision"] = json!(REVISION);
        current["revision"] = json!("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb");
        current["signedIn"] = json!(true);
        current["signingIn"] = json!(true);
        s.reply("sites.changed", &json!({"sites":[current]}));
        s.reply("sites.listResult", &json!({"sites":[old]}));
        assert_eq!(s.site["authorizationRevision"], REVISION);
        assert_eq!(s.site["revision"], current["revision"]);
        assert!(s.next_command().is_none());
        current["signingIn"] = json!(false);
        s.reply("sites.changed", &json!({"sites":[current]}));
        assert_eq!(s.next_command().unwrap().0, "sites.test");
    }

    #[test]
    fn new_revision_push_survives_a_stale_paste_reply() {
        let mut s = setup(true);
        s.set_field("token", "fixture");
        s.action("sites.submit");
        let mut current = s.site.clone();
        current["authorizationRevision"] = json!(REVISION);
        current["signedIn"] = json!(true);
        s.reply("sites.changed", &json!({"sites":[current]}));
        assert!(matches!(s.oauth, OAuth::Pasting { .. }));
        s.reply(
            "sites.signInResult",
            &json!({"ok":true,"site":{
                "id":"a","signedIn":true,"authorizationRevision":"33333333333333334444444444444444"
            }}),
        );
        assert_eq!(s.site["authorizationRevision"], REVISION);
        assert!(s.next_command().is_none());
    }
}
