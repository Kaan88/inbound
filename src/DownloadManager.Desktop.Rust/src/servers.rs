//! `load` takes ServerStore.servers and lastShown. Never retain sealedToken.
//! The shell routes commands and correlates replies (including host generation).
//! `server.test` probes the address without credentials. Only `server.save`
//! carries a one-use password. A null id means add, or This PC for switch.
//! Refresh `load` after changes; forward server.hello on each connection.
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
use std::net::{IpAddr, Ipv6Addr};

#[cfg(test)]
#[path = "servers/tests.rs"]
mod tests;
#[path = "servers/view.rs"]
mod view;

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}

struct Address {
    base: String,
    host: String,
    insecure: bool,
}

// Only emit an origin. Reject ambiguous authorities before asking for consent;
// the transport must independently enforce ServerAddress.MaySend.
fn address(raw: &str) -> Option<Address> {
    let raw = raw.trim();
    let typed = raw.split_once("://");
    let (scheme, rest) = typed.unwrap_or(("http", raw));
    let scheme = scheme.to_ascii_lowercase();
    let default = match scheme.as_str() {
        "http" => 80,
        "https" => 443,
        _ => return None,
    };
    let authority = rest.split(['/', '?', '#']).next()?;
    let (host, port) = if let Some(v6) = authority.strip_prefix('[') {
        let (ip, suffix) = v6.split_once(']')?;
        (
            format!("[{}]", ip.parse::<Ipv6Addr>().ok()?),
            if suffix.is_empty() {
                None
            } else {
                Some(suffix.strip_prefix(':')?)
            },
        )
    } else {
        let (host, port) = authority
            .split_once(':')
            .map_or((authority, None), |(h, p)| (h, Some(p)));
        if host.trim_matches('.').is_empty()
            || !host
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || ".-_".contains(c))
        {
            return None;
        }
        (host.to_ascii_lowercase(), port)
    };
    let port = match port {
        Some(s) if s.bytes().all(|b| b.is_ascii_digit()) => s.parse::<u16>().ok()?,
        Some(_) => return None,
        None if typed.is_none() => 8080,
        None => default,
    };
    if port == 0 {
        return None;
    }
    let suffix = if port == default {
        String::new()
    } else {
        format!(":{port}")
    };
    let local = host == "localhost"
        || host
            .trim_matches(['[', ']'])
            .parse::<IpAddr>()
            .is_ok_and(|ip| ip.is_loopback());
    Some(Address {
        base: format!("{scheme}://{host}{suffix}/"),
        host,
        insecure: scheme == "http" && !local,
    })
}

struct Entry {
    id: String,
    name: String,
    address: String,
    confirmed: bool,
    version: String,
    update: bool,
}

#[derive(Default, Copy, Clone, PartialEq, Eq)]
enum Page {
    #[default]
    Closed,
    Menu,
    List,
    Pair,
    Remove,
    Folder,
    NewFolder,
}
const CANCEL: &str = "server.cancel";
const FIELDS: [&str; 3] = ["server.name", "server.address", "server.password"];

#[derive(Default)]
pub struct Servers {
    tab: Option<(Rect, String)>,
    surface: crate::overlay::MenuSurface,
    entries: Vec<Entry>,
    active: Option<String>,
    selected: Option<String>,
    page: Page,
    previous: Page,
    require_password: bool,
    discard: bool,
    confirmed: bool,
    fields: [FramedField; 3],
    inputs: [FieldInput; 3],
    controls: Vec<(String, Rect)>,
    focus: String,
    caret: Option<Rect>,
    queued: Option<String>,
    pending: Option<&'static str>,
    message: String,
    offset: usize,
    capacity: usize,
    bar: crate::scrollbar::Bar,
    folders: bool,
    listing: Value,
    chosen: Option<String>,
    choose_after: bool,
}

impl Servers {
    pub(crate) fn focus_id(&self) -> &str {
        &self.focus
    }
    pub fn load(&mut self, entries: &[Value], active: Option<&str>) {
        self.entries.clear();
        for v in entries {
            let id = text(v, "id");
            let Some(addr) = address(text(v, "address")) else {
                continue;
            };
            if id.len() != 32
                || !id.bytes().all(|b| b.is_ascii_hexdigit())
                || self.entries.iter().any(|e| e.id.eq_ignore_ascii_case(id))
            {
                continue;
            }
            let name = text(v, "name").trim();
            self.entries.push(Entry {
                id: id.to_owned(),
                name: if name.is_empty() {
                    addr.host
                } else {
                    name.to_owned()
                },
                address: addr.base,
                confirmed: v["plainHttpConfirmed"] == true,
                version: text(v, "lastVersion").to_owned(),
                update: v["updateAvailable"] == true,
            });
            if self.entries.len() == 50 {
                break;
            }
        }
        if self.active.as_deref() != active {
            self.active = active.map(str::to_owned);
            self.folders = false;
            self.chosen = None;
            if matches!(self.page, Page::Folder | Page::NewFolder)
                || self.pending == Some("server.switch")
            {
                self.pending = None;
                self.show(Page::Closed);
            }
        }
        if let Some(v) = entries.iter().find(|v| {
            v["id"].as_str() == active && active.is_some() && v["capabilities"].is_array()
        }) {
            self.reply("server.hello", v);
        }
    }

