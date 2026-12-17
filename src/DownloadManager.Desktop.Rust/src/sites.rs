//! Remote files. The shell correlates replies and drains `next_command` after each reply.
//! A push can update the lists, but never supplies the target of a pending confirmation.
use crate::field_input::FieldInput;
use mdshared_ui::{
    controls::field::{self, FramedField},
    gfx::{Face, Painter, Rect},
    host::{Cx, Event},
    keys::KeyName,
    textfield::{FieldColors, FieldOutcome},
    theme::{DARK, LIGHT, Palette},
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, VecDeque},
    path::Path,
    sync::mpsc,
};
mod activity;
mod compare;
mod device;
mod device_read;
mod device_write;
mod drops;
mod form;
mod gestures;
mod home;
mod local_navigation;
mod mutation;
mod recycle;
mod second;
mod setup;
mod sync;
#[cfg(test)]
mod tests;
mod transfer;
mod trust;
mod view;

#[cfg(test)]
#[test]
fn transfer_shortcut_opens_the_live_drawer_and_collapse_restores_home() {
    let mut s = Sites::default();
    let hello = json!({"capabilities":["sites"]});
    assert_eq!(
        s.open("sites-transfers", &hello, &[]).unwrap().0,
        "sites.get"
    );
    assert_eq!(s.rail_key().as_deref(), Some("sites-transfers"));
    s.reply("sites.getResult", &json!({"enabled":true}));
    assert_eq!(s.next_command().unwrap().0, "sites.list");
    s.reply("sites.listResult", &json!({"sites":[]}));
    assert_eq!(s.next_command().unwrap().0, "sites.transfer.list");
    s.reply("sites.transfer.listResult", &json!({"transfers":[]}));
    s.action("sites.transfers");
    assert_eq!(s.rail_key().as_deref(), Some("sites-home"));
}
#[cfg(test)]
#[test]
fn local_preferences_survive_open_but_managed_browsing_stays_on_the_host() {
    let mut s = Sites::default();
    let folder = if cfg!(windows) { r"C:\Inbox" } else { "/Inbox" };
    let site = json!({"id":"a","lastFolder":"/pub","localFolder":folder});
    let mut hello = json!({"hostKind":"windows","capabilities":["sites","folderPicker","folders"]});
    s.restore_local_navigation(
        &json!({"sitesTwoPanes":true,"localStarredFolders":[folder]}),
        "",
    );
    for managed in [false, true] {
        hello["managed"] = json!(managed);
        let cmd = s
            .open("remote:a", &hello, std::slice::from_ref(&site))
            .unwrap();
        assert_eq!(cmd.0, "sites.list");
        s.reply("sites.listResult", &json!({"sites":[site]}));
        assert!(s.two);
        assert_eq!(s.local_stars().is_empty(), managed);
        if managed {
            assert_eq!(s.next_command().unwrap().0, "sites.browse");
            s.reply(
                "sites.browseResult",
                &json!({
                    "ok":true,"path":"/pub","listing":"rev","total":0,"items":[]
                }),
            );
            assert!(s.remote.ready && !s.local_pending());
            assert_eq!(s.next_command().unwrap().0, "sites.transfer.list");
            s.reply("sites.transfer.listResult", &json!({"transfers":[]}));
            for action in ["sites.localPath", "sites.localStars", "sites.localLink"] {
                assert!(s.action(action).is_none());
                assert!(!s.modal() && !s.local_pending());
            }
            assert_eq!(s.action("sites.local").unwrap().0, "folders.browse");
        }
    }
}

#[cfg(test)]
mod activity_dispatch {
    use super::*;

    #[test]
    fn local_activation_requires_review_and_the_same_live_batch() {
        let mut s = Sites {
            visible: true,
            expanded: true,
            hello: json!({"hostKind":"windows","capabilities":["sites","folderPicker"]}),
            transfers: vec![json!({"id":"a","direction":"download","state":"done",
                "localFolder":"C:\\Inbox","filesDone":1,"files":1})],
            detail: "a".into(),
            files: vec![json!({"state":"done","path":"a.txt","target":"a (1).txt"})],
            ..Sites::default()
        };
        for target in [
            r"..\file",
            "../file",
            "C:/other",
            "a:stream",
            "NUL.txt",
            "bad\u{202e}txt",
        ] {
            s.files[0]["target"] = json!(target);
            assert!(s.action("sites.file:open:0").is_none());
            assert!(!s.modal());
        }
        s.files[0]["target"] = json!("a (1).txt");
        s.hello["managed"] = json!(true);
        for action in [
            "sites.file:open:0",
            "sites.file:reveal:0",
            "sites.batch:open:a",
        ] {
            assert!(s.action(action).is_none());
            assert!(!s.modal());
        }
        s.hello["managed"] = json!(false);
        assert!(s.action("sites.file:open:0").is_none());
        assert_eq!(s.confirm.as_ref().unwrap().lines[0], r"C:\Inbox\a (1).txt");
        // Before the review has been drawn the command is inert.
        assert!(s.action("sites.confirm").is_none());
        assert!(s.modal());
        s.last_page = 0;
        s.reply("sites.transfer.changed", &json!({"transfers":[]}));
        assert!(s.action("sites.confirm").is_none());
        assert!(!s.modal());
        assert!(s.notice.contains("changed"));
        assert!(s.queue.is_empty());
    }
}

