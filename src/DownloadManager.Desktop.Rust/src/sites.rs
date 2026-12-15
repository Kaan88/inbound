//! Remote files. The shell correlates replies and drains `next_command` after each reply.
//! A push can update the lists, but never supplies the target of a pending confirmation.
use mdshared_ui::{
    controls::field::{self, FramedField},
    gfx::{Face, Painter, Rect},
    host::{Cx, Event},
    keys::KeyName,
    textfield::{FieldColors, FieldInput, FieldOutcome},
    theme::{DARK, LIGHT, Palette},
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, VecDeque},
    path::Path,
    sync::mpsc,
};
mod compare;
mod form;
#[cfg(test)]
mod tests;
mod transfer;
mod trust;
mod view;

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
        "webdav" => text(v, "url"),
        "s3" => text(v, "endpoint"),
        _ => text(v, "host"),
    };
    format!(
        "{}  ·  {}  {}:{}  {}",
        name(v),
        text(v, "kind"),
        host,
        num(v, "port"),
        text(v, "user")
    )
}
fn identity(v: &Value) -> Value {
    json!([
        v["id"],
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
    Stars,
    SignIn,
    Info,
    Sync,
}
struct Confirmation {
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
    opening: Option<Value>,
    filters: compare::Filters,
    visible: bool,
    hello: Value,
    status: Value,
    sites: Vec<Value>,
    site: Value,
    kinds: Vec<Value>,
    remote: Pane,
    local: Pane,
    two: bool,
    local_rx: Option<mpsc::Receiver<Result<Pane, String>>>,
    transfers: Vec<Value>,
    expanded: bool,
    detail: String,
    files: Vec<Value>,
    transfer_scroll: usize,
    home_scroll: usize,
    pending: Option<Command>,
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
}
impl Sites {
    pub fn visible(&self) -> bool {
        self.visible
    }
    pub fn local_pending(&self) -> bool {
        self.local_rx.is_some()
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
            && self.hello["hostKind"] == "windows"
            && has(&self.hello, "folderPicker")
    }
    fn enabled(&self) -> bool {
        has(&self.hello, "sites") && self.status["enabled"] != false
    }
    fn reset_dialog(&mut self) {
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
    fn push(&mut self, k: &str, b: Value) {
        self.queue.push_back((k.into(), b))
    }
    pub fn next_command(&mut self) -> Option<Command> {
        if self.pending.is_some() || !has(&self.hello, "sites") {
            return None;
        }
        let (k, b) = self.queue.pop_front()?;
        if !self.enabled()
            && !matches!(
                k.as_str(),
                "sites.get" | "sites.setEnabled" | "sites.rclone.install"
            )
        {
            self.queue.clear();
            return None;
        }
        // Never retain the secret-bearing wire payload as correlation state.
        if k == "sites.testDraft" {
            self.draft_endpoint =
                Some((text(&b["site"], "host").to_owned(), num(&b["site"], "port")));
        }
        let safe = match k.as_str() {
            "sites.save" | "sites.testDraft" | "sites.openOnce" | "sites.signIn" => Value::Null,
            _ => b.clone(),
        };
        self.pending = Some((k.clone(), safe));
        Some((k, b))
    }
    pub fn open(&mut self, id: &str, hello: &Value, sites: &[Value]) -> Option<Command> {
        *self = Self::default();
        self.visible = matches!(id, "sites-home" | "sites-add") || id.starts_with("remote:");
        if !self.visible {
            return None;
        }
        self.hello = hello.clone();
        if !has(hello, "sites") {
            self.notice = "This Host does not support Remote files.".into();
            return None;
        }
        self.sites = sites.to_vec();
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
        self.reset_dialog();
        self.site = site;
        self.remote = Pane::default();
        self.local = Pane::default();
        self.local_rx = None;
        self.remote.sort = text(&self.site, "sort").into();
        self.remote.desc = self.site["sortDescending"] == true;
        self.two = self.local_allowed() || has(&self.hello, "folders");
        let path = text(&self.site, "lastFolder").to_owned();
        self.browse(&path, false);
        self.push("sites.transfer.list", json!({}));
    }
    fn browse(&mut self, path: &str, refresh: bool) {
        self.push("sites.browse",json!({"id":self.id(),"path":path,"refresh":refresh,"includeFreeSpace":true,"limit":500}));
    }
    fn refresh(&mut self) {
        let path = self.remote.path.clone();
        self.browse(&path, true);
    }
    fn update_list(&mut self, body: &Value) {
        if let Some(c) = &self.conflict
            && let Some(id) = c.request["targetSiteId"].as_str()
        {
            let target = |list: &[Value]| list.iter().find(|v| v["id"] == id).map(identity);
            if target(&self.sites) != target(rows(body, "sites")) {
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
        if identity(&current) != identity(&self.site) {
            // Invalidate the pending request without permitting a second in-flight action.
            if let Some((k, _)) = &mut self.pending
                && !matches!(
                    k.as_str(),
                    "sites.save"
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
            self.remote = Pane::default();
            self.local = Pane::default();
            self.local_rx = None;
            self.notice = "Remote changed. Reopen it before continuing.".into();
            self.site = Value::Null;
        } else {
            self.site = current
        }
    }
    pub fn reply(&mut self, kind: &str, body: &Value) {
        match kind {
            "sites.changed" => {
                if self.opening.as_ref().is_some_and(|selected| {
                    body["status"]["enabled"] == false
                        || !rows(body, "sites")
                            .iter()
                            .any(|v| identity(v) == identity(selected))
                }) {
                    self.opening = None;
                    self.pending = Some(("obsolete".into(), Value::Null));
                    self.notice = "Remote list changed. Reopen the remote to continue.".into();
                }
                if body["status"].is_object() {
                    self.status = body["status"].clone()
                }
                self.update_list(body);
                if !self.enabled() {
                    self.reset_dialog();
                    self.queue.clear();
                    self.site = Value::Null;
                    self.local_rx = None;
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
        let Some((k, req)) = self.pending.take() else {
            return;
        };
        if k == "obsolete"
            || !self.enabled()
                && !matches!(
                    k.as_str(),
                    "sites.get" | "sites.setEnabled" | "sites.rclone.install"
                )
        {
            return;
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
            if k == "sites.browse" {
                if req["offset"].is_null() {
                    self.remote.ready = false;
                    self.remote.picked.clear()
                }
                match text(body, "problem") {
                    "listingChanged" if num(&req, "offset") > 0 => self.refresh(),
                    "hostKeyNotAccepted" | "hostKeyChanged" if self.site["kind"] == "sftp" => {
                        self.changed_key = body["problem"] == "hostKeyChanged"
                            || !rows(&self.site, "hostKeys").is_empty();
                        self.push(
                            "sites.probe",
                            json!({"host":self.site["host"],"port":self.site["port"]}),
                        )
                    }
                    "certificateNotTrusted" => {
                        self.push("sites.certificate", json!({"id":self.id()}))
                    }
                    "passwordNeeded" if self.site["unsaved"] == true => {
                        self.single(Dialog::Password, "password", "Password", "")
                    }
                    "signInNeeded" if has(&self.site, "signIn") => self.single(
                        Dialog::SignIn,
                        "token",
                        "Authorization token (optional)",
                        "",
                    ),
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
                self.update_list(body);
                if let Some(previous) = self.opening.take() {
                    if kind == "sites.listResult"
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
                if !path.starts_with('/')
                    || num(body, "offset") as usize != offset
                    || offset > 0
                        && (offset != self.remote.items.len()
                            || path != self.remote.path
                            || body["listing"] != self.remote.listing)
                {
                    self.notice = "The listing changed. Refresh to continue.".into();
                    self.remote.ready = false;
                    return;
                }
                if offset == 0 {
                    self.remote.items.clear()
                }
                let pane = &mut self.remote;
                pane.items.extend_from_slice(rows(body, "items"));
                pane.total = num(body, "total") as usize;
                pane.path = path.into();
                pane.listing = text(body, "listing").into();
                pane.ready = true;
                pane.sort();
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
                self.review_keys(rows(body, "keys"), false)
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
            "sites.save"
            | "sites.keep"
            | "sites.openOnce"
            | "sites.trust"
            | "sites.trustSftpEndpoint"
                if body["ok"] == true =>
            {
                self.reset_dialog();
                let site = &body["site"];
                let id = text(site, "id");
                if !id.is_empty() {
                    self.sites.retain(|v| v["id"] != id);
                    self.sites.push(site.clone());
                    self.select(id)
                } else {
                    self.site = Value::Null;
                    self.push("sites.list", json!({}))
                }
            }
            "sites.star" | "sites.remember" | "sites.sync.schedule"
                if body["site"]["id"] == self.id() =>
            {
                self.site = body["site"].clone()
            }
            "sites.remove" | "sites.close" => {
                self.site = Value::Null;
                self.push("sites.list", json!({}))
            }
            "sites.count"
                if complete_count(&req, body)
                    && req["id"] == self.id()
                    && req["path"] == self.remote.path
                    && req["listing"] == self.remote.listing =>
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
            "sites.signIn" if body["ok"] == true => {
                if let Some(url) = body["url"].as_str() {
                    self.ask(
                        "Finish signing in in your browser",
                        vec![
                            "Open the following address on the Host, then refresh.".into(),
                            url.into(),
                        ],
                        "",
                        "",
                        Value::Null,
                    )
                } else {
                    self.refresh()
                }
            }
            "host.pickFolder" if body["ok"] == true => {
                let path = text(body, "path");
                if self.dialog == Dialog::Form {
                    self.set_field("localFolder", path)
                } else {
                    self.read_local(path)
                }
            }
            "folders.browse" if body["ok"] == true => self.host_folder(body),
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
        if id == "cancel" {
            if self.modal() {
                if self.pending.is_some() {
                    self.pending = Some(("obsolete".into(), Value::Null));
                    self.queue.clear()
                }
                self.cancel_dialog();
            } else if self.expanded {
                self.expanded = false
            } else if self.pending.is_none() {
                if self.id().is_empty() {
                    self.visible = false
                } else {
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
        if self.modal() {
            self.dialog_action(id);
            return self.next_command();
        }
        if self.filter_action(id) {
            return None;
        }
        match id {
            "home" => {
                self.site = Value::Null;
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
        let site = self.id().to_owned();
        let path = self.remote.path.clone();
        match id{
            "refresh"=>self.refresh(),
            "two" if self.local_allowed()||has(&self.hello,"folders")=>{self.two=true},
            "one"=>self.two=false,
            "remove"=>self.ask("Forget this remote?",vec![endpoint(&self.site),"Saved credentials will be removed. Remote files stay in place.".into()],"Forget",if self.site["unsaved"]==true{"sites.close"}else{"sites.remove"},json!({"id":site})),
            "keep" if self.site["unsaved"]==true=>{let n=name(&self.site).to_owned();self.single(Dialog::Keep,"name","Remote name",&n)}
            "signIn" if has(&self.site,"signIn")=>self.single(Dialog::SignIn,"token","Authorization token (optional)",""),
            "stopSignIn" if self.site["signingIn"]==true=>self.push("sites.signInCancel",json!({"id":site})),
            "local" if self.local_allowed()=>self.push("host.pickFolder",json!({"initialPath":self.local.path})),
            "localUp" if self.local_allowed()=>{
                if let Some(parent)=Path::new(&self.local.path).parent().and_then(Path::to_str).map(str::to_owned){self.read_local(&parent)}
            }
            "localUp" if has(&self.hello,"folders")=>{let parent=self.local.listing.clone();self.host_browse(&parent)}
            "localRefresh" if self.local.ready=>{let path=self.local.path.clone();if self.local_allowed(){self.read_local(&path)}else{self.host_browse(&path)}}
            "local" if has(&self.hello,"folders")=>self.host_browse(""),
            "path"=>self.single(Dialog::Path,"path","Remote folder",&path),
            "stars"=>self.dialog=Dialog::Stars,
            _ if !self.remote.ready=>{}
            "up"=>self.browse(path.rsplit_once('/').map(|(p,_)|if p.is_empty(){"/"}else{p}).unwrap_or("/"),false),
            "more" if !self.remote.listing.is_empty()&&self.remote.total>self.remote.items.len()=>self.push("sites.browse",json!({"id":site,"path":path,"offset":self.remote.items.len(),"limit":500,"listing":self.remote.listing})),
            "star"=>self.push("sites.star",json!({"id":site,"path":path,"starred":!rows(&self.site,"stars").iter().any(|v|v==&path)})),
            "mkdir" if has(&self.site,"newFolder")=>self.single(Dialog::Mkdir,"name","New folder",""),
            "rename" if self.remote.picked.len()==1=>{
                if let Some(v)=self.remote.selection().first(){
                    self.single(Dialog::Rename,"newName","Rename to",name(v));
                    self.target=json!({"id":site,"path":path,"name":name(v)})
                }
            }
            "delete"=>{
                let items=self.remote.selection();if items.is_empty(){return}
                if !items.iter().any(folder)&&(!has(&self.hello,"sitesDeleteFiles")||self.remote.listing.is_empty()){
                    self.notice="Refresh or update the Host for verified file deletion.".into();return
                }
                self.push("sites.count",json!({"id":site,"path":path,"items":items,"listing":self.remote.listing}))
            }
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