    fn find(&self, id: Option<&str>) -> Option<&Entry> {
        self.entries.iter().find(|e| Some(e.id.as_str()) == id)
    }
    fn selected(&self) -> Option<&Entry> {
        self.find(self.selected.as_deref())
    }
    fn can_change(&self) -> bool {
        self.selected().is_some() && self.selected != self.active
    }

    pub(crate) fn loading_repair(&mut self) {
        self.show(Page::List);
        self.pending = Some("server.list");
    }

    pub(crate) fn open_repair(&mut self, id: &str, require_password: bool) -> bool {
        if self.page != Page::List
            || self.pending.is_some()
            || self.active.is_some()
            || self.find(Some(id)).is_none()
        {
            return false;
        }
        self.selected = Some(id.to_owned());
        self.previous = Page::Closed;
        self.show(Page::Pair);
        self.require_password = require_password;
        self.focus = FIELDS[if require_password { 2 } else { 1 }].into();
        true
    }
    pub fn visible(&self) -> bool {
        self.page != Page::Closed
    }
    pub fn take_action(&mut self) -> Option<String> {
        self.queued.take()
    }
    pub fn take_folder(&mut self) -> Option<String> {
        self.chosen.take()
    }
    pub fn caret(&self) -> Option<Rect> {
        self.caret
    }

    pub fn dirty(&self) -> bool {
        match self.page {
            Page::NewFolder => !self.fields[1].is_empty(),
            Page::Pair => {
                let old = self.selected();
                self.fields[0].text() != old.map_or("", |e| &e.name)
                    || self.fields[1].text() != old.map_or("", |e| &e.address)
                    || !self.fields[2].is_empty()
                    || self.confirmed != old.is_some_and(|e| e.confirmed)
            }
            _ => false,
        }
    }

    fn show(&mut self, page: Page) {
        self.page = page;
        self.require_password = false;
        self.choose_after = false;
        self.discard = false;
        self.offset = 0;
        self.bar.clear();
        self.message.clear();
        self.controls.clear();
        self.queued = None;
        self.caret = None;
        self.inputs = Default::default();
        self.fields = std::array::from_fn(|i| {
            let mut f = FramedField::new();
            f.set_escape_clears(false);
            f.field_mut().set_secret(i == 2);
            f
        });
        self.confirmed = false;
        self.focus = match page {
            Page::Menu => format!("server.switch:{}", self.active.as_deref().unwrap_or("")),
            Page::Pair => FIELDS[0].into(),
            Page::Folder => FIELDS[0].into(),
            Page::NewFolder => FIELDS[1].into(),
            _ => CANCEL.into(),
        };
        if page == Page::Pair
            && let Some(e) = self.selected()
        {
            let (name, addr, confirmed) = (e.name.clone(), e.address.clone(), e.confirmed);
            self.fields[0].field_mut().set_text(&name);
            self.fields[1].field_mut().set_text(&addr);
            self.confirmed = confirmed;
        }
        if !matches!(page, Page::Folder | Page::NewFolder) {
            self.listing = Value::Null;
        } else {
            self.fields[0]
                .field_mut()
                .set_text(text(&self.listing, "path"));
        }
    }

    pub fn open(&mut self, id: &str) {
        self.surface = Default::default();
        if self.pending.is_some() || self.dirty() {
            return;
        }
        self.previous = Page::Closed;
        match id {
            "servers-switch" => self.show(Page::Menu),
            "servers-list" => self.show(Page::List),
            "server-add" => {
                self.selected = None;
                self.show(Page::Pair);
            }
            "server-folder" => {
                self.chosen = None;
                self.listing = Value::Null;
                self.show(Page::Folder);
                if self.can_browse() {
                    self.queued = Some("server.roots".into())
                } else {
                    self.message = "This server can’t list its folders for this app.".into()
                }
            }
            _ => {}
        }
    }
    /// Populate a fresh Add form. Consent must still come from the HTTP checkbox.
    pub fn prefill_pairing(&mut self, name: &str, address: &str, password: &str) -> bool {
        if self.page != Page::Pair
            || self.selected.is_some()
            || self.pending.is_some()
            || self.discard
            || self.dirty()
        {
            return false;
        }
        for (field, value) in self.fields.iter_mut().zip([name, address, password]) {
            field.field_mut().set_text(value);
        }
        self.confirmed = false;
        self.message.clear();
        self.focus = CANCEL.into();
        self.caret = None;
        true
    }