type Command = (String, Value);
fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_default()
}
fn num(v: &Value, k: &str) -> i64 {
    v[k].as_i64().unwrap_or_default()
}
fn rows<'a>(v: &'a Value, k: &str) -> &'a [Value] {
    v[k].as_array().map(Vec::as_slice).unwrap_or_default()
}
fn has(v: &Value, k: &str) -> bool {
    rows(v, "capabilities").iter().any(|c| c == k)
}
fn name(v: &Value) -> &str {
    text(v, "name")
}
fn folder(v: &Value) -> bool {
    v["isFolder"] == true
}
fn valid_revision(site: &Value) -> bool {
    let revision = text(site, "revision");
    revision.len() == 32 && revision.bytes().all(|b| b.is_ascii_hexdigit())
}
fn complete_count(request: &Value, result: &Value) -> bool {
    let items = rows(request, "items");
    let folders = items.iter().filter(|v| folder(v)).count() as u64;
    let files = items.len() as u64 - folders;
    !items.is_empty()
        && result["ok"] == true
        && result["missing"] == 0
        && result["folders"] == folders
        && result["files"]
            .as_u64()
            .is_some_and(|n| if folders == 0 { n == files } else { n >= files })
        && result["bytes"].is_u64()
}
fn leaf(n: &str) -> bool {
    !matches!(n, "" | "." | "..") && !n.contains(['/', '\\', '\0'])
}
fn join(path: &str, n: &str) -> String {
    format!("{}/{n}", path.trim_end_matches('/'))
}
fn endpoint(v: &Value) -> String {
    let host = match text(v, "kind") {
        "webdav" => text(v, "url").to_owned(),
        "s3" => text(v, "endpoint").to_owned(),
        _ if num(v, "port") > 0 && !text(v, "host").is_empty() => {
            format!("{}:{}", text(v, "host"), num(v, "port"))
        }
        _ => text(v, "host").to_owned(),
    };
    format!(
        "{}  ·  {}  {}  {}",
        name(v),
        text(v, "kind"),
        host,
        text(v, "user")
    )
}
fn identity(v: &Value) -> Value {
    json!([
        v["id"],
        v["revision"],
        v["kind"],
        v["host"],
        v["port"],
        v["user"],
        v["url"],
        v["endpoint"],
        v["tls"],
        v["encrypted"],
        v["provider"],
        v["region"],
        v["clientId"],
        v["authorizationRevision"],
        v["remoteFolder"],
        v["localFolder"],
        v["hostKeys"],
        v["trustedCertificates"]
    ])
}
fn size(n: i64) -> String {
    if n < 0 {
        return String::new();
    }
    let mut v = n as f64;
    for unit in ["B", "KB", "MB", "GB", "TB", "PB"] {
        if v < 1024. {
            return if unit == "B" {
                format!("{n} B")
            } else {
                format!("{v:.1} {unit}")
            };
        }
        v /= 1024.;
    }
    format!("{n} B")
}

