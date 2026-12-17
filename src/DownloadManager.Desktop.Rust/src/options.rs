//! Options. SettingsModel owns the revisioned document. Account, archive, Web UI
//! and rclone replies belong to separate Host contracts, never settings.update.
use crate::field_input::FieldInput;
use crate::{scrollbar::Bar, settings_model::SettingsModel};
use mdshared_ui::{
    controls::field::{self, FramedField},
    gfx::{Face, Painter, Rect, rgb},
    host::{Button, Cx, Event},
    keys::KeyName,
    platform,
    textfield::{FieldColors, FieldOutcome},
    theme::{DARK, LIGHT, Palette},
};
use serde_json::{Value, json};
use std::collections::HashMap;
use uuid::Uuid;
#[cfg(all(test, windows))]
mod acceptance;
mod firewall;
mod status;
mod validation;

type Command = (String, Value);
const LOCAL: [&str; 13] = [
    "General",
    "Save to",
    "Downloads",
    "Connection",
    "Proxy",
    "Site logins",
    "Updates",
    "Sounds",
    "TorBox account",
    "Torrents",
    "Extraction",
    "Web UI",
    "Remote files",
];
const MANAGED: [&str; 7] = [
    "This PC",
    "Sounds on this PC",
    "Server",
    "TorBox account",
    "Extraction",
    "Web UI on this PC",
    "Remote files on this PC",
];
const STORES: [(&str, &str, &str); 3] = [
    (
        "Chrome",
        "Chrome Web Store",
        "https://chromewebstore.google.com/detail/olhbcdbjdnfoiinllnlpandggadfabfm",
    ),
    (
        "Edge",
        "Microsoft Edge Add-ons",
        "https://microsoftedge.microsoft.com/addons/detail/ifoagddcenmjpbklkhghbdmgplldcdci",
    ),
    (
        "Firefox",
        "Firefox Add-ons",
        "https://addons.mozilla.org/firefox/addon/inbound-download-manager/",
    ),
];

struct Editor {
    field: FramedField,
    input: FieldInput,
    bounds: Rect,
    local_page: bool,
}
impl Editor {
    fn new(text: &str, secret: bool, local_page: bool) -> Self {
        let mut field = FramedField::new();
        field.set_escape_clears(false);
        if secret {
            field.field_mut().set_secret(true)
        } else {
            field = field.with_undo()
        }
        field.field_mut().set_text(text);
        Self {
            field,
            input: FieldInput::new(),
            bounds: Rect::default(),
            local_page,
        }
    }
}

#[derive(Default)]
struct AutoBar {
    bar: Bar,
    pressed: bool,
}

impl AutoBar {
    fn event(&mut self, event: &Event, offset: &mut f32, max: f32, page: f32) -> bool {
        let handled = self.bar.event(event, offset, max, page);
        match event {
            Event::Press {
                button: Button::Left,
                ..
            } => self.pressed = handled,
            Event::Release {
                button: Button::Left,
                ..
            } => {
                // A resize can remove the track before the button comes up.
                return std::mem::take(&mut self.pressed) || handled;
            }
            Event::Focus(false)
            | Event::Scale(_)
            | Event::PressLost {
                button: Button::Left,
            } => self.pressed = false,
            _ => {}
        }
        handled
    }

    fn draw(
        &mut self,
        p: &mut Painter<'_>,
        view: Rect,
        offset: f32,
        max: f32,
        hot: bool,
        pal: &Palette,
    ) {
        if max <= 0. || view.h <= 0. || !(hot || offset > 0. || self.pressed) {
            self.bar.clear();
            return;
        }
        let h = (view.h * view.h / (view.h + max)).max(22.).min(view.h);
        let track = Rect::new(view.right() - 12., view.y, 12., view.h);
        let thumb = Rect::new(
            view.right() - 7.,
            view.y + (view.h - h) * offset / max,
            4.,
            h,
        );
        self.bar.draw(p, track, thumb, pal.faint);
    }
}

#[derive(Default)]
pub struct Options {
    pub(crate) dense_rows: bool,
    pub(crate) saved_density: bool,
    pub(crate) applied_density: Option<bool>,
    visible: bool,
    managed: bool,
    hello: Value,
    model: SettingsModel,
    local: Option<SettingsModel>,
    edited_sounds: Vec<String>,
    page: usize,
    scroll: f32,
    max_scroll: f32,
    content_bar: AutoBar,
    nav_bar: AutoBar,
    nav_scroll: f32,
    nav_height: f32,
    nav: Rect,
    content: Rect,
    pointer: (f32, f32),
    focus: String,
    keyboard_focus: bool,
    caret: Option<Rect>,
    order: Vec<(String, Rect)>,
    editors: HashMap<String, Editor>,
    pending_action: Option<String>,
    invalid: HashMap<String, String>,
    removed_categories: Vec<(usize, Value)>,
    original_deletions: Value,
    reveal_page: bool,
    firewall: firewall::Firewall,
    notice: String,
    pending: String,
    close_after_save: bool,
    saving_web: bool,
    followup: Option<Command>,
    extraction_failure: Option<String>,
    validating_saved_key: bool,
    rclone_deferred: bool,
    rclone_retry: bool,
    local_offline: bool,
    server_offline: bool,
    saved_targets: Vec<String>,
    continuing: bool,
    confirm: String,
    extra: Value,
    archive_saved: Value,
    folder_target: String,
    folder_list: Value,
    combo: String,
}

fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => a
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(" "),
        Value::Null => String::new(),
        _ => v.to_string(),
    }
}
fn short_date(value: &str) -> String {
    let months = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    if let Some(date) = value.get(..10) {
        let mut parts = date.split('-');
        if let (Some(year), Some(month), Some(day)) = (parts.next(), parts.next(), parts.next())
            && let Ok(month) = month.parse::<usize>()
            && let Some(name) = months.get(month.wrapping_sub(1))
        {
            return format!("{} {name} {year}", day.trim_start_matches('0'));
        }
    }
    value.to_owned()
}
fn root(key: &str) -> &str {
    key.split('.').next().unwrap_or(key)
}
fn nested<'a>(mut v: &'a Value, key: &str) -> &'a Value {
    for part in key.split('.').skip(1) {
        v = if let Ok(i) = part.parse::<usize>() {
            &v[i]
        } else {
            &v[part]
        };
    }
    v
}
fn patch(mut v: &mut Value, key: &str, value: Value) {
    let remove = key.ends_with(".password") && value.is_null();
    let mut parts = key.split('.').skip(1).peekable();
    while let Some(part) = parts.next() {
        if remove && parts.peek().is_none() {
            if let Some(obj) = v.as_object_mut() {
                obj.remove(part);
            }
            return;
        }
        if let Ok(i) = part.parse::<usize>() {
            let Some(child) = v.get_mut(i) else { return };
            v = child;
        } else {
            if !v.is_object() {
                *v = json!({})
            }
            v = &mut v[part];
        }
    }
    *v = value;
}