    fn can_browse(&self) -> bool {
        self.folders && self.find(self.active.as_deref()).is_some()
    }

    fn back(&mut self) {
        self.show(match self.page {
            Page::Pair => self.previous,
            Page::Remove => Page::List,
            Page::NewFolder => Page::Folder,
            _ => Page::Closed,
        });
    }

    fn send(&mut self, kind: &'static str, body: Value) -> Option<(String, Value)> {
        self.pending = Some(kind);
        self.message.clear();
        self.caret = None;
        self.queued = None;
        Some((kind.into(), body))
    }

    fn invalid(&mut self, msg: &str) -> Option<(String, Value)> {
        self.message = msg.into();
        None
    }

    fn pair(&mut self, test: bool) -> Option<(String, Value)> {
        let Some(addr) = address(self.fields[1].text()) else {
            return self
                .invalid("Enter a host or HTTP(S) address without a user name or password.");
        };
        let same = self.selected().is_some_and(|e| e.address == addr.base);
        let keep = same && !self.require_password && self.fields[2].is_empty();
        if self.selected.is_some() && self.selected == self.active {
            return self.invalid("Switch to This PC before editing the active server.");
        }
        if self.selected.is_some() && self.selected().is_none() {
            return self.invalid("That server is no longer saved.");
        }
        if addr.insecure && !self.confirmed && (test || !keep) {
            return self.invalid("Allow unencrypted sign-in for this address, or use HTTPS.");
        }
        let mut body =
            json!({"address":addr.base,"plainHttpConfirmed":addr.insecure && self.confirmed});
        if test {
            return self.send("server.test", body);
        }
        if !keep && self.fields[2].is_empty() {
            return self.invalid("Type the server’s password to pair with this address.");
        }
        if self.selected.is_none() && self.entries.len() >= 50 {
            return self.invalid("At most 50 servers can be saved.");
        }
        let name: String = self.fields[0]
            .text()
            .chars()
            .filter(|c| !c.is_control())
            .collect();
        if name.trim().chars().count() > 80 {
            return self.invalid("Use at most 80 characters for the name.");
        }
        body["id"] = json!(self.selected);
        body["name"] = json!(name.trim());
        if !keep {
            body["password"] = json!(self.fields[2].text());
            self.fields[2] = FramedField::new();
            self.fields[2].field_mut().set_secret(true);
            self.fields[2].set_escape_clears(false);
            self.inputs[2] = FieldInput::new();
        }
        self.send("server.save", body)
    }