#[derive(Default)]
struct Pane {
    space: Option<(u64, u64)>,
    path: String,
    items: Vec<Value>,
    picked: BTreeSet<usize>,
    scroll: usize,
    total: usize,
    listing: String,
    ready: bool,
    sort: String,
    desc: bool,
}
impl Pane {
    fn load_page(&mut self, req: &Value, body: &Value) -> bool {
        let path = text(body, "path");
        let offset = num(req, "offset") as usize;
        if !path.starts_with('/')
            || num(body, "offset") as usize != offset
            || offset > 0
                && (offset != self.items.len()
                    || path != self.path
                    || body["listing"] != self.listing)
        {
            self.ready = false;
            self.picked.clear();
            return false;
        }
        if offset == 0 {
            self.items.clear();
        }
        self.items.extend_from_slice(rows(body, "items"));
        self.total = num(body, "total") as usize;
        self.path = path.into();
        self.listing = text(body, "listing").into();
        self.ready = true;
        self.sort();
        true
    }
    fn selection(&self) -> Vec<Value> {
        self.picked
            .iter()
            .filter_map(|i| self.items.get(*i))
            .filter(|v| leaf(name(v)))
            .map(|v| json!({"name":name(v),"isFolder":folder(v)}))
            .collect()
    }
    fn sort(&mut self) {
        let (key, desc) = (self.sort.as_str(), self.desc);
        self.items.sort_by(|a, b| {
            folder(b).cmp(&folder(a)).then_with(|| {
                let cmp = match key {
                    "size" => num(a, key).cmp(&num(b, key)),
                    "modified" => text(a, key).cmp(text(b, key)),
                    _ => name(a).to_lowercase().cmp(&name(b).to_lowercase()),
                };
                if desc { cmp.reverse() } else { cmp }
            })
        });
        self.picked.clear();
        self.scroll = 0;
    }
}
#[derive(Default, PartialEq, Eq)]
enum Dialog {
    #[default]
    None,
    Kinds,
    Form,
    Password,
    Address,
    Path,
    Rename,
    Mkdir,
    Keep,
    Confirm,
    Conflict,
    Copy,
    Second,
    SecondPath,
    Stars,
    LocalStars,
    SignIn,
    Info,
    Sync,
}
struct Confirmation {
    contents_checked: bool,
    title: String,
    lines: Vec<String>,
    label: String,
    cmd: Command,
    trust: Option<trust::Review>,
}
struct Editor {
    key: String,
    label: String,
    field: FramedField,
    input: FieldInput,
    bounds: Rect,
    choices: Vec<Value>,
}
#[derive(Default)]
pub struct Sites {
    home: home::Home,
    gestures: gestures::Gestures,
    device: Option<device::Transfer>,
    recycle: recycle::Recycle,
    activity: activity::Activity,
    drops: drops::Drops,
    nav: view::navigation::Navigation,
    setup: setup::Setup,
    opening: Option<Value>,
    filters: compare::Filters,
    visible: bool,
    hello: Value,
    status: Value,
    sites: Vec<Value>,
    site: Value,
    kinds: Vec<Value>,
    remote: Pane,
    second: second::Second,
    local_nav: local_navigation::LocalNavigation,
    local: Pane,
    two: bool,
    local_rx: Option<mpsc::Receiver<Result<Pane, String>>>,
    transfers: Vec<Value>,
    expanded: bool,
    pub(crate) transfer_height: Option<f32>,
    transfer_split: Option<(Rect, mdshared_ui::splitter::Splitter)>,
    detail: String,
    files: Vec<Value>,
    file_limit: usize,
    transfer_scroll: usize,
    home_scroll: usize,
    bars: [view::RowBar; 4],
    scrolling: Option<usize>,
    pending: Option<Command>,
    count_id: Option<String>,
    queue: VecDeque<Command>,
    notice: String,
    dialog: Dialog,
    confirm: Option<Confirmation>,
    page: usize,
    last_page: usize,
    fields: Vec<Editor>,
    focus: usize,
    caret: Option<Rect>,
    kind: Value,
    editing: bool,
    advanced: bool,
    target: Value,
    conflict: Option<transfer::Conflict>,
    wait: bool,
    changed_key: bool,
    draft_endpoint: Option<(String, i64)>,
    pointer: (f32, f32),
    regions: [Rect; 4],
    add_after_status: bool,
    preview: Option<view::preview::Preview>,
    oauth: view::oauth::OAuth,
}
impl Sites {
    pub fn visible(&self) -> bool {
        self.visible
    }
    pub(crate) fn rail_key(&self) -> Option<String> {
        self.visible.then(|| {
            if self.expanded && self.id().is_empty() {
                "sites-transfers".into()
            } else if self.id().is_empty() || self.home.reviewing {
                "sites-home".into()
            } else {
                format!("remote:{}", self.id())
            }
        })
    }
    pub(crate) fn rail_details(&self, site: &Value) -> (String, String, f32) {
        let mut running = 0;
        let mut directions = 0;
        let mut bytes = 0f64;
        let mut done = 0f64;
        for batch in &self.transfers {
            if batch["siteId"] == site["id"] && batch["state"] == "running" {
                running += 1;
                directions |= match text(batch, "direction") {
                    "download" => 1,
                    "upload" => 2,
                    _ => 4,
                };
                bytes += batch["bytes"].as_f64().unwrap_or_default();
                done += batch["bytesDone"].as_f64().unwrap_or_default();
            }
        }
        (
            view::kind_label(site),
            if running > 0 {
                let symbol = match directions {
                    1 => "↓",
                    2 => "↑",
                    3 => "↓↑",
                    _ => "⇄",
                };
                format!("{symbol}{running}")
            } else {
                String::new()
            },
            if bytes > 0. {
                (done / bytes).clamp(0., 1.) as f32
            } else {
                0.
            },
        )
    }
    pub(crate) fn bind_activity(&mut self, hello: &Value) {
        self.hello = hello.clone();
        self.status = Value::Null;
        self.transfers.clear();
    }
    pub(crate) fn footer_status(&self) -> String {
        if !self.enabled() {
            return String::new();
        }
        let mut counts = [0usize; 4];
        let mut speed = 0i64;
        for t in &self.transfers {
            match text(t, "state") {
                "running" => {
                    counts[0] += 1;
                    speed = speed.saturating_add(num(t, "speed").max(0));
                }
                "waiting" => counts[1] += 1,
                "paused" if t["waitsForSchedule"] == true => counts[1] += 1,
                "paused" => counts[2] += 1,
                "failed" => counts[3] += 1,
                _ => {}
            }
        }
        if counts == [0; 4] {
            return String::new();
        }
        let mut summary = String::from("Remote files");
        for (n, state) in counts
            .into_iter()
            .zip(["running", "waiting", "paused", "failed"])
        {
            if n > 0 {
                summary.push_str(&format!(" · {n} {state}"));
            }
        }
        if counts[0] > 0 {
            summary.push_str(&format!(" · {}/s", size(speed)));
        }
        summary
    }
    pub(crate) fn prefill_local(&mut self, listing: &Value) {
        assert!(self.local_allowed());
        self.host_folder(listing);
    }
    pub(crate) fn prefill_form(&mut self, key: &str, value: &str) {
        assert!(self.dialog == Dialog::Form);
        self.set_field(key, value);
    }
    pub fn local_pending(&self) -> bool {
        if self.recycle_pending() {
            return true;
        }
        self.local_rx.is_some()
            || self.local_follow_pending()
            || self.preview_pending()
            || self.drop_pending()
    }
    pub fn modal(&self) -> bool {
        self.dialog != Dialog::None
    }
    pub fn caret(&self) -> Option<Rect> {
        self.caret
    }
    fn id(&self) -> &str {
        text(&self.site, "id")
    }
    fn local_allowed(&self) -> bool {
        self.hello["managed"] != true
            && crate::local_desktop(&self.hello)
            && has(&self.hello, "folderPicker")
    }
    fn enabled(&self) -> bool {
        has(&self.hello, "sites") && self.status["enabled"] != false
    }
    fn reset_dialog(&mut self) {
        if self.pending_count().is_some() {
            self.pending = None;
        }
        self.count_id = None;
        self.device = None;
        self.cancel_recycle_review();
        self.oauth = Default::default();
        self.setup = setup::Setup::default();
        self.preview = None;
        self.dialog = Dialog::None;
        self.fields.clear();
        self.confirm = None;
        self.conflict = None;
        self.target = Value::Null;
        self.page = 0;
        self.last_page = 0;
        self.focus = 0;
        self.caret = None;
        self.wait = false;
        self.advanced = false;
        self.draft_endpoint = None;
    }
    fn ask(&mut self, title: &str, lines: Vec<String>, label: &str, kind: &str, body: Value) {
        self.confirm = Some(Confirmation {
            contents_checked: false,
            title: title.into(),
            lines,
            label: label.into(),
            cmd: (kind.into(), body),
            trust: None,
        });
        self.dialog = if kind.is_empty() {
            Dialog::Info
        } else {
            Dialog::Confirm
        };
        self.page = 0;
        self.last_page = usize::MAX;
    }
    fn push(&mut self, k: &str, mut b: Value) {
        // Setup has just checked the entire reviewed identity (including revision)
        // against the idle address. Freeze it now, never at queue drain time.
        if k == "sites.close"
            && self.dialog == Dialog::Address
            && let Some(site) = self.sites.iter().find(|s| s["id"] == b["id"])
        {
            b["expectedRevision"] = site["revision"].clone();
        }
        self.queue.push_back((k.into(), b))
    }
    pub fn next_command(&mut self) -> Option<Command> {
        self.finish_home_review();
        if self.pending.is_some() || !has(&self.hello, "sites") {
            return None;
        }
        self.activity_next();
        let Some((k, b)) = self.queue.pop_front() else {
            return self.next_here();
        };
        if !self.enabled()
            && !matches!(
                k.as_str(),
                "sites.get" | "sites.setEnabled" | "sites.rclone.install" | "sites.device.close"
            )
        {
            self.queue.clear();
            return None;
        }
        if !self.review_current(&k, &b) {
            self.queue.clear();
            self.reset_dialog();
            self.notice = "Refresh the remote or update the Host before trying again.".into();
            return None;
        }
        // Never retain the secret-bearing wire payload as correlation state.
        if k == "sites.testDraft" {
            self.draft_endpoint =
                Some((text(&b["site"], "host").to_owned(), num(&b["site"], "port")));
        }
        let safe = match k.as_str() {
            "sites.save" | "sites.testDraft" | "sites.openOnce" | "sites.signIn"
            | "sites.device.write" => Value::Null,
            _ => b.clone(),
        };
        self.pending = Some((k.clone(), safe));
        if k == "sites.count" {
            // A counting review has no executable confirmation.
            self.dialog = Dialog::Info;
            self.page = 0;
            self.last_page = 0;
        }
        // The original SSH fingerprint and site binding are local correlation data.
        if k == "sites.probe" {
            return Some((k, json!({"host":b["host"],"port":b["port"]})));
        }
        // Keep the pane in correlation state only. Both panes can browse the same id.
        let wire = match k.as_str() {
            "left.list" => "sites.list".into(),
            "left.browse" => "sites.browse".into(),
            _ => k,
        };
        Some((wire, b))
    }
    pub(crate) fn leave_workspace(&mut self) {
        self.cancel_local_follow();
        self.cancel_recycle_review();
        *self = Self {
            local_nav: std::mem::take(&mut self.local_nav),
            recycle: std::mem::take(&mut self.recycle),
            transfer_height: self.transfer_height,
            ..Default::default()
        };
    }
    pub(crate) fn leave_host(&mut self) {
        self.leave_workspace();
        // A replacement Host can advertise an identical site. Its pane is unrelated.
        #[cfg(windows)]
        self.recycle.detach_host();
    }
    pub fn open(&mut self, id: &str, hello: &Value, sites: &[Value]) -> Option<Command> {
        self.leave_workspace();
        self.visible = matches!(id, "sites-home" | "sites-add" | "sites-transfers")
            || id.starts_with("remote:");
        if !self.visible {
            return None;
        }
        self.hello = hello.clone();
        if !has(hello, "sites") {
            self.notice = "This Host does not support Remote files.".into();
            return None;
        }
        self.sites = sites.to_vec();
        self.expanded = id == "sites-transfers";
        if let Some(id) = id.strip_prefix("remote:") {
            self.check_endpoint(id);
        } else {
            self.add_after_status = id == "sites-add";
            self.push("sites.get", json!({}));
        }
        self.next_command()
    }
    fn check_endpoint(&mut self, id: &str) {
        self.opening = self
            .sites
            .iter()
            .find(|v| !id.is_empty() && v["id"] == id)
            .cloned();
        if self.opening.is_some() {
            self.push("sites.list", json!({}));
        } else {
            self.notice = "Remote no longer available. Refresh the list.".into();
        }
    }
    fn select(&mut self, id: &str) {
        let Some(site) = self
            .sites
            .iter()
            .find(|v| !id.is_empty() && v["id"] == id)
            .cloned()
        else {
            self.notice = "Remote no longer available. Refresh the list.".into();
            return;
        };
        self.home = Default::default();
        self.gestures = Default::default();
        self.reset_dialog();
        self.reset_navigation();
        self.site = site;
        self.second = Default::default();
        self.remote = Pane::default();
        self.local = Pane::default();
        self.local_rx = None;
        self.cancel_local_follow();
        self.remote.sort = text(&self.site, "sort").into();
        self.remote.desc = self.site["sortDescending"] == true;
        self.apply_pane_choice();
        let path = text(&self.site, "lastFolder").to_owned();
        self.browse(&path, false);
        self.push("sites.transfer.list", json!({}));
    }
    fn browse(&mut self, path: &str, refresh: bool) {
        self.navigation_started();
        self.push("sites.browse",json!({"id":self.id(),"path":path,"refresh":refresh,"includeFreeSpace":true,"limit":500}));
    }
    fn refresh(&mut self) {
        let path = self.remote.path.clone();
        self.browse(&path, true);
    }
    fn update_list(&mut self, body: &Value) {
        self.update_second(rows(body, "sites"));
        if let Some(c) = &self.conflict
            && let Some(id) = c.request["targetSiteId"].as_str()
        {
            let target = |list: &[Value]| list.iter().find(|v| v["id"] == id).map(identity);
            if target(&self.sites) != target(rows(body, "sites"))
                || rows(body, "sites")
                    .iter()
                    .any(|v| v["id"] == id && v["readOnly"] == true)
            {
                self.reset_dialog();
                self.notice = "Copy destination changed. Review the remote again.".into()
            }
        }
        self.sites = rows(body, "sites").to_vec();
        if self.id().is_empty() {
            return;
        }
        let current = self
            .sites
            .iter()
            .find(|v| v["id"] == self.id())
            .cloned()
            .unwrap_or_default();
        // OAuth's pane reset clears the queue. A device stream must instead
        // drain on the original connection, even when only the account changed.
        if self.device.is_none() && self.oauth_revision_changed(&current) {
            return;
        }
        if identity(&current) != identity(&self.site) {
            if !self.retire_device() {
                // Invalidate the pending request without permitting a second in-flight action.
                if let Some((k, _)) = &mut self.pending
                    && !matches!(
                        k.as_str(),
                        "sites.count" // reset_dialog retires this read by request ID
                            | "sites.save"
                            | "sites.openOnce"
                            | "sites.trust"
                            | "sites.trustSftpEndpoint"
                            | "sites.keep"
                            | "sites.close"
                            | "sites.remove"
                    )
                {
                    *k = "obsolete".into();
                }
                self.queue.clear();
                self.reset_dialog();
            }
            self.second = Default::default();
            self.remote = Pane::default();
            self.local = Pane::default();
            self.local_rx = None;
            self.cancel_local_follow();
            self.notice = "Remote changed. Reopen it before continuing.".into();
            self.site = Value::Null;
        } else {
            self.site = current
        }
    }
    fn reply_inner(&mut self, kind: &str, body: &Value) {
        match kind {
            "sites.changed" => {
                // A list requested before this push cannot replace its newer rows.
                if let Some((k, request)) = &mut self.pending
                    && k == "sites.list"
                {
                    request["superseded"] = json!(true);
                }
                if self.opening.as_ref().is_some_and(|selected| {
                    body["status"]["enabled"] == false
                        || !rows(body, "sites")
                            .iter()
                            .any(|v| identity(v) == identity(selected))
                }) {
                    self.opening = None;
                    if let Some((k, _)) = &mut self.pending {
                        *k = "obsolete".into();
                    }
                    self.notice = "Remote list changed. Reopen the remote to continue.".into();
                }
                if body["status"].is_object() {
                    self.status = body["status"].clone()
                }
                self.update_list(body);
                self.oauth_changed();
                if !self.enabled() {
                    self.second = Default::default();
                    if !self.retire_device() {
                        self.reset_dialog();
                        self.queue.clear();
                    }
                    self.site = Value::Null;
                    self.local_rx = None;
                    self.cancel_local_follow();
                    self.local = Pane::default();
                    self.remote = Pane::default()
                }
                return;
            }
            "sites.transfer.changed" => {
                self.update_transfers(body);
                return;
            }
            _ => {}
        }
        if kind == "sites.countResult" && self.pending_count().is_none() {
            return;
        }
        let Some((k, req)) = self.pending.take() else {
            return;
        };
        #[cfg(windows)]
        if self.confirmed_transfer_check(&k, kind, body) {
            return;
        }
        if k == "sites.count" {
            self.reset_dialog();
        }
        if k.starts_with("sites.device.") {
            self.device_reply(kind, body);
            return;
        }
        if k == "obsolete"
            || !self.enabled()
                && !matches!(
                    k.as_str(),
                    "sites.get" | "sites.setEnabled" | "sites.rclone.install"
                )
        {
            return;
        }
        if k == "left.list" || k == "left.browse" {
            return self.second_reply(&k, kind, &req, body);
        }
        // OAuth owns its connection test until the sign-in dialog closes.
        if self.oauth_reply(&k, kind, body) {
            return;
        }
        // A late close must not make setup remove a replacement with the same id.
        if k == "sites.close"
            && self.dialog == Dialog::Address
            && self
                .sites
                .iter()
                .any(|site| site["id"] == req["id"] && site["revision"] != req["expectedRevision"])
        {
            self.reset_dialog();
            self.notice = "The address changed. Review it before opening another.".into();
            return;
        }
        if self.setup_reply(&k, kind, &req, body) {
            return;
        }
        if k == "sites.preview" {
            return self.preview_reply(kind, &req, body);
        }
        if kind == "error" || body["ok"] == false {
            self.opening = None;
            self.queue.clear();
            self.notice = ["message", "error"]
                .iter()
                .find_map(|k| body[k].as_str())
                .unwrap_or("Request failed. Refresh before trying again.")
                .into();
            if body["cancelled"] == true {
                self.notice.clear()
            }
            if k == "sites.testDraft" {
                self.draft_failure(body);
                return;
            }
            if matches!(k.as_str(), "sites.browse" | "sites.test") {
                if k == "sites.browse" {
                    self.navigation_failure(&req, body, std::time::Instant::now());
                }
                match text(body, "problem") {
                    "listingChanged" if num(&req, "offset") > 0 => self.refresh(),
                    "hostKeyNotAccepted" | "hostKeyChanged" if self.site["kind"] == "sftp" => {
                        self.ssh_failure(body)
                    }
                    "certificateNotTrusted" => {
                        self.push("sites.certificate", json!({"id":self.id()}))
                    }
                    "passwordNeeded" if self.site["unsaved"] == true => {
                        self.single(Dialog::Password, "password", "Password", "")
                    }
                    "signInNeeded" if has(&self.site, "signIn") => self.oauth_prompt(),
                    _ => {}
                }
            }
            if matches!(k.as_str(), "sites.delete" | "sites.deleteFiles") {
                self.remote.ready = false;
                self.remote.picked.clear()
            }
            return;
        }
        match k.as_str() {
            "sites.get" | "sites.setEnabled" | "sites.rclone.install" => {
                self.status = body.clone();
                self.notice = text(body, "error").into();
                if body["enabled"] == true {
                    if std::mem::take(&mut self.add_after_status) {
                        self.push("sites.kinds", json!({}))
                    } else {
                        self.push("sites.list", json!({}));
                        self.push("sites.transfer.list", json!({}))
                    }
                }
            }
            "sites.list" => {
                if kind != "sites.listResult" || !body["sites"].is_array() {
                    self.opening = None;
                    self.notice = "Could not verify the remote list. Refresh and try again.".into();
                    return;
                }
                if req["superseded"] != true {
                    self.update_list(body);
                }
                if let Some(previous) = self.opening.take() {
                    if rows(body, "sites")
                        .iter()
                        .any(|v| identity(v) == identity(&previous))
                        && self
                            .sites
                            .iter()
                            .any(|v| identity(v) == identity(&previous))
                    {
                        self.select(text(&previous, "id"));
                    } else {
                        self.notice =
                            "Remote changed. Review its address before opening it.".into();
                    }
                }
            }
            "sites.kinds" => {
                self.kinds = rows(body, "kinds").to_vec();
                if self.editing {
                    if let Some(k) = self
                        .kinds
                        .iter()
                        .find(|v| v["kind"] == self.site["kind"])
                        .cloned()
                    {
                        self.start_form(k)
                    } else {
                        self.notice = "This Host cannot edit this kind of remote.".into()
                    }
                } else {
                    self.dialog = Dialog::Kinds
                }
            }
            "sites.browse" if body["ok"] == true && req["id"] == self.id() => {
                let path = text(body, "path");
                let offset = num(&req, "offset") as usize;
                if !self.remote.load_page(&req, body) {
                    self.notice = "The listing changed. Refresh to continue.".into();
                    return;
                }
                self.site["deviceCreateLimitBytes"] = body["deviceCreateLimitBytes"].clone();
                self.navigation_loaded(body);
                if offset == 0 {
                    self.follow_local();
                }
                self.notice.clear();
                if offset == 0 && self.site["unsaved"] != true && self.site["lastFolder"] != path {
                    self.push("sites.remember", json!({"id":self.id(),"lastFolder":path}))
                }
            }
            "sites.probe"
                if kind == "sites.probeResult"
                    && body["ok"] == true
                    && req["host"] == self.site["host"]
                    && req["port"] == self.site["port"] =>
            {
                self.review_probe(&req, rows(body, "keys"))
            }
            "sites.certificate"
                if kind == "sites.certificateResult"
                    && body["ok"] == true
                    && req["id"] == self.id() =>
            {
                self.review_certificate(body)
            }
            "sites.probe" | "sites.certificate" => {
                self.notice = "Could not verify the remote. Refresh to review it again.".into();
            }
            "sites.testDraft" if body["ok"] == true => {
                self.notice = format!("It works. Listed {} items.", num(body, "itemCount"))
            }
            "sites.trust" if req["forgetCertificates"] == true => {
                self.forgot_certificate(kind, &req, body)
            }
            "sites.save"
            | "sites.keep"
            | "sites.openOnce"
            | "sites.trust"
            | "sites.trustSftpEndpoint"
                if kind == "sites.result" && body["ok"] == true =>
            {
                self.reset_dialog();
                let site = &body["site"];
                // A mutation reply can trail sites.changed. It is only a candidate
                // for opening; the authoritative list supplies the actual row.
                self.site = Value::Null;
                self.opening = (!text(site, "id").is_empty()
                    && (req["id"].is_null() || req["id"] == site["id"])
                    && (!has(&self.hello, "sitesReviewGuard") || valid_revision(site)))
                .then(|| site.clone());
                self.push("sites.list", json!({}));
            }
            "sites.star" | "sites.remember" | "sites.sync.schedule"
                if body["site"]["id"] == self.id()
                    && identity(&body["site"]) == identity(&self.site) =>
            {
                self.site = body["site"].clone()
            }
            "sites.remove" | "sites.close" => {
                self.site = Value::Null;
                self.push("sites.list", json!({}))
            }
            "sites.count"
                if kind == "sites.countResult"
                    && complete_count(&req, body)
                    && self.review_current("sites.count", &req) =>
            {
                let mut lines = vec![
                    endpoint(&self.site),
                    format!(
                        "{} files · {} folders · {}{}. No undo.",
                        num(body, "files"),
                        num(body, "folders"),
                        if body["sizeUnknown"] == true {
                            "at least "
                        } else {
                            ""
                        },
                        size(num(body, "bytes"))
                    ),
                ];
                lines.extend(
                    rows(&req, "items")
                        .iter()
                        .map(|v| join(text(&req, "path"), name(v))),
                );
                let cmd = if rows(&req, "items").iter().any(folder) {
                    "sites.delete"
                } else {
                    "sites.deleteFiles"
                };
                self.ask(
                    "Permanently delete on the remote?",
                    lines,
                    "Delete",
                    cmd,
                    req,
                );
            }
            "sites.count" => self.notice = "Selection changed. Refresh before deleting.".into(),
            "sites.rename" | "sites.mkdir" | "sites.delete" | "sites.deleteFiles"
                if body["ok"] == true =>
            {
                self.refresh()
            }
            "host.pickFolder" if body["ok"] == true => {
                let path = text(body, "path");
                if self.dialog == Dialog::Form {
                    self.set_field("localFolder", path);
                    self.draft_changed()
                } else {
                    self.read_local(path)
                }
            }
            "folders.browse" if body["ok"] == true => self.host_folder(body),
            "sites.sync.plan" if self.linked_sync() => self.review_linked_sync(kind, req, body),
            "sites.sync.plan" if body["ok"] == true => self.review_sync(req, body),
            _ if k.starts_with("sites.transfer.") || k == "sites.sync.run" => {
                self.transfer_reply(&k, &req, body)
            }
            _ => self.notice = text(body, "message").into(),
        }
    }
    pub fn action(&mut self, id: &str) -> Option<Command> {
        let id = id.strip_prefix("sites.")?;
        if !self.visible || !has(&self.hello, "sites") {
            return None;
        }
        // A stale local action must never dispatch a queued Host command.
        #[cfg(not(windows))]
        if matches!(id, "localDelete" | "localPermanent" | "localDeleteReview") {
            return None;
        }
        #[cfg(windows)]
        if id == "cancel" && self.recycle.checking.take().is_some() {
            self.pending = Some(("obsolete".into(), Value::Null));
            self.notice = "Local removal canceled.".into();
            return None;
        }
        if self.device_action(id) {
            return self.next_command();
        }
        if self.recycle_action(id) {
            #[cfg(windows)]
            if self.recycle.checking.is_some() && self.pending.is_none() {
                return self.next_command();
            }
            return None;
        }
        if self.activity_action(id) {
            return self.next_command();
        }
        if id == "cancel" && self.dialog == Dialog::SignIn {
            if let Some((kind, _)) = &mut self.pending
                && kind == "sites.test"
            {
                *kind = "obsolete".into();
            }
            self.oauth_dismiss();
            return self.next_command();
        }
        if id == "cancel" {
            if self.modal() {
                if self.pending.is_some() && self.pending_count().is_none() {
                    self.pending = Some(("obsolete".into(), Value::Null));
                    self.queue.clear()
                }
                self.cancel_dialog();
                self.finish_home_review();
            } else if self.expanded {
                self.expanded = false
            } else if self.pending.is_none() {
                if self.id().is_empty() {
                    self.visible = false
                } else {
                    self.cancel_local_follow();
                    self.cancel_recycle_review();
                    self.local.picked.clear();
                    self.local_rx = None;
                    self.site = Value::Null
                }
            }
            return None;
        }
        if self.pending.is_some() {
            return None;
        }
        if id == "next" {
            return self.next_command();
        }
        self.notice.clear();
        if !self.enabled() {
            if id == "enable" {
                self.push("sites.setEnabled", json!({"enabled":true}))
            }
            return self.next_command();
        }
        if self.setup_action(id) {
            return self.next_command();
        }
        if self.modal() {
            if !self.second_dialog(id) && !self.local_dialog_action(id) {
                self.dialog_action(id);
            }
            return self.next_command();
        }
        if self.filter_action(id) {
            return None;
        }
        match id {
            "homeOpen" => self.home_open(),
            "home" => {
                self.site = Value::Null;
                self.cancel_local_follow();
                self.cancel_recycle_review();
                self.local_rx = None;
                self.push("sites.list", json!({}))
            }
            "add" | "edit" => {
                self.editing = id == "edit";
                self.push("sites.kinds", json!({}))
            }
            "address" => self.single(
                Dialog::Address,
                "address",
                "Open an address once · sftp://user@host/folder",
                "",
            ),
            "install" if self.status["rclone"] == "missing" => {
                self.push("sites.rclone.install", json!({}))
            }
            "transfers" => {
                self.expanded = !self.expanded;
                if self.expanded {
                    self.push("sites.transfer.list", json!({}))
                }
            }
            _ if id.starts_with("batch:") || id.starts_with("file:") => self.batch_action(id),
            _ if id.starts_with("open:") => self.check_endpoint(&id[5..]),
            _ if !self.id().is_empty() => self.pane_action(id),
            "refresh" => self.push("sites.get", json!({})),
            _ => {}
        }
        self.next_command()
    }
    fn pane_action(&mut self, id: &str) {
        if self.navigation_action(id) || self.second_action(id) || self.local_navigation_action(id)
        {
            return;
        }
        let site = self.id().to_owned();
        let path = self.remote.path.clone();
        match id{
            "refresh"=>{
                self.refresh();
                if self.two && !self.has_second() && self.local.ready {
                    let path=self.local.path.clone();
                    if self.local_allowed(){self.read_local(&path)}else{self.host_browse(&path)}
                }
            },
            "forgetCertificate" if self.can_forget_certificate()=>self.ask_forget_certificate(),
            "remove"=>self.ask("Forget this remote?",vec![endpoint(&self.site),"This cancels transfers to and from this remote and removes its credentials. Remote files stay in place.".into()],"Forget",if self.site["unsaved"]==true{"sites.close"}else{"sites.remove"},json!({"id":site,"expectedRevision":self.site["revision"]})),
            "keep" if self.site["unsaved"]==true=>{let n=name(&self.site).to_owned();self.single(Dialog::Keep,"name","Remote name",&n)}
            "signIn" if has(&self.site,"signIn")=>self.oauth_prompt(),
            "local" if self.local_allowed()=>self.push("host.pickFolder",json!({"initialPath":self.local.path})),
            "localUp" if self.local_allowed()=>{
                if let Some(parent)=Path::new(&self.local.path).parent().and_then(Path::to_str).map(str::to_owned){self.read_local(&parent)}
            }
            "localUp" if has(&self.hello,"folders")=>{let parent=self.local.listing.clone();self.host_browse(&parent)}
            "localRefresh" if self.local.ready=>{let path=self.local.path.clone();if self.local_allowed(){self.read_local(&path)}else{self.host_browse(&path)}}
            "local" if has(&self.hello,"folders")=>self.host_browse(""),
            "path"=>self.single(Dialog::Path,"path","Remote folder",&path),
            "stars"=>self.dialog=Dialog::Stars,
            _ if !self.remote.ready && !(self.has_second() && (id.starts_with("lpick:") || id.starts_with("lsort:")))=>{}
            "up"=>self.browse(path.rsplit_once('/').map(|(p,_)|if p.is_empty(){"/"}else{p}).unwrap_or("/"),false),
            "more" if !self.remote.listing.is_empty()&&self.remote.total>self.remote.items.len()=>self.push("sites.browse",json!({"id":site,"path":path,"offset":self.remote.items.len(),"limit":500,"listing":self.remote.listing})),
            "star"=>self.push("sites.star",json!({"id":site,"path":path,"starred":!rows(&self.site,"stars").iter().any(|v|v==&path)})),
            "mkdir" if has(&self.site,"newFolder")=>self.start_mkdir(),
            "rename" if self.remote.picked.len()==1=>{
                if let Some(v)=self.remote.selection().first(){
                    self.start_rename(v);
                    self.target=json!({"id":site,"path":path,"name":name(v)})
                }
            }
            "delete"=>{
                let items=self.remote.selection();
                if items.is_empty() || items.len()!=self.remote.picked.len(){
                    self.notice="Refresh and select the items again.".into();return
                }
                if !items.iter().any(folder)&&(!has(&self.hello,"sitesDeleteFiles")||self.remote.listing.is_empty()){
                    self.notice="Refresh or update the Host for verified file deletion.".into();return
                }
                self.push("sites.count",json!({"id":site,"expectedRevision":self.site["revision"],"path":path,"items":items,"listing":self.remote.listing}))
            }
            "linkedSync"=>self.open_linked_sync(),
            "pullNewer"=>self.pull_newer(),
            "preview"=>self.start_preview(),
            "download"|"upload"|"copy"|"sync"=>self.prepare_transfer(id),
            _=>{
                let Some((op,arg))=id.split_once(':')else{return};
                let local=op.starts_with('l');
                let pane=if local{&mut self.local}else{&mut self.remote};
                if matches!(op,"sort"|"lsort")&&matches!(arg,"name"|"modified"|"size"){
                    pane.desc=pane.sort==arg&&!pane.desc;pane.sort=arg.into();pane.sort();
                    let desc=pane.desc;
                    if !local&&self.site["unsaved"]!=true{self.push("sites.remember",json!({"id":site,"sort":arg,"sortDescending":desc}))}
                    return
                }
                let Ok(i)=arg.parse::<usize>()else{return};let Some(v)=pane.items.get(i)else{return};
                if !pane.ready{return}
                match op{
                    "pick"|"lpick" if leaf(name(v))=>{if !pane.picked.remove(&i){pane.picked.insert(i);}}
                    "dir" if folder(v)&&leaf(name(v))=>{let p=join(&path,name(v));self.browse(&p,false)}
                    "ldir" if folder(v)=>{let p=text(v,"path").to_owned();if self.local_allowed(){self.read_local(&p)}else{self.host_browse(&p)}}
                    _=>{}
                }
            }
        }
    }
}