impl Options {
    pub fn visible(&self) -> bool {
        self.visible
    }
    pub(crate) fn closing_draft(&self) -> bool {
        self.visible
            && !self.busy()
            && self.combo.is_empty()
            && self.confirm.is_empty()
            && self.folder_target.is_empty()
            && !self.firewall.reset_pending()
            && self.dirty()
    }
    pub(crate) fn force_cancel(&mut self) {
        *self = Self::default();
    }
    pub fn caret(&self) -> Option<Rect> {
        self.caret
    }
    pub fn take_action(&mut self) -> Option<String> {
        self.pending_action.take()
    }
    pub fn take_request(&mut self) -> Option<Command> {
        if let Some(cmd) = self.followup.take()
            && self.pending == cmd.0
        {
            return Some(cmd);
        }
        if let Some(cmd) = self.model.take_request() {
            return Some(cmd);
        }
        if let Some(local) = self.local.as_mut()
            && let Some(cmd) = local.take_request()
        {
            return Some(cmd);
        }
        if let Some(cmd) = self.take_status_request() {
            return Some(cmd);
        }
        let id = self.take_action()?;
        let follow = self.continuing;
        let request = self.action(&id);
        if follow && request.is_none() && !self.notice.is_empty() {
            self.partial_notice();
        }
        self.continuing = false;
        request
    }
    pub fn open(&mut self, hello: &Value, settings: &Value, managed: bool) {
        *self = Self {
            visible: true,
            managed,
            hello: hello.clone(),
            page: if managed { 2 } else { 0 },
            extra: json!({}),
            ..Self::default()
        };
        self.model.load(hello, settings, managed);
    }
    fn pages(&self) -> &'static [&'static str] {
        if self.managed { &MANAGED } else { &LOCAL }
    }
    pub(crate) fn show_torrents(&mut self) {
        if !self.managed
            && let Some(index) = self.pages().iter().position(|p| *p == "Torrents")
        {
            self.page(index);
        }
    }
    fn server(&self) -> &str {
        self.hello["serverName"]
            .as_str()
            .or_else(|| self.hello["name"].as_str())
            .unwrap_or("Managed server")
    }
    pub(crate) fn page_label(&self, key: &str) -> Option<String> {
        let i = key.strip_prefix("options.page:")?.parse::<usize>().ok()?;
        self.pages().get(i).map(|_| self.title(i))
    }

    fn title(&self, i: usize) -> String {
        if self.managed {
            if i == 2 {
                return self.server().into();
            }
            if matches!(i, 3 | 4) {
                return format!("{} ({})", MANAGED[i], self.server());
            }
        }
        self.pages()[i].into()
    }
    fn local_page(&self) -> bool {
        self.managed && matches!(self.page, 0 | 1 | 5 | 6)
    }
    fn has(&self, name: &str) -> bool {
        self.hello["capabilities"]
            .as_array()
            .is_some_and(|caps| caps.iter().any(|c| c == name))
    }
    fn can_browse(&self) -> bool {
        self.has(if self.managed {
            "folders"
        } else {
            "folderPicker"
        })
    }
    /// Attach only when the shell can route this PC's commands independently.
    pub fn attach_local(&mut self, hello: &Value, settings: &Value) {
        if self.managed {
            if hello.is_object() {
                self.local_offline = false;
            }
            if self.local.is_some() {
                self.settings_reply("settings.changed", settings, true);
            } else if hello.is_object() {
                self.editors.retain(|_, e| !e.local_page);
                self.local
                    .get_or_insert_with(SettingsModel::default)
                    .load(hello, settings, false);
            }
            if hello.is_object() {
                self.status_reconnected();
            }
        }
    }
    pub(crate) fn disconnect_local(&mut self) {
        self.local_offline = true;
        self.firewall.reset_consent();
    }
    pub(crate) fn server_online(&mut self, online: bool) {
        self.server_offline = !online;
        if !self.managed && !online {
            self.firewall.reset_consent();
        }
    }
    fn partial_notice(&mut self) {
        if let Some(error) = self.extraction_failure.take() {
            self.notice = format!("Extraction: {error}. {}", self.notice);
        }
        if !self.saved_targets.is_empty() {
            self.notice = format!("Saved: {}. {}", self.saved_targets.join(", "), self.notice);
            self.saved_targets.clear();
        }
    }
    pub(crate) fn correlated(&mut self, local: bool, kind: &str, body: &Value) {
        if self.managed && self.command_is_local() != local {
            return;
        }
        if self.pending == "remote.account.setKey" && kind == "remote.account.result" {
            if body["ok"] != true || body["error"].is_string() {
                self.reply("error", body);
                return;
            }
            self.pending.clear();
            self.update_account(body);
            self.editors.remove("$secret.api");
            self.validating_saved_key = true;
            self.followup = self.request("remote.account.validate", json!({"provider":"torbox"}));
            self.notice = "Key saved. Validating…".into();
        } else if self.model.busy() || self.local.as_ref().is_some_and(SettingsModel::busy) {
            self.reply(
                if kind == "settings.result" {
                    kind
                } else {
                    "error"
                },
                body,
            );
        } else {
            self.reply(kind, body);
        }
    }
    /// Pass snapshot.status for the same local connection used by open().
    pub fn set_extension_status(&mut self, status: &Value) {
        if self.visible && !self.managed {
            self.extra["extensionsSeen"] = status["extensionsSeen"].clone();
            self.extra["browserIntegration"] = status["browserIntegration"].clone();
        }
    }
    pub fn command_is_local(&self) -> bool {
        !self.managed
            || self.local.as_ref().is_some_and(SettingsModel::busy)
            || self.pending.starts_with("webui.")
            || self.pending.starts_with("sites.")
    }
    pub(crate) fn busy(&self) -> bool {
        self.firewall_running()
            || self.model.busy()
            || self.local.as_ref().is_some_and(SettingsModel::busy)
            || !self.pending.is_empty()
    }
    pub(crate) fn dirty(&self) -> bool {
        self.dense_rows != self.saved_density
            || self.model.dirty()
            || self.local.as_ref().is_some_and(SettingsModel::dirty)
            || self.extra["archive"] != self.archive_saved
            || self.web_dirty()
            || self.unsaved_password()
            || !self.invalid.is_empty()
            || !self.secret("$secret.api").is_empty()
    }
    fn scoped_extraction(&self) -> bool {
        self.managed && self.hello["hostKind"] == "windows"
    }
    // Match HostCommandDispatcher.RefuseArchiveFor against the last accepted
    // settings, not the draft: turning an option off is reversible until Apply.
    fn extraction_choice_allowed(&self, key: &str, value: &str) -> bool {
        if !self.scoped_extraction() {
            return true;
        }
        match key {
            "$archive.folder" => value.trim() == text(&self.archive_saved["folder"]).trim(),
            "$archive.destination" if value == "folder" => {
                !text(&self.archive_saved["folder"]).trim().is_empty()
            }
            "$archive.deleteArchives" if value == "true" => {
                self.archive_saved["deleteArchives"] == true
            }
            "$archive.conflictPolicy" if value.trim().eq_ignore_ascii_case("overwrite") => {
                text(&self.archive_saved["conflictPolicy"]).eq_ignore_ascii_case("overwrite")
            }
            _ => true,
        }
    }
    fn supports_desktop_option(&self, key: &str) -> bool {
        self.local
            .as_ref()
            .unwrap_or(&self.model)
            .supports_desktop_option(key)
    }
    fn allowed(&self, key: &str) -> bool {
        if key == "$archive.folder" && self.scoped_extraction() {
            return false;
        }
        if self.local_page() && self.local.is_none() {
            return false;
        }
        if key.starts_with("$secret.") {
            return true;
        }
        if let Some(k) = key.strip_prefix('$') {
            return !self.extra[root(k)].is_null();
        }
        if self.local_page() {
            return self.local.as_ref().is_some_and(|m| m.allowed(root(key)));
        }
        self.model.allowed(root(key))
    }
    fn get(&self, key: &str) -> &Value {
        if let Some(k) = key.strip_prefix('$') {
            nested(&self.extra[root(k)], key)
        } else if self.local_page() {
            self.local
                .as_ref()
                .map_or(&Value::Null, |m| nested(m.value(root(key)), key))
        } else {
            nested(self.model.value(root(key)), key)
        }
    }
    fn set(&mut self, key: &str, v: Value) {
        if !self.allowed(key)
            || (key.starts_with("$archive.") && !self.extraction_choice_allowed(key, &text(&v)))
        {
            return;
        }
        if key.starts_with("eventSoundFiles.") && !self.edited_sounds.iter().any(|k| k == key) {
            self.edited_sounds.push(key.into());
        }
        if let Some(k) = key.strip_prefix('$') {
            patch(&mut self.extra[root(k)], key, v)
        } else {
            let m = if self.local_page() {
                let Some(m) = self.local.as_mut() else { return };
                m
            } else {
                &mut self.model
            };
            let mut doc = m.value(root(key)).clone();
            patch(&mut doc, key, v);
            m.set(root(key), doc)
        }
    }
    fn checked(&self, key: &str) -> bool {
        self.get(key).as_bool().unwrap_or_else(|| {
            key == "useTorrentCategoryFolders" && self.get("useCategoryFolders") == true
        })
    }
    fn display(&self, key: &str) -> String {
        if key.starts_with("$secret.") {
            return String::new();
        }
        let v = self.get(key);
        match key {
            "proxy.address" => v
                .as_str()
                .unwrap_or("")
                .split_once("://")
                .map_or_else(|| text(v), |(_, host)| host.to_string()),
            "globalSpeedLimitBytesPerSecond" | "torrentUploadLimit"
                if v.as_u64().is_some_and(|n| n > 0) =>
            {
                (v.as_u64().unwrap() as f64 / 1024.).to_string()
            }
            k if k.starts_with("torrent") && v.as_f64() == Some(0.) => String::new(),
            "$web.alsoReachableAs" => text(v).replace(' ', ", "),
            _ => text(v),
        }
    }
    fn scheme(&self) -> &str {
        self.get("proxy.address")
            .as_str()
            .and_then(|s| s.split_once("://"))
            .map_or("http", |(scheme, _)| scheme)
    }
    fn edit(&mut self, key: &str, raw: &str) {
        self.firewall.reset_consent();
        self.notice.clear();
        self.invalid.remove(key);
        if key.starts_with("$secret.") {
            return;
        }
        let s = raw.trim();
        let invalid = || {
            format!(
                "Enter a valid number for {}.",
                key.rsplit('.').next().unwrap_or(key)
            )
        };
        let v = match key {
            k if k.starts_with("eventSoundFiles.") && s.is_empty() => Value::Null,
            "proxy.address"
                if !s.contains("://")
                    && self.get(key).as_str().is_some_and(|v| v.contains("://")) =>
            {
                json!(format!("{}://{s}", self.scheme()))
            }
            "globalSpeedLimitBytesPerSecond" | "torrentUploadLimit" => {
                let n = s.parse::<f64>().ok();
                if s.is_empty() || (key == "torrentUploadLimit" && n == Some(0.)) {
                    if key == "torrentUploadLimit" {
                        json!(0)
                    } else {
                        Value::Null
                    }
                } else if let Some(bytes) = n.map(|n| (n * 1024.).round())
                    && (1. ..i64::MAX as f64).contains(&bytes)
                {
                    json!(bytes as i64)
                } else {
                    self.invalid.insert(key.into(), invalid());
                    return;
                }
            }
            "torrentSeedRatio" | "torrentSeedHours" => {
                if s.is_empty() {
                    json!(0)
                } else if let Ok(n) = s.parse::<f64>()
                    && n.is_finite()
                    && n >= 0.
                {
                    json!(n)
                } else {
                    self.invalid.insert(key.into(), invalid());
                    return;
                }
            }
            k if matches!(
                k,
                "maxConcurrentDownloads"
                    | "defaultConnections"
                    | "maxConnectionsPerHost"
                    | "updateCheckIntervalHours"
                    | "torrentListenPort"
                    | "torrentSeedsAtOnce"
                    | "torrentConnectionsPerTorrent"
                    | "torrentMaxConnections"
                    | "$web.port"
                    | "$sites.maxTransfers"
            ) || k.ends_with(".maxConnections") =>
            {
                if s.is_empty() && k.starts_with("torrent") {
                    json!(0)
                } else if let Ok(n) = s.parse::<i32>()
                    && n >= 0
                    && (k != "$web.port" || (1024..=65535).contains(&n))
                    && (k != "$sites.maxTransfers" || (1..=10).contains(&n))
                {
                    json!(n)
                } else {
                    self.invalid.insert(key.into(), invalid());
                    return;
                }
            }
            "$web.alsoReachableAs" => {
                let mut names = Vec::new();
                for name in s
                    .split(|c: char| c.is_whitespace() || c == ',' || c == ';')
                    .map(|t| t.trim_end_matches('.').to_lowercase())
                    .filter(|t| !t.is_empty())
                {
                    if !names.contains(&name) {
                        names.push(name);
                    }
                }
                json!(names)
            }
            k if k.ends_with(".extensions") => json!(
                s.split(|c: char| c.is_whitespace() || c == ',' || c == ';')
                    .filter(|t| !t.is_empty())
                    .collect::<Vec<_>>()
            ),
            k if k.ends_with(".password") => {
                if raw.is_empty() {
                    Value::Null
                } else {
                    json!(raw)
                }
            }
            k if k.starts_with("categoryFolders.") && s.is_empty() => {
                let mut map = self.get("categoryFolders").clone();
                if let Some(obj) = map.as_object_mut() {
                    obj.remove(&k["categoryFolders.".len()..]);
                }
                self.set("categoryFolders", map);
                return;
            }
            "postDownloadCommand" if s.is_empty() => Value::Null,
            _ => json!(s),
        };
        self.set(key, v);
    }
    fn secret(&self, k: &str) -> &str {
        self.editors.get(k).map_or("", |e| e.field.text())
    }
    fn clear_focus(&mut self) {
        if let Some(e) = self.editors.get_mut(&self.focus) {
            e.field.field_mut().set_preedit(None);
            e.field.cancel_press();
            e.input.cancel();
        }
        self.focus.clear();
        self.caret = None;
    }
    pub fn timer<M: 'static>(&mut self, cx: &mut Cx<'_, M>, name: &str) {
        if let Some(e) = self.editors.get_mut(&self.focus) {
            e.field.on_timer(cx, &mut e.input, e.bounds, name);
        }
    }
    pub(crate) fn cancel_scroll(&mut self) {
        self.scrollbar_event(&Event::PressLost {
            button: Button::Left,
        });
    }
    fn scrollbar_event(&mut self, event: &Event) -> bool {
        let nav_max = self.nav_max();
        let nav = self
            .nav_bar
            .event(event, &mut self.nav_scroll, nav_max, self.nav.h);
        let content =
            self.content_bar
                .event(event, &mut self.scroll, self.max_scroll, self.content.h);
        nav || content
    }
    pub fn event<M: 'static>(&mut self, cx: &mut Cx<'_, M>, event: &Event) -> bool {
        if !self.visible {
            return false;
        }
        let old_pointer = self.pointer;
        match event {
            Event::PointerMove { x, y } | Event::Release { x, y, .. } => self.pointer = (*x, *y),
            Event::Press { x, y, .. } => {
                self.pointer = (*x, *y);
                self.keyboard_focus = false;
            }
            Event::PointerLeave => self.pointer = (-1., -1.),
            _ => {}
        }
        if [self.nav, self.content].iter().any(|view| {
            view.contains(old_pointer.0, old_pointer.1)
                != view.contains(self.pointer.0, self.pointer.1)
        }) {
            cx.request_redraw_all();
        }
        let menu = self
            .editors
            .get(&self.focus)
            .is_some_and(|e| e.input.menu_open());
        if ((!menu && !self.busy()) || self.nav_bar.pressed || self.content_bar.pressed)
            && self.scrollbar_event(event)
        {
            cx.request_redraw_all();
            return true;
        }
        if self.busy() {
            return false;
        }
        if !menu {
            if let Event::Wheel { dy, .. } = event {
                if self.nav.contains(self.pointer.0, self.pointer.1) {
                    self.nav_scroll = (self.nav_scroll - dy).clamp(0., self.nav_max());
                } else {
                    self.scroll = (self.scroll - dy).clamp(0., self.max_scroll)
                }
                cx.request_redraw_all();
                return true;
            }
            if let Event::Key(k) = event
                && !k.mods.alt
                && !k.mods.ctrl
            {
                match k.name {
                    Some(KeyName::Tab) if !self.order.is_empty() => {
                        let n = self.order.len();
                        let pos = self.order.iter().position(|(id, _)| id == &self.focus);
                        let next = if k.mods.shift {
                            (pos.unwrap_or(0) + n - 1) % n
                        } else {
                            pos.map_or(0, |i| (i + 1) % n)
                        };
                        let (id, r) = self.order[next].clone();
                        cx.cancel_ime_composition();
                        self.clear_focus();
                        if id.starts_with("options.page:") {
                            self.nav_scroll = reveal(self.nav_scroll, self.nav, r, self.nav_max())
                        } else if !matches!(
                            id.as_str(),
                            "options.ok" | "options.apply" | "options.cancel"
                        ) {
                            self.scroll = reveal(self.scroll, self.content, r, self.max_scroll)
                        }
                        self.focus = id;
                        self.keyboard_focus = true;
                        cx.request_redraw_all();
                        return true;
                    }
                    Some(KeyName::PageUp | KeyName::PageDown) => {
                        let delta = if k.name == Some(KeyName::PageUp) {
                            -1.
                        } else {
                            1.
                        };
                        self.scroll = (self.scroll + delta * self.content.h * 0.85)
                            .clamp(0., self.max_scroll);
                        cx.request_redraw_all();
                        return true;
                    }
                    Some(KeyName::Up | KeyName::Down)
                        if self.focus.starts_with("options.page:") =>
                    {
                        let i = self.focus["options.page:".len()..]
                            .parse::<usize>()
                            .unwrap_or(self.page);
                        let n = self.pages().len();
                        let index = if k.name == Some(KeyName::Up) {
                            (i + n - 1) % n
                        } else {
                            (i + 1) % n
                        };
                        let id = format!("options.page:{index}");
                        if let Some((_, r)) = self.order.iter().find(|(target, _)| target == &id) {
                            self.keyboard_focus = true;
                            self.nav_scroll = reveal(self.nav_scroll, self.nav, *r, self.nav_max());
                            self.pending_action = Some(id);
                        }
                        return true;
                    }
                    Some(KeyName::Space | KeyName::Enter)
                        if self.focus.starts_with("options.")
                            && self.order.iter().any(|(id, _)| id == &self.focus) =>
                    {
                        if !k.repeat {
                            self.keyboard_focus = true;
                            self.pending_action = Some(self.focus.clone())
                        }
                        return true;
                    }
                    _ => {}
                }
            }
        }
        cx.set_ime_focus(self.caret);
        let mut keys = vec![self.focus.clone()];
        if let Event::Press { x, y, .. } = event {
            // A partially scrolled field still uses its full text layout, but
            // never receives a click through the fixed header or footer.
            if !menu && !self.content.contains(*x, *y) {
                keys.clear();
            } else {
                keys.extend(
                    self.editors
                        .iter()
                        .filter(|(id, e)| {
                            **id != self.focus && e.bounds.w > 0. && e.bounds.contains(*x, *y)
                        })
                        .map(|(id, _)| id.clone()),
                );
            }
        }
        for key in keys {
            let Some(e) = self.editors.get_mut(&key) else {
                continue;
            };
            let outcome =
                e.input
                    .framed_event(cx, &mut e.field, e.bounds, key == self.focus, event);
            match outcome {
                FieldOutcome::Focus => {
                    if self.focus != key {
                        cx.cancel_ime_composition();
                        self.clear_focus();
                        self.focus = key;
                    }
                    if let Some(editor) = self.editors.get(&self.focus) {
                        self.scroll =
                            reveal(self.scroll, self.content, editor.bounds, self.max_scroll);
                    }
                    cx.request_redraw_all();
                }
                FieldOutcome::Edited => {
                    let raw = e.field.text().to_owned();
                    self.edit(&key, &raw);
                    cx.request_redraw_all();
                }
                _ => {}
            }
            if outcome.taken() {
                return true;
            }
        }
        if let Event::Press { x, y, .. } = event {
            cx.cancel_ime_composition();
            self.clear_focus();
            if let Some((id, _)) = self.order.iter().find(|(id, r)| {
                id.starts_with("options.")
                    && r.contains(*x, *y)
                    && (self.content.contains(*x, *y)
                        || id.starts_with("options.page:") && self.nav.contains(*x, *y)
                        || matches!(
                            id.as_str(),
                            "options.ok"
                                | "options.cancel"
                                | "options.apply"
                                | "options.useFolder"
                                | "options.back"
                        ))
            }) {
                self.focus = id.clone();
            }
            cx.set_ime_focus(None);
            cx.request_redraw_all();
        }
        false
    }
    fn request(&mut self, kind: &str, body: Value) -> Option<Command> {
        if kind.starts_with("webui.") {
            self.firewall.web_verified = false;
            self.firewall.reset_consent();
        }
        self.pending = kind.into();
        Some((kind.into(), body))
    }
    fn select_page(&mut self, index: usize) {
        self.firewall.reset_consent();
        self.page = index;
        self.reveal_page = true;
        self.scroll = 0.;
        self.combo.clear();
        self.confirm.clear();
        self.clear_focus();
        self.focus = format!("options.page:{index}");
    }
    fn page(&mut self, index: usize) -> Option<Command> {
        if index >= self.pages().len() {
            return None;
        }
        self.select_page(index);
        if self.local_page() && self.local.is_none() {
            return None;
        }
        match self.pages()[index] {
            "TorBox account" if !self.has("remote") => {
                self.notice = "This Host does not offer provider accounts.".into();
                None
            }
            "Torrents" if !self.has("torrents") => {
                self.notice = "Torrents are unavailable on this Host.".into();
                None
            }
            "Extraction" if !self.has("archives") => {
                self.notice = "Extraction is unavailable on this Host.".into();
                None
            }
            "Remote files" if !self.has("sites") => {
                self.notice = "Remote files is unavailable on this Host.".into();
                None
            }
            "TorBox account" => self.request("remote.account.get", json!({"provider":"torbox"})),
            "Extraction" if self.archive_saved.is_null() => {
                self.request("archive.settings.get", json!({}))
            }
            "Web UI" | "Web UI on this PC" | "Remote files" | "Remote files on this PC" => {
                self.refresh_status()
            }
            _ => None,
        }
    }
    fn list_action(&mut self, op: &str, key: &str, i: usize) {
        if !self.allowed(key) {
            return;
        }
        let mut entries = self.get(key).as_array().cloned().unwrap_or_default();
        match op {
            "add"=>entries.push(match key{
                "favoriteFolders"=>json!({"name":"","path":""}),
                "siteLogins"=>json!({"id":Uuid::new_v4().to_string(),"site":"","username":"","hasPassword":false}),
                "connectionProfiles"=>json!({"pattern":"","maxConnections":4}),
                "customCategories"=>json!({"id":Uuid::new_v4().simple().to_string(),"name":"","extensions":[]}),
                _=>return
            }),
            "remove" if i<entries.len()=>{
                let old=entries.remove(i);
                if key=="customCategories" && old["id"].as_str().is_some_and(|id|self.model.original_category(id)){
                    if self.removed_categories.is_empty() {
                        self.original_deletions = self.get("deleteCategoryIds").clone();
                    }
                    let mut removed=self.get("deleteCategoryIds").as_array().cloned().unwrap_or_default();
                    removed.push(old["id"].clone());self.set("deleteCategoryIds",Value::Array(removed));
                    // Keep a position relative to the complete list, so individual
                    // removals can be undone in any order.
                    let mut index = i;
                    for (hidden, _) in &self.removed_categories {
                        if *hidden <= index {
                            index += 1;
                        }
                    }
                    let slot = self.removed_categories.partition_point(|(pos, _)| *pos < index);
                    self.removed_categories.insert(slot, (index, old));
                }
            }
            "undo" if key=="customCategories" && self.allowed("deleteCategoryIds") => {
                if i >= self.removed_categories.len() { return; }
                let (index, row) = self.removed_categories.remove(i);
                let ids = if self.removed_categories.is_empty() {
                    self.original_deletions.take()
                } else {
                    let mut ids = self.get("deleteCategoryIds").clone();
                    if let Some(ids) = ids.as_array_mut() {
                        ids.retain(|id| *id != row["id"]);
                    }
                    ids
                };
                entries.insert(index.saturating_sub(i).min(entries.len()), row);
                self.set("deleteCategoryIds", ids);
            }
            "up" if i>0&&i<entries.len()=>entries.swap(i,i-1),
            "down" if i+1<entries.len()=>entries.swap(i,i+1),
            _=>return
        }
        self.editors.retain(|k, _| root(k) != key);
        self.invalid.retain(|k, _| root(k) != key);
        self.set(key, Value::Array(entries));
    }
    fn save(&mut self, close: bool) -> Option<Command> {
        if !self.continuing {
            self.saved_targets.clear();
        }
        if let Some((page, message)) = self.first_problem() {
            if page != self.page {
                self.select_page(page);
            }
            self.notice = message;
            return None;
        }
        if let Some(problem) = self.web_problem() {
            self.select_web();
            self.notice = problem.into();
            return None;
        }
        if self.scoped_extraction()
            && ["folder", "destination", "deleteArchives", "conflictPolicy"]
                .iter()
                .any(|&key| {
                    let value = &self.extra["archive"][key];
                    value != &self.archive_saved[key]
                        && !self.extraction_choice_allowed(&format!("$archive.{key}"), &text(value))
                })
        {
            self.select_page(
                MANAGED
                    .iter()
                    .position(|&name| name == "Extraction")
                    .unwrap(),
            );
            self.notice =
                "Change the folder or enable deletion or overwrite in the app on the remote PC."
                    .into();
            return None;
        }
        if self.server_offline
            && (self.model.dirty() || self.extra["archive"] != self.archive_saved)
        {
            self.notice = "The server is disconnected. Reconnect before saving.".into();
            return None;
        }
        if self.local_offline && self.local.as_ref().is_some_and(SettingsModel::dirty) {
            self.notice = "This PC is disconnected. Reconnect before saving.".into();
            return None;
        }
        for m in std::iter::once(&self.model).chain(self.local.iter()) {
            if m.dirty()
                && let Err(e) = m.preflight()
            {
                self.notice = e;
                return None;
            }
        }
        self.close_after_save = close;
        if self.model.dirty() {
            match self.model.save() {
                Ok(cmd) => return Some(cmd),
                Err(error) => {
                    self.notice = error;
                    return None;
                }
            }
        }
        self.save_remaining(close)
    }
    fn sound_problem(&self) -> Option<String> {
        let sounds = self
            .local
            .as_ref()
            .unwrap_or(&self.model)
            .value("eventSoundFiles");
        for key in &self.edited_sounds {
            let Some(path) = nested(sounds, key).as_str() else {
                return Some("Choose a WAV file or select another sound mode.".into());
            };
            if matches!(path, "" | "@system") {
                continue;
            }
            let path = std::path::Path::new(path);
            if !path.is_absolute()
                || !path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("wav"))
                || !path
                    .metadata()
                    .is_ok_and(|m| m.is_file() && (1..=10 * 1024 * 1024).contains(&m.len()))
            {
                return Some("Choose an existing WAV file up to 10 MB.".into());
            }
        }
        None
    }
    fn save_remaining(&mut self, close: bool) -> Option<Command> {
        // Extraction belongs to the selected Host. In managed mode its
        // acknowledgement must precede both writes to This PC.
        if self.extra["archive"] != self.archive_saved {
            let mut changes = json!({});
            for k in [
                "autoExtract",
                "destination",
                "folder",
                "preserveFolders",
                "conflictPolicy",
                "deleteArchives",
            ] {
                if self.extra["archive"][k] != self.archive_saved[k] {
                    changes[k] = self.extra["archive"][k].clone()
                }
            }
            return self.request("archive.settings.set", changes);
        }
        if let Some(m) = self.local.as_mut()
            && m.dirty()
        {
            return match m.save() {
                Ok(cmd) => Some(cmd),
                Err(e) => {
                    self.notice = e;
                    None
                }
            };
        }
        if self.web_dirty() {
            return self.start_web_save();
        }
        let density = (self.dense_rows != self.saved_density).then_some(self.dense_rows);
        self.saved_density = self.dense_rows;
        if close {
            *self = Self::default()
        } else {
            self.notice = "Settings saved.".into()
        }
        self.applied_density = density;
        None
    }
    pub fn action(&mut self, id: &str) -> Option<Command> {
        if !self.visible || self.busy() {
            return None;
        }
        let action = id.strip_prefix("options.")?;
        self.notice.clear();
        if let Some(op) = action.strip_prefix("firewall:") {
            self.firewall_action(op);
            return None;
        }
        if self.firewall.reset_consent() && action == "cancel" {
            return None;
        }
        if action == "cancel" {
            if !self.combo.is_empty() {
                self.combo.clear()
            } else if !self.confirm.is_empty() {
                self.confirm.clear()
            } else if !self.folder_target.is_empty() {
                self.end_browse()
            } else if !self.secret("$secret.api").is_empty() {
                self.show_unsaved_key();
            } else {
                self.force_cancel()
            }
            return None;
        }
        let mut parts = action.split(':');
        let op = parts.next()?;
        let key = parts.next().unwrap_or("");
        let arg = parts.next().unwrap_or("");
        if op != "combo" {
            self.combo.clear()
        }
        if op != "confirm" {
            self.confirm.clear()
        }
        match op {
            "page" => return self.page(key.parse().ok()?),
            "ok" | "apply" => return self.save(op == "ok"),
            "store" => {
                platform::open_url(STORES.get(key.parse::<usize>().ok()?)?.2);
            }
            "serverWeb" => {
                platform::open_url(self.hello["serverUrl"].as_str()?);
            }
            _ if self.local_page() && self.local.is_none() => return None,
            "density" => self.dense_rows = !self.dense_rows,
            "toggle" => {
                let on = !self.checked(key);
                self.set(key, json!(on));
                if key == "proxy.clearPassword" && on {
                    self.set("proxy.password", Value::Null);
                    self.editors.remove("proxy.password");
                }
            }
            "combo" => {
                if self.combo == key {
                    self.combo.clear()
                } else {
                    self.combo = key.into()
                }
            }
            "choose" => {
                if key == "proxy.scheme" {
                    let host = self.display("proxy.address");
                    if self.scheme().eq_ignore_ascii_case(arg) {
                        return None;
                    }
                    self.set(
                        "proxy.address",
                        if arg == "http" {
                            json!(host)
                        } else {
                            json!(format!("{arg}://{host}"))
                        },
                    );
                    self.editors.remove("proxy.address");
                    return None;
                }
                let value = match arg {
                    "true" => json!(true),
                    "false" => json!(false),
                    _ => json!(arg),
                };
                self.set(key, value)
            }
            "sound" => {
                self.editors.remove(key);
                self.set(
                    key,
                    match arg {
                        "system" => json!("@system"),
                        "off" => json!(""),
                        _ => Value::Null,
                    },
                );
            }
            "add" | "remove" | "up" | "down" | "undo" => {
                self.list_action(op, key, arg.parse().unwrap_or(0))
            }
            "favorite"
                if !self.managed
                    && matches!(
                        key,
                        "defaultDownloadDirectory"
                            | "torrentCategoryFoldersRoot"
                            | "$archive.folder"
                    ) =>
            {
                let path = self
                    .get("favoriteFolders")
                    .get(arg.parse::<usize>().ok()?)?["path"]
                    .as_str()?
                    .trim()
                    .to_owned();
                if !path.is_empty() && self.allowed(key) {
                    self.set(key, json!(path));
                    self.editors.remove(key);
                }
            }
            "browse" if self.allowed(key) && self.can_browse() => {
                if self.managed {
                    self.folder_target = key.into();
                    self.scroll = 0.;
                    return self.request("folders.browse", json!({"path":null}));
                }
                return self
                    .request("host.pickFolder", json!({"initialPath":self.get(key)}))
                    .inspect(|_| self.folder_target = key.into());
            }
            "dir" if self.managed => {
                let path = match key {
                    "parent" => self.folder_list["parent"].clone(),
                    "root" => self.folder_list["roots"][arg.parse::<usize>().ok()?].clone(),
                    _ => self.folder_list["folders"][arg.parse::<usize>().ok()?]["path"].clone(),
                };
                return self.request("folders.browse", json!({"path":path}));
            }
            "useFolder" => {
                self.pick(self.folder_list["path"].clone());
                self.end_browse()
            }
            "back" => self.end_browse(),
            "file" if (!self.managed || self.local_page()) && self.allowed(key) => {
                let files = if key == "$sites.ownRclonePath" {
                    platform::pick_files(
                        None,
                        "rclone",
                        if cfg!(windows) { &["exe"] } else { &["*"] },
                    )
                } else {
                    platform::pick_files(None, "Wave audio", &["wav"])
                };
                if let Some(path) = files.first() {
                    self.editors.remove(key);
                    self.edit(key, &path.to_string_lossy())
                }
            }
            "discardKey" if self.pages()[self.page] == "TorBox account" => {
                self.editors.remove("$secret.api");
            }
            "saveKey" if self.has("remote") => {
                let secret = self.secret("$secret.api").trim().to_owned();
                if secret.is_empty() {
                    return None;
                }
                return self.request(
                    "remote.account.setKey",
                    json!({"provider":"torbox","key":secret}),
                );
            }
            "validate" if self.has("remote") => {
                return self.request("remote.account.validate", json!({"provider":"torbox"}));
            }
            "clearKey"
                if self.has("remote")
                    && (self.checked("$account.hasKey")
                        || self.checked("$account.keyUnreadable")) =>
            {
                self.confirm = "clearKey".into()
            }
            "confirm" if self.has("remote") && self.confirm == "clearKey" => {
                self.confirm.clear();
                return self.request("remote.account.clearKey", json!({"provider":"torbox"}));
            }
            "password" if (!self.managed || self.local_page()) && self.extra["web"].is_object() => {
                let password = self.secret("$secret.password").to_owned();
                if !(8..=1024).contains(&password.encode_utf16().count())
                    || password != self.secret("$secret.again")
                {
                    self.notice = "Enter matching passwords of 8 to 1024 characters.".into();
                    return None;
                }
                return self.request("webui.setPassword",json!({"password":password,"keepPairedBrowsers":self.checked("$web.keepPairedBrowsers")}));
            }
            "webToggle" if self.allowed("$web.enabled") => {
                let on = !self.checked("$web.enabled");
                if on && !self.checked("$web.hasPassword") {
                    self.notice = "Set a password before enabling the Web UI.".into();
                } else {
                    self.set("$web.enabled", json!(on));
                }
            }
            "webCheck" if !self.managed || self.local_page() => {
                return self.request("webui.recheck", json!({}));
            }
            "webOpen"
                if (!self.managed || self.local_page()) && self.get("$web.state") == "running" =>
            {
                return self.request("webui.openTicket", json!({}));
            }
            "sitesToggle" | "sitesAuto" | "sitesPath" | "sitesTransfers"
                if !self.managed || self.local_page() =>
            {
                return self.preflight_status(op);
            }
            "sitesLater" if self.can_download_rclone() => {
                self.rclone_deferred = true;
            }
            "sitesDownload" if self.can_download_rclone() => {
                self.rclone_deferred = false;
                self.rclone_retry = true;
                return self.request("sites.rclone.install", json!({"version":null}));
            }
            "sitesCheck" if self.can_check_rclone() => {
                return self.request("sites.rclone.check", json!({}));
            }
            "sitesInstall" if self.can_update_rclone() => {
                return self.request(
                    "sites.rclone.install",
                    json!({"version":self.extra["sites"]["rcloneUpdate"]["version"]}),
                );
            }
            _ => {}
        }
        None
    }
    fn end_browse(&mut self) {
        self.folder_target.clear();
        self.folder_list = Value::Null;
        self.scroll = 0.;
    }
    fn pick(&mut self, path: Value) {
        let key = self.folder_target.clone();
        if path.is_string() && !key.is_empty() {
            self.set(&key, path);
            self.editors.remove(&key);
        }
    }
    // The model merges whole settings (including lists/maps). Compare the
    // accepted draft, not the incoming DTO: a conflict leaves the draft intact.
    // An index may now refer to a different row even if its text is identical.
    fn settings_reply(&mut self, kind: &str, body: &Value, local_page: bool) -> bool {
        if !matches!(kind, "settings.changed" | "settings.result" | "error") {
            return false;
        }
        let model = if local_page {
            self.local.as_mut().expect("pending local settings")
        } else {
            &mut self.model
        };
        let mut before = HashMap::new();
        for (key, editor) in &self.editors {
            if !key.starts_with('$') && editor.local_page == local_page {
                let name = root(key);
                before
                    .entry(name.to_owned())
                    .or_insert_with(|| model.value(name).clone());
            }
        }
        model.reply(kind, body);
        let saved = kind == "settings.result"
            && !model.busy()
            && model.error().is_empty()
            && !model.dirty();
        if saved && !local_page {
            self.removed_categories.clear();
            self.original_deletions = Value::Null;
        }
        self.editors.retain(|key, editor| {
            if key.starts_with('$') || editor.local_page != local_page {
                return true;
            }
            let name = root(key);
            let old = &before[name];
            let new = model.value(name);
            let row = key.split('.').nth(1).and_then(|s| s.parse::<usize>().ok());
            let changed = match row {
                Some(i) => old[i] != new[i],
                None => nested(old, key) != nested(new, key),
            };
            // Invalid numeric input only lives in the editor. Preserve it
            // unless the row itself has been replaced.
            if !saved && (!changed || (row.is_none() && self.invalid.contains_key(key))) {
                return true;
            }
            self.invalid.remove(key);
            if self.focus == *key {
                self.focus.clear();
                self.caret = None;
            }
            false
        });
        saved
    }
    fn saved_leg(&mut self, target: String) {
        if self.dirty() {
            self.saved_targets.push(target);
            self.continuing = true;
            self.pending_action = Some(
                if self.close_after_save {
                    "options.ok"
                } else {
                    "options.apply"
                }
                .into(),
            );
        } else if self.close_after_save {
            *self = Self::default();
        } else {
            self.edited_sounds.clear();
            self.saved_targets.clear();
            self.notice = "Settings saved.".into();
        }
    }
    fn update_account(&mut self, body: &Value) {
        if let Some(rows) = body["accounts"].as_array() {
            self.extra["account"] = rows
                .iter()
                .find(|a| a["provider"] == "torbox")
                .cloned()
                .unwrap_or_default();
        }
    }
    pub fn reply(&mut self, kind: &str, body: &Value) {
        if !self.visible {
            return;
        }
        if kind == "extensions.seen" && !self.managed && body["seen"].is_object() {
            self.extra["extensionsSeen"] = body["seen"].clone();
            return;
        }
        if kind == "settings.changed" {
            self.settings_reply(kind, body, false);
            return;
        }
        if self.model.busy() || self.local.as_ref().is_some_and(SettingsModel::busy) {
            let local = !self.model.busy();
            let target = if local || !self.managed {
                "This PC".to_owned()
            } else {
                self.server().to_owned()
            };
            if self.settings_reply(kind, body, local) {
                self.saved_leg(target);
            } else if !self.busy() {
                let m = if local {
                    self.local.as_ref().unwrap()
                } else {
                    &self.model
                };
                self.notice = format!("{target}: {}", m.error());
                self.partial_notice();
            }
            return;
        }
        if self.pending.is_empty() {
            return;
        }
        if self.pending == "remote.account.setKey" && kind != "error" {
            // Only correlated() can acknowledge a write and authorize validation.
            return;
        }
        // A broadcast can arrive between an action and its correlated reply.
        // In particular, sites.changed must not consume a pending password/key request.
        let expected = match self.pending.as_str() {
            "host.pickFolder" => "host.folderPicked",
            "folders.browse" => "folders.browseResult",
            "webui.openTicket" => "webui.ticket",
            k if k.starts_with("webui.") => "webui.status",
            k if k.starts_with("sites.") => "sites.status",
            k if k.starts_with("archive.") => "archive.settings.result",
            k if k.starts_with("remote.account.") => "remote.account.result",
            _ => return,
        };
        // ArchiveIpcDispatcher reports parsing and persistence failures with
        // the generic archive action envelope even for settings.get/set.
        let kind = if expected == "archive.settings.result"
            && kind == "archive.actionResult"
            && body["ok"] == false
        {
            "error"
        } else {
            kind
        };
        if kind != "error" && kind != expected {
            return;
        }
        let request = std::mem::take(&mut self.pending);
        if request == "host.pickFolder" && body["cancelled"] == true {
            self.folder_target.clear();
            return;
        }
        let failed = kind == "error"
            || body["ok"] == false
            || (request == "archive.settings.set"
                && (body["ok"] != true || !body["settings"].is_object()))
            || (request == "remote.account.validate"
                && (body["ok"] != true || body["error"].is_string()));
        if failed {
            if request.starts_with("webui.") {
                self.firewall.web_verified = false;
                self.firewall.reset_consent();
            }
            self.cancel_status_write();
            self.notice = body["error"]
                .as_str()
                .unwrap_or("The Host could not complete this request.")
                .into();
            if request == "archive.settings.set" {
                self.extraction_failure = Some(std::mem::take(&mut self.notice));
                if !self.managed && self.web_dirty() {
                    self.followup = self.start_web_save();
                } else {
                    if self.managed
                        && (self.web_dirty()
                            || self.local.as_ref().is_some_and(SettingsModel::dirty))
                    {
                        self.notice = "This PC changes were not saved.".into();
                    }
                    self.partial_notice();
                }
                return;
            }
            if self.saving_web {
                self.web_save_failed();
            }
            if request == "remote.account.validate"
                && std::mem::take(&mut self.validating_saved_key)
            {
                self.notice = format!("Key saved. Validation failed: {}", self.notice);
            } else if request == "remote.account.setKey" {
                self.notice = format!("Key save failed: {}", self.notice);
            }
            if request == "host.pickFolder"
                || request == "folders.browse" && self.folder_list.is_null()
            {
                self.end_browse()
            }
            return;
        }
        match request.as_str() {
            "host.pickFolder" => {
                self.pick(body["path"].clone());
                self.folder_target.clear()
            }
            "folders.browse" => {
                self.folder_list = body.clone();
                self.scroll = 0.
            }
            "archive.settings.get" | "archive.settings.set" => {
                self.archive_saved = body["settings"].clone();
                self.extra["archive"] = self.archive_saved.clone();
                self.extra["tool"] = body["tool"].clone();
                self.editors.remove("$archive.folder");
                if request == "archive.settings.set" {
                    let target = if self.managed {
                        format!("{} Extraction", self.server())
                    } else {
                        "Extraction".into()
                    };
                    self.saved_leg(target);
                }
            }
            "webui.openTicket" => {
                if let Some(url) = body["url"].as_str()
                    && let Some(port) = self.extra["runningPort"].as_u64()
                    && ["127.0.0.1", "localhost", "[::1]"].iter().any(|host| {
                        url.strip_prefix(&format!("http://{host}:{port}/api/auth/ticket?t="))
                            .is_some_and(|t| !t.is_empty() && !t.chars().any(char::is_whitespace))
                    })
                    && platform::open_url(url)
                {
                    self.notice = "Opened in your browser.".into();
                } else {
                    self.notice = "Could not open the local Web UI.".into();
                }
            }
            k if k.starts_with("webui.") || k.starts_with("sites.") => {
                self.accept_status(k, body);
                if self.saving_web && self.pending.is_empty() {
                    self.finish_web_save(k, body);
                }
            }
            k if k.starts_with("remote.account.") => {
                self.update_account(body);
                if k != "remote.account.get" {
                    self.notice = match k {
                        "remote.account.validate"
                            if std::mem::take(&mut self.validating_saved_key) =>
                        {
                            "Key saved. TorBox accepted this key."
                        }
                        "remote.account.validate" => "TorBox accepted this key.",
                        "remote.account.clearKey" => "Key cleared.",
                        _ => "Key saved.",
                    }
                    .into()
                }
            }
            _ => {}
        }
    }
    fn nav_max(&self) -> f32 {
        (self.nav_height - self.nav.h).max(0.)
    }
}
fn reveal(y: f32, view: Rect, r: Rect, max: f32) -> f32 {
    (y + (r.bottom() - view.bottom() + 4.).max(0.) + (r.y - view.y - 4.).min(0.)).clamp(0., max)
}

