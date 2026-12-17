//! Transfer bar actions. The Host owns execution; a local shell action is never IPC.
use super::*;

mod unix;
#[cfg(unix)]
use unix::shell;

#[derive(Default)]
pub(super) struct Activity {
    visit: Option<Visit>,
    opening: Option<(Value, bool)>,
    refresh: Option<String>,
    bulk: VecDeque<(&'static str, String)>,
}

struct Visit {
    batch: Value,
    endpoint: Value,
    path: String,
    select: Option<String>,
    fix: bool,
}

type Button = (&'static str, &'static str);
const BULK: [Button; 4] = [
    ("pause", "Pause all"),
    ("resume", "Resume all"),
    ("retry", "Retry all"),
    ("clear", "Clear done"),
];

fn eligible(op: &str, t: &Value) -> bool {
    !text(t, "id").trim().is_empty()
        && match op {
            "pause" => t["state"] == "running",
            // Don't override the user's scheduled start, or resume a failed batch.
            "resume" => t["state"] == "paused" && t["waitsForSchedule"] != true,
            "retry" => t["state"] == "failed" && num(t, "filesFailed") > 0,
            "clear" => matches!(text(t, "state"), "done" | "canceled"),
            _ => false,
        }
}

fn signature(t: &Value) -> Value {
    json!([
        t["state"],
        t["files"],
        t["filesDone"],
        t["filesSkipped"],
        t["filesFailed"],
        t["filesStopped"],
        t["filesRunning"]
    ])
}

// Trust and OAuth sign-in can change during a repair (which bumps revision),
// but the account, address, TLS mode and roots cannot.
fn visit_endpoint(site: &Value, problem: Option<&str>) -> Value {
    let mut site = site.clone();
    if let Some(m) = site.as_object_mut()
        && let Some(problem) = problem
    {
        m.remove("revision");
        match problem {
            "hostKeyChanged" | "hostKeyNotAccepted" => {
                m.remove("hostKeys");
            }
            "certificateNotTrusted" => {
                m.remove("trustedCertificates");
            }
            "signInNeeded" => {
                m.remove("authorizationRevision");
            }
            _ => {}
        }
    }
    identity(&site)
}

fn fixable(t: &Value, site: &Value) -> bool {
    t["state"] == "failed"
        && t["direction"] != "between" // The DTO doesn't say which endpoint failed.
        && match text(t, "problem") {
            "hostKeyChanged" | "hostKeyNotAccepted" => site["kind"] == "sftp",
            "certificateNotTrusted" => true,
            "signInNeeded" => has(site, "signIn"),
            _ => false,
        }
}

fn ready(t: &Value, site: &Value) -> bool {
    fixable(t, site)
        && match text(t, "problem") {
            "hostKeyChanged" | "hostKeyNotAccepted" => !rows(site, "hostKeys").is_empty(),
            "certificateNotTrusted" => !rows(site, "trustedCertificates").is_empty(),
            "signInNeeded" => site["signedIn"] == true && site["signingIn"] != true,
            _ => false,
        }
}

fn picked(t: &Value) -> Option<&str> {
    match rows(t, "picked") {
        [one] if t["pickedCount"] == 1 => one.as_str().filter(|n| leaf(n)),
        _ => None,
    }
}

fn relative(f: &Value, target: bool) -> Option<&str> {
    let path = if target && !f["target"].is_null() {
        f["target"].as_str()?
    } else {
        f["path"].as_str()?
    };
    path.split('/').all(leaf).then_some(path)
}

fn remote_target(t: &Value, f: Option<&Value>) -> Option<(String, Option<String>)> {
    let root = text(t, "remoteFolder").trim_end_matches('/');
    if !root.is_empty() && !root.strip_prefix('/')?.split('/').all(leaf) {
        return None;
    }
    let root = if root.is_empty() { "/" } else { root };
    let Some(f) = f else {
        return Some((root.into(), picked(t).map(str::to_owned)));
    };
    // Between-remotes rows show the source site, so use the source path there.
    let path = relative(f, t["direction"] == "upload")?;
    Some(match path.rsplit_once('/') {
        Some((parent, n)) => (join(root, parent), Some(n.into())),
        None => (root.into(), Some(path.into())),
    })
}

pub(super) fn component(n: &str) -> bool {
    let stem = n
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    leaf(n)
        && !n.ends_with([' ', '.'])
        && !n.contains([':', '*', '?', '"', '<', '>', '|'])
        && !n.chars().any(|c| {
            c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        && !matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        )
        && !["COM", "LPT"].iter().any(|p| {
            stem.strip_prefix(*p)
                .is_some_and(|s| s.chars().count() == 1 && "0123456789¹²³".contains(s))
        })
}

fn local_root(t: &Value, unix: bool) -> Option<String> {
    if unix {
        let base = text(t, "localFolder");
        if base.starts_with("//") {
            return None;
        }
        let root = if base == "/" {
            base
        } else {
            base.strip_suffix('/').unwrap_or(base)
        };
        return unix::valid(root).then(|| root.to_owned());
    }
    let base = text(t, "localFolder").replace('/', "\\");
    let bytes = base.as_bytes();
    if !bytes.first()?.is_ascii_alphabetic() || bytes.get(1..3)? != b":\\" {
        return None;
    }
    let tail = base[3..].trim_end_matches('\\');
    (tail.is_empty() || tail.split('\\').all(component)).then_some(base)
}

fn can_open(t: &Value, f: Option<&Value>, unix: bool) -> bool {
    if unix {
        return matches!(text(t, "direction"), "download" | "upload")
            && t["state"] == "done"
            && num(t, "filesDone") > 0
            && f.is_none_or(|item| item["state"] == "done");
    }
    match text(t, "direction") {
        "upload" => true,
        "download" => match f {
            Some(f) => matches!(text(f, "state"), "done" | "skipped"),
            None => num(t, "filesDone") > 0 || num(t, "filesSkipped") > 0,
        },
        _ => false,
    }
}

fn local_target(t: &Value, f: Option<&Value>, files: &[Value], unix: bool) -> Option<String> {
    let base = local_root(t, unix)?;
    if unix && t["pickedCount"] == 1 && !picked(t).is_some_and(component) {
        return None;
    }
    let download = t["direction"] == "download";
    let part = if let Some(f) = f {
        relative(f, download)?
    } else if let Some(n) = picked(t) {
        if !download {
            n
        } else {
            // Keep both can rename the selected file. Never guess the original name.
            let Some(item) = files.iter().find(|v| {
                can_open(t, Some(v), unix) && text(v, "path").split('/').next() == Some(n)
            }) else {
                return (!unix || files.is_empty()).then_some(base);
            };
            let target = relative(item, true)?;
            if unix && !target.split('/').all(component) {
                return None;
            }
            target.split('/').next()?
        }
    } else {
        return Some(base);
    };
    if unix {
        return part.split('/').all(component).then(|| join(&base, part));
    }
    part.split('/').all(component).then(|| {
        format!(
            "{}\\{}",
            base.trim_end_matches('\\'),
            part.replace('/', "\\")
        )
    })
}

impl Sites {
    pub(super) fn bulk_actions(&self) -> Vec<Button> {
        BULK.into_iter()
            .filter(|(op, _)| self.transfers.iter().any(|t| eligible(op, t)))
            .collect()
    }

    fn activity_local(&self) -> bool {
        self.local_allowed() && self.hello["serverUrl"].is_null()
    }

    fn unix_host(&self) -> bool {
        self.hello["hostKind"] == "linux"
    }

    pub(super) fn activity_actions(&self, t: &Value, f: Option<&Value>) -> Vec<Button> {
        let mut out = Vec::new();
        if text(t, "id").trim().is_empty()
            || !matches!(text(t, "direction"), "upload" | "download" | "between")
        {
            return out;
        }
        if self.activity_local()
            && can_open(t, f, self.unix_host())
            && local_target(t, f, &[], self.unix_host()).is_some()
        {
            out.extend([("open", "Open"), ("reveal", "Open folder")]);
        }
        if let Some(site) = self
            .sites
            .iter()
            .find(|v| v["id"] == t["siteId"] && !text(v, "id").is_empty())
            && remote_target(t, f).is_some()
        {
            out.push(("show", "Show on remote"));
            if f.is_none() && fixable(t, site) {
                out.push(("fix", "Fix"));
            }
        }
        out
    }

    pub(super) fn activity_action(&mut self, id: &str) -> bool {
        if id == "cancel" {
            self.activity.visit = None;
            self.activity.opening = None;
            return false;
        }
        if self.modal() {
            return self.activity_confirm(id);
        }
        if !matches!(id, "refresh" | "next") {
            self.activity.visit = None;
        }
        if !self.expanded || !self.enabled() || self.pending.is_some() {
            return false;
        }
        if let Some(op) = id.strip_prefix("bulk:") {
            if let Some((_, label)) = self.bulk_actions().into_iter().find(|(k, _)| *k == op) {
                let ids: Vec<_> = self
                    .transfers
                    .iter()
                    .filter(|t| eligible(op, t))
                    .map(|t| text(t, "id").to_owned())
                    .collect();
                self.ask(&format!("{label}?"), vec![
                    format!("{} transfers across all remotes.", ids.len()),
                    match op {
                        "clear" => "Only completed and canceled history is removed. Files stay in place.",
                        "resume" => "Transfers waiting for a schedule stay paused.",
                        "retry" => "Retry failed files. Stopped files stay stopped.",
                        _ => "Pause running transfers.",
                    }.into(),
                ], label, "activity", json!({"bulk":op,"ids":ids}));
            }
            return true;
        }
        let mut parts = id.splitn(3, ':');
        let (Some(row), Some(op), Some(arg)) = (parts.next(), parts.next(), parts.next()) else {
            return false;
        };
        if !matches!(op, "open" | "reveal" | "show" | "fix") || !matches!(row, "batch" | "file") {
            return false;
        }
        let batch = if row == "file" {
            self.detail.as_str()
        } else {
            arg
        };
        let Some(t) = self.transfers.iter().find(|t| t["id"] == batch).cloned() else {
            return true;
        };
        let f = if row == "file" {
            let Some(f) = self.shown_file(arg) else {
                return true;
            };
            Some(f.clone())
        } else {
            None
        };
        if !self
            .activity_actions(&t, f.as_ref())
            .iter()
            .any(|(k, _)| *k == op)
        {
            return true;
        }
        if matches!(op, "show" | "fix") {
            let (path, select) = remote_target(&t, f.as_ref()).unwrap();
            let fix = op == "fix";
            self.check_endpoint(text(&t, "siteId"));
            if let Some(site) = &self.opening {
                let endpoint = visit_endpoint(site, fix.then(|| text(&t, "problem")));
                self.activity.visit = Some(Visit {
                    batch: t,
                    endpoint,
                    path,
                    select,
                    fix,
                });
            }
        } else if f.is_none() && t["direction"] == "download" && picked(&t).is_some() {
            self.push("sites.transfer.get", json!({"id":t["id"]}));
            self.activity.opening = Some((t, op == "reveal"));
        } else {
            self.review_open(&t, f.as_ref(), &[], op == "reveal");
        }
        true
    }

    fn review_open(&mut self, t: &Value, file: Option<&Value>, files: &[Value], reveal: bool) {
        let Some(path) = local_target(t, file, files, self.unix_host()) else {
            self.notice = "Cannot open that path on this PC.".into();
            return;
        };
        let label = if reveal { "Open folder" } else { "Open" };
        self.ask(
            &format!("{label} on this PC?"),
            vec![
                path.clone(),
                if reveal {
                    "Show this location in the file manager."
                } else {
                    "Opening a file can run a program. Only open files you trust."
                }
                .into(),
            ],
            label,
            "activity",
            json!({"batch":t,"path":path,"reveal":reveal}),
        );
    }

    fn activity_confirm(&mut self, id: &str) -> bool {
        if id != "confirm"
            || self.dialog != Dialog::Confirm
            || !self.confirm.as_ref().is_some_and(|c| c.cmd.0 == "activity")
        {
            return false;
        }
        if self.page != self.last_page || self.pending.is_some() || !self.enabled() {
            return true;
        }
        let b = self.confirm.take().unwrap().cmd.1;
        self.reset_dialog();
        if let Some((op, _)) = BULK.into_iter().find(|(op, _)| b["bulk"] == *op) {
            self.activity.bulk = rows(&b, "ids")
                .iter()
                .filter_map(Value::as_str)
                .map(|id| (op, id.to_owned()))
                .collect();
            self.push("sites.transfer.list", json!({}));
            return true;
        }
        let old = &b["batch"];
        let Some(t) = self.transfers.iter().find(|t| same_batch(old, t)) else {
            self.notice = "Transfer changed. Review it again.".into();
            return true;
        };
        if b["retry"] == true {
            if t["problem"] == old["problem"]
                && ready(t, &self.site)
                && identity(&self.site) == b["endpoint"]
                && self.site["id"] == t["siteId"]
            {
                self.filter_action("tab:running");
                self.push("sites.transfer.retry", json!({"id":old["id"]}));
            } else {
                self.notice = "Remote or transfer changed. Review it again.".into();
            }
        } else if self.activity_local()
            && can_open(t, None, self.unix_host())
            && self.unix_host() == text(&b, "path").starts_with('/')
            && !shell(
                text(&b, "path"),
                b["reveal"] == true,
                t["direction"] == "download",
            )
        {
            self.notice =
                "Could not safely open this location. Check the file in your file manager.".into();
        }
        true
    }

    // Called just before next_command pops the next request. A push can invalidate
    // a queued bulk target; never send an empty id (Host clear would remove failures).
    pub(super) fn activity_next(&mut self) {
        if self.pending.is_some() || !self.enabled() || self.modal() || !self.queue.is_empty() {
            return;
        }
        while let Some((op, id)) = self.activity.bulk.pop_front() {
            if self
                .transfers
                .iter()
                .any(|t| t["id"] == id && eligible(op, t))
            {
                self.push(&format!("sites.transfer.{op}"), json!({"id":id}));
                return;
            }
        }
        if self.expanded
            && let Some(id) = self.activity.refresh.take()
            && !id.is_empty()
            && id == self.detail
        {
            self.push("sites.transfer.get", json!({"id":id}));
        }
    }

    // Wrap the existing reply handler so it remains the sole owner of browse,
    // trust, sign-in and list validation. No new wire fields or secret snapshots.
    pub fn reply(&mut self, kind: &str, body: &Value) {
        let event = matches!(kind, "sites.changed" | "sites.transfer.changed");
        let cmd = self.pending.as_ref().map(|(k, _)| k.as_str()).unwrap_or("");
        let list = cmd == "sites.list" && !event;
        let browse = cmd == "sites.browse" && !event;
        let get = cmd == "sites.transfer.get" && !event;
        let loaded = get
            && kind == "sites.transfer.result"
            && body["ok"] == true
            && self
                .pending
                .as_ref()
                .is_some_and(|(_, req)| req["id"] == body["transfer"]["id"]);
        let update = kind == "sites.transfer.changed"
            || (cmd == "sites.transfer.list" && kind == "sites.transfer.listResult");
        let before = update.then(|| self.detail_signature());
        let reading = (kind == "sites.transfer.changed" && cmd == "sites.transfer.get")
            .then(|| text(&self.pending.as_ref().unwrap().1, "id").to_owned());
        let signing_in = self.dialog == Dialog::SignIn
            && self
                .activity
                .visit
                .as_ref()
                .is_some_and(|v| v.fix && text(&v.batch, "problem") == "signInNeeded");
        if !event && (kind == "error" || body["ok"] == false || cmd == "obsolete") {
            self.activity.bulk.clear();
            self.activity.opening = None;
            if !signing_in
                && (!browse
                    || !matches!(
                        text(body, "problem"),
                        "hostKeyChanged"
                            | "hostKeyNotAccepted"
                            | "certificateNotTrusted"
                            | "signInNeeded"
                    ))
            {
                self.activity.visit = None;
            }
        }
        if get && let Some((t, reveal)) = self.activity.opening.take() {
            self.pending = None;
            if self.enabled()
                && self.activity_local()
                && kind == "sites.transfer.result"
                && body["ok"] == true
                && same_batch(&t, &body["transfer"])
                && can_open(&body["transfer"], None, self.unix_host())
                && self.transfers.iter().any(|v| same_batch(&t, v))
            {
                self.review_open(&t, None, rows(body, "items"), reveal);
            } else {
                self.notice = "Transfer changed. Review it again.".into();
            }
            return;
        }
        if loaded
            && !self
                .transfers
                .iter()
                .any(|t| t["id"] == body["transfer"]["id"])
        {
            self.pending = None;
            self.activity.refresh = None;
            return;
        }
        // OAuth's clear_authorized_panes resets self.activity when sign-in updates
        // authorizationRevision; preserve an active signInNeeded repair while
        // sign-in continues or finishes its connection test on the same endpoint.
        let oauth_tested = cmd == "sites.test" && kind == "sites.result" && body["ok"] == true;
        let oauth_repair = signing_in.then(|| self.activity.visit.take()).flatten();
        self.reply_inner(kind, body);
        if !self.enabled() {
            self.activity = Activity::default();
            return;
        }
        if let Some(visit) = oauth_repair
            && self.activity.visit.is_none()
            && visit_endpoint(&self.site, Some("signInNeeded")) == visit.endpoint
            && (self.dialog == Dialog::SignIn || oauth_tested)
        {
            self.activity.visit = Some(visit);
        }
        if let Some(old) = before
            && old != self.detail_signature()
            && !self.detail.is_empty()
        {
            self.activity.refresh = Some(self.detail.clone());
        }
        if let Some(id) = reading
            && self.activity.opening.is_none()
        {
            self.activity.refresh = Some(id);
        }
        // A push while get was in flight may already have superseded it. Only
        // follow up on a push, not on a get that is newer than the cached list.
        if loaded
            && self.detail == body["transfer"]["id"]
            && self.detail_signature() == Some(signature(&body["transfer"]))
        {
            self.activity.refresh = None;
        }
        if let Some(visit) = &self.activity.visit {
            if list {
                let problem = visit.fix.then(|| text(&visit.batch, "problem"));
                if kind != "sites.listResult"
                    || visit_endpoint(&self.site, problem) != visit.endpoint
                {
                    self.activity.visit = None;
                } else if let Some((_, b)) = self
                    .queue
                    .iter_mut()
                    .find(|(k, b)| k == "sites.browse" && b["id"] == visit.batch["siteId"])
                {
                    b["path"] = json!(visit.path);
                    b["refresh"] = json!(true);
                }
            } else if browse && kind == "sites.browseResult" && body["ok"] == true {
                self.finish_visit();
            }
        }
    }

    fn detail_signature(&self) -> Option<Value> {
        self.transfers
            .iter()
            .find(|t| t["id"] == self.detail)
            .map(signature)
    }

    fn finish_visit(&mut self) {
        let Some(v) = self.activity.visit.take() else {
            return;
        };
        let problem = v.fix.then(|| text(&v.batch, "problem"));
        if !self.remote.ready || visit_endpoint(&self.site, problem) != v.endpoint {
            return;
        }
        if v.fix {
            self.expanded = true;
            self.filter_action("tab:failed");
            // SiteTransfers binds the batch to its original authorization.
            // The browser may return under a different account and the
            // transfer summary cannot prove continuity with that binding.
            if problem == Some("signInNeeded") {
                self.notice = "Review the signed-in remote and start a new transfer.".into();
                return;
            }
            if let Some(t) = self.transfers.iter().find(|t| same_batch(&v.batch, t))
                && t["problem"] == v.batch["problem"]
                && ready(t, &self.site)
            {
                self.ask(
                    "Remote available. Retry transfer?",
                    vec![
                        self.batch_route(t, true),
                        format!("Batch {}", text(t, "id")),
                    ],
                    "Retry",
                    "activity",
                    json!({"retry":true,"batch":t,"endpoint":identity(&self.site)}),
                );
            } else {
                self.notice = "Check the remote and transfer before retrying.".into();
            }
        } else if self.remote.path.trim_end_matches('/') == v.path.trim_end_matches('/') {
            self.expanded = false;
            self.filter_action("filter:all");
            if let Some(n) = &v.select {
                if let Some(i) = self.remote.items.iter().position(|f| name(f) == n) {
                    self.remote.picked.insert(i);
                    self.remote.scroll = i;
                } else if self.remote.items.len() < self.remote.total
                    && !self.remote.listing.is_empty()
                {
                    self.activity.visit = Some(v);
                    self.pane_action("more");
                } else {
                    self.notice = format!("{n} is no longer in this folder.");
                }
            }
        }
    }
}

fn same_batch(a: &Value, b: &Value) -> bool {
    !text(a, "id").is_empty()
        && [
            "id",
            "createdAt",
            "siteId",
            "direction",
            "localFolder",
            "remoteFolder",
            "targetSiteId",
            "targetFolder",
            "picked",
            "pickedCount",
        ]
        .iter()
        .all(|k| a[*k] == b[*k])
}

#[cfg(windows)]
fn shell(path: &str, reveal: bool, downloaded: bool) -> bool {
    use std::os::windows::fs::MetadataExt;
    use windows::{
        Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
        core::{HSTRING, w},
    };
    let p = Path::new(path);
    if !p.is_absolute()
        || p.ancestors().any(|part| {
            !std::fs::symlink_metadata(part).is_ok_and(|m| m.file_attributes() & 0x400 == 0)
        })
    {
        return false;
    }
    if p.is_file() && reveal {
        let Some(root) = std::env::var_os("SystemRoot") else {
            return false;
        };
        return std::process::Command::new(Path::new(&root).join("explorer.exe"))
            .arg("/select,")
            .arg(p)
            .spawn()
            .is_ok();
    }
    if p.is_file() && downloaded {
        // Preserve existing zone metadata. Do not launch if the disk cannot
        // retain an Internet mark or an existing mark would be less restrictive.
        let zone = format!("{path}:Zone.Identifier");
        if let Ok(mark) = std::fs::read_to_string(&zone) {
            if !mark.starts_with("[ZoneTransfer]\r\nZoneId=3\r\n")
                && !mark.starts_with("[ZoneTransfer]\r\nZoneId=4\r\n")
            {
                return false;
            }
        } else {
            use std::io::Write;
            if std::fs::File::create_new(zone)
                .and_then(|mut f| f.write_all(b"[ZoneTransfer]\r\nZoneId=3\r\n"))
                .is_err()
            {
                return false;
            }
        }
    }
    if !p.is_file() && !p.is_dir() {
        return false;
    }
    let file = HSTRING::from(path);
    let result = unsafe { ShellExecuteW(None, w!("open"), &file, None, None, SW_SHOWNORMAL) };
    result.0 as isize > 32
}

#[cfg(not(any(windows, unix)))]
fn shell(_: &str, _: bool, _: bool) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Sites {
        Sites {
            visible: true,
            expanded: true,
            hello: json!({"hostKind":"windows","capabilities":["sites","folderPicker"]}),
            sites: vec![json!({"id":"storage","kind":"sftp","host":"storage.example","port":22})],
            transfers: vec![json!({"id":"job","siteId":"storage","direction":"download",
                "localFolder":"C:\\Inbox","remoteFolder":"/docs","state":"done",
                "files":1,"filesDone":1,"pickedCount":1,"picked":["a.txt"]})],
            ..Sites::default()
        }
    }

    #[test]
    fn local_actions_require_local_host_and_landed_file() {
        let mut s = fixture();
        let mut t = s.transfers[0].clone();
        let open = |s: &Sites, t: &Value| s.activity_actions(t, None).contains(&("open", "Open"));
        assert!(open(&s, &t));
        s.hello["managed"] = json!(true);
        assert!(!open(&s, &t));
        s.hello["managed"] = json!(false);
        t["direction"] = json!("between");
        assert!(!open(&s, &t));
        t["direction"] = json!("download");
        t["filesDone"] = json!(0);
        assert!(!open(&s, &t));
        t["direction"] = json!("upload");
        assert!(open(&s, &t));
        for path in [
            "../other",
            "/absolute",
            "dir\\escape",
            "safe/CON.txt",
            "x:stream",
            "x./file",
        ] {
            assert!(local_target(&t, Some(&json!({"path":path})), &[], false).is_none());
        }
        t["localFolder"] = json!(r"\\server\share");
        assert!(!open(&s, &t));
    }

    #[cfg(unix)]
    #[test]
    fn unix_review_requires_a_local_host_and_can_be_canceled() {
        let mut s = fixture();
        s.hello["hostKind"] = json!("linux");
        s.transfers[0]["localFolder"] = json!("/home/me");
        let t = s.transfers[0].clone();
        let f = json!({"state":"done","path":"a.txt","target":"a (1).txt"});
        s.hello["managed"] = json!(true);
        assert!(
            !s.activity_actions(&t, Some(&f))
                .iter()
                .any(|(op, _)| matches!(*op, "open" | "reveal"))
        );
        s.hello["managed"] = json!(false);
        assert!(s.activity_action("batch:reveal:job"));
        assert_eq!(s.next_command().unwrap().0, "sites.transfer.get");
        s.reply(
            "sites.transfer.result",
            &json!({"ok":true,"transfer":t,"items":[f]}),
        );
        let review = s.confirm.as_ref().unwrap();
        assert_eq!(review.lines[0], "/home/me/a (1).txt");
        assert!(review.cmd.1["reveal"] == true);
        assert!(!s.activity_action("cancel"));
        assert!(s.next_command().is_none());
    }

    #[test]
    fn single_download_reads_keep_both_target_before_review() {
        let mut s = fixture();
        let t = s.transfers[0].clone();
        assert!(s.activity_action("batch:open:job"));
        assert_eq!(s.next_command().unwrap().0, "sites.transfer.get");
        let f = json!({"path":"a.txt","target":"a (1).txt","state":"done"});
        s.reply(
            "sites.transfer.result",
            &json!({"ok":true,"transfer":t,"items":[f]}),
        );
        assert_eq!(s.confirm.unwrap().lines[0], r"C:\Inbox\a (1).txt");
        assert_eq!(remote_target(&t, Some(&f)).unwrap().1.unwrap(), "a.txt");
        let upload = json!({"direction":"upload","remoteFolder":"/photos"});
        let nested = json!({"path":"d/a","target":"d/b"});
        assert_eq!(
            remote_target(&upload, Some(&nested)),
            Some(("/photos/d".into(), Some("b".into())))
        );
    }

    #[test]
    fn clear_done_rechecks_snapshot_and_never_sends_empty_or_failed_ids() {
        let mut s = fixture();
        s.transfers.extend([
            json!({"id":"","state":"done"}),
            json!({"id":"keep","state":"failed","filesFailed":1}),
            json!({"id":"changed","state":"done"}),
            json!({"id":"cancel","state":"canceled"}),
        ]);
        assert!(s.activity_action("bulk:clear"));
        s.last_page = 0;
        assert!(s.activity_action("confirm"));
        assert_eq!(s.next_command().unwrap().0, "sites.transfer.list");
        s.transfers[3]["state"] = json!("failed");
        let snapshot = json!({"transfers":s.transfers});
        s.reply("sites.transfer.listResult", &snapshot);
        s.activity_next();
        assert_eq!(
            s.next_command(),
            Some(("sites.transfer.clear".into(), json!({"id":"job"})))
        );
        s.reply("sites.transfer.result", &json!({"ok":true}));
        assert_eq!(s.next_command().unwrap().0, "sites.transfer.list");
        s.reply("sites.transfer.listResult", &snapshot);
        s.activity_next();
        assert_eq!(
            s.next_command(),
            Some(("sites.transfer.clear".into(), json!({"id":"cancel"})))
        );
        assert!(!eligible(
            "resume",
            &json!({"id":"x","state":"paused","waitsForSchedule":true})
        ));
        assert!(!eligible(
            "retry",
            &json!({"id":"x","state":"failed","filesFailed":0})
        ));
        assert!(eligible("retry", &s.transfers[2]));
    }

    #[test]
    fn show_validates_endpoint_then_selects_nested_file() {
        let mut s = fixture();
        s.detail = "job".into();
        s.files = vec![json!({"path":"d/a.txt","state":"done"})];
        assert!(s.activity_action("file:show:0"));
        assert_eq!(s.next_command().unwrap().0, "sites.list");
        let list = json!({"sites":s.sites});
        s.reply("sites.listResult", &list);
        assert_eq!(s.next_command().unwrap().1["path"], "/docs/d");
        s.reply(
            "sites.browseResult",
            &json!({"ok":true,"path":"/docs/d","items":[{"name":"a.txt"}],"total":1}),
        );
        assert!(s.remote.picked.contains(&0));
        assert!(!s.expanded);
    }

    #[test]
    fn repair_requires_readiness_and_cannot_retry_changed_endpoint() {
        let mut s = fixture();
        s.site = s.sites[0].clone();
        s.transfers[0]["state"] = json!("failed");
        s.transfers[0]["problem"] = json!("hostKeyChanged");
        assert!(!ready(&s.transfers[0], &s.site));
        s.site["hostKeys"] = json!(["accepted"]);
        s.remote.ready = true;
        s.activity.visit = Some(Visit {
            batch: s.transfers[0].clone(),
            endpoint: visit_endpoint(&s.site, Some("hostKeyChanged")),
            path: "/docs".into(),
            select: None,
            fix: true,
        });
        s.finish_visit();
        assert!(s.confirm.is_some());
        s.site["host"] = json!("other.example");
        s.last_page = 0;
        assert!(s.activity_action("confirm"));
        assert!(s.next_command().is_none());
    }

    #[test]
    fn fix_supports_host_key_not_accepted_and_oauth_sign_in_return() {
        let mut s = fixture();
        s.sites[0]["revision"] = json!("11111111111111111111111111111111");
        s.transfers[0]["state"] = json!("failed");
        s.transfers[0]["problem"] = json!("hostKeyNotAccepted");
        assert!(
            s.activity_actions(&s.transfers[0], None)
                .contains(&("fix", "Fix"))
        );
        assert!(s.activity_action("batch:fix:job"));
        assert_eq!(s.next_command().unwrap().0, "sites.list");
        s.reply("sites.listResult", &json!({"sites":s.sites}));
        assert_eq!(s.next_command().unwrap().0, "sites.browse");
        s.reply(
            "sites.browseResult",
            &json!({
                "ok":false,
                "problem":"hostKeyNotAccepted",
                "offeredKeys":[{"fingerprint":"SHA256:test","entry":"ssh-ed25519 AAAA"}]
            }),
        );
        s.queue.clear();
        s.reset_dialog();
        s.sites[0]["revision"] = json!("22222222222222222222222222222222");
        s.sites[0]["hostKeys"] = json!(["ssh-ed25519 AAAA"]);
        s.site = Value::Null;
        s.opening = Some(s.sites[0].clone());
        s.push("sites.list", json!({}));
        assert_eq!(s.next_command().unwrap().0, "sites.list");
        s.reply("sites.listResult", &json!({"sites":s.sites}));
        assert_eq!(s.next_command().unwrap().0, "sites.browse");
        s.reply(
            "sites.browseResult",
            &json!({"ok":true,"path":"/docs","items":[],"total":0}),
        );
        while let Some((cmd, _)) = s.next_command() {
            match cmd.as_str() {
                "sites.transfer.list" => s.reply(
                    "sites.transfer.listResult",
                    &json!({"transfers":s.transfers}),
                ),
                "sites.remember" => s.reply("sites.result", &json!({"ok":true,"site":s.sites[0]})),
                other => panic!("unexpected command {other}"),
            }
        }
        assert!(s.confirm.is_some());
        s.last_page = 0;
        assert!(s.activity_action("confirm"));
        assert_eq!(
            s.next_command(),
            Some(("sites.transfer.retry".into(), json!({"id":"job"})))
        );

        let mut o = Sites {
            visible: true,
            expanded: true,
            hello: json!({"hostKind":"windows","capabilities":["sites"]}),
            sites: vec![json!({
                "id":"drive","name":"Drive","kind":"drive",
                "revision":"11111111111111111111111111111111",
                "authorizationRevision":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                "capabilities":["signIn"],"signedIn":false,"signingIn":false
            })],
            transfers: vec![json!({
                "id":"o1","siteId":"drive","siteName":"Drive","direction":"download",
                "localFolder":"C:\\Inbox","remoteFolder":"/docs","state":"failed",
                "problem":"signInNeeded","files":1,"filesFailed":1
            })],
            ..Sites::default()
        };
        assert!(o.activity_action("batch:fix:o1"));
        assert_eq!(o.next_command().unwrap().0, "sites.list");
        o.reply("sites.listResult", &json!({"sites":o.sites}));
        assert_eq!(o.next_command().unwrap().0, "sites.browse");
        o.reply(
            "sites.browseResult",
            &json!({"ok":false,"problem":"signInNeeded"}),
        );
        assert!(o.dialog == Dialog::SignIn);
        o.pending = Some(("obsolete".into(), Value::Null));
        o.reply("sites.listResult", &json!({"sites":o.sites}));
        o.sites[0]["revision"] = json!("22222222222222222222222222222222");
        o.sites[0]["authorizationRevision"] = json!("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb");
        o.sites[0]["signedIn"] = json!(true);
        o.site = o.sites[0].clone();
        o.reset_dialog();
        o.push(
            "sites.browse",
            json!({"id":"drive","path":"/docs","refresh":true}),
        );
        assert_eq!(o.next_command().unwrap().0, "sites.browse");
        o.reply(
            "sites.browseResult",
            &json!({"ok":true,"path":"/docs","items":[],"total":0}),
        );
        while let Some((cmd, _)) = o.next_command() {
            match cmd.as_str() {
                "sites.transfer.list" => o.reply(
                    "sites.transfer.listResult",
                    &json!({"transfers":o.transfers}),
                ),
                "sites.remember" => o.reply("sites.result", &json!({"ok":true,"site":o.sites[0]})),
                other => panic!("unexpected command {other}"),
            }
        }
        assert!(o.confirm.is_none());
        assert!(o.notice.contains("new transfer"), "{}", o.notice);
        assert!(o.next_command().is_none());
    }

    #[test]
    fn expanded_files_refresh_on_counts_not_byte_ticks() {
        let mut s = fixture();
        s.detail = "job".into();
        let mut t = s.transfers[0].clone();
        t["bytesDone"] = json!(123);
        s.reply("sites.transfer.changed", &json!({"transfers":[t]}));
        s.activity_next();
        assert!(s.next_command().is_none());
        t["filesDone"] = json!(2);
        s.reply("sites.transfer.changed", &json!({"transfers":[t]}));
        s.activity_next();
        assert_eq!(
            s.next_command(),
            Some(("sites.transfer.get".into(), json!({"id":"job"})))
        );
        s.reply("sites.transfer.changed", &json!({"transfers":[]}));
        assert!(s.detail.is_empty());
    }
}