    pub fn action(&mut self, id: &str) -> Option<(String, Value)> {
        if id == CANCEL && self.pending == Some("folders.browse") {
            self.pending = None;
            self.chosen = None;
            self.show(Page::Closed);
            return None;
        }
        if self.pending.is_some() {
            return None;
        }
        if self.discard {
            match id {
                "server.discard" => self.back(),
                CANCEL => {
                    self.discard = false;
                    self.focus = FIELDS[usize::from(self.page == Page::NewFolder)].into();
                }
                _ => {}
            }
            return None;
        }
        if id == CANCEL {
            if self.dirty() {
                self.discard = true;
                self.focus = CANCEL.into();
                self.controls.clear();
                self.caret = None;
            } else {
                self.back();
            }
            return None;
        }
        let (verb, arg) = id.split_once(':').unwrap_or((id, ""));
        match (self.page, verb) {
            (Page::Menu, "server.list") => self.show(Page::List),
            (Page::Menu | Page::List, "server.add") => {
                self.previous = if self.page == Page::List {
                    Page::List
                } else {
                    Page::Closed
                };
                self.selected = None;
                self.show(Page::Pair);
            }
            (Page::List, "server.select") if self.find(Some(arg)).is_some() => {
                self.selected = Some(arg.into())
            }
            (Page::List, "server.edit") if self.can_change() => {
                self.previous = Page::List;
                self.show(Page::Pair);
            }
            (Page::List, "server.remove") if self.can_change() => self.show(Page::Remove),
            (Page::Remove, "server.confirm") if self.can_change() => {
                return self.send("server.remove", json!({"id":self.selected}));
            }
            (Page::Menu, "server.switch") | (Page::List, "server.show") => {
                let target = if self.page == Page::List {
                    Some(self.selected()?.id.as_str())
                } else {
                    (!arg.is_empty()).then_some(arg)
                };
                if target == self.active.as_deref() {
                    self.show(Page::Closed);
                } else if target.is_none() || self.find(target).is_some() {
                    return self.send("server.switch", json!({"id":target}));
                }
            }
            (Page::Pair, "server.http")
                if address(self.fields[1].text()).is_some_and(|a| a.insecure) =>
            {
                self.confirmed = !self.confirmed
            }
            (Page::Pair, "server.test" | "server.save") => return self.pair(verb == "server.test"),
            (Page::Folder | Page::NewFolder, _) if !self.can_browse() => return None,
            (Page::Folder, "server.new") if self.listing["path"].is_string() => {
                self.show(Page::NewFolder)
            }
            (Page::NewFolder, "server.create") => {
                let parent = self.listing["path"].as_str()?;
                let name = self.fields[1].text().trim();
                if matches!(name, "" | "." | "..")
                    || name.contains(['/', '\\', '\0'])
                    || name.chars().count() > 255
                {
                    return self.invalid("Enter a single folder name, up to 255 characters.");
                }
                return self.send("folders.create", json!({"parent":parent,"name":name}));
            }
            (
                Page::Folder,
                "server.roots" | "server.up" | "server.folder" | "server.browse" | "server.choose",
            ) => {
                let path = match verb {
                    "server.roots" => None,
                    "server.up" => self.listing["parent"].as_str(),
                    "server.folder" => Some(
                        self.listing["folders"].get(arg.parse::<usize>().ok()?)?["path"]
                            .as_str()?,
                    ),
                    _ => Some(self.fields[0].text().trim()).filter(|s| !s.is_empty()),
                };
                if verb == "server.choose" {
                    let path = path?;
                    if Some(path) == self.listing["path"].as_str() {
                        self.chosen = Some(path.into());
                        self.show(Page::Closed);
                        return None;
                    }
                    self.choose_after = true;
                }
                return self.send("folders.browse", json!({"path":path}));
            }
            _ => {}
        }
        None
    }

    pub fn reply(&mut self, kind: &str, body: &Value) {
        if kind == "server.hello" {
            self.folders = body["capabilities"]
                .as_array()
                .is_some_and(|a| a.iter().any(|c| c == "folders"));
            if !self.folders && matches!(self.page, Page::Folder | Page::NewFolder) {
                self.pending = None;
                self.show(Page::Closed);
            }
            return;
        }
        let Some(request) = self.pending else { return };
        let folder = request.starts_with("folders.");
        if kind != request && !(folder && kind == "folders.browseResult") && kind != "error" {
            return;
        }
        self.pending = None;
        let choose = std::mem::take(&mut self.choose_after);
        if kind == "error" || body["ok"] != true {
            self.message = if folder {
                body["error"]
                    .as_str()
                    .unwrap_or("Couldn’t open that folder.")
                    .into()
            } else {
                match request {
                    "server.save" => {
                        "Couldn’t save. Check the address, password and server access."
                    }
                    "server.remove" => "Couldn’t remove the server. Try again.",
                    "server.switch" => "Couldn’t switch. Check the pairing in Servers.",
                    _ => "Couldn’t reach an Inbound server at this address.",
                }
                .into()
            };
            return;
        }
        match request {
            "server.list" => {}
            "server.test" => {
                self.message = match body["serverName"].as_str() {
                    Some(name) => format!("Connected to {name}."),
                    None => "Server reached.".into(),
                }
            }
            "server.switch" => self.show(Page::Closed),
            "server.save" | "server.remove" => {
                self.selected = body["id"].as_str().map(str::to_owned);
                self.show(Page::List);
                if request == "server.remove" && body["unpaired"] == false {
                    self.message="Removed here. Remove this PC under Sign-in and browsers on the server too.".into();
                } else if request == "server.save" && body["unpaired"] == false {
                    self.message="Saved. Revoke the previous pairing under Sign-in and browsers on the old server.".into();
                }
            }
            _ if self.can_browse() => {
                self.listing = body.clone();
                if choose && !text(body, "path").is_empty() {
                    self.chosen = Some(text(body, "path").into());
                    self.show(Page::Closed);
                } else {
                    self.show(Page::Folder);
                }
            }
            _ => {}
        }
    }
}