struct Form<'a, 'p> {
    state: &'a mut Options,
    p: &'a mut Painter<'p>,
    pal: Palette,
    hit: &'a mut dyn FnMut(Rect, &str),
    x: f32,
    y: f32,
    w: f32,
    clip: Rect,
    enabled: bool,
}
fn visible_part(r: Rect, clip: Rect) -> Option<Rect> {
    let x = r.x.max(clip.x);
    let y = r.y.max(clip.y);
    let w = r.right().min(clip.right()) - x;
    let h = r.bottom().min(clip.bottom()) - y;
    (w > 0. && h > 0.).then(|| Rect::new(x, y, w, h))
}
impl Options {
    pub fn draw(
        &mut self,
        p: &mut Painter<'_>,
        bounds: Rect,
        dark: bool,
        hit: &mut dyn FnMut(Rect, &str),
    ) {
        if !self.visible {
            return;
        }
        let pal = if dark {
            Palette {
                accent: rgb(0x4aa3f0),
                on_accent: rgb(0x0b1a24),
                press: rgb(0x333a48),
                text: rgb(0xe6e6e6),
                muted: rgb(0xa3a3a3),
                field: rgb(0x1d1d1d),
                line: rgb(0x383838),
                pane: rgb(0x292929),
                ..DARK
            }
        } else {
            LIGHT
        };
        let w = bounds.w.min(900.);
        let h = bounds.h.min(800.);
        let panel = Rect::new(bounds.cx() - w / 2., bounds.cy() - h / 2., w, h);
        let nav_w = 190_f32.min(w * 0.35);
        self.nav = Rect::new(panel.x + 1., panel.y + 56., nav_w, (h - 144.).max(0.));
        self.content = Rect::new(self.nav.right(), self.nav.y, w - nav_w - 2., self.nav.h);
        self.order.clear();
        self.caret = None;
        for e in self.editors.values_mut() {
            e.bounds = Rect::default()
        }
        let labels: Vec<_> = (0..self.pages().len())
            .map(|i| {
                let label = self.title(i);
                let width = nav_w - 31.;
                let split = if p.measure(Face::Semibold, 13., &label) > width {
                    label
                        .match_indices([' ', '-', '.'])
                        .rev()
                        .map(|(i, _)| i + 1)
                        .find(|&i| p.measure(Face::Semibold, 13., &label[..i]) <= width)
                } else {
                    None
                };
                (label, split)
            })
            .collect();
        self.nav_height = 16.
            + labels
                .iter()
                .map(|(_, split)| if split.is_some() { 40. } else { 28. })
                .sum::<f32>();
        self.nav_scroll = self.nav_scroll.min(self.nav_max());
        if std::mem::take(&mut self.reveal_page) {
            let y = labels[..self.page]
                .iter()
                .map(|(_, split)| if split.is_some() { 40. } else { 28. })
                .sum::<f32>();
            let row = Rect::new(
                self.nav.x,
                self.nav.y + 8. + y - self.nav_scroll,
                nav_w,
                if labels[self.page].1.is_some() {
                    38.
                } else {
                    26.
                },
            );
            self.nav_scroll = reveal(self.nav_scroll, self.nav, row, self.nav_max());
        }
        let title = if self.managed {
            format!("Options — {} — Inbound Download Manager", self.server())
        } else {
            "Options — Inbound Download Manager".into()
        };
        crate::overlay::modal_shadow(p, panel, dark);
        p.frame(panel, 10., pal.popup, pal.popup_line);
        let outer = p.clip(panel);
        p.text(
            Face::Semibold,
            16.,
            panel.x + 19.,
            panel.y + 28.,
            &title,
            pal.text,
            w - 72.,
        );
        let nav = self.nav;
        let content = self.content;
        p.fill(Rect::new(panel.x, nav.y - 1., w, 1.), pal.line);
        p.fill(Rect::new(nav.right() - 1., nav.y, 1., nav.h), pal.line);
        let mut ui = Form {
            state: self,
            p,
            pal,
            hit,
            x: content.x + 22.,
            w: (content.w - 44.).clamp(1., 640.),
            y: 0.,
            clip: panel,
            enabled: true,
        };
        let close = Rect::new(panel.right() - 50., panel.y + 12., 32., 32.);
        ui.p.text_center(Face::Ui, 18., close, "×", pal.text);
        if !ui.state.busy() {
            (ui.hit)(close, "options.cancel")
        }
        ui.clip = nav;
        let nc = ui.p.clip(nav);
        let mut nav_y = nav.y + 8. - ui.state.nav_scroll;
        for (i, (label, split)) in labels.iter().enumerate() {
            let r = Rect::new(
                nav.x + 6.,
                nav_y,
                nav.w - 13.,
                if split.is_some() { 38. } else { 26. },
            );
            nav_y = r.bottom() + 2.;
            let active = i == ui.state.page;
            if active {
                ui.p.rbox(r, 5., pal.press);
                ui.p.rbox(Rect::new(r.x + 2., r.cy() - 7., 3., 14.), 1.5, pal.accent);
            } else if ui.hot(r) {
                ui.p.rbox(r, 5., pal.hover)
            }
            let face = if active { Face::Semibold } else { Face::Ui };
            let (first, second) = label.split_at(split.unwrap_or(label.len()));
            ui.p.text(
                face,
                13.,
                r.x + 9.,
                r.cy() - if second.is_empty() { 0. } else { 8. },
                first,
                pal.text,
                r.w - 16.,
            );
            if !second.is_empty() {
                ui.p.text(
                    face,
                    13.,
                    r.x + 9.,
                    r.cy() + 8.,
                    second,
                    pal.text,
                    r.w - 16.,
                );
            }
            if ui.state.folder_target.is_empty() {
                ui.register(r, &format!("page:{i}"), true)
            }
        }
        let hot = ui.hot(nav);
        let max = ui.state.nav_max();
        ui.state
            .nav_bar
            .draw(ui.p, nav, ui.state.nav_scroll, max, hot, &pal);
        ui.p.restore(nc);
        ui.clip = content;
        let c = ui.p.clip(content);
        let start = content.y + 16. - ui.state.scroll;
        ui.y = start;
        let folder = !ui.state.folder_list.is_null();
        let title = if folder {
            "Choose a server folder".to_owned()
        } else {
            ui.state.title(ui.state.page)
        };
        let r = ui.row(27.);
        ui.y += 2.;
        ui.p.text(Face::Semibold, 20., r.x, r.cy(), &title, pal.text, r.w);
        if folder {
            ui.folders()
        } else {
            ui.page()
        }
        ui.state.max_scroll = (ui.y - start + 21. - content.h).max(0.);
        ui.state.scroll = ui.state.scroll.min(ui.state.max_scroll);
        let hot = ui.hot(content);
        ui.state.content_bar.draw(
            ui.p,
            content,
            ui.state.scroll,
            ui.state.max_scroll,
            hot,
            &pal,
        );
        ui.p.restore(c);
        ui.clip = panel;
        ui.enabled = true;
        let y = panel.bottom() - 56.;
        ui.p.fill(
            Rect::new(panel.x + 1., y, w - 2., 47.),
            if dark { rgb(0x262626) } else { pal.pane },
        );
        ui.p.rbox(
            Rect::new(panel.x + 1., y + 12., w - 2., 43.),
            9.,
            if dark { rgb(0x262626) } else { pal.pane },
        );
        ui.p.fill(Rect::new(panel.x, y, w, 1.), pal.line);
        let bx = panel.right() - 202.;
        let button = |offset: f32, width: f32| Rect::new(bx + offset, y + 13., width, 30.);
        if folder {
            ui.button(
                button(20., 82.),
                "useFolder",
                "Choose",
                true,
                ui.state.folder_list["path"].is_string(),
            );
            ui.button(button(110., 73.), "back", "Cancel", false, true);
        } else {
            ui.button(button(0., 45.), "ok", "OK", true, true);
            ui.button(button(53., 65.), "cancel", "Cancel", false, true);
            ui.button(button(126., 57.), "apply", "Apply", false, ui.state.dirty());
        }
        let error = if let Some(m) = &ui.state.local
            && !m.error().is_empty()
        {
            m.error()
        } else {
            ui.state.model.error()
        };
        let status = if ui.state.firewall_running() {
            "Waiting for Windows Firewall permission."
        } else if ui.state.busy() {
            "Waiting for the Host…"
        } else if !ui.state.notice.is_empty() {
            &ui.state.notice
        } else if !error.is_empty() {
            error
        } else if ui.state.dirty() {
            "Unsaved changes"
        } else {
            ""
        };
        ui.p.text(
            Face::Ui,
            12.,
            panel.x + 18.,
            y + 28.,
            status,
            if error.is_empty() {
                pal.muted
            } else {
                pal.danger
            },
            (bx - panel.x - 28.).max(0.),
        );
        ui.p.restore(outer);
        if let Some(e) = ui.state.editors.get_mut(&ui.state.focus) {
            e.input.draw_menu(ui.p, &pal, bounds)
        }
    }
}
impl Form<'_, '_> {
    fn row(&mut self, h: f32) -> Rect {
        let r = Rect::new(self.x, self.y, self.w, h);
        self.y += h + 11.;
        r
    }
    fn hot(&self, r: Rect) -> bool {
        r.contains(self.state.pointer.0, self.state.pointer.1)
    }
    fn register(&mut self, r: Rect, id: &str, enabled: bool) {
        if !enabled || self.state.busy() || !self.enabled {
            return;
        }
        let id = format!("options.{id}");
        if let Some(part) = visible_part(r, self.clip) {
            (self.hit)(part, &id)
        }
        if self.state.keyboard_focus && self.state.focus == id {
            self.p.fill(
                Rect::new(r.x + 3., r.bottom() - 2., r.w - 6., 1.5),
                self.pal.accent,
            )
        }
        self.state.order.push((id, r));
    }
    fn button(&mut self, r: Rect, id: &str, label: &str, primary: bool, enabled: bool) {
        let pal = self.pal;
        let on = enabled && self.enabled && !self.state.busy();
        if primary && on {
            self.p.rbox(r, 6., pal.accent)
        } else {
            self.p.frame(
                r,
                6.,
                if on && self.hot(r) {
                    pal.hover
                } else {
                    pal.pane
                },
                pal.line,
            )
        }
        let c = self.p.clip(r.inset(3.));
        self.p.text_center(
            if primary { Face::Semibold } else { Face::Ui },
            if r.h <= 26. { 12. } else { 12.5 },
            r,
            label,
            if !on {
                pal.muted
            } else if primary {
                pal.on_accent
            } else {
                pal.text
            },
        );
        self.p.restore(c);
        self.register(r, id, on)
    }
    fn actions(&mut self, items: &[(&str, &str, bool)]) {
        let mut x = self.x;
        let account = items.iter().any(|(id, _, _)| *id == "saveKey");
        let h = if account { 30. } else { 26. };
        for &(id, label, on) in items {
            let w = if account {
                92.
            } else {
                self.p.measure(Face::Ui, 12., label) + 20.
            };
            if x > self.x && x + w > self.x + self.w {
                x = self.x;
                self.y += h + 8.
            }
            self.button(
                Rect::new(x, self.y, w, h),
                id,
                label,
                id == "sitesInstall",
                on,
            );
            x += w + 8.;
        }
        self.y += h + 11.;
    }
    fn section(&mut self, label: &str) {
        self.y += 4.;
        let r = self.row(19.);
        self.p
            .text(Face::Semibold, 14., r.x, r.cy(), label, self.pal.text, r.w);
    }
    fn hint(&mut self, label: &str) {
        self.paragraph(label, self.pal.muted, 17.4);
    }
    fn paragraph(&mut self, label: &str, color: mdshared_ui::gfx::Rgb, line_height: f32) {
        if label.is_empty() {
            return;
        }
        let mut line = String::new();
        for word in label.split_whitespace() {
            if !line.is_empty() && self.p.measure(Face::Ui, 12., &format!("{line} {word}")) > self.w
            {
                self.p
                    .text(Face::Ui, 12., self.x, self.y + 8., &line, color, self.w);
                self.y += line_height;
                line.clear();
            }
            if !line.is_empty() {
                line.push(' ')
            }
            line.push_str(word);
        }
        self.p
            .text(Face::Ui, 12., self.x, self.y + 8., &line, color, self.w);
        self.y += line_height + 11.;
    }
    fn label(&mut self, label: &str) {
        if label.is_empty() {
            return;
        }
        self.p.text(
            Face::Ui,
            12.,
            self.x,
            self.y + 8.,
            label,
            self.pal.muted,
            self.w,
        );
        self.y += 20.;
    }
    fn tick(&mut self, id: &str, label: &str, checked: bool, enabled: bool, radio: bool) {
        let pal = self.pal;
        let r = self.row(19.);
        let on = self.enabled && enabled && !self.state.busy();
        let b = Rect::new(r.x + if radio { 5. } else { 4. }, r.cy() - 6.5, 13., 13.);
        let radius = if radio { 6.5 } else { 2. };
        if checked {
            self.p
                .rbox(b, radius, if on { rgb(0x0075ff) } else { pal.faint });
            if radio {
                self.p.rbox(b.inset(3.), 4., rgb(0xffffff))
            } else {
                self.p
                    .text_center(Face::Semibold, 12., b, "✓", rgb(0xffffff))
            }
        } else {
            self.p.frame(
                b,
                radius,
                if on { rgb(0xffffff) } else { pal.muted },
                if self.hot(r) && on {
                    pal.accent
                } else {
                    pal.faint
                },
            )
        }
        self.p.text(
            Face::Ui,
            12.5,
            r.x + 27.,
            r.cy(),
            label,
            if on { pal.text } else { pal.muted },
            r.w - 27.,
        );
        self.register(r, id, on);
    }
    fn check(&mut self, key: &str, label: &str) {
        self.tick(
            &format!("toggle:{key}"),
            label,
            self.state.checked(key),
            self.state.allowed(key),
            false,
        )
    }
    fn radio(&mut self, key: &str, label: &str, choices: &[(&str, &str)]) {
        self.label(label);
        let value = self.state.display(key);
        for (i, &(v, name)) in choices.iter().enumerate() {
            if i > 0 {
                self.y -= 7.;
            }
            let checked = value == v || key == "torrentRoute" && value == "ask" && v == "thisPc";
            self.tick(
                &format!("choose:{key}:{v}"),
                name,
                checked,
                self.state.allowed(key) && self.state.extraction_choice_allowed(key, v),
                true,
            );
        }
    }
    fn select(&mut self, key: &str, label: &str, value: &str, choices: &[(&str, &str)], op: &str) {
        self.label(label);
        let r = self.row(30.);
        let r = Rect::new(r.x, r.y, r.w.min(240.), r.h);
        let shown = choices
            .iter()
            .find(|(v, _)| *v == value)
            .map_or(value, |(_, name)| *name);
        let on = self.state.allowed(key);
        self.p.frame(r, 5., self.pal.field, self.pal.line);
        self.p.text(
            Face::Ui,
            13.,
            r.x + 15.,
            r.cy(),
            shown,
            if on && self.enabled {
                self.pal.text
            } else {
                self.pal.muted
            },
            r.w - 34.,
        );
        self.p.text(
            Face::Ui,
            14.,
            r.right() - 14.,
            r.cy() - 2.,
            "⌄",
            self.pal.text,
            17.,
        );
        self.register(r, &format!("combo:{key}"), on);
        if self.state.combo == key {
            for &(v, name) in choices {
                self.tick(&format!("{op}:{key}:{v}"), name, value == v, on, true)
            }
        }
    }
    fn editor(&mut self, r: Rect, key: &str, placeholder: &str) {
        let on = self.enabled && !self.state.busy() && self.state.allowed(key);
        let focused = on && self.state.focus == key;
        let hot = on && self.hot(r);
        let secret = key.starts_with("$secret.") || key.ends_with(".password");
        let s = self.state.display(key);
        let local_page = self.state.local_page();
        let e = self
            .state
            .editors
            .entry(key.into())
            .or_insert_with(|| Editor::new(&s, secret, local_page));
        if on {
            self.state.order.push((key.into(), r));
            if visible_part(r, self.clip).is_some() {
                e.bounds = r
            }
        }
        if visible_part(r, self.clip).is_none() {
            return;
        }
        let pal = self.pal;
        self.p.frame(
            r,
            5.,
            pal.field,
            if focused {
                pal.accent
            } else if hot {
                pal.faint
            } else {
                pal.line
            },
        );
        if let Some(clear) = e.field.clear_rect(r)
            && (focused || hot)
        {
            self.p.text_center(Face::Ui, 15., clear, "×", pal.muted)
        }
        let rect = e.field.text_rect(r);
        let face = e.field.face();
        let caret = e.field.field_mut().draw_with_caret(
            self.p,
            rect,
            face,
            field::TEXT,
            &FieldColors {
                text: if on { pal.text } else { pal.muted },
                placeholder: pal.faint,
                selection: pal.selection,
                caret: pal.text,
            },
            placeholder,
            focused,
            true,
        );
        if focused {
            self.state.caret = Some(caret)
        }
        if self.state.invalid.contains_key(key) {
            self.p
                .fill(Rect::new(r.x, r.bottom() - 2., r.w, 2.), pal.danger)
        }
    }
    fn field(&mut self, key: &str, label: &str, ph: &str) {
        self.label(label);
        let r = self.row(30.);
        self.editor(r, key, ph)
    }
    fn number(&mut self, key: &str, label: &str, ph: &str) {
        self.label(label);
        let mut r = self.row(30.);
        r.w = r.w.min(220.);
        self.editor(r, key, ph)
    }
    fn path(&mut self, key: &str, label: &str, ph: &str, file: bool) {
        self.label(label);
        let mut r = self.row(30.);
        let favorites = !file
            && !self.state.managed
            && r.w >= 235.
            && matches!(
                key,
                "defaultDownloadDirectory" | "torrentCategoryFoldersRoot" | "$archive.folder"
            );
        r.w = (r.w - if favorites { 118. } else { 80. }).max(1.);
        self.editor(r, key, ph);
        let op = if file { "file" } else { "browse" };
        self.button(
            Rect::new(r.right() + 8., r.y + 4., 72., 26.),
            &format!("{op}:{key}"),
            "Browse…",
            false,
            self.state.allowed(key) && (file || self.state.can_browse()),
        );
        if favorites {
            let menu = format!("favorites.{key}");
            let rows = self.count("favoriteFolders");
            self.button(
                Rect::new(r.right() + 88., r.y + 4., 30., 26.),
                &format!("combo:{menu}"),
                "★",
                false,
                rows > 0 && self.state.allowed(key),
            );
            if self.state.combo == menu {
                for i in 0..rows {
                    let folder = &self.state.get("favoriteFolders")[i];
                    let path = text(&folder["path"]);
                    let name = text(&folder["name"]);
                    let title = if name.is_empty() {
                        path.clone()
                    } else {
                        format!("{name} — {path}")
                    };
                    let row = self.row(26.);
                    self.button(
                        row,
                        &format!("favorite:{key}:{i}"),
                        &title,
                        false,
                        !path.trim().is_empty(),
                    );
                }
            }
        }
    }
    fn count(&self, key: &str) -> usize {
        self.state.get(key).as_array().map_or(0, Vec::len)
    }
    fn page(&mut self) {
        if self.state.local_page() && self.state.local.is_none() {
            self.hint("This page needs a connection to this PC’s Host. Switch to This PC to change these options.");
            self.enabled = false;
        }
        match self.state.pages()[self.state.page] {
            "General" | "This PC" => self.general(),
            "Save to" => self.destinations(),
            "Downloads" => {
                self.completion();
                self.hook()
            }
            "Connection" => self.connections(),
            "Proxy" => self.proxy(),
            "Site logins" => self.logins(),
            "Updates" => self.updates(),
            "Sounds" | "Sounds on this PC" => self.sounds(),
            "Server" => self.server_page(),
            "TorBox account" => self.account(),
            "Torrents" => self.torrents(),
            "Extraction" => self.extraction(),
            "Web UI" | "Web UI on this PC" => self.web(),
            "Remote files" | "Remote files on this PC" => self.sites(),
            _ => {}
        }
    }
    fn general(&mut self) {
        if self.state.managed {
            self.hint(&format!("This PC's own choices. They are saved on this PC, whichever server the window shows, and never change {}.", self.state.server()));
            let label = "All of This PC's options…";
            let mut button = self.row(30.);
            button.w = button
                .w
                .min(166.4_f32.max(self.p.measure(Face::Ui, 12.5, label) + 26.));
            self.button(button, "allLocal", label, false, true);
            self.hint("Shows this PC's downloads in the window and opens this PC's Options, with its folders, connection and the rest.");
        }
        self.section("Startup");
        self.check("launchAtStartup", "Start Inbound when I sign in");
        if !self.state.managed {
            self.check(
                "autoResumeUnfinishedOnStartup",
                "Resume unfinished downloads when Inbound starts",
            )
        }
        self.section("Window");
        self.select(
            "theme",
            "Theme",
            &self.state.display("theme"),
            &[
                ("System", "Use system theme"),
                ("Light", "Light"),
                ("Dark", "Dark"),
            ],
            "choose",
        );
        self.check(
            "closeWindowCompletely",
            "Close the window completely (it opens a moment slower next time)",
        );
        self.tick(
            "density",
            "Compact download rows",
            self.state.dense_rows,
            true,
            false,
        );
        self.section("Browser downloads");
        self.check(
            "browserIntegrationEnabled",
            "Accept downloads sent from your browser",
        );
        if self.state.supports_desktop_option("clipboardMonitoring") {
            self.check(
                "clipboardMonitoring",
                "Add links I copy to the download list, without asking",
            );
        }
        if self.state.managed {
            self.completion();
            self.section("Updates");
            self.updates();
            return;
        }
        self.section("Browser extension");
        self.hint("The extension sends downloads you start in your browser to Inbound. Get it for each browser you use.");
        for (i, (name, store, _)) in STORES.iter().enumerate() {
            let r = self.row(49.);
            self.p.frame(r, 8., self.pal.pane, self.pal.line);
            self.p.text(
                Face::Semibold,
                13.,
                r.x + 10.,
                r.y + 15.,
                name,
                self.pal.text,
                r.w - 80.,
            );
            self.p.text(
                Face::Ui,
                12.,
                r.x + 10.,
                r.y + 33.,
                store,
                self.pal.muted,
                r.w - 80.,
            );
            let link = Rect::new(r.right() - 53., r.y + 8., 53., 33.);
            let seen = &self.state.extra["extensionsSeen"];
            if seen.is_object() && r.w > 385. {
                let last = seen[name.to_ascii_lowercase()].as_str();
                let off = self.state.extra["browserIntegration"] == "disabled";
                let label = match (off, last) {
                    (true, _) => "Browser downloads are off".to_owned(),
                    (_, Some(day)) => format!("Connected · last {}", short_date(day)),
                    _ => "Not connected yet".to_owned(),
                };
                let w = (self.p.measure(Face::Ui, 11., &label) + 18.).min(r.w - 210.);
                let chip = Rect::new(link.x - w + 3., r.cy() - 10.5, w, 21.);
                let connected = !off && last.is_some();
                let ink = if connected {
                    rgb(if self.pal.dark { 0x55cc72 } else { 0x16733a })
                } else {
                    self.pal.muted
                };
                self.p.frame(
                    chip,
                    10.,
                    self.pal.pane,
                    if connected { ink } else { self.pal.line },
                );
                self.p
                    .text(Face::Ui, 11., chip.x + 9., chip.cy(), &label, ink, w - 18.);
            }
            self.p
                .text_center(Face::Ui, 13., link, "Get it", self.pal.accent);
            self.register(link, &format!("store:{i}"), true)
        }
        if self.state.get("preventSleepWhileDownloading").is_boolean() {
            self.section("Power");
            self.check(
                "preventSleepWhileDownloading",
                "Keep this PC awake during downloads and Remote files transfers",
            );
        }
    }
    fn updates(&mut self) {
        if !self.state.supports_desktop_option("autoCheckUpdates") {
            self.hint("This installation does not support automatic updates.");
            return;
        }
        self.check(
            "autoCheckUpdates",
            "Check for and install updates automatically while no downloads are running",
        );
        self.number("updateCheckIntervalHours", "Check every (hours)", "1–168")
    }
    fn completion(&mut self) {
        if self.state.managed {
            self.section(&format!(
                "When a download on {} finishes, while this window is open",
                self.state.server()
            ));
        } else {
            self.section("When a download finishes");
        }
        self.check("showCompletionDialog", "Show the download-complete window");
        self.check("notifyOnCompletion", "Show a notification");
        if self.state.managed {
            self.hint(&format!(
                "For {}, the notification is a line in this window’s status bar, and no sound plays.",
                self.state.server()
            ))
        } else if self.state.supports_desktop_option("playCompletionSound") {
            self.check("playCompletionSound", "Play a sound")
        }
    }
    fn hook(&mut self) {
        self.field(
            "postDownloadCommand",
            "Run this program after each download (optional)",
            "Path to a program",
        );
        self.hint("It gets the finished file’s full path as its only argument.");
        self.hint(&self.state.display("postDownloadCommandProblem"));
    }
    fn server_page(&mut self) {
        let name = self.state.server().to_owned();
        self.hint(&format!("{name}'s own options, saved on {name}. Its other options (proxy, site logins, categories and more) are changed in its web UI."));
        if self.state.hello["serverUrl"].is_string() {
            let label = format!("Open {name}'s web UI");
            let mut link = self.row(17.);
            link.w = self.p.measure(Face::Ui, 13., &label).min(link.w);
            self.p.text(
                Face::Ui,
                13.,
                link.x,
                link.cy(),
                &label,
                self.pal.accent,
                link.w + 1.,
            );
            self.register(link, "serverWeb", true);
        }
        self.section("Save to");
        self.path(
            "defaultDownloadDirectory",
            "Default download folder",
            "",
            false,
        );
        self.check(
            "useCategoryFolders",
            "Save downloads to a folder for their category",
        );
        self.check(
            "useTorrentCategoryFolders",
            "Sort torrents into folders by kind (Video, Music, …)",
        );
        self.torrent_hint();
        self.section("Connection");
        self.connections();
        self.check(
            "autoResumeUnfinishedOnStartup",
            &format!("Resume unfinished downloads when {name} starts"),
        );
        self.section("When a download finishes");
        self.hook();
    }
    fn connections(&mut self) {
        self.number(
            "maxConcurrentDownloads",
            "Maximum simultaneous downloads",
            "1–16",
        );
        self.number("defaultConnections", "Connections per download", "1–32");
        if !self.state.managed {
            self.hint("Each new download asks for this many. It never gets more than the per-server limit below, and downloads from one server share that limit.");
        }
        self.number(
            "maxConnectionsPerHost",
            "Connections per server, all downloads",
            "1–64",
        );
        if !self.state.managed {
            self.hint("Up to 32 for one download.");
        }
        self.number(
            "globalSpeedLimitBytesPerSecond",
            "Total speed limit, all downloads (KB/s)",
            "Unlimited",
        );
        self.hint("Leave the speed limit empty for unlimited.");
        if self.state.managed {
            return;
        }
        self.section("Per-site limits");
        self.hint("Caps each download from that site, below the per-server limit. *.example.com covers its subdomains.");
        let n = self.count("connectionProfiles");
        let on = self.state.allowed("connectionProfiles");
        for i in 0..n {
            let limit = (self.w * 0.35).min(140.);
            let w = (self.w - limit - 81.).max(1.);
            let x = self.x + w + 8.;
            self.p.text(
                Face::Ui,
                12.,
                x,
                self.y + 8.,
                "Connections per",
                self.pal.muted,
                limit,
            );
            self.y += 16.;
            self.p.text(
                Face::Ui,
                12.,
                x,
                self.y + 8.,
                "download",
                self.pal.muted,
                limit,
            );
            self.label("Site");
            let r = self.row(30.);
            self.editor(
                Rect::new(r.x, r.y, w, r.h),
                &format!("connectionProfiles.{i}.pattern"),
                "example.com or *.example.com",
            );
            self.editor(
                Rect::new(x, r.y, limit, r.h),
                &format!("connectionProfiles.{i}.maxConnections"),
                "1–32",
            );
            self.button(
                Rect::new(r.right() - 65., r.y + 4., 65., 26.),
                &format!("remove:connectionProfiles:{i}"),
                "Remove",
                false,
                on,
            );
        }
        self.actions(&[("add:connectionProfiles", "Add per-site limit", on && n < 50)]);
        if self
            .state
            .supports_desktop_option("pauseOnCostlyNetworkOrLowPower")
        {
            self.check(
                "pauseOnCostlyNetworkOrLowPower",
                "Pause downloads on costly networks or when power is low",
            );
        }
    }
    fn destinations(&mut self) {
        self.path(
            "defaultDownloadDirectory",
            "Default download folder",
            "",
            false,
        );
        self.section("Folders by category");
        self.check(
            "useCategoryFolders",
            "Save downloads to a folder for their category",
        );
        self.hint("Downloads of these types go to their own folder. Leave a field empty to use the default folder. Turned off, every download goes to the default folder, and so do torrents when the torrent folder is empty.");
        self.enabled = self.state.checked("useCategoryFolders");
        for name in [
            "Compressed",
            "Documents",
            "Music",
            "Programs",
            "Video",
            "Other",
        ] {
            let key = format!("categoryFolders.{}", name.to_ascii_lowercase());
            let r = self.row(26.);
            self.p
                .text(Face::Ui, 12., r.x, r.cy(), name, self.pal.text, 100.);
            self.editor(
                Rect::new(r.x + 118., r.y, (r.w - 198.).max(1.), r.h),
                &key,
                "Use the default folder",
            );
            self.button(
                Rect::new(r.right() - 72., r.y, 72., r.h),
                &format!("browse:{key}"),
                "Browse…",
                false,
                self.state.allowed(&key) && self.state.can_browse(),
            );
        }
        self.enabled = true;
        self.section("Torrent folders");
        self.check(
            "useTorrentCategoryFolders",
            "Sort torrents into folders by kind (Video, Music, …)",
        );
        self.path(
            "torrentCategoryFoldersRoot",
            "Torrent folder",
            "Same folders as other downloads",
            false,
        );
        self.torrent_hint();
        self.section("Custom categories");
        for i in 0..self.count("customCategories") {
            let key = format!("customCategories.{i}");
            self.field(&format!("{key}.name"), "Name", "");
            self.field(
                &format!("{key}.extensions"),
                "File extensions (space separated)",
                "csv parquet tar.gz jsonl",
            );
            self.path(
                &format!("{key}.destinationDirectory"),
                "Destination folder (optional)",
                "",
                false,
            );
            self.actions(&[(
                &format!("remove:customCategories:{i}"),
                "Remove category",
                self.state.allowed("customCategories") && self.state.allowed("deleteCategoryIds"),
            )]);
        }
        for i in 0..self.state.removed_categories.len() {
            let (_, row) = &self.state.removed_categories[i];
            self.hint(&format!(
                "Removed {}. Apply to save this change.",
                text(&row["name"])
            ));
            self.actions(&[(
                &format!("undo:customCategories:{i}"),
                "Undo removal",
                self.state.allowed("deleteCategoryIds"),
            )]);
        }
        self.actions(&[(
            "add:customCategories",
            "Add category",
            self.state.allowed("customCategories"),
        )]);
        self.section("Favorite folders");
        self.hint("Named folders offered first by the star button beside every folder box. A name left empty becomes the folder’s own name.");
        let on = self.state.allowed("favoriteFolders");
        let n = self.count("favoriteFolders");
        for i in 0..n {
            let r = self.row(29.);
            let w = ((r.w - 212.) * 0.35).clamp(30., 160.);
            self.editor(
                Rect::new(r.x, r.y, w, r.h),
                &format!("favoriteFolders.{i}.name"),
                "Name",
            );
            self.editor(
                Rect::new(r.x + w + 8., r.y, (r.w - w - 206.).max(1.), r.h),
                &format!("favoriteFolders.{i}.path"),
                "Folder",
            );
            self.button(
                Rect::new(r.right() - 190., r.y, 82., r.h),
                &format!("browse:favoriteFolders.{i}.path"),
                "Browse…",
                false,
                on && self.state.can_browse(),
            );
            for (j, (id, s, ok)) in [
                ("up", "↑", i > 0),
                ("down", "↓", i + 1 < n),
                ("remove", "×", true),
            ]
            .iter()
            .enumerate()
            {
                self.button(
                    Rect::new(r.right() - 102. + 36. * j as f32, r.y, 30., r.h),
                    &format!("{id}:favoriteFolders:{i}"),
                    s,
                    false,
                    on && *ok,
                );
            }
        }
        self.actions(&[("add:favoriteFolders", "Add favorite", on)]);
    }
    fn torrent_hint(&mut self) {
        let mut folder = self.state.display("torrentCategoryFoldersRoot");
        if folder.is_empty() {
            folder = self.state.display("defaultDownloadDirectory")
        }
        let suffix = if self.state.checked("useTorrentCategoryFolders") {
            ", in a folder for its kind"
        } else {
            ""
        };
        let extra = if self.state.pages()[self.state.page] == "Torrents" {
            " Change the folder in Save to."
        } else {
            ""
        };
        self.hint(&format!("Torrents go to {folder}{suffix}.{extra}"))
    }
    fn proxy(&mut self) {
        self.radio(
            "proxy.mode",
            "Connection",
            &[
                ("none", "No proxy"),
                ("system", "Use the system proxy"),
                ("manual", "Use this proxy server:"),
            ],
        );
        self.enabled = self.state.get("proxy.mode") == "manual";
        let (left, width) = (self.x, self.w);
        if width > 350. {
            self.x += 28.;
            self.w -= 28.;
        }
        let (x, w, top) = (self.x, self.w, self.y);
        if w > 340. {
            self.w = 110.;
        }
        let scheme = self.state.scheme().to_owned();
        self.select(
            "proxy.scheme",
            "Type",
            &scheme,
            &[
                ("http", "HTTP"),
                ("https", "HTTPS"),
                ("socks4", "SOCKS4"),
                ("socks4a", "SOCKS4a"),
                ("socks5", "SOCKS5"),
            ],
            "choose",
        );
        let bottom = self.y;
        if w > 340. {
            self.x += 118.;
            self.w = w - 118.;
            self.y = top;
        }
        self.field(
            "proxy.address",
            "Address (host:port)",
            "proxy.example.com:8080",
        );
        self.x = x;
        self.w = w;
        self.y = self.y.max(bottom);
        self.field(
            "proxy.username",
            "User name (optional; SOCKS4/4a send it as the user ID)",
            "",
        );
        let saved = self.state.checked("proxy.hasPassword");
        if saved {
            self.check("proxy.clearPassword", "Forget the saved password")
        }
        self.enabled &= !self.state.checked("proxy.clearPassword");
        self.field(
            "proxy.password",
            "Password (optional)",
            if saved { "Leave empty to keep" } else { "" },
        );
        self.x = left;
        self.w = width;
    }
    fn logins(&mut self) {
        self.hint("Inbound encrypts saved passwords on this computer and uses them for matching downloads. Re-enter the password when changing a saved site’s address or user name. A login without http:// is sent over https only. Write *.example.com to include its subdomains.");
        let on = self.state.allowed("siteLogins");
        for i in 0..self.count("siteLogins") {
            let key = format!("siteLogins.{i}");
            let wide = self.w >= 475.;
            let card = Rect::new(self.x, self.y, self.w, if wide { 166. } else { 224. });
            self.p.frame(card, 8., self.pal.pane, self.pal.line);
            self.x += 12.;
            self.w -= 24.;
            self.y += 12.;
            self.field(
                &format!("{key}.site"),
                "Site or URL prefix",
                "https://example.com/private/ or example.com",
            );
            let saved = self.state.checked(&format!("{key}.hasPassword"));
            self.y -= 3.;
            let top = self.y;
            if wide {
                self.w = (self.w - 8.) / 2.;
            }
            self.field(&format!("{key}.username"), "User name", "");
            if wide {
                self.x += self.w + 8.;
                self.y = top;
            } else {
                self.y -= 3.;
            }
            self.field(
                &format!("{key}.password"),
                if saved {
                    "Password (saved; leave empty to keep)"
                } else {
                    "Password"
                },
                "",
            );
            self.button(
                Rect::new(card.right() - 77., card.bottom() - 38., 65., 26.),
                &format!("remove:siteLogins:{i}"),
                "Remove",
                false,
                on,
            );
            self.x = card.x;
            self.w = card.w;
            self.y = card.bottom() + 11.;
        }
        self.actions(&[("add:siteLogins", "Add site login", on)])
    }
    fn sounds(&mut self) {
        if !self.state.supports_desktop_option("eventSoundFiles") {
            if cfg!(target_os = "linux") {
                self.hint("Inbound on Linux supports desktop notifications but does not play event sounds.");
            }
            return;
        }
        if self.state.managed {
            self.check(
                "playCompletionSound",
                "Play a sound when a download on this PC finishes",
            )
        } else {
            self.hint(
            "Choose a system sound, disable a sound, or select a local WAV file for each event.",
        );
        }
        for (key, label) in [
            ("completed", "Download completed"),
            ("failed", "Download failed"),
            ("queueFinished", "Queue finished"),
        ] {
            let k = format!("eventSoundFiles.{key}");
            let current = self.state.get(&k);
            let mode = match current.as_str() {
                Some("@system") => "system",
                Some("") => "off",
                None if self.state.get("eventSoundFiles").get(key).is_none() => {
                    if key == "completed" { "system" } else { "off" }
                }
                _ => "wav",
            };
            self.p.text(
                Face::Semibold,
                13.,
                self.x,
                self.y + 8.,
                label,
                self.pal.text,
                self.w,
            );
            self.y += 21.;
            let top = self.y;
            let width = self.w;
            if width > 365. {
                self.w = 150.;
            }
            self.select(
                &k,
                "",
                mode,
                &[
                    ("system", "System sound"),
                    ("off", "Disabled"),
                    ("wav", "WAV file"),
                ],
                "sound",
            );
            self.w = width;
            if width > 365. {
                let rest = Rect::new(self.x + 158., top, width - 238., 30.);
                if mode == "wav" {
                    self.editor(rest, &k, "Select a WAV file")
                } else {
                    self.p.frame(rest, 5., self.pal.field, self.pal.line);
                    self.p.text(
                        Face::Ui,
                        12.,
                        rest.x + 8.,
                        rest.cy(),
                        "Select a WAV file",
                        self.pal.muted,
                        rest.w - 16.,
                    );
                }
                self.button(
                    Rect::new(rest.right() + 8., top + 2., 72., 26.),
                    &format!("file:{k}"),
                    "Browse…",
                    false,
                    mode == "wav" && self.state.allowed(&k),
                )
            } else if mode == "wav" {
                self.path(&k, "", "Select a WAV file", true)
            }
        }
    }
    fn account(&mut self) {
        self.enabled &= self.state.has("remote");
        if self.state.managed {
            self.hint(&format!(
                "TorBox account of {0}. What is changed here changes it on {0}, not on this PC.",
                self.state.server()
            ))
        } else {
            self.section("API key");
        }
        let saved = self.state.checked("$account.hasKey");
        let unreadable = self.state.checked("$account.keyUnreadable");
        let message = if unreadable {
            "The saved key can't be read. Enter it again to use this account."
        } else if saved {
            "An API key is saved. It can’t be shown again. Enter a new one to replace it."
        } else {
            "No API key is saved. Enter your TorBox API key to use your account here. You'll find it in your account settings on the TorBox site."
        };
        let lines = (self.p.measure(Face::Ui, 12., message) / (self.w - 40.).max(80.)).ceil();
        let bar = Rect::new(self.x, self.y, self.w, 18. + 16. * lines);
        let bg = if self.pal.dark && saved && !unreadable {
            rgb(0x1d2e1e)
        } else {
            self.pal.pane
        };
        self.p.rbox(bar, 6., bg);
        self.x += 12.;
        self.w -= 24.;
        self.y += 9.;
        let muted = self.pal.muted;
        self.pal.muted = self.pal.text;
        self.hint(message);
        self.pal.muted = muted;
        self.x = bar.x;
        self.w = bar.w;
        self.y = self.y.max(bar.bottom() + 11.);
        self.field(
            "$secret.api",
            if saved {
                "Replace the API key"
            } else {
                "API key"
            },
            "",
        );
        self.actions(&[
            (
                "saveKey",
                "Save key",
                !self.state.secret("$secret.api").trim().is_empty(),
            ),
            ("validate", "Validate", saved && !unreadable),
            ("clearKey", "Clear key…", saved || unreadable),
        ]);
        if !self.state.secret("$secret.api").is_empty() {
            self.actions(&[("discardKey", "Discard typed key", true)]);
        }
        if self.state.confirm == "clearKey" {
            self.hint("Remove the saved TorBox key? This takes effect immediately.");
            self.actions(&[
                ("confirm", "Clear key", true),
                ("dismiss", "Keep key", true),
            ])
        }
        if self.state.managed {
            self.hint(&format!("This is the account {0} uses, and the key is saved on {0}. These buttons take effect straight away, whichever way this window is closed.", self.state.server()));
        } else {
            self.hint("These buttons take effect straight away, whichever way this window is closed. Inbound encrypts the API key on this computer.");
        }
        if saved {
            self.section("Account");
            let card = self.row(86.);
            self.p.frame(card, 8., self.pal.pane, self.pal.line);
            let mut y = card.y + 20.;
            for (k, label) in [
                ("plan", "Plan"),
                ("premiumUntil", "Premium until"),
                ("checkedAt", "Checked"),
            ] {
                let val = self.state.display(&format!("$account.{k}"));
                if !val.is_empty() {
                    let val = if k == "premiumUntil" {
                        short_date(&val)
                    } else {
                        val
                    };
                    self.p.text(
                        Face::Ui,
                        12.,
                        card.x + 12.,
                        y,
                        &format!("{label}: {val}"),
                        self.pal.text,
                        card.w - 24.,
                    );
                    y += 20.;
                }
            }
        }
    }
    fn torrents(&mut self) {
        let base = self.enabled && self.state.has("torrents");
        if !self.state.has("torrents") {
            self.hint("Torrents are unavailable on this Host.");
        }
        self.enabled = base;
        self.check("torrentsEnabled", "Download torrents on this PC");
        self.torrent_hint();
        self.hint("Adds Add Magnet and Import Torrent File, and a Torrents view. The torrent engine runs only while needed. With nothing to do it is closed and nothing listens on the network.");
        self.enabled = base && self.state.checked("torrentsEnabled");
        self.x += 28.;
        self.w -= 28.;
        self.radio(
            "torrentRoute",
            "Magnets and .torrent files go to",
            &[("thisPc", "This PC"), ("provider", "TorBox")],
        );
        self.check(
            "torrentChooseFiles",
            "Ask which files to download before starting",
        );
        self.x -= 28.;
        self.w += 28.;
        self.hint("For a torrent with several files. A magnet asks once its file list arrives.");
        self.enabled = base;
        self.check(
            "torrentHandler",
            "Open magnet links and .torrent files with Inbound",
        );
        self.hint(if cfg!(target_os = "macos") {
            "macOS asks you to confirm each change. Turn this off to restore the previous apps where Inbound is still the default."
        } else if cfg!(windows) {
            "If another app still opens them, choose Inbound in Windows Settings › Apps › Default apps."
        } else {
            "Inbound uses xdg-mime to set both defaults. If another app still opens them, check your desktop’s default applications."
        });
        self.section("Network");
        self.number("torrentListenPort", "Listening port", "Automatic");
        self.hint("Other peers connect to this port while a torrent runs. Nothing listens while no torrent runs.");
        self.check(
            "torrentUpnp",
            "Ask my router to forward the port (UPnP and NAT-PMP)",
        );
        self.firewall_controls(false);
        self.section("Seeding");
        self.check(
            "torrentSeedAfterDownload",
            "Keep seeding after a download finishes",
        );
        self.enabled = base && self.state.checked("torrentSeedAfterDownload");
        self.number(
            "torrentSeedRatio",
            "Stop seeding at ratio",
            "No ratio limit",
        );
        self.number(
            "torrentSeedHours",
            "Stop seeding after (hours)",
            "No time limit",
        );
        self.enabled = base;
        self.number(
            "torrentUploadLimit",
            "Torrent upload limit (KB/s)",
            "Total speed limit",
        );
        self.section("Finding peers and privacy");
        self.check("torrentDht", "DHT (find peers without a tracker)");
        self.check("torrentPex", "Peer exchange (PEX)");
        self.check("torrentLsd", "Local peers on this network (LSD)");
        self.hint("All three are always off for private torrents.");
        self.select(
            "torrentEncryption",
            "Encryption",
            &self.state.display("torrentEncryption"),
            &[
                ("prefer", "Prefer encrypted"),
                ("require", "Require encrypted"),
                ("off", "Don’t encrypt"),
            ],
            "choose",
        );
        self.check(
            "torrentUseProxy",
            "Use the proxy from Options › Proxy for peers and trackers",
        );
        self.section("Limits");
        self.number(
            "torrentSeedsAtOnce",
            "Torrents seeding at once",
            "All of them",
        );
        self.number(
            "torrentConnectionsPerTorrent",
            "Connections per torrent",
            "No limit of their own",
        );
        self.number(
            "torrentMaxConnections",
            "Torrent connections in all",
            "The torrent program’s default",
        );
    }
    fn extraction(&mut self) {
        let base = self.enabled && self.state.has("archives");
        if !self.state.has("archives") {
            self.hint("Extraction is unavailable on this Host.");
        }
        self.enabled = base;
        if self.state.managed {
            self.hint(&format!("Applied to {}.", self.state.server()))
        }
        if self.state.scoped_extraction() {
            self.hint("Change the extraction folder or enable deletion or overwrite in the app on the remote PC. You can turn either option off here.");
        }
        self.section("When a download finishes");
        self.check(
            "$archive.autoExtract",
            "Extract archives automatically after they finish downloading",
        );
        self.hint("Applies to archives that finish after this is turned on. A multi-part archive waits for all its parts. Any finished archive can also be extracted by hand.");
        self.section("Extractor");
        self.hint("Inbound extracts with 7-Zip: RAR, 7z, zip and the other formats 7-Zip reads, with passwords and multi-part sets. 7-Zip is free software under the GNU LGPL, from www.7-zip.org.");
        if self.state.extra["tool"].is_object() && self.state.extra["tool"]["available"] == false {
            let msg = self.state.display("$tool.message");
            let text = if msg.is_empty() {
                "7-Zip is not available on this Host."
            } else {
                msg.as_str()
            };
            self.paragraph(text, self.pal.warn, 16.);
        } else {
            self.hint(&self.state.display("$tool.message"));
        }
        self.section("Where files go");
        self.radio(
            "$archive.destination",
            "Extract to",
            &[
                ("nextToArchive", "The download folder, next to the archive"),
                ("subfolder", "A subfolder named after the archive"),
                ("folder", "This folder:"),
            ],
        );
        self.enabled = base && self.state.get("$archive.destination") == "folder";
        self.path("$archive.folder", "Extraction folder", "", false);
        self.enabled = base;
        self.check(
            "$archive.preserveFolders",
            "Keep the folders stored in the archive",
        );
        self.hint("Turned off, every file goes straight into the destination.");
        self.radio(
            "$archive.conflictPolicy",
            "If a file with the same name is already there",
            &[
                ("rename", "Keep both: give the new file another name"),
                ("overwrite", "Overwrite the existing file"),
                ("skip", "Keep the existing file and skip the new one"),
            ],
        );
        self.section("Archive files");
        self.radio(
            "$archive.deleteArchives",
            "After a successful extraction",
            &[
                ("false", "Keep the archive files"),
                ("true", "Delete the archive files"),
            ],
        );
        self.hint("Archives are deleted only after extraction succeeds and the files pass verification. If it fails or is cancelled, they are kept.");
    }
    fn web(&mut self) {
        if self.state.managed {
            self.hint(&format!("This PC's own web UI: a browser on another device can control this PC's downloads through it. It doesn't change {0}; {0}'s web UI is set on {0}.",self.state.server()));
        }
        self.paragraph("A browser on another device opens an address below and signs in with the password. From there it can add, stop and delete downloads and change speed limits and queues, within the folders Inbound already uses. It can’t run programs on this PC. Nothing runs while the box is off.", self.pal.muted, 16.);
        self.section("1. Password");
        self.enabled &= self.state.extra["web"].is_object();
        let ready = self.state.checked("$web.hasPassword");
        if ready {
            self.paragraph("A password is set.", self.pal.text, 16.);
        }
        let width = self.w;
        self.w = width.min(320.);
        self.field("$secret.password", "New password", "");
        self.field("$secret.again", "Type it again", "");
        self.w = width;
        if ready
            && (!self.state.secret("$secret.password").is_empty()
                || self.state.checked("$web.keepPairedBrowsers"))
        {
            self.check("$web.keepPairedBrowsers", "Keep paired browsers signed in")
        }
        self.actions(&[(
            "password",
            "Set password",
            !self.state.secret("$secret.password").is_empty(),
        )]);
        self.hint("Set password takes effect immediately. Use 8 to 1024 characters.");
        self.section("2. Turn it on");
        let enabled = self.state.checked("$web.enabled");
        self.tick(
            "webToggle",
            "Let other devices on my network control this PC’s downloads",
            enabled,
            ready || enabled,
            false,
        );
        self.hint(&self.state.display("$web.error"));
        if self.state.get("$web.state") == "running" {
            let port = text(&self.state.extra["runningPort"]);
            if self.state.checked("$web.localOnly") {
                self.paragraph(
                    &format!("On, at port {port}, but only this computer can reach it."),
                    self.pal.warn,
                    16.,
                );
            } else {
                self.hint(&format!("On, at port {port}."));
            }
        }
        self.number("$web.port", "Port", "1024–65535");
        self.section("Addresses");
        self.field(
            "$web.alsoReachableAs",
            "Also reachable as",
            "nas, nas.example.com",
        );
        self.hint("Names that other devices use for this PC, such as nas or nas.local. Separate them with commas.");
        self.hint("Apply or OK saves the checkbox, port and names.");
        self.actions(&[(
            "webOpen",
            "Open in browser",
            self.state.get("$web.state") == "running",
        )]);
        for i in 0..self.count("$web.addresses") {
            self.hint(&self.state.display(&format!("$web.addresses.{i}")))
        }
        if cfg!(windows) {
            self.section("Windows Firewall");
            self.hint("Firewall changes take effect immediately.");
            let status = self.state.display("$web.firewall");
            if !status.is_empty() {
                self.hint(&format!("Firewall status: {status}"))
            }
            self.firewall_controls(true);
        } else {
            self.hint("Try an address above from another device on your network. If it cannot connect, check your firewall settings.");
        }
        self.actions(&[("webCheck", "Check again", true)]);
    }
    fn sites(&mut self) {
        if self.state.managed {
            self.hint(&format!("Remote files is for this PC and is set up here, whichever server the window shows. It never changes {}.",self.state.server()));
        }
        self.enabled &= self.state.extra["sites"].is_object();
        self.section("Remote files");
        let enabled = self.state.checked("$sites.enabled");
        self.tick("sitesToggle", "Use Remote files", enabled, true, false);
        self.hint("Browse and move files on your own remotes (SFTP, FTP, WebDAV, S3 and cloud storage) through rclone. Off, nothing runs and rclone never starts.");
        self.section("rclone");
        let transfers_enabled = self.enabled && enabled;
        let version = self.state.display("$sites.rcloneVersion");
        let status = self.state.display("$sites.rclone");
        let update = self.state.display("$sites.rcloneUpdate.version");
        if status == "running" && !version.is_empty() {
            let source = if self.state.get("$sites.rcloneSource") == "downloaded" {
                " (downloaded by Inbound)"
            } else {
                ""
            };
            let mut message = format!(
                "rclone v{} is in use{source}.",
                version.trim_start_matches('v')
            );
            if !update.is_empty() {
                message.push_str(&format!(
                    " rclone v{} is available.",
                    update.trim_start_matches('v')
                ));
            }
            self.paragraph(&message, self.pal.text, 16.);
        } else if !status.is_empty() {
            self.hint(&format!("rclone {version} · {status}"))
        }
        self.hint(&self.state.display("$sites.rcloneUpdateError"));
        let installing = self.state.checked("$sites.rcloneInstalling");
        self.enabled &= enabled && !installing;
        if installing {
            self.hint("Installing rclone…")
        }
        if self.state.can_download_rclone() {
            if self.state.rclone_deferred {
                self.actions(&[("sitesDownload", "Download rclone", true)]);
            } else {
                self.hint("Remote files needs rclone. Download about 32 MB from downloads.rclone.org now? Inbound checks it before use.");
                let label = if self.state.rclone_retry {
                    "Retry download"
                } else {
                    "Download rclone"
                };
                self.actions(&[
                    ("sitesDownload", label, true),
                    ("sitesLater", "Not now", true),
                ]);
            }
        } else if !self.state.can_update_rclone() {
            self.actions(&[(
                "sitesCheck",
                "Check for updates",
                self.state.can_check_rclone(),
            )])
        } else {
            self.actions(&[
                ("sitesCheck", "Check for updates", true),
                (
                    "sitesInstall",
                    &format!("Update to v{}", update.trim_start_matches('v')),
                    true,
                ),
            ])
        }
        self.tick(
            "sitesAuto",
            "Update rclone automatically",
            self.state.checked("$sites.autoUpdateRclone"),
            self.state.automatic_rclone(),
            false,
        );
        self.hint("rclone is free software under the MIT licence (rclone.org). Inbound downloads it from downloads.rclone.org, about 32 MB, and checks it before using it. A new release is installed a week after it comes out.");
        let width = self.w;
        if width >= 380. {
            self.w -= 98.;
        }
        self.path(
            "$sites.ownRclonePath",
            "Use my own rclone",
            "Automatic: the rclone Inbound downloads",
            true,
        );
        self.w = width;
        if width >= 380. {
            self.button(
                Rect::new(self.x + width - 90., self.y - 37., 90., 26.),
                "sitesPath",
                "Use this path",
                false,
                true,
            );
        } else {
            self.actions(&[("sitesPath", "Use this path", true)]);
        }
        self.hint("Empty uses the rclone Inbound downloads. Inbound never updates your own.");
        self.section("Remotes");
        self.hint("Manage remotes in All remotes.");
        self.hint(
            "Everything on this page acts at once, so OK and Apply have nothing to save for it.",
        );
        if enabled {
            self.enabled = transfers_enabled;
            self.section("Transfers");
            self.number("$sites.maxTransfers", "Transfers at once", "1–10");
            self.actions(&[("sitesTransfers", "Save transfer limit", true)]);
        }
    }
    fn folders(&mut self) {
        let path = text(&self.state.folder_list["path"]);
        if !path.is_empty() {
            self.hint(&path);
            self.actions(&[("dir:parent", "↑ Parent folder", true)]);
        }
        for key in ["roots", "folders"] {
            let n = self.state.folder_list[key].as_array().map_or(0, Vec::len);
            for i in 0..n {
                let item = &self.state.folder_list[key][i];
                let (id, label) = if key == "roots" {
                    ("root", text(item))
                } else {
                    ("child", text(&item["name"]))
                };
                let r = self.row(27.);
                if self.hot(r) {
                    self.p.rbox(r, 4., self.pal.hover)
                }
                self.p.text(
                    Face::Ui,
                    13.,
                    r.x + 8.,
                    r.cy(),
                    &label,
                    self.pal.text,
                    r.w - 16.,
                );
                self.register(r, &format!("dir:{id}:{i}"), true)
            }
        }
        if self.state.folder_list["truncated"] == true {
            self.hint("Only part of this folder could be listed.")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hello() -> Value {
        json!({"capabilities":["settings","settingsCompareAndSwap","torrents","archives","remote"]})
    }

    #[cfg(windows)]
    #[test]
    fn options_tracks_page_and_drag_independently_and_consume_release() {
        use mdshared_text::Bitmap;
        use mdshared_ui::gfx::Gfx;
        let mut gfx = Gfx::new();
        let mut bitmap = Bitmap::new(900, 800);
        let mut p = Painter::new(&mut bitmap, &mut gfx, 1.);
        let mut options = Options::default();
        options.open(&hello(), &json!({"revision":1}), false);
        let small = Rect::new(0., 0., 900., 300.);
        let press = |x, y| Event::Press {
            x,
            y,
            button: Button::Left,
            clicks: 1,
        };
        let release = |x, y| Event::Release {
            x,
            y,
            button: Button::Left,
        };
        options.pointer = (100., 100.);
        options.draw(&mut p, small, false, &mut |_, _| {});
        let nav = options.nav;
        let content = options.content;
        let nx = nav.right() - 10.;
        let cx = content.right() - 10.;
        assert!(options.scrollbar_event(&press(nx, nav.bottom() - 2.)));
        assert_eq!(options.nav_scroll, nav.h);
        assert_eq!(options.scroll, 0.);
        assert!(options.scrollbar_event(&release(cx, content.cy())));
        options.pointer = (cx, content.cy());
        options.draw(&mut p, small, false, &mut |_, _| {});
        assert!(options.scrollbar_event(&Event::PointerMove {
            x: cx,
            y: content.cy()
        }));
        assert!(options.scrollbar_event(&press(cx, content.y + 3.)));
        options.pointer = (nx, nav.y);
        options.draw(&mut p, small, false, &mut |_, _| {});
        assert!(options.scrollbar_event(&Event::PointerMove {
            x: nx,
            y: nav.bottom()
        }));
        assert!(options.scroll > 0.);
        assert_eq!(options.scroll, options.max_scroll);
        assert_eq!(options.nav_scroll, nav.h);
        assert!(options.scrollbar_event(&release(nx, nav.bottom())));
        assert!(!options.scrollbar_event(&release(nx, nav.bottom())));
        assert!(options.scrollbar_event(&press(nx, nav.y + 1.)));
        let old = options.nav_scroll;
        options.cancel_scroll();
        options.scrollbar_event(&Event::PointerMove {
            x: nx,
            y: nav.bottom(),
        });
        assert_eq!(options.nav_scroll, old);
        assert!(!options.scrollbar_event(&release(nx, nav.bottom())));
        assert!(options.scrollbar_event(&press(nx, nav.y + 1.)));
        options.draw(&mut p, Rect::new(0., 0., 900., 800.), false, &mut |_, _| {});
        assert_eq!(options.nav_max(), 0.);
        assert!(options.scrollbar_event(&release(750., 760.)));
        assert!(!options.scrollbar_event(&press(nx, nav.y + 1.)));
    }

    #[test]
    fn remembered_folder_push_refreshes_cached_text_without_losing_other_edits() {
        let mut options = Options::default();
        let mut settings = json!({"revision":7,"theme":"System","categoryFolders":{"video":"C:/old"},
            "defaultDownloadDirectory":"C:/downloads"});
        options.open(&hello(), &settings, false);
        let folder = "categoryFolders.video";
        let other = "defaultDownloadDirectory";
        options.editors.insert(
            folder.into(),
            Editor::new(&options.display(folder), false, false),
        );
        options.action("options.choose:theme:Dark");
        options.edit(other, "D:/mine ");
        options
            .editors
            .insert(other.into(), Editor::new("D:/mine ", false, false));
        // An Add can remember a new folder without advancing the revision.
        settings["categoryFolders"]["video"] = json!("D:/remembered");
        options.reply("settings.changed", &settings);
        assert!(!options.editors.contains_key(folder));
        assert_eq!(options.editors[other].field.text(), "D:/mine ");
        options.edit(folder, &format!("{}/next", options.display(folder)));
        assert_eq!(options.action("options.apply").unwrap().0, "settings.get");
        options.reply("settings.result", &json!({"ok":true,"settings":settings}));
        let (_, body) = options.take_request().unwrap();
        let saved = &body["settings"];
        assert_eq!(saved["categoryFolders"]["video"], "D:/remembered/next");
        assert_eq!(saved[other], "D:/mine");
        assert_eq!(saved["theme"], "Dark");
    }

    #[test]
    fn staged_rebase_refreshes_indexed_editors_and_original_category_identity() {
        let mut options = Options::default();
        let first = Uuid::new_v4().simple().to_string();
        let added = Uuid::new_v4().simple().to_string();
        let mut settings = json!({"revision":1,"theme":"Light","customCategories":[
            {"id":first,"name":"First","extensions":["csv"]}],"deleteCategoryIds":[]});
        options.open(&hello(), &settings, false);
        options.action("options.choose:theme:Dark");
        let key = "customCategories.0.extensions";
        options
            .editors
            .insert(key.into(), Editor::new("csv", false, false));
        options.focus = key.into();
        assert_eq!(options.action("options.apply").unwrap().0, "settings.get");
        // Same extension text, new category at index zero. The old selection
        // and undo stack must not be applied to this different row.
        settings["customCategories"]
            .as_array_mut()
            .unwrap()
            .insert(0, json!({"id":added,"name":"Added","extensions":["csv"]}));
        options.reply("settings.result", &json!({"ok":true,"settings":settings}));
        assert!(!options.editors.contains_key(key));
        assert!(options.focus.is_empty());
        assert_eq!(options.take_request().unwrap().0, "settings.update");
        options.reply("error", &json!({"error":"Not saved"}));
        options.action("options.remove:customCategories:0");
        assert_eq!(options.get("deleteCategoryIds"), &json!([added]));
        assert_eq!(options.get("customCategories.0.id"), first.as_str());
    }

    #[test]
    fn staged_options_commit_only_deletes_saved_categories() {
        let id = Uuid::new_v4().simple().to_string();
        let settings = json!({"revision":5,"customCategories":[{"id":id,"name":"Old","extensions":[]}],
            "deleteCategoryIds":[],"torrentCategoryFoldersRoot":"C:/old"});
        let mut options = Options::default();
        options.open(&hello(), &settings, false);
        options.action("options.page:1");
        options.action("options.add:customCategories");
        let temp = options.get("customCategories.1.id").as_str().unwrap();
        assert_eq!(temp.len(), 32);
        assert!(temp.bytes().all(|b| b.is_ascii_hexdigit()));
        options.action("options.remove:customCategories:1");
        assert!(!options.dirty());
        options.action("options.remove:customCategories:0");
        options.edit("torrentCategoryFoldersRoot", "");
        assert_eq!(options.action("options.ok").unwrap().0, "settings.get");
        options.reply("settings.result", &json!({"ok":true,"settings":settings}));
        let (kind, body) = options.take_request().unwrap();
        assert_eq!(kind, "settings.update");
        assert_eq!(body["settings"]["deleteCategoryIds"], json!([id]));
        assert_eq!(body["settings"]["torrentCategoryFoldersRoot"], "");
        assert!(options.visible());
        assert!(options.take_request().is_none());
        options.reply("settings.result", &json!({"ok":false,"error":"Conflict"}));
        assert!(options.visible() && options.dirty());
    }

    #[test]
    fn favorites_change_only_local_drafts_and_invalidate_cached_text() {
        let settings = json!({"revision":2,"defaultDownloadDirectory":"C:/old",
            "favoriteFolders":[{"name":"Videos","path":"C:/Video"}]});
        let mut options = Options::default();
        options.open(&hello(), &settings, false);
        options.action("options.page:1");
        options.editors.insert(
            "defaultDownloadDirectory".into(),
            Editor::new("C:/old", false, false),
        );
        assert!(
            options
                .action("options.favorite:defaultDownloadDirectory:0")
                .is_none()
        );
        assert_eq!(options.get("defaultDownloadDirectory"), "C:/Video");
        assert!(!options.editors.contains_key("defaultDownloadDirectory"));
        assert!(options.dirty());
        let mut server = hello();
        server["hostKind"] = json!("server");
        options.open(&server, &settings, true);
        options.action("options.favorite:defaultDownloadDirectory:0");
        assert_eq!(options.get("defaultDownloadDirectory"), "C:/old");
        assert!(!options.dirty());
    }

    #[test]
    fn invalid_or_disconnected_pc_draft_stops_server_save_and_partial_failure_names_the_target() {
        let mut o = Options::default();
        let server = json!({"revision":31,"useCategoryFolders":true});
        let pc = json!({"revision":9,"updateCheckIntervalHours":24});
        let mut h = hello();
        h["hostKind"] = json!("server");
        h["serverName"] = json!("Test NAS");
        o.open(&h, &server, true);
        h["capabilities"]
            .as_array_mut()
            .unwrap()
            .push(json!("updater"));
        o.attach_local(&h, &pc);
        o.action("options.toggle:useCategoryFolders");
        o.local
            .as_mut()
            .unwrap()
            .set("updateCheckIntervalHours", json!(169));
        assert!(o.action("options.apply").is_none());
        o.local
            .as_mut()
            .unwrap()
            .set("updateCheckIntervalHours", json!(12));
        o.disconnect_local();
        assert!(o.action("options.apply").is_none());
        o.attach_local(&h, &pc);
        assert_eq!(o.action("options.apply").unwrap().0, "settings.get");
        o.correlated(true, "settings.result", &json!({"ok":true,"settings":pc}));
        assert!(o.take_request().is_none());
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
        assert_eq!(o.take_request().unwrap().0, "settings.get");
        o.correlated(
            false,
            "settings.result",
            &json!({"ok":true,"settings":server}),
        );
        assert!(o.take_request().is_none() && o.busy());
        o.correlated(true, "error", &json!({"error":"Disconnected"}));
        assert!(
            o.notice.contains("Saved: Test NAS") && o.notice.contains("This PC"),
            "{}",
            o.notice
        );
        assert!(o.local.as_ref().unwrap().dirty() && !o.model.dirty() && !o.busy());
    }

    #[test]
    fn density_is_a_local_draft_until_apply_or_ok() {
        for action in ["options.cancel", "options.apply", "options.ok"] {
            let mut o = Options::default();
            o.open(
                &json!({"capabilities":["settings","settingsCompareAndSwap"]}),
                &json!({"revision":1}),
                false,
            );
            o.action("options.density");
            assert!(o.dirty());
            assert!(o.action(action).is_none());
            assert_eq!(
                o.applied_density,
                (action != "options.cancel").then_some(true)
            );
            assert!(!o.dirty());
        }
    }

    #[test]
    fn desktop_controls_follow_the_local_host_even_while_managing_a_server() {
        let mut o = Options::default();
        let mut remote = hello();
        remote["hostKind"] = json!("server");
        let settings = json!({"revision":1});
        o.open(&remote, &settings, true);
        assert!(!o.allowed("torrentHandler"));
        assert!(!o.supports_desktop_option("autoCheckUpdates"));
        let mut local = hello();
        local["hostKind"] = json!(if cfg!(windows) { "windows" } else { "linux" });
        local["capabilities"]
            .as_array_mut()
            .unwrap()
            .extend([json!("tray"), json!("updater")]);
        o.attach_local(&local, &settings);
        o.action("options.page:0");
        assert!(o.allowed("launchAtStartup"));
        assert!(o.allowed("autoCheckUpdates"));
        assert_eq!(
            o.allowed("clipboardMonitoring"),
            cfg!(any(windows, target_os = "macos"))
        );
        o.action("options.page:1");
        assert_eq!(
            o.allowed("eventSoundFiles.completed"),
            cfg!(any(windows, target_os = "macos"))
        );
    }

    #[test]
    fn desktop_settings_before_the_menu_bar_helper_starts() {
        let mut o = Options::default();
        let mut h = hello();
        h["hostKind"] = json!(if cfg!(windows) { "windows" } else { "linux" });
        let settings = json!({"revision":1,"clipboardMonitoring":false,"playCompletionSound":true,"torrentsEnabled":true});
        o.open(&h, &settings, false);
        for key in [
            "launchAtStartup",
            "torrentHandler",
            "preventSleepWhileDownloading",
        ] {
            assert!(o.allowed(key), "{key}");
        }
        assert!(!o.allowed("pauseOnCostlyNetworkOrLowPower"));
        o.action("options.toggle:clipboardMonitoring");
        assert_eq!(o.dirty(), cfg!(any(windows, target_os = "macos")));
        if !cfg!(windows) {
            o.show_torrents();
            o.action("options.firewall:allow");
            assert!(!o.firewall.reset_consent());
        }
        if cfg!(target_os = "linux") {
            o.action("options.toggle:playCompletionSound");
            o.action("options.sound:eventSoundFiles.completed:off");
            assert!(!o.dirty());
        }
    }

    #[test]
    fn sleep_toggle_round_trips_false_without_changing_other_fields() {
        let mut o = Options::default();
        let mut h = hello();
        h["hostKind"] = json!("windows");
        let live =
            json!({"revision":3,"preventSleepWhileDownloading":true,"launchAtStartup":false});
        o.open(&h, &live, false);
        o.action("options.toggle:preventSleepWhileDownloading");
        assert_eq!(o.action("options.apply").unwrap().0, "settings.get");
        o.reply("settings.result", &json!({"ok":true,"settings":live}));
        let (_, request) = o.take_request().unwrap();
        assert_eq!(request["settings"]["preventSleepWhileDownloading"], false);
        assert_eq!(request["settings"]["launchAtStartup"], false);
    }

    #[test]
    fn server_and_pc_saves_use_separate_revisions() {
        let mut options = Options::default();
        let server = json!({"revision":31,"useCategoryFolders":true});
        let local = json!({"revision":9,"launchAtStartup":false});
        let mut target = hello();
        target["hostKind"] = json!("server");
        options.open(&target, &server, true);
        options.attach_local(&hello(), &local);
        options.action("options.toggle:useCategoryFolders");
        options.action("options.page:0");
        options.action("options.toggle:launchAtStartup");
        assert_eq!(options.action("options.apply").unwrap().0, "settings.get");
        assert!(!options.command_is_local());
        options.reply("settings.result", &json!({"ok":true,"settings":server}));
        let (_, body) = options.take_request().unwrap();
        assert_eq!(body["expectedRevision"], 31);
        assert!(body["settings"].get("launchAtStartup").is_none());
        options.reply(
            "settings.result",
            &json!({"ok":true,"settings":{"revision":32,"useCategoryFolders":false}}),
        );
        assert_eq!(options.take_request().unwrap().0, "settings.get");
        assert!(options.command_is_local());
        options.reply("settings.result", &json!({"ok":true,"settings":local}));
        let (_, body) = options.take_request().unwrap();
        assert_eq!(body["expectedRevision"], 9);
        assert_eq!(body["settings"]["launchAtStartup"], true);
        assert!(body["settings"].get("useCategoryFolders").is_none());
    }

    #[test]
    fn extraction_scope_only_restricts_a_managed_windows_bridge() {
        for (kind, managed) in [
            ("windows", true),
            ("windows", false),
            ("server", true),
            ("linux", true),
        ] {
            let mut o = Options::default();
            let h = json!({"hostKind":kind,"capabilities":["archives","folders","folderPicker"]});
            o.open(&h, &json!({"revision":1}), managed);
            o.action(if managed {
                "options.page:4"
            } else {
                "options.page:10"
            });
            o.reply("archive.settings.result", &json!({"ok":true,"settings":{
                "destination":"nextToArchive","folder":null,"deleteArchives":false,"conflictPolicy":"rename"
            }}));
            o.action("options.choose:$archive.destination:folder");
            o.edit("$archive.folder", "C:/new");
            o.action("options.choose:$archive.deleteArchives:true");
            o.action("options.choose:$archive.conflictPolicy:overwrite");
            if managed && kind == "windows" {
                assert!(!o.dirty());
                assert!(o.action("options.browse:$archive.folder").is_none());
                o.extra["archive"]["deleteArchives"] = json!(true);
                assert!(o.action("options.apply").is_none() && !o.busy() && o.dirty());
            } else {
                assert_eq!(
                    o.action("options.apply").unwrap().1,
                    json!({
                        "destination":"folder","folder":"C:/new","deleteArchives":true,"conflictPolicy":"overwrite"
                    })
                );
            }
        }
    }

    #[test]
    fn bridge_can_reuse_saved_folder_and_reverse_destructive_options_until_applied() {
        let mut o = Options::default();
        o.open(
            &json!({"hostKind":"windows","capabilities":["archives"]}),
            &json!({"revision":1}),
            true,
        );
        o.action("options.page:4");
        let mut saved = json!({"destination":"subfolder","folder":"C:/saved","deleteArchives":true,"conflictPolicy":"overwrite"});
        o.reply(
            "archive.settings.result",
            &json!({"ok":true,"settings":saved}),
        );
        o.action("options.choose:$archive.deleteArchives:false");
        o.action("options.choose:$archive.conflictPolicy:skip");
        assert!(o.dirty());
        o.action("options.choose:$archive.deleteArchives:true");
        o.action("options.choose:$archive.conflictPolicy:overwrite");
        assert!(!o.dirty());
        o.action("options.choose:$archive.destination:folder");
        o.edit("$archive.folder", "C:/different");
        o.action("options.choose:$archive.deleteArchives:false");
        o.action("options.choose:$archive.conflictPolicy:rename");
        assert_eq!(
            o.action("options.apply").unwrap().1,
            json!({"destination":"folder","deleteArchives":false,"conflictPolicy":"rename"})
        );
        saved["destination"] = json!("folder");
        saved["deleteArchives"] = json!(false);
        saved["conflictPolicy"] = json!("rename");
        o.reply(
            "archive.settings.result",
            &json!({"ok":true,"settings":saved}),
        );
        o.action("options.choose:$archive.deleteArchives:true");
        o.action("options.choose:$archive.conflictPolicy:overwrite");
        assert!(!o.dirty());
    }

    #[test]
    fn broadcasts_do_not_acknowledge_archive_changes() {
        let mut options = Options::default();
        options.open(&hello(), &json!({"revision":1}), false);
        assert_eq!(
            options.action("options.page:10").unwrap().0,
            "archive.settings.get"
        );
        options.reply("sites.changed", &json!({}));
        assert!(options.busy());
        options.reply(
            "archive.settings.result",
            &json!({"ok":true,"settings":{"autoExtract":false,"savedPasswords":4}}),
        );
        options.action("options.toggle:$archive.autoExtract");
        assert_eq!(
            options.action("options.ok").unwrap(),
            ("archive.settings.set".into(), json!({"autoExtract":true}))
        );
        options.reply("remote.changed", &json!({}));
        assert!(options.visible() && options.busy());
        options.reply(
            "archive.settings.result",
            &json!({"ok":true,"settings":{"autoExtract":true}}),
        );
        assert!(!options.visible());
    }
}
