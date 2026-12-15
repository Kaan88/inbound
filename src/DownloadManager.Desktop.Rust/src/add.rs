//! Smart Add. The shell owns the modal, command transport and reply correlation.
use crate::field_input::FieldInput;
use mdshared_ui::{
    controls::field::{self, FramedField},
    gfx::{Face, Painter, Rect},
    glyph,
    host::{Button, Cx, Event},
    keys::KeyName,
    textarea::{Area, AreaColors, Outcome, TabKey, TextArea},
    textfield::{FieldColors, FieldOutcome},
    theme::{DARK, LIGHT, Palette},
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    time::{Duration, Instant},
};
use uuid::Uuid;

mod choices;
mod clipboard;
mod inputs;
mod metadata;
mod review;
mod single;
use choices::Choices;
use review::{Panel, Review, Route, Save};

const LIMIT: usize = 1000;
const POLICIES: [&str; 3] = ["rename", "overwrite", "fail"];
const DEST: usize = 1;
const NAME: usize = 2;
const DESCRIPTION: usize = 3;
const USER: usize = 4;
const PASSWORD: usize = 5;
const SITE: usize = 6;
const ARCHIVE: usize = 7;
const PACKAGE: usize = 8;
const CATEGORY: usize = 9;
const EXTENSIONS: usize = 10;

struct Editor {
    field: FramedField,
    input: FieldInput,
    bounds: Rect,
}

impl Editor {
    fn new(index: usize) -> Self {
        let mut field = FramedField::new();
        field.set_escape_clears(false);
        if matches!(index, PASSWORD | SITE | ARCHIVE | PACKAGE) {
            field.field_mut().set_secret(true);
        } else if index != USER {
            field = field.with_undo();
        }
        Self {
            field,
            input: FieldInput::new(),
            bounds: Rect::default(),
        }
    }
}

struct Row {
    via: Route,
    ordinary_link: bool,
    web_account: Option<String>,
    cached: Option<bool>,
    only_if_cached: bool,
    provider_chosen: bool,
    torrent_badge: Option<TorrentBadge>,
    files: Option<review::TorrentFiles>,
    url: String,
    key: String,
    label: String,
    problem: Option<&'static str>,
    duplicate: bool,
    selected: bool,
    excluded: bool,
    allow_duplicate: bool,
    accepted: bool,
    range: Option<(usize, String)>,
}

fn display_size(n: u64) -> String {
    let mut value = n as f64;
    for unit in ["B", "KB", "MB", "GB", "TB", "PB"] {
        if value < 1024. {
            return if value < 10. && value.fract() != 0. {
                format!("{value:.2} {unit}")
            } else if value < 100. && value.fract() != 0. {
                format!("{value:.1} {unit}")
            } else {
                format!("{value:.0} {unit}")
            };
        }
        value /= 1024.;
    }
    format!("{value:.2} EB")
}

// Presentation only. The review owns the route and file selection.
struct TorrentBadge {
    provider: String,
    size: Option<u64>,
}

impl TorrentBadge {
    fn read(reply: &Value) -> Option<Self> {
        if reply["ok"] != true || reply["kind"] != "magnet" {
            return None;
        }
        let provider = reply["providerName"].as_str()?.trim();
        if provider.is_empty() || provider.chars().any(char::is_control) {
            return None;
        }
        // A multi-file selection can change during review. Only a single
        // selectable file has an unambiguous download size here.
        let size = match reply["files"].as_array().map(Vec::as_slice) {
            Some([file]) if file["selectable"] == true && file["infected"] != true => {
                file["size"].as_u64()
            }
            _ => None,
        };
        Some(Self {
            provider: provider.to_owned(),
            size,
        })
    }
}

impl Row {
    fn route(&self) -> Option<(&'static str, &'static str)> {
        if self.via != Route::Plain {
            return None;
        }
        self.input_route()
    }
    fn input_route(&self) -> Option<(&'static str, &'static str)> {
        if self.problem.is_none() {
            return None;
        }
        match crate::intake::route(&self.url)? {
            "torrent-add"
                if self
                    .url
                    .trim_matches('"')
                    .get(..8)
                    .is_some_and(|s| s.eq_ignore_ascii_case("magnet:?")) =>
            {
                Some(("Magnet", "add.torrent"))
            }
            "torrent-add" => Some(("Torrent", "add.torrent")),
            "container-import" => Some(("Container", "add.container")),
            _ => None,
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
enum Target {
    Editor(usize),
    Control(String),
}

// A signed path or query can be case sensitive. Only the scheme and host fold.
fn url_key(url: &str) -> String {
    let url = url.trim();
    let Some((scheme, rest)) = url.split_once("://") else {
        return url.to_owned();
    };
    let boundary = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, suffix) = rest.split_at(boundary);
    let scheme = scheme.to_ascii_lowercase();
    let authority = match scheme.as_str() {
        "https" => authority.strip_suffix(":443"),
        "http" => authority.strip_suffix(":80"),
        _ => None,
    }
    .unwrap_or(authority);
    let slash = if suffix.starts_with('/') { "" } else { "/" };
    format!(
        "{scheme}://{}{slash}{suffix}",
        authority.to_ascii_lowercase()
    )
}

struct Queue {
    id: i64,
    slots: Option<usize>,
    name: String,
    generation: Option<String>,
}

struct Submission {
    queue_changed: bool,
    direct_ids: Vec<String>,
    existing: usize,
    stopping: bool,
    remaining: VecDeque<usize>,
    current: Option<usize>,
    mode: &'static str,
    package: Option<String>,
    failed: usize,
}

pub struct Add {
    advanced: bool,
    local_torrents: bool,
    torrents_disabled: bool,
    prefer_torrent_provider: bool,
    ordinary_web: bool,
    provider_configured: bool,
    retired_probe: bool,
    metadata: metadata::Metadata,
    pending_settings: Option<Value>,
    settings_revision: Option<u64>,
    review_state: Review,
    choices: Choices,
    managed: Option<String>,
    links: TextArea,
    links_menu_bar: crate::menu_bar::MenuBar,
    area: Area,
    fields: [Editor; 11],
    focus: usize,
    control: Option<String>,
    tab_order: Vec<(Target, Rect)>,
    pending_action: Option<String>,
    caret: Option<Rect>,
    rows: Vec<Row>,
    page: usize,
    expanded: bool,
    default_folder: String,
    single_folder: bool,
    later: bool,
    close_rect: Rect,
    close_pressed: bool,
    existing: HashMap<String, String>,
    unfinished: HashMap<String, (u64, usize)>,
    queue_load: HashMap<i64, usize>,
    queues: Vec<Queue>,
    queue: usize,
    categories: Vec<(String, String)>,
    category: usize,
    policy: usize,
    remember: bool,
    skip: bool,
    package: bool,
    auth: bool,
    revision: u64,
    probe: Option<u64>,
    due: Option<Instant>,
    preview: String,
    refused: bool,
    picking: bool,
    submission: Option<Submission>,
    uncertain: Option<String>,
    accepted_keys: HashSet<[u8; 32]>,
    unconfirmed_keys: HashSet<[u8; 32]>,
    complete: bool,
    notice: String,
}

fn categories() -> Vec<(String, String)> {
    [
        "Automatic",
        "Compressed",
        "Documents",
        "Music",
        "Programs",
        "Video",
        "Other",
    ]
    .into_iter()
    .map(|name| (name.to_ascii_lowercase(), name.to_owned()))
    .collect()
}

impl Default for Add {
    fn default() -> Self {
        Self {
            provider_configured: false,
            advanced: false,
            local_torrents: false,
            torrents_disabled: false,
            prefer_torrent_provider: false,
            ordinary_web: false,
            retired_probe: false,
            metadata: Default::default(),
            pending_settings: None,
            settings_revision: None,
            review_state: Review::default(),
            choices: Choices::default(),
            managed: None,
            links_menu_bar: Default::default(),
            links: TextArea::new()
                .tab_key(TabKey::MoveFocus)
                .line_height(1.44)
                .placeholder("Paste HTTP or HTTPS links, one per line. Try file-[01-24].zip"),
            area: Area::new(Rect::default(), Face::Ui, 12.5, 1.),
            fields: std::array::from_fn(Editor::new),
            focus: 0,
            control: None,
            tab_order: vec![],
            pending_action: None,
            caret: None,
            rows: vec![],
            page: 0,
            expanded: false,
            default_folder: String::new(),
            single_folder: false,
            later: false,
            close_rect: Rect::default(),
            close_pressed: false,
            existing: HashMap::new(),
            unfinished: HashMap::new(),
            queue_load: HashMap::new(),
            queues: vec![],
            queue: 0,
            categories: categories(),
            category: 0,
            policy: 0,
            remember: false,
            skip: true,
            package: true,
            auth: false,
            revision: 0,
            probe: None,
            due: None,
            preview: String::new(),
            refused: false,
            picking: false,
            submission: None,
            uncertain: None,
            accepted_keys: HashSet::new(),
            unconfirmed_keys: HashSet::new(),
            complete: false,
            notice: String::new(),
        }
    }
}

// Keep expansion bounded in both count and bytes, even for malicious clipboard input.
fn expand(line: &str, limit: usize) -> Result<Vec<String>, &'static str> {
    const BAD: &str = "Invalid range or list";
    const BIG: &str = "Too many links or too much text";
    if line.len() > 8192 || limit == 0 || line.matches('[').count() > 32 {
        return Err(BIG);
    }
    let mut rest = line;
    let mut values = vec![String::new()];
    // A bracketed IPv6 address isn't a batch expression.
    if let Some((_, tail)) = line.split_once("://[")
        && let Some((addr, after)) = tail.split_once(']')
        && addr.parse::<std::net::Ipv6Addr>().is_ok()
    {
        values[0].push_str(&line[..line.len() - after.len()]);
        rest = after;
    }
    while let Some((prefix, tail)) = rest.split_once('[') {
        let (token, next) = tail.split_once(']').ok_or(BAD)?;
        if token.contains('[') {
            return Err(BAD);
        }
        let cap = limit / values.len();
        let mut parts = Vec::new();
        if token.contains(',') {
            for item in token.split(',').map(str::trim) {
                if item.is_empty() {
                    return Err(BAD);
                }
                if parts.len() >= cap {
                    return Err(BIG);
                }
                parts.push(item.to_owned());
            }
        } else {
            let (a, b) = token.split_once('-').ok_or(BAD)?;
            let (a, b) = (a.trim(), b.trim());
            if let (Ok(start), Ok(end)) = (a.parse::<u32>(), b.parse::<u32>()) {
                let width =
                    if (a.len() > 1 && a.starts_with('0')) || (b.len() > 1 && b.starts_with('0')) {
                        a.len().max(b.len())
                    } else {
                        0
                    };
                if start.abs_diff(end) as usize >= cap || width > 32 {
                    return Err(BIG);
                }
                for i in 0..=start.abs_diff(end) {
                    let n = if start <= end { start + i } else { start - i };
                    parts.push(format!("{n:0width$}"));
                }
            } else if let ([a], [b]) = (a.as_bytes(), b.as_bytes())
                && a.is_ascii_alphabetic()
                && b.is_ascii_alphabetic()
                && a.is_ascii_uppercase() == b.is_ascii_uppercase()
            {
                if a.abs_diff(*b) as usize >= cap {
                    return Err(BIG);
                }
                for i in 0..=a.abs_diff(*b) {
                    parts.push(char::from(if a <= b { *a + i } else { *a - i }).to_string());
                }
            } else {
                return Err(BAD);
            }
        }
        let mut product = Vec::new();
        for head in values {
            for part in &parts {
                product.push(format!("{head}{prefix}{part}"));
            }
        }
        values = product;
        rest = next;
    }
    for value in &mut values {
        value.push_str(rest);
    }
    Ok(values)
}

// Decode only the key. The signed URL and its values must never be rewritten.
fn query_key(key: &str) -> Option<String> {
    let mut bytes = key.bytes();
    let mut result = String::new();
    while let Some(b) = bytes.next() {
        let byte = if b == b'%' {
            let high = char::from(bytes.next()?).to_digit(16)?;
            let low = char::from(bytes.next()?).to_digit(16)?;
            (high * 16 + low) as u8
        } else {
            b
        };
        if byte.is_ascii_control() {
            return None;
        }
        result.push(char::from(byte.to_ascii_lowercase()));
    }
    Some(result)
}

// A rejected address must not be passed to the torrent/container sheet either.
// Inspect the authority separately: '@' in a file path is ordinary data.
fn embedded_credentials(line: &str) -> bool {
    if let Some((_, tail)) = line.split_once("://")
        && tail
            .trim_start_matches(['/', '\\'])
            .split(['/', '\\', '?', '#'])
            .next()
            .is_some_and(|authority| authority.contains(['@', '%']))
    {
        return true;
    }
    // OAuth fragments and hash-router queries can follow an ordinary
    // query, or be the only parameter section in the URL.
    line.split_once(['?', '#']).is_some_and(|(_, query)| {
        query.split(['&', ';', '#', '?']).any(|part| {
            let Some((key, _)) = part.split_once('=') else {
                return false;
            };
            let Some(decoded) = query_key(key) else {
                return true;
            };
            matches!(
                decoded
                    .trim()
                    .rsplit(['?', '#', '&', ';'])
                    .next()
                    .unwrap_or_default()
                    .trim_start_matches(['!', '/']),
                "password"
                    | "passwd"
                    | "access_token"
                    | "refresh_token"
                    | "token"
                    | "api_key"
                    | "apikey"
                    | "authorization"
            )
        })
    })
}

// A conservative input guard. The Host still applies its own URL and network policies.
pub(crate) fn clipboard_url(url: &str) -> bool {
    url.len() <= 8192
        && !url.contains(char::is_whitespace)
        && address(url).is_ok()
        && !embedded_credentials(url)
}
fn address(url: &str) -> Result<(&str, &str), &'static str> {
    const BAD: &str = "Enter an HTTP or HTTPS link";
    let (scheme, tail) = url.split_once("://").ok_or(BAD)?;
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return Err(BAD);
    }
    if url.contains('\\') || url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(BAD);
    }
    let path = tail.split(['?', '#']).next().unwrap_or_default();
    let (host, file) = path.split_once('/').unwrap_or((path, ""));
    if host.contains('@') {
        return Err("Remove credentials from the URL");
    }
    if host.is_empty() || host.starts_with(':') || host.contains('%') {
        return Err(BAD);
    }
    let name = file.rsplit('/').next().unwrap_or_default();
    if name.to_ascii_lowercase().ends_with(".torrent") {
        return Err("Torrent routing unavailable");
    }
    Ok((host, name))
}

// RFC 7617, UTF-8 as in MainWindow.AddUrl. Do not create a joined plaintext credential.
fn basic(user: &str, password: &str) -> String {
    const TABLE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::from("Basic ");
    let mut bits = 0u16;
    let mut count = 0;
    for byte in user.bytes().chain([b':']).chain(password.bytes()) {
        bits = (bits << 8) | u16::from(byte);
        count += 8;
        while count >= 6 {
            count -= 6;
            out.push(TABLE[((bits >> count) & 63) as usize] as char);
        }
    }
    if count != 0 {
        out.push(TABLE[((bits << (6 - count)) & 63) as usize] as char);
    }
    while (out.len() - 6) % 4 != 0 {
        out.push('=');
    }
    out
}

impl Add {
    /// Pass this to cx.set_ime_focus after draw, including on scale/size changes.
    pub fn caret(&self) -> Option<Rect> {
        self.caret
    }
    pub fn timer<M: 'static>(&mut self, cx: &mut Cx<'_, M>, name: &str) {
        if self.control.is_some() {
            return;
        }
        if self.focus == 0 {
            self.links.on_timer(cx, self.area, name);
        } else {
            let e = &mut self.fields[self.focus];
            e.field.on_timer(cx, &mut e.input, e.bounds, name);
        }
    }
    pub fn take_action(&mut self) -> Option<String> {
        self.pending_action.take()
    }
    fn target(&self) -> Target {
        self.control
            .clone()
            .map_or(Target::Editor(self.focus), Target::Control)
    }
    fn tab_target(&self, backward: bool) -> Option<Target> {
        let n = self.tab_order.len();
        if n == 0 {
            return None;
        }
        let current = self.target();
        let pos = self
            .tab_order
            .iter()
            .position(|(target, _)| target == &current);
        let index = if backward {
            (pos.unwrap_or(0) + n - 1) % n
        } else {
            pos.map_or(0, |i| (i + 1) % n)
        };
        Some(self.tab_order[index].0.clone())
    }
    fn activate_key(&mut self, key: &KeyName, repeat: bool) -> bool {
        if !matches!(key, KeyName::Enter | KeyName::Space) {
            return false;
        }
        let Some(id) = self.control.as_ref() else {
            return false;
        };
        if !repeat
            && self
                .tab_order
                .iter()
                .any(|(t, _)| matches!(t,Target::Control(action) if action==id))
        {
            self.pending_action = Some(id.clone());
        }
        true
    }
    fn focus<M: 'static>(&mut self, cx: &mut Cx<'_, M>, target: Target) {
        if target == self.target() {
            return;
        }
        if self.control.is_none() {
            cx.cancel_ime_composition();
            if self.focus == 0 {
                self.links.set_preedit(None);
                self.links.cancel();
                self.links_menu_bar.clear();
            } else {
                let old = &mut self.fields[self.focus];
                old.field.field_mut().set_preedit(None);
                old.field.cancel_press();
                old.input.cancel();
            }
        }
        match target {
            Target::Editor(index) => {
                self.focus = index;
                self.control = None;
            }
            Target::Control(id) => {
                self.control = Some(id);
                cx.set_ime_focus(None);
            }
        }
        self.caret = None;
        cx.request_redraw_all();
    }
    pub fn event<M: 'static>(&mut self, cx: &mut Cx<'_, M>, event: &Event) -> bool {
        if self.choices.menu.is_some() {
            return self.choice_event(cx, event);
        }
        match event {
            Event::Press {
                x,
                y,
                button: Button::Left,
                ..
            } if self.close_rect.contains(*x, *y)
                && !self.links.menu_open()
                && !self.fields.iter().any(|e| e.input.menu_open()) =>
            {
                self.close_pressed = true;
                return true;
            }
            Event::Release {
                x,
                y,
                button: Button::Left,
            } if self.close_pressed => {
                self.close_pressed = false;
                if self.close_rect.contains(*x, *y) {
                    self.pending_action = Some("add.cancel".into());
                }
                return true;
            }
            Event::Focus(false) | Event::Scale(_) | Event::PressLost { .. } => {
                self.close_pressed = false
            }
            _ => {}
        }
        if let Event::Key(key) = event
            && !key.mods.ctrl
            && !key.mods.alt
            && let Some(name) = &key.name
        {
            if self.activate_key(name, key.repeat) {
                cx.request_redraw_all();
                return true;
            }
            if *name == KeyName::Tab
                && !self.links.menu_open()
                && !self.fields.iter().any(|e| e.input.menu_open())
            {
                if let Some(target) = self.tab_target(key.mods.shift) {
                    self.focus(cx, target);
                }
                return true;
            }
        }
        if self.busy() {
            return false;
        }
        cx.set_ime_focus(
            self.control
                .is_none()
                .then_some(self.caret.unwrap_or(Rect::new(0., 0., -1., -1.))),
        );
        // The focused editor (in particular its context menu) gets first refusal.
        for offset in 0..self.fields.len() {
            let i = (self.focus + offset) % self.fields.len();
            let focused = i == self.focus && self.control.is_none();
            if i == 0 {
                if let Some(menu) = self.links.menu_mut() {
                    if self.links_menu_bar.event(menu, event) {
                        cx.request_redraw_all();
                        return true;
                    }
                } else {
                    self.links_menu_bar.clear();
                }
                let result = self.links.on_event(cx, self.area, focused, event);
                if result == Outcome::Focus {
                    self.focus(cx, Target::Editor(0));
                }
                if result == Outcome::Edited {
                    self.changed();
                    if let Some(due) = self.due {
                        cx.wake_at(due);
                    }
                    cx.request_redraw_all();
                }
                if result.taken() {
                    return true;
                }
            } else {
                let e = &mut self.fields[i];
                if e.bounds.w == 0. {
                    continue;
                }
                let result = e
                    .input
                    .framed_event(cx, &mut e.field, e.bounds, focused, event);
                if result == FieldOutcome::Focus {
                    self.focus(cx, Target::Editor(i));
                }
                if result == FieldOutcome::Edited {
                    self.notice.clear();
                    if i == DEST {
                        self.choices.space_due = None;
                        self.choices.measured = None;
                        if self.managed.is_none() && self.destination().is_some() {
                            let due = Instant::now() + Duration::from_millis(400);
                            self.choices.space_due = Some(due);
                            cx.wake_at(due);
                        }
                    }
                    if i == NAME {
                        self.refresh_category_folder();
                    }
                    if matches!(i, USER | PASSWORD) {
                        self.invalidate();
                    }
                    cx.request_redraw_all();
                }
                if result.taken() {
                    return true;
                }
            }
        }
        if self.review_state.panel == Panel::Files && self.files_event(cx, event) {
            return true;
        }
        if let Event::Press { x, y, .. } = event
            && let Some((target, _)) = self
                .tab_order
                .iter()
                .find(|(t, r)| matches!(t, Target::Control(_)) && r.contains(*x, *y))
        {
            self.focus(cx, target.clone());
        }
        false
    }
    pub fn complete(&self) -> bool {
        self.complete
    }
    pub fn stop_after_current(&mut self) -> bool {
        if let Some(batch) = &mut self.submission {
            batch.stopping = true;
            batch.remaining.clear();
            return true;
        }
        self.picking || self.review_state.saving.is_some()
    }
    pub fn focus_id(&self) -> &str {
        self.control.as_deref().unwrap_or("add.links")
    }
    /// A missing display name must never turn a managed connection into a local one.
    pub fn set_managed(&mut self, name: &str) {
        self.choices = Choices::default();
        self.pending_settings = None;
        self.settings_revision = None;
        self.queues.clear();
        self.queue = 0;
        self.categories = categories();
        self.category = 0;
        self.default_folder.clear();
        let name = name.trim();
        let label = if let Some((_, endpoint)) = name.split_once("://") {
            endpoint
                .split(['/', '?', '#'])
                .next()
                .unwrap_or_default()
                .rsplit('@')
                .next()
                .unwrap_or_default()
        } else {
            name
        };
        self.managed = Some(
            if label.is_empty()
                || label.contains(['@', '?', '#', '\\', '/'])
                || label.chars().any(char::is_control)
            {
                "Managed server".into()
            } else {
                label.to_owned()
            },
        );
        // Reset pending work before rebinding. In particular, a local authenticated
        // preview must neither survive nor automatically run on the selected server.
        self.review_state = Review::default();
        self.picking = false;
        self.submission = None;
        self.pending_action = None;
        self.tab_order.clear();
        self.control = None;
        self.focus = 0;
        self.caret = None;
        self.changed();
        self.due = None;
    }
    fn target_name(&self) -> &str {
        self.managed.as_deref().unwrap_or("This PC")
    }
    pub fn input_text(&self) -> String {
        self.links.text().to_owned()
    }
    /// Header shortcuts open a blank sheet. Row buttons pass just the reviewed input.
    pub fn handoff(&self, id: &str) -> Option<(&'static str, &str)> {
        if self.busy() {
            return None;
        }
        let (action, index) = match id.rsplit_once('.') {
            Some((action, n)) if action.starts_with("add.") => {
                (action, Some(n.parse::<usize>().ok()?))
            }
            _ => (id, None),
        };
        let sheet = match action {
            "add.torrent" => "torrent-add",
            "add.container" => "container-import",
            _ => return None,
        };
        let Some(index) = index else {
            return Some((sheet, ""));
        };
        let row = self.rows.get(index)?;
        if row.accepted
            || row.route()?.1 != action
            || (self.managed.is_some() && embedded_credentials(&row.url))
        {
            return None;
        }
        Some((sheet, row.url.trim_matches('"')))
    }
    pub fn existing_id(&self) -> Option<&str> {
        if !self.single() {
            return None;
        }
        self.existing
            .get(&self.rows[0].key)
            .map(String::as_str)
            .filter(|id| !id.is_empty())
    }
    pub fn set_links(&mut self, text: &str) {
        if !self.busy() {
            self.links.set_text(text);
            self.changed();
            // Prefilled reviews open on the safe footer action, as in the approved sheet.
            self.control = (!self.links.is_empty()).then(|| "add.cancel".to_owned());
            // The shell may prefill without a subsequent keystroke or wake.
            if self.due.is_some() {
                self.due = Some(Instant::now());
            }
        }
    }
    pub(crate) fn redownload_destination(&mut self, source: &Value) -> bool {
        // A saved URL is one literal input, never a numbered batch.
        if self.rows.len() != 1
            || source["url"] != self.rows[0].url
            || self.rows[0].problem.is_some()
        {
            return false;
        }
        let Some(folder) = source["destinationDirectory"]
            .as_str()
            .filter(|p| !p.trim().is_empty())
        else {
            return false;
        };
        self.fields[DEST].field.field_mut().set_text(folder);
        // The user explicitly asked for another copy. Keep duplicate
        // protection for fresh edits and ordinary pastes.
        let row = &mut self.rows[0];
        if row.duplicate && row.eligible() && !row.accepted {
            row.allow_duplicate = true;
            row.selected = true;
        }
        self.due = None;
        self.choices.measured = None;
        self.choices.space_due = None;
        true
    }
    fn value(&self, i: usize) -> Option<&str> {
        let text = self.fields[i].field.text().trim();
        (!text.is_empty()).then_some(text)
    }
    fn single(&self) -> bool {
        self.rows.len() == 1 && self.rows[0].problem.is_none() && self.rows[0].via.direct()
    }
    fn can_auth(&self) -> bool {
        self.managed.is_none()
            && self.single()
            && !(self.provider_configured && self.rows[0].via == Route::Plain)
            && self.links.text().trim() == self.rows[0].url
            && inputs::origin(&self.rows[0].url).is_some()
    }
    /// On input edits, and before registering another request, remove the
    /// previous Add-owned file.metadata ID from the shell's pending maps.
    pub fn take_retired_probe(&mut self) -> bool {
        std::mem::take(&mut self.retired_probe)
    }
    /// Supply the selected Host's usable provider-account state before prefill.
    /// No URL leaves the editor just because the account state changed.
    pub fn set_provider_configured(&mut self, configured: bool) {
        if self.provider_configured == configured {
            return;
        }
        self.provider_configured = configured;
        self.provider_changed();
    }
    /// A change push can replace one usable account with another.
    pub fn provider_account_event(&mut self, configured: bool) {
        self.provider_configured = configured;
        self.provider_changed();
    }
    pub fn set_route_capabilities(&mut self, hello: &Value) {
        let has = |name: &str| {
            hello["capabilities"]
                .as_array()
                .is_some_and(|caps| caps.iter().any(|c| c == name))
        };
        self.local_torrents = has("torrents");
        self.ordinary_web = has("remoteOrdinaryWeb");
    }
    fn can_route(&self, i: usize) -> bool {
        if self.managed.is_some()
            || self.auth
            || self.busy()
            || self.probe.is_some()
            || self.uncertain.is_some()
            || !self.provider_configured
            || self.review_state.panel != Panel::Closed
        {
            return false;
        }
        self.row_can_switch(i)
    }
    fn row_can_switch(&self, i: usize) -> bool {
        let Some(row) = self.rows.get(i).filter(|row| !row.accepted) else {
            return false;
        };
        match row.via {
            Route::Torrent | Route::LocalMagnet => {
                self.local_torrents
                    && !self.torrents_disabled
                    && row.input_route().is_some_and(|(kind, _)| kind == "Magnet")
            }
            Route::Direct | Route::TorBoxWeb => {
                self.ordinary_web
                    && row.ordinary_link
                    && row.web_account.is_some()
                    && clipboard_url(&row.url)
                    && !row.url.contains('#')
                    && address(&row.url).is_ok_and(|(host, leaf)| {
                        let host = host
                            .split(':')
                            .next()
                            .unwrap_or("")
                            .trim_end_matches('.')
                            .to_ascii_lowercase();
                        !leaf.is_empty()
                            && host.contains('.')
                            && !host.ends_with(".local")
                            && !host.ends_with(".lan")
                            && !host.ends_with(".localhost")
                            && !host.ends_with(".home.arpa")
                            && !host.bytes().all(|c| c.is_ascii_digit() || c == b'.')
                    })
            }
            _ => false,
        }
    }
    fn needs_classification(&self) -> bool {
        self.provider_configured
            && self
                .rows
                .iter()
                .any(|r| r.via == Route::Plain && r.problem.is_none() && !r.accepted && r.selected)
    }
    fn invalidate(&mut self) {
        self.retired_probe |= self.probe.take().is_some();
        self.metadata = Default::default();
        self.choices.needed = None;
        if self.choices.metadata_name.take().is_some() {
            self.refresh_category_folder();
        }
        self.revision += 1;
        self.preview.clear();
        self.notice.clear();
        self.refused = false;
        self.complete = false;
        self.due = None;
    }
    fn forget_auth(&mut self) {
        self.auth = false;
        for i in [USER, PASSWORD] {
            self.fields[i] = Editor::new(i);
        }
        if self.focus >= USER {
            self.focus = 0;
        }
    }
    fn changed(&mut self) {
        // The editor already holds the new text. Only the old reviewed row
        // identifies the origin for which the credentials were entered.
        let previous = if self.auth && self.single() {
            inputs::origin(&self.rows[0].url)
        } else {
            None
        };
        self.reset_review();
        self.invalidate();
        self.rebuild_rows();
        if previous.is_none() || !self.can_auth() || previous != inputs::origin(&self.rows[0].url) {
            self.forget_auth();
        }
        self.refresh_category_folder();
    }
    fn rebuild_rows(&mut self) {
        use sha2::{Digest, Sha256};

        // Remember outcomes across empty and invalid edits without retaining
        // removed signed URLs. Direct lost replies still require reconciliation
        // through self.uncertain, which only the jobs feed can resolve.
        for row in &self.rows {
            if row.accepted {
                self.accepted_keys.insert(Sha256::digest(&row.key).into());
            } else if row.via == Route::Unconfirmed {
                self.unconfirmed_keys
                    .insert(Sha256::digest(&row.key).into());
            }
        }
        const BLOCKED: &str = "Credentials removed — enter a public URL";
        if self.managed.is_some() && self.links.text().lines().any(inputs::sensitive) {
            let safe = self
                .links
                .text()
                .split('\n')
                .map(|line| {
                    if inputs::sensitive(line) {
                        BLOCKED
                    } else {
                        line
                    }
                })
                .collect::<Vec<_>>()
                .join("\n");
            // set_text also discards undo history and composition for the removed input.
            self.links.set_text(&safe);
        }
        self.page = 0;
        self.expanded = false;
        self.rows.clear();
        let mut seen = HashSet::new();
        let mut bytes = 0;
        for (index, line) in self
            .links
            .text()
            .lines()
            .enumerate()
            .flat_map(|(index, line)| inputs::extract(line).map(move |input| (index, input)))
        {
            let urls = match inputs::expand_input(line, LIMIT - self.rows.len()) {
                Ok(urls) => urls,
                Err(reason) => {
                    self.rows.clear();
                    self.notice = format!("Line {}: {reason} (limit {LIMIT}).", index + 1);
                    return;
                }
            };
            let count = urls.len();
            let file = line
                .split(['?', '#'])
                .next()
                .unwrap_or_default()
                .rsplit('/')
                .next()
                .unwrap_or_default();
            for (offset, url) in urls.into_iter().enumerate() {
                bytes += url.len();
                if bytes > 4 * 1024 * 1024 {
                    self.rows.clear();
                    self.notice = "Expanded links exceed 4 MB.".into();
                    return;
                }
                let key = url_key(&url);
                let duplicate = !seen.insert(key.clone()) || self.existing.contains_key(&key);
                let checked =
                    if self.managed.is_some() && (url == BLOCKED || embedded_credentials(&url)) {
                        Err(BLOCKED)
                    } else {
                        address(&url)
                    };
                let no_path = checked.is_ok() && inputs::no_path(&url);
                let (label, problem) = match checked {
                    Ok((host, "")) if no_path => (format!("{host} · No file path"), None),
                    Ok((host, "")) => (host.to_owned(), None),
                    Ok((_, file)) => (file.to_owned(), None),
                    Err(reason) => (format!("Line {}: {reason}", index + 1), Some(reason)),
                };
                self.rows.push(Row {
                    via: Route::Plain,
                    ordinary_link: false,
                    web_account: None,
                    cached: None,
                    only_if_cached: false,
                    provider_chosen: false,
                    torrent_badge: None,
                    files: None,
                    url,
                    key,
                    label,
                    problem,
                    duplicate,
                    selected: !no_path && problem.is_none() && !(duplicate && self.skip),
                    excluded: no_path,
                    allow_duplicate: false,
                    accepted: false,
                    range: (offset == 0 && count > 1).then(|| {
                        (
                            count,
                            format!("{file} — {count} files from a numbered range"),
                        )
                    }),
                });
            }
        }
        if self.single() && self.rows[0].url == self.links.text().trim() {
            let row = &mut self.rows[0];
            row.excluded = false;
            row.selected = !(row.duplicate && self.skip);
        }
        if !self.accepted_keys.is_empty() || !self.unconfirmed_keys.is_empty() {
            for row in &mut self.rows {
                let identity: [u8; 32] = Sha256::digest(&row.key).into();
                if self.unconfirmed_keys.contains(&identity) {
                    row.via = Route::Unconfirmed;
                    row.selected = false;
                } else if self.accepted_keys.contains(&identity) {
                    row.accepted = true;
                    row.selected = false;
                }
            }
        }
        // A URL may contain a signed query even without recognizable credentials.
        // Only a local Host may see a draft before the user chooses an action.
        if self.managed.is_none()
            && self.uncertain.is_none()
            && !self.provider_configured
            && self.single()
            && self.rows[0].selected
        {
            self.due = Some(Instant::now() + Duration::from_millis(550));
        }
    }
    fn review(&self) -> Vec<(usize, usize)> {
        let mut result = Vec::new();
        let mut i = 0;
        while i < self.rows.len() {
            let n = if self.expanded {
                1
            } else {
                self.rows[i].range.as_ref().map_or(1, |r| r.0)
            };
            result.push((i, n));
            i += n;
        }
        result
    }
    fn destination(&self) -> Option<&str> {
        self.value(DEST).or_else(|| {
            if !self.single_folder && self.choices.category_folder.is_some() {
                self.choices.category_folder.as_deref()
            } else if self.single_folder || self.rows.len() == 1 || self.category != 0 {
                // Null lets the Host select a remembered folder instead of
                // the default shown and measured in this review.
                (!self.default_folder.is_empty()).then_some(self.default_folder.as_str())
            } else {
                None
            }
        })
    }
    fn credentials_valid(&self) -> bool {
        let user = self.fields[USER].field.text();
        self.can_auth()
            && !user.trim().is_empty()
            && !user.contains(':')
            && !self.fields[PASSWORD].field.is_empty()
    }
    fn headers(&self) -> Option<Value> {
        if self.managed.is_some() && self.auth {
            return None;
        }
        if !self.auth {
            return Some(json!({}));
        }
        let user = self.fields[USER].field.text();
        let password = self.fields[PASSWORD].field.text();
        if !self.credentials_valid() {
            return None;
        }
        Some(json!({"Authorization":basic(user,password)}))
    }
    fn check(&mut self) -> Option<(String, Value)> {
        self.due = None;
        if !self.single() || self.probe.is_some() {
            return None;
        }
        if self.provider_configured && self.rows[0].via == Route::Plain {
            return self.check_before_submit();
        }
        let Some(headers) = self.headers() else {
            self.advanced = true;
            self.notice = "Enter a user name without a colon and a password.".into();
            return None;
        };
        self.notice.clear();
        self.probe = Some(self.revision);
        Some((
            "file.metadata".into(),
            json!({"url":self.rows[0].url,"headers":headers}),
        ))
    }
    /// Refresh duplicate information without rebuilding editors or discarding row choices.
    pub fn update_jobs(&mut self, jobs: &[Value]) {
        self.queue_load.clear();
        self.unfinished.clear();
        for job in jobs {
            if job["isQueued"] == true
                && let Some(id) = job["queueId"].as_i64()
                && matches!(
                    job["state"].as_str(),
                    Some("queued" | "connecting" | "downloading" | "verifying" | "finishing")
                )
            {
                *self.queue_load.entry(id).or_default() += 1;
            }
            if matches!(job["state"].as_str(), Some("completed" | "cancelled")) {
                continue;
            }
            let Some(folder) = job["destinationDirectory"]
                .as_str()
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let (bytes, unknown) = self
                .unfinished
                .entry(single::folder_key(folder))
                .or_default();
            match (job["totalBytes"].as_u64(), job["receivedBytes"].as_u64()) {
                (Some(total), Some(received)) => {
                    *bytes = bytes.saturating_add(total.saturating_sub(received))
                }
                _ => *unknown += 1,
            }
        }
        self.existing = jobs
            .iter()
            .filter(|j| {
                !j["state"]
                    .as_str()
                    .is_some_and(|s| s.eq_ignore_ascii_case("cancelled"))
            })
            .filter_map(|j| {
                Some((
                    url_key(j["url"].as_str()?),
                    j["id"].as_str().unwrap_or_default().to_owned(),
                ))
            })
            .collect();
        let mut seen = HashSet::new();
        for row in &mut self.rows {
            row.duplicate = !seen.insert(&row.key) || self.existing.contains_key(&row.key);
            if !row.duplicate {
                row.allow_duplicate = false;
            }
            row.selected = !row.excluded
                && !row.accepted
                && row.eligible()
                && (!self.skip || !row.duplicate || row.allow_duplicate);
        }
        // A live event can establish presence. Only a new full snapshot establishes
        // absence after a lost reply, never a refresh of the shell's cached jobs.
        if self
            .uncertain
            .as_ref()
            .is_some_and(|key| self.existing.contains_key(key))
        {
            let key = self.uncertain.take().unwrap();
            for row in self.rows.iter_mut().filter(|row| row.key == key) {
                row.selected = false;
                row.excluded = true;
            }
            self.notice = "A matching download is in the list. Review remaining links.".into();
        }
    }
    fn finish_if_done(&mut self) {
        let Some(batch) = self.submission.as_mut() else {
            return;
        };
        if batch.current.is_some() {
            return;
        }
        if self.review_state.routes_stale || batch.queue_changed {
            batch.failed += batch.remaining.len();
            batch.remaining.clear();
        }
        batch.remaining.retain(|&i| self.rows[i].selected);
        if !batch.remaining.is_empty() {
            return;
        }
        let failed = batch.failed;
        let queue_changed = batch.queue_changed;
        let existing = batch.existing;
        if !batch.stopping
            && batch.package.is_some()
            && !self.fields[PACKAGE].field.is_empty()
            && self.managed.is_none()
            && !batch.direct_ids.is_empty()
        {
            self.review_state.saving = Some(Save::PackageRead(
                format!("batch:{}", batch.package.take().unwrap()),
                std::mem::take(&mut batch.direct_ids),
            ));
            return;
        }
        self.submission = None;
        self.apply_pending_settings();
        self.complete = failed == 0 && existing == 0 && self.rows.iter().all(|r| r.eligible());
        self.notice = if queue_changed {
            "The selected queue changed. Review the queue before adding remaining links.".into()
        } else if failed > 0 {
            format!("{failed} not added. Review the selected links and retry.")
        } else if existing > 0 {
            format!("{existing} already listed. Review the results.")
        } else if self.complete {
            "Added to downloads.".into()
        } else {
            "Selected links added. Unsupported lines were skipped.".into()
        };
        self.forget_auth();
        self.clear_passwords();
        self.refresh_routes();
    }
    /// Transport diagnostics may contain private URLs or headers; present a local message.
    pub fn failed(&mut self, kind: &str, _message: &str, uncertain: bool) {
        self.request_failed(kind, uncertain);
        self.refresh_routes();
    }
    fn request_failed(&mut self, kind: &str, uncertain: bool) {
        match kind {
            "remote.classify" | "remote.classifyResult" => self.classification_failed(),
            "settings.get"
            | "settings.update"
            | "settings.result"
            | "archive.setPassword"
            | "archive.actionResult" => self.save_failed(),
            "folders.space" | "folders.spaceResult" => self.space_reply(&Value::Null),
            "file.metadata" | "file.metadataResult" => {
                if self.rows.len() > 1 {
                    self.stop_sizes();
                    self.notice = "Size check failed. Check again to retry.".into();
                    return;
                }
                if self.probe.take() == Some(self.revision) {
                    self.preview = "File check failed. Check again or try downloading.".into();
                }
            }
            "host.pickFolder" | "host.folderPicked" => {
                self.picking = false;
                self.notice = "Folder picker unavailable. Enter the destination directly.".into();
            }
            "torrent.add" | "torrent.addResult" | "remote.add" | "remote.addResult" | "job.add"
            | "job.addResult" => {
                let Some(batch) = self.submission.take() else {
                    return;
                };
                self.apply_pending_settings();
                self.complete = false;
                self.clear_passwords();
                if uncertain && let Some(index) = batch.current {
                    if self.rows[index].via.remote() || self.rows[index].via == Route::LocalMagnet {
                        self.rows[index].via = Route::Unconfirmed;
                        self.rows[index].clear_hints();
                        self.rows[index].selected = false;
                        self.notice = "Check downloads before adding this link again.".into();
                        return;
                    }
                    self.uncertain = Some(self.rows[index].key.clone());
                    self.forget_auth();
                }
                self.notice = "Download request failed. Review remaining links and retry.".into();
            }
            _ => {}
        }
    }
    fn next(&mut self) -> Option<(String, Value)> {
        self.finish_if_done();
        if self.review_state.saving.is_some() {
            return self.save_next();
        }
        let batch = self.submission.as_mut()?;
        if batch.current.is_some() {
            return None;
        }
        let index = batch.remaining.pop_front()?;
        batch.current = Some(index);
        let mode = batch.mode;
        if self.rows[index].via == Route::LocalMagnet {
            return Some((
                "torrent.add".into(),
                json!({"input":self.rows[index].url,
                "destination":self.destination(),"queueId":self.queues.get(self.queue).map_or(0,|q|q.id),
                "startMode":mode,"files":"askWhenReady"}),
            ));
        }
        if self.rows[index].via.remote() {
            return Some(self.remote_request(index, mode));
        }
        let package = batch.package.clone();
        let queue = self.queues.get(self.queue);
        let multiple = self.rows.len() > 1;
        Some((
            "job.add".into(),
            json!({
                "url":self.rows[index].url,"source":if multiple {"batch"} else {"api"},
                "startMode":if mode=="startNow" {"now"} else {mode},
                "destinationDirectory":self.destination(),"rememberDestination":self.remember,
                "fileName":if multiple {None} else {self.value(NAME)},
                "description":self.value(DESCRIPTION),
                "categoryId":(self.category!=0).then(||&self.categories[self.category].0),
                "queueId":queue.map_or(0,|q|q.id),"requireQueue":queue.is_some(),
                "expectedQueueGeneration":queue.and_then(|q|q.generation.as_deref()),
                "conflictPolicy":POLICIES[self.policy],"headers":self.headers()?,
                "packageKey":package,"packageName":package.as_ref().map(|_|"Pasted links"),
            }),
        ))
    }
    /// Dispatch add.next after a reply and on Wake. Never pipeline additions.
    fn submission_mode(&self, later: bool, count: usize) -> &'static str {
        if later || self.later {
            return "later";
        }
        if let Some(q) = self.queues.get(self.queue)
            && let Some(slots) = q.slots
            && self
                .queue_load
                .get(&q.id)
                .copied()
                .unwrap_or_default()
                .saturating_add(count)
                > slots
        {
            return "queue";
        }
        "startNow"
    }

    pub fn action(&mut self, id: &str) -> Option<(String, Value)> {
        if id == "add.next" {
            if self.review_state.saving.is_some() {
                return self.save_next();
            }
            if self.review_state.checking() {
                return self.classify_next();
            }
            if self.submission.is_some() {
                return self.next();
            }
            if self.choices.menu.is_some() || self.picking {
                return None;
            }
            if self.rows.len() > 1 && self.probe.is_some() {
                return self.next_size();
            }
            // A queued local wake can arrive after switching to a managed Host.
            if self.managed.is_none()
                && !self.provider_configured
                && self.due.is_some_and(|t| Instant::now() >= t)
                && self.probe.is_none()
                && !self.auth
                && self.single()
                && self.rows[0].selected
                && !self.picking
            {
                return self.check();
            }
            if self
                .choices
                .space_due
                .is_some_and(|due| Instant::now() >= due)
            {
                return self.measure_space();
            }
            return None;
        }
        if self.busy() {
            return None;
        }
        if self.choices.menu.is_some()
            || id.starts_with("add.route.")
            || matches!(id, "add.recent" | "add.favorites")
        {
            return self.choice_action(id);
        }
        if let Some(action) = id.strip_prefix("add.review.") {
            return self.review_action(action);
        }
        match id {
            "add.routeLocal" => {
                self.set_single_route(false);
            }
            "add.routeTorbox" => {
                self.set_single_route(true);
            }
            "add.cachedOnly" => {
                self.apply_cached_only();
            }
            "add.space" => return self.measure_space(),
            "add.cancelCheck" => {
                if self.rows.len() > 1 {
                    self.stop_sizes();
                    return None;
                }
                // The IPC contract has no cancel command. The shell forgets the
                // corresponding request ID before permitting a replacement check.
                if self.probe.take() == Some(self.revision) {
                    self.preview = "File check cancelled.".into();
                }
                self.due = None;
                self.control = Some("add.check".into());
            }
            "add.check" if self.rows.len() > 1 => return self.check_sizes(),
            "add.check" => return self.check(),
            "add.browse" => {
                self.picking = true;
                return Some((
                    "host.pickFolder".into(),
                    json!({"initialPath":self.destination()}),
                ));
            }
            "add.auth" if self.can_auth() => {
                self.invalidate();
                if self.auth {
                    self.forget_auth();
                } else {
                    self.auth = true;
                    self.advanced = true;
                }
            }
            "add.category" => {
                self.category = (self.category + 1) % self.categories.len();
                self.refresh_category_folder();
            }
            "add.folders" => {
                if self.single_folder || self.value(DEST).is_some() {
                    self.fields[DEST].field.clear();
                    self.single_folder = false;
                } else {
                    self.single_folder = true;
                }
                self.choices.measured = None;
                if self.single_folder || self.destination().is_some() {
                    return self.measure_space();
                }
            }
            "add.mode" => self.later = !self.later,
            "add.advanced" => {
                self.advanced = !self.advanced;
                if !self.advanced && self.focus != 0 {
                    self.focus = 0;
                }
                self.control = Some("add.advanced".into());
            }
            "add.expand" => {
                self.expanded = !self.expanded;
                self.page = 0;
            }
            _ if id.starts_with("add.expand.") => {
                if let Some(i) = id[11..]
                    .parse::<usize>()
                    .ok()
                    .filter(|&i| i < self.rows.len())
                {
                    self.expanded = true;
                    self.page = i / 4;
                    self.control = Some("add.expand".into());
                }
            }
            "add.queue" if !self.queues.is_empty() => {
                self.queue = (self.queue + 1) % self.queues.len()
            }
            "add.policy" => self.policy = (self.policy + 1) % POLICIES.len(),
            "add.remember" => self.remember = !self.remember,
            "add.package" => {
                self.package = !self.package;
                self.fields[PACKAGE] = Editor::new(PACKAGE);
            }
            "add.skip" => {
                self.skip = !self.skip;
                for row in &mut self.rows {
                    if row.duplicate && !row.accepted && row.eligible() {
                        row.allow_duplicate = false;
                        row.selected = !self.skip && !row.excluded;
                    }
                }
            }
            "add.prev" => self.page = self.page.saturating_sub(1),
            "add.more" if (self.page + 1) * 4 < self.review().len() => self.page += 1,
            "add.start" | "add.later" => {
                if matches!(self.review_state.panel, Panel::Category | Panel::Files) {
                    return None;
                }
                if self.refused
                    || self.probe == Some(self.revision)
                    || self.complete
                    || self.uncertain.is_some()
                {
                    return None;
                }
                if self.needs_classification() {
                    return self.check_before_submit();
                }
                if !self.valid_file_choices() {
                    return None;
                }
                if self.rows.iter().any(|r| {
                    r.selected
                        && (r.via == Route::LocalMagnet
                            && (!self.local_torrents
                                || self.torrents_disabled
                                || self.managed.is_some())
                            || r.via == Route::TorBoxWeb
                                && (!self.ordinary_web
                                    || !self.provider_configured
                                    || self.managed.is_some()))
                }) {
                    self.notice =
                        "The selected route is unavailable. Check the links again.".into();
                    return None;
                }
                if (self.single_folder || POLICIES[self.policy] == "overwrite")
                    && self.destination().is_none()
                {
                    self.advanced = true;
                    self.notice = "Choose a destination folder.".into();
                    return None;
                }
                if self.auth && !self.credentials_valid() {
                    self.advanced = true;
                    self.notice = "Enter a user name without a colon and a password.".into();
                    return None;
                }
                let remaining: VecDeque<_> = self
                    .rows
                    .iter()
                    .enumerate()
                    .filter(|(_, r)| r.selected && !r.accepted && r.eligible())
                    .map(|(i, _)| i)
                    .collect();
                if remaining.is_empty() {
                    self.notice = "Select a link to download.".into();
                    return None;
                }
                self.due = None;
                self.notice.clear();
                let direct = remaining
                    .iter()
                    .filter(|&&i| self.rows[i].via.direct())
                    .count();
                if direct < remaining.len()
                    && self.destination().is_some_and(|d| !review::full_path(d))
                {
                    self.notice = "Use a full destination path for provider links.".into();
                    return None;
                }
                let mode = self.submission_mode(id == "add.later", remaining.len());
                self.submission = Some(Submission {
                    queue_changed: false,
                    direct_ids: vec![],
                    existing: 0,
                    stopping: false,
                    package: (direct > 1 && self.package).then(|| Uuid::new_v4().to_string()),
                    remaining,
                    current: None,
                    mode,
                    failed: 0,
                });
                return self.next();
            }
            _ => {
                if let Some(index) = id
                    .strip_prefix("add.range.")
                    .and_then(|s| s.parse::<usize>().ok())
                    && let Some(count) = self
                        .rows
                        .get(index)
                        .and_then(|r| r.range.as_ref())
                        .map(|r| r.0)
                {
                    let range = &mut self.rows[index..index + count];
                    let select = !range.iter().any(|r| r.selected);
                    for row in range.iter_mut().filter(|r| !r.accepted && r.eligible()) {
                        row.selected = select && (!self.skip || !row.duplicate);
                        row.excluded = !select;
                        row.allow_duplicate = false;
                    }
                }
                if let Some(index) = id
                    .strip_prefix("add.row.")
                    .and_then(|s| s.parse::<usize>().ok())
                    && let Some(row) = self.rows.get_mut(index)
                    && row.eligible()
                    && !row.accepted
                {
                    row.selected = !row.selected;
                    row.excluded = !row.selected;
                    row.allow_duplicate = row.duplicate && row.selected;
                }
            }
        }
        None
    }
    pub fn reply(&mut self, kind: &str, payload: &Value) {
        self.handle_reply(kind, payload);
        self.refresh_routes();
        if matches!(kind, "remote.classify" | "remote.classifyResult") {
            self.refresh_category_folder();
        }
    }
    fn handle_reply(&mut self, kind: &str, payload: &Value) {
        match kind {
            "remote.classify" | "remote.classifyResult" => return self.classified(payload),
            "settings.get"
            | "settings.update"
            | "settings.result"
            | "archive.setPassword"
            | "archive.actionResult"
                if self.review_state.saving.is_some() =>
            {
                return self.saved(kind, payload);
            }
            _ => {}
        }
        if kind == "jobs.snapshot"
            && let Some(jobs) = payload["jobs"].as_array()
        {
            self.update_jobs(jobs);
            if self.uncertain.take().is_some() {
                self.notice =
                    "No matching download in the refreshed list. Review before retrying.".into();
            }
        }
        match kind {
            "jobs.snapshot" | "settings.result" | "settings.changed" | "settings.updated" => {
                let settings = payload.get("settings").unwrap_or(payload);
                self.update_settings(settings);
            }
            "host.folderPicked" | "host.pickFolder" if self.picking => {
                self.picking = false;
                if payload["ok"] == true
                    && let Some(path) = payload["path"].as_str()
                {
                    self.fields[DEST].field.field_mut().set_text(path);
                    self.choices.measured = None;
                    self.choices.space_due = Some(Instant::now());
                } else if payload["cancelled"] != true {
                    self.notice =
                        "Folder picker unavailable. Enter the destination directly.".into();
                }
            }
            _ => self.request_reply(kind, payload),
        }
    }
    fn apply_pending_settings(&mut self) {
        if let Some(settings) = self.pending_settings.take() {
            self.update_settings(&settings);
        }
    }
    /// Pass the settings DTO from snapshots and settings.changed broadcasts.
    pub fn update_settings(&mut self, settings: &Value) {
        if !settings.is_object()
            || !(settings.get("revision").is_some()
                || [
                    "queues",
                    "torrentsEnabled",
                    "torrentRoute",
                    "customCategories",
                    "categoryFolders",
                    "useCategoryFolders",
                    "favoriteFolders",
                    "recentUrls",
                    "recentDestinationDirectories",
                    "defaultDownloadDirectory",
                ]
                .iter()
                .any(|key| settings.get(*key).is_some()))
        {
            return;
        }
        if let Some(revision) = settings["revision"].as_u64() {
            if self.settings_revision.is_some_and(|old| revision < old) {
                return;
            }
            self.settings_revision = Some(revision);
        }
        if let Some(route) = settings["torrentRoute"].as_str() {
            self.prefer_torrent_provider = route == "provider";
        }
        if let Some(enabled) = settings["torrentsEnabled"].as_bool() {
            self.torrents_disabled = !enabled;
            if !enabled && let Some(batch) = &mut self.submission {
                for &index in &batch.remaining {
                    if self.rows[index].via == Route::LocalMagnet {
                        self.rows[index].selected = false;
                        self.rows[index].excluded = true;
                        batch.failed += 1;
                    }
                }
            }
        }
        if let Some(batch) = &mut self.submission {
            // remote.add has no expectedQueueGeneration. A new queue can
            // reuse an old numeric ID, even before this request returns.
            if let Some(selected) = self.queues.get(self.queue)
                && let Some(queues) = settings["queues"].as_array()
                && !batch.remaining.is_empty()
                && !queues.iter().any(|q| {
                    q["id"].as_i64() == Some(selected.id)
                        && q["generation"].as_str() == selected.generation.as_deref()
                })
            {
                batch.queue_changed = true;
            }
            self.pending_settings = Some(settings.clone());
            return;
        }
        self.choices.load(settings);
        if let Some(folder) = settings["defaultDownloadDirectory"].as_str() {
            self.default_folder = folder.trim().to_owned();
        }
        if let Some(queues) = settings["queues"].as_array() {
            let selected = self
                .queues
                .get(self.queue)
                .map(|q| (q.id, q.generation.clone()));
            self.queues = queues
                .iter()
                .filter_map(|q| {
                    Some(Queue {
                        slots: if q["isRunning"] == false
                            || q["conditionWaitReason"]
                                .as_str()
                                .is_some_and(|r| !r.is_empty())
                        {
                            Some(0)
                        } else {
                            q["maxConcurrentDownloads"]
                                .as_u64()
                                .and_then(|v| usize::try_from(v).ok())
                        },
                        id: q["id"].as_i64()?,
                        name: q["name"].as_str()?.into(),
                        generation: q["generation"].as_str().map(str::to_owned),
                    })
                })
                .collect();
            self.queue = self
                .queues
                .iter()
                .position(|q| {
                    selected
                        .as_ref()
                        .is_some_and(|(id, generation)| *id == q.id && *generation == q.generation)
                })
                .or_else(|| {
                    self.queues
                        .iter()
                        .position(|q| Some(q.id) == settings["defaultQueueId"].as_i64())
                })
                .unwrap_or(0);
        }
        if let Some(custom) = settings["customCategories"].as_array() {
            let selected = self.categories[self.category].0.clone();
            self.categories = categories();
            self.categories.extend(custom.iter().filter_map(|c| {
                Some((c["id"].as_str()?.to_owned(), c["name"].as_str()?.to_owned()))
            }));
            self.category = self
                .categories
                .iter()
                .position(|c| c.0 == selected)
                .unwrap_or(0);
        }
        self.refresh_category_folder();
    }
    fn request_reply(&mut self, kind: &str, payload: &Value) {
        match kind {
            "folders.spaceResult" | "folders.space" => self.space_reply(payload),
            "file.metadataResult" | "file.metadata" => {
                if self.rows.len() > 1 {
                    return self.size_reply(payload);
                }
                if self.probe.take() != Some(self.revision) {
                    return;
                }
                self.refused = payload["addRefused"] == true;
                self.choices.metadata_name = payload["fileName"]
                    .as_str()
                    .filter(|s| {
                        !s.trim().is_empty()
                            && !self.refused
                            && payload["ok"] == true
                            && self.managed.is_none()
                            && self.rows[0].via == Route::Plain
                    })
                    .map(str::to_owned);
                self.refresh_category_folder();
                self.choices.needed = if !self.refused && payload["ok"] == true {
                    payload["totalBytes"].as_u64()
                } else {
                    None
                };
                self.preview = if self.refused {
                    "The Host refused this address.".into()
                } else if payload["ok"] == true {
                    let name = if self.managed.is_none() && self.rows[0].via == Route::Plain {
                        payload["fileName"].as_str().unwrap_or("File available")
                    } else {
                        "File available"
                    };
                    match payload["totalBytes"].as_u64() {
                        Some(n) => format!("{name} · {} ({n} bytes)", display_size(n)),
                        None => name.to_owned(),
                    }
                } else {
                    "Preview unavailable. You can still try downloading.".into()
                };
            }
            "torrent.add" | "torrent.addResult" | "remote.add" | "remote.addResult"
            | "job.addResult" | "job.add" => {
                let Some(batch) = self.submission.as_mut() else {
                    return;
                };
                let Some(i) = batch.current else {
                    return;
                };
                let remote = self.rows[i].via.remote();
                let local_magnet = self.rows[i].via == Route::LocalMagnet;
                if remote != kind.starts_with("remote.")
                    || local_magnet != kind.starts_with("torrent.")
                {
                    return;
                }
                let success = &payload[if remote || local_magnet {
                    "ok"
                } else {
                    "accepted"
                }];
                if !success.is_boolean() {
                    self.failed(kind, "", true);
                    return;
                }
                batch.current = None;
                if success == true {
                    self.rows[i].clear_hints();
                    self.rows[i].accepted = true;
                    self.rows[i].selected = false;
                    if remote || local_magnet {
                        if payload["existing"] == true {
                            batch.existing += 1;
                            self.rows[i].label = "Already listed".into();
                        }
                    } else {
                        let id = payload["job"]["id"].as_str().unwrap_or_default().to_owned();
                        if !id.is_empty() && payload["duplicate"] != true {
                            batch.direct_ids.push(id.clone());
                        }
                        self.existing.insert(self.rows[i].key.clone(), id);
                    }
                } else {
                    batch.failed += 1;
                }
                self.finish_if_done();
            }
            "error" => {
                self.failed("job.add", "", true);
                self.stop_sizes();
                self.picking = false;
                self.notice = "Request failed. Check the download list before retrying.".into();
            }
            _ => {}
        }
    }
}

struct Form<'a, 'p> {
    p: &'a mut Painter<'p>,
    pal: Palette,
    hit: &'a mut dyn FnMut(Rect, &str),
    busy: bool,
    order: Vec<(Target, Rect)>,
}
impl Form<'_, '_> {
    fn register(&mut self, r: Rect, id: &str) {
        if !self.busy && !id.is_empty() {
            (self.hit)(r, id);
            self.order.push((Target::Control(id.to_owned()), r));
        }
    }
    fn select(&mut self, r: Rect, id: &str, label: &str, value: &str) {
        let inline = label.is_empty();
        if !inline {
            self.label(Rect::new(r.x, r.y - 20., r.w, 16.), label);
        }
        self.p.frame(r, 5., self.pal.field, self.pal.line);
        self.p.text(
            Face::Ui,
            if inline { 12. } else { 13. },
            r.x + 14.,
            r.cy(),
            value,
            self.pal.text,
            r.w - 35.,
        );
        if !id.is_empty() {
            self.p
                .icon(glyph::DOWN, 16., r.right() - 9., r.cy(), self.pal.text);
            self.register(r, id);
        }
    }
    fn chip(&mut self, r: Rect, text: &str, id: &str) {
        self.p.frame(r, 10., self.pal.pane, self.pal.line);
        if self.p.measure(Face::Ui, 11., text) > r.w - 8. {
            self.p.text(
                Face::Ui,
                11.,
                r.x + 4.,
                r.cy(),
                text,
                self.pal.muted,
                r.w - 8.,
            );
        } else {
            self.p.text_center(Face::Ui, 11., r, text, self.pal.muted);
        }
        self.register(r, id);
    }
    fn label(&mut self, r: Rect, text: &str) {
        self.p
            .text(Face::Ui, 12., r.x, r.cy(), text, self.pal.muted, r.w);
    }
    fn button(&mut self, r: Rect, id: &str, text: &str, primary: bool) {
        let enabled = !id.is_empty() && (!self.busy || id == "add.cancel");
        let pal = self.pal;
        let ink = if !enabled {
            pal.muted
        } else if primary {
            pal.on_accent
        } else {
            pal.text
        };
        if primary && enabled {
            self.p.rbox(r, 6., pal.accent);
        } else {
            self.p
                .frame(r, 6., if enabled { pal.pane } else { pal.field }, pal.line);
        }
        let clip = self.p.clip(r.inset(3.));
        self.p.text_center(
            if primary { Face::Semibold } else { Face::Ui },
            if id == "add.browse" { 12. } else { 12.5 },
            r,
            text,
            ink,
        );
        self.p.restore(clip);
        if enabled {
            (self.hit)(r, id);
            self.order.push((Target::Control(id.to_owned()), r));
        }
    }
    fn check(&mut self, r: Rect, id: &str, text: &str, on: bool) {
        let b = Rect::new(r.x + 4., (r.cy() - 6.5).round(), 13., 13.);
        if on {
            self.p.rbox(b, 2., [0, 117, 255]);
            self.p.icon(glyph::CHECK, 14., b.cx(), b.cy(), [255; 3]);
        } else {
            self.p.frame(b, 3., self.pal.field, self.pal.faint);
        }
        let review = id.starts_with("add.row.") || id.starts_with("add.range.");
        // The toolkit's heaviest face is semibold. Give review names the
        // stronger emphasis only when the full label (including size) fits.
        let size = if review && self.p.measure(Face::Semibold, 13.5, text) <= r.w - 30. {
            13.5
        } else if id == "add.skip" {
            12.5
        } else {
            13.
        };
        self.p.text(
            if review { Face::Semibold } else { Face::Ui },
            size,
            r.x + if review { 28. } else { 27. },
            r.cy(),
            text,
            self.pal.text,
            r.w - 30.,
        );
        if !self.busy && !id.is_empty() {
            (self.hit)(r, id);
            self.order.push((Target::Control(id.to_owned()), r));
        }
    }
    fn frame(&mut self, r: Rect, focused: bool) {
        if !focused {
            self.p.frame(r, 6., self.pal.field, self.pal.line);
            return;
        }
        field::draw_frame(
            self.p,
            &self.pal,
            r,
            field::FrameStyle::Toolkit,
            field::FrameState {
                focused,
                disabled: self.busy,
                ..Default::default()
            },
        );
    }
    fn editor(&mut self, state: &mut Add, index: usize, r: Rect, placeholder: &str) {
        let e = &mut state.fields[index];
        e.bounds = r;
        if !self.busy {
            self.order.push((Target::Editor(index), r));
        }
        let focused = state.control.is_none() && state.focus == index && !self.busy;
        self.frame(r, focused);
        let pal = self.pal;
        if let Some(clear) = e.field.clear_rect(r)
            && !self.busy
        {
            if e.field.clear_held() {
                self.p.rbox(clear, 4., pal.press);
            }
            self.p.text_center(Face::Ui, 15., clear, "×", pal.muted);
        }
        // FramedField's public draw discards the anchor. Use its actual text area and
        // engine so preedit, horizontal scrolling and masked text all use shaped stops.
        let rect = e.field.text_rect(r);
        let face = e.field.face();
        let caret = e.field.field_mut().draw_with_caret(
            self.p,
            rect,
            face,
            field::TEXT,
            &FieldColors {
                text: pal.text,
                placeholder: pal.muted,
                selection: pal.selection,
                caret: pal.text,
            },
            placeholder,
            focused,
            true,
        );
        if focused {
            state.caret = Some(caret);
        }
    }
}

/// The shell keeps its 46 px command bar and 28 px status bar outside the scrim.
/// On small windows shorten the paste box first, then tighten vertical spacing.
fn layout(bounds: Rect) -> (Rect, Rect, f32, f32) {
    let workspace = Rect::new(bounds.x, bounds.y + 46., bounds.w, (bounds.h - 74.).max(0.));
    let width = (bounds.w - 36.).clamp(0., 700.);
    let height = (workspace.h - 12.).clamp(0., 606.);
    let panel = Rect::new(
        (workspace.cx() - width / 2.).round(),
        (workspace.cy() - height / 2.).round(),
        width,
        height,
    );
    let paste = (height - 516.).clamp(42., 90.);
    (workspace, panel, paste, ((height - paste) / 516.).max(0.))
}

pub fn draw(
    p: &mut Painter<'_>,
    bounds: Rect,
    state: &mut Add,
    dark: bool,
    hit: &mut dyn FnMut(Rect, &str),
) {
    let pal = if dark {
        Palette {
            pane: [41; 3],
            bar: [38; 3],
            popup_line: [68; 3],
            accent: [74, 163, 240],
            ..DARK
        }
    } else {
        Palette {
            pane: [255; 3],
            accent: [31, 111, 197],
            ..LIGHT
        }
    };
    let busy = state.busy();
    let mut ui = Form {
        p,
        pal,
        hit,
        busy,
        order: Vec::new(),
    };
    let (workspace, mut panel, mut paste, mut s) = layout(bounds);
    let multi = state.rows.len() > 1;
    let single_mode = !multi && state.review_state.panel == Panel::Closed;
    if single_mode && state.choices.menu.is_none() {
        if !state.single_expanded() {
            let height = (workspace.h - 12.).clamp(0., single::COMPACT_HEIGHT);
            let width = panel.w.min(566.);
            panel = Rect::new(
                (workspace.cx() - width / 2.).round(),
                (workspace.cy() - height / 2.).round(),
                width,
                height,
            );
            s = (height / single::COMPACT_HEIGHT).max(0.);
        } else {
            s = (panel.h / 606.).max(0.);
        }
        paste = 44. * s;
    }
    let x = panel.x + 19.;
    let w = panel.w - 38.;
    let y = panel.y;
    ui.p.fill_a(workspace, [0; 3], if dark { 0.54 } else { 0.28 });
    let clip = ui.p.clip(workspace);
    crate::overlay::modal_shadow(ui.p, panel, dark);
    ui.p.frame(panel, 10., pal.popup, pal.popup_line);
    if let Some(menu) = state.choices.menu {
        state.draw_choices(&mut ui, panel, menu);
        ui.p.restore(clip);
        return;
    }
    let header = y + 27. * s;
    ui.p.fill(
        Rect::new(panel.x + 1., y + 55. * s, panel.w - 2., 1.),
        pal.line,
    );
    let foot = panel.bottom() - 56. * s;
    ui.p.rbox(
        Rect::new(panel.x + 1., foot, panel.w - 2., 56. * s - 1.),
        9.,
        pal.bar,
    );
    ui.p.fill(Rect::new(panel.x + 1., foot, panel.w - 2., 10.), pal.bar);
    ui.p.fill(Rect::new(panel.x + 1., foot, panel.w - 2., 1.), pal.line);
    let compact = w < 640.;
    let first_step = single_mode && !state.single_expanded() && state.managed.is_none();
    let parts = if state.managed.is_some() {
        [
            ("Add to ", ""),
            ("Torrents", "add.torrent"),
            (" · ", ""),
            ("Containers", "add.container"),
        ]
    } else if single_mode && !state.single_expanded() {
        [
            ("Smart Add", ""),
            ("Torrent files", "add.torrent"),
            ("    ", ""),
            ("Import container", "add.container"),
        ]
    } else if compact {
        [
            ("Add URLs, ranges, ", ""),
            ("magnets, torrents", "add.torrent"),
            (" or ", ""),
            ("containers", "add.container"),
        ]
    } else {
        [
            ("Add anything — URLs, numbered ranges, ", ""),
            ("magnet links, .torrent files", "add.torrent"),
            (" or ", ""),
            ("containers", "add.container"),
        ]
    };
    let review = state.review();
    let first = state.page * 4;
    let route_row = |id: &str| {
        review.iter().skip(first).take(4).find_map(|&(i, _)| {
            state.rows[i]
                .route()
                .filter(|(_, action)| *action == id)
                .map(|_| i)
        })
    };
    let mut left = x;
    for (index, (text, id)) in parts.into_iter().enumerate() {
        if index == 1 && first_step {
            left = x;
        }
        if index == 1
            && let Some(name) = state.managed.as_deref()
        {
            let target_width = (x + w - left - 236.).max(0.);
            ui.p.text(
                Face::Semibold,
                16.,
                left,
                header,
                name,
                pal.accent,
                target_width,
            );
            left = x + w - 218.;
        }
        let link = first_step && index > 0;
        let line_y = if link { foot - 20. * s } else { header };
        let font = if link { 12.5 } else { 16. };
        let len =
            ui.p.measure(Face::Semibold, font, text)
                .min((x + w - left - 33.).max(0.));
        ui.p.text(
            Face::Semibold,
            font,
            left,
            line_y,
            text,
            if link { pal.accent } else { pal.text },
            len + 1.,
        );
        if !id.is_empty() && (first_step || route_row(id).is_none()) {
            ui.register(Rect::new(left, line_y - 12., len, 24.), id);
        }
        left += len;
    }
    state.close_rect = if state.picking || state.submission.as_ref().is_some_and(|b| b.stopping) {
        Rect::default()
    } else {
        Rect::new(x + w - 30., header - 13., 30., 26.)
    };
    if state.close_rect.w > 0. {
        ui.p.icon(glyph::CLOSE, 15., state.close_rect.cx(), header, pal.text);
    }
    state.caret = None;
    for e in &mut state.fields {
        e.bounds = Rect::default();
    }
    let focused = state.control.is_none() && state.focus == 0 && !busy;
    if first_step {
        ui.p.text(
            Face::Semibold,
            12.,
            x,
            y + 76. * s,
            "Links or magnets",
            pal.text,
            w,
        );
    }
    let box_rect = Rect::new(
        x,
        y + if first_step {
            90.
        } else if single_mode {
            66.
        } else {
            72.
        } * s,
        w,
        paste,
    );
    let size_button = state.size_button();
    let bottom_sizes =
        !state.expanded && state.review_state.panel == Panel::Closed && review.len() <= 4;
    let paste_sizes = size_button.filter(|_| !bottom_sizes);
    let recent_width = if paste_sizes.is_some() {
        104.
    } else if state.choices.recent.is_empty() || multi {
        0.
    } else {
        82.
    };
    if !busy {
        ui.order.push((Target::Editor(0), box_rect));
    }
    ui.frame(box_rect, focused);
    let inset = if paste < 55. { 3. } else { 9. };
    state.area = Area::new(
        Rect::new(
            x + 11.,
            box_rect.y + inset,
            w - 22. - recent_width,
            box_rect.h - inset - inset.min(5.),
        ),
        Face::Ui,
        12.5,
        ui.p.scale,
    );
    let anchor = state.links.draw(
        ui.p,
        state.area,
        &AreaColors::from_palette(&pal),
        focused,
        true,
    );
    if focused {
        state.caret = anchor;
    }
    state.links.draw_bars(ui.p, &pal, state.area, true);
    if let Some((id, text)) = paste_sizes {
        ui.button(
            Rect::new(box_rect.right() - 99., box_rect.y + 7., 92., 26.),
            id,
            text,
            false,
        );
    } else if recent_width > 0. {
        let btn_h = (26. * s).clamp(20., 26.);
        let btn_y = if box_rect.h >= 40. {
            box_rect.y + 7.
        } else {
            box_rect.y + ((box_rect.h - btn_h) / 2.).round().max(2.)
        };
        ui.button(
            Rect::new(box_rect.right() - 81., btn_y, 74., btn_h),
            "add.recent",
            "Recent ▾",
            false,
        );
    }
    if first_step {
        ui.label(
            Rect::new(x, box_rect.bottom() + 3. * s, w, 21. * s),
            "One per line, or use a numbered range such as [01-05].",
        );
    }
    let top = box_rect.bottom()
        + if first_step {
            34.
        } else if single_mode {
            10.
        } else {
            12.
        } * s;
    if single_mode {
        state.draw_single(&mut ui, x, top, w, s, dark);
    } else {
        let section = |dy, h| Rect::new(x, top + dy * s, w, h * s);
        let card = section(0., 147.);
        ui.p.frame(card, 8., pal.pane, pal.line);
        if state.review_state.panel != Panel::Closed {
            state.draw_review(&mut ui, card, s);
        } else {
            let cached_batch = state.cached_only_batch();
            let good = if dark { [118, 213, 172] } else { [19, 116, 81] };
            let on_good = if dark { [11, 26, 36] } else { [255; 3] };
            if let Some(batch) = cached_batch {
                let banner_h = 30. * s;
                let banner = Rect::new(
                    card.x + 1.,
                    card.y + 1.,
                    card.w - 2.,
                    (banner_h - 1.).max(0.),
                );
                ui.p.rbox_a(banner, 7., good, if dark { 0.09 } else { 0.08 });
                ui.p.fill(
                    Rect::new(card.x + 1., card.y + banner_h, card.w - 2., 1.),
                    pal.line,
                );
                let bcy = card.y + banner_h / 2.;
                if batch.applied {
                    let pill_text = "✓ Cached only";
                    let pill_w = (ui.p.measure(Face::Semibold, 11., pill_text).ceil() + 18.)
                        .min(card.w - 24.);
                    let pill_h = (20. * s).clamp(16., 20.);
                    let pill = Rect::new(
                        card.right() - 12. - pill_w,
                        (bcy - pill_h / 2.).round(),
                        pill_w,
                        pill_h,
                    );
                    ui.p.rbox(pill, 10., good);
                    ui.p.text_center(Face::Semibold, 11., pill, pill_text, on_good);
                    let summary = format!(
                        "TorBox for cached only · {} via TorBox · {} on This PC",
                        batch.torbox, batch.local
                    );
                    ui.p.text(
                        Face::Ui,
                        12.,
                        card.x + 12.,
                        bcy,
                        &summary,
                        pal.text,
                        (pill.x - card.x - 20.).max(0.),
                    );
                } else {
                    let btn_text = "Use TorBox for cached only";
                    let btn_w = (ui.p.measure(Face::Semibold, 12., btn_text).ceil() + 20.)
                        .min(card.w - 24.);
                    let btn_h = (22. * s).clamp(18., 22.);
                    let btn = Rect::new(
                        card.right() - 12. - btn_w,
                        (bcy - btn_h / 2.).round(),
                        btn_w,
                        btn_h,
                    );
                    let can_apply = !busy && state.probe.is_none();
                    ui.p.frame(
                        btn,
                        5.,
                        if can_apply { pal.pane } else { pal.field },
                        if can_apply { pal.accent } else { pal.line },
                    );
                    let bclip = ui.p.clip(btn.inset(2.));
                    ui.p.text_center(
                        Face::Semibold,
                        12.,
                        btn,
                        btn_text,
                        if can_apply { pal.accent } else { pal.muted },
                    );
                    ui.p.restore(bclip);
                    if can_apply {
                        ui.register(btn, "add.cachedOnly");
                    }
                    let summary = format!(
                        "{} cached · {} eligible · {} via TorBox · {} on This PC",
                        batch.cached, batch.eligible, batch.torbox, batch.local
                    );
                    ui.p.text(
                        Face::Ui,
                        12.,
                        card.x + 12.,
                        bcy,
                        &summary,
                        pal.muted,
                        (btn.x - card.x - 20.).max(0.),
                    );
                }
            }
            let row_h = if cached_batch.is_some() {
                24. * s
            } else {
                26. * s
            };
            let chip_h = if cached_batch.is_some() {
                (20. * s).clamp(16., 20.)
            } else {
                21.
            };
            for (pos, &(i, count)) in review.iter().skip(first).take(4).enumerate() {
                let item = &state.rows[i];
                let rows = &state.rows[i..i + count];
                let selected = rows.iter().filter(|r| r.selected).count();
                let cy = if cached_batch.is_some() {
                    top + (45. + pos as f32 * 28.5 - if count > 1 { 1. } else { 0. }) * s
                } else {
                    top + (25. + pos as f32 * 34. - if count > 1 { 2.5 } else { 0. }) * s
                };
                let end = x + w - 12.;
                let group = count > 1;
                let ordinary = rows.iter().all(|r| {
                    matches!(r.via, Route::Direct | Route::TorBoxWeb)
                        && !r.duplicate
                        && !r.accepted
                        && r.ordinary_link
                });
                let badge = item.torrent_badge.as_ref().filter(|_| {
                    matches!(item.via, Route::Torrent | Route::LocalMagnet)
                        && !item.accepted
                        && !group
                });
                let magnet = badge.is_some()
                    || (matches!(item.via, Route::Torrent | Route::LocalMagnet)
                        && item.input_route().is_some_and(|(k, _)| k == "Magnet")
                        && !item.accepted
                        && !group);
                let kind = if rows.iter().all(|r| r.accepted) {
                    "Added"
                } else if magnet {
                    "Magnet"
                } else if ordinary {
                    "Ordinary link"
                } else if item.via != Route::Plain {
                    item.via.name()
                } else if let Some((kind, _)) = item.route() {
                    kind
                } else if item.problem.is_some() {
                    "Unsupported"
                } else if rows.iter().any(|r| r.duplicate) {
                    "Duplicate"
                } else if state.provider_configured {
                    "Unchecked"
                } else {
                    "Ordinary link"
                };
                let id = if group {
                    format!("add.range.{i}")
                } else {
                    format!("add.row.{i}")
                };
                let label = if group && !ordinary && rows.iter().any(|r| r.via != Route::Plain) {
                    format!("{selected} of {count} selected · Review routes")
                } else if group {
                    if selected > 0 && selected < count {
                        format!("{selected} of {count} selected · {}", item.label)
                    } else {
                        item.range.as_ref().unwrap().1.clone()
                    }
                } else if ordinary {
                    address(&item.url)
                        .ok()
                        .map(|(host, file)| if file.is_empty() { host } else { file })
                        .unwrap_or(&item.label)
                        .to_owned()
                } else if item.route().is_some() || magnet {
                    let name = item
                        .url
                        .split_once('?')
                        .and_then(|(_, args)| args.split('&').find_map(|kv| kv.strip_prefix("dn=")))
                        .filter(|s| !s.is_empty())
                        .unwrap_or(kind);
                    match badge.and_then(|b| b.size) {
                        Some(n) => format!("{name} ({})", display_size(n)),
                        None => name.to_owned(),
                    }
                } else {
                    item.label.clone()
                };
                let label = match state.batch_size(i, count) {
                    Some(bytes) => format!("{label} ({})", display_size(bytes)),
                    None => label,
                };
                let right = if group { end - 128. } else { end - 89. };
                let cached_pill = (item.cached == Some(true) && magnet)
                    .then(|| badge.map(|b| b.provider.as_str()));
                let uncached_pill = item.cached == Some(false) && magnet;
                let width = if magnet { 56. } else { 80. };
                let (pill_w, gap) = if let Some(provider) = cached_pill {
                    if provider.is_some() {
                        (108., 116.)
                    } else {
                        (64., 72.)
                    }
                } else if uncached_pill {
                    (76., 84.)
                } else {
                    (0., 0.)
                };
                let chip = Rect::new(right - gap - width, cy - chip_h / 2., width, chip_h);
                let enabled = rows.iter().any(|r| !r.accepted && r.eligible());
                ui.check(
                    Rect::new(x + 12., cy - row_h / 2., chip.x - x - 20., row_h),
                    if enabled { &id } else { "" },
                    &label,
                    selected != 0,
                );
                ui.chip(chip, kind, "");
                if let Some(provider) = cached_pill {
                    let r = Rect::new(right - pill_w, cy - chip_h / 2., pill_w, chip_h);
                    ui.p.rbox(r, 10., good);
                    let text =
                        provider.map_or_else(|| "Cached".to_owned(), |p| format!("Cached on {p}"));
                    let fits = ui.p.measure(Face::Semibold, 11., &text) <= pill_w - 8.;
                    ui.p.text_center(
                        Face::Semibold,
                        11.,
                        r,
                        if fits { &text } else { "Cached" },
                        on_good,
                    );
                } else if uncached_pill {
                    ui.chip(
                        Rect::new(right - pill_w, cy - chip_h / 2., pill_w, chip_h),
                        "Not cached",
                        "",
                    );
                }
                if group {
                    ui.chip(
                        Rect::new(end - 120., cy - chip_h / 2., 120., chip_h),
                        if state.package {
                            "Keep as one package"
                        } else {
                            "Review files ›"
                        },
                        &format!("add.expand.{i}"),
                    );
                } else if let Some((kind, action)) = item.route() {
                    ui.button(
                        Rect::new(end - 80., cy - row_h / 2., 80., row_h),
                        &format!("{action}.{i}"),
                        if kind == "Container" {
                            "Import…"
                        } else {
                            "Torrents…"
                        },
                        false,
                    );
                } else if state.can_route(i) {
                    ui.select(
                        Rect::new(end - 81., cy - row_h / 2., 81., row_h),
                        &format!("add.route.{i}"),
                        "",
                        if item.via.remote() {
                            "TorBox"
                        } else {
                            "This PC"
                        },
                    );
                } else if (item.via.remote() || item.via == Route::LocalMagnet) && !item.accepted {
                    ui.chip(
                        Rect::new(end - 80., cy - chip_h / 2., 80., chip_h),
                        if item.via == Route::LocalMagnet {
                            "This PC"
                        } else if item.via == Route::TorBoxWeb {
                            "TorBox"
                        } else {
                            badge.map_or("Provider", |b| b.provider.as_str())
                        },
                        "",
                    );
                } else if item.problem.is_none() && item.via.direct() {
                    ui.chip(
                        Rect::new(end - 80., cy - chip_h / 2., 80., chip_h),
                        state.target_name(),
                        "",
                    );
                }
            }
            let cy = top + 350. * s;
            if state.expanded {
                ui.button(
                    Rect::new(x + 250., cy - 11., 86., 22.),
                    "add.expand",
                    "Collapse",
                    false,
                );
            }
            if review.len() > 4 {
                ui.label(
                    Rect::new(x + w - 170., cy - 11., 100., 22.),
                    &format!(
                        "{}–{} of {}",
                        first + 1,
                        (first + 4).min(review.len()),
                        review.len()
                    ),
                );
                if first > 0 {
                    ui.button(
                        Rect::new(x + w - 64., cy - 11., 26., 22.),
                        "add.prev",
                        "‹",
                        false,
                    );
                }
                if first + 4 < review.len() {
                    ui.button(
                        Rect::new(x + w - 30., cy - 11., 26., 22.),
                        "add.more",
                        "›",
                        false,
                    );
                }
            }
        }
        ui.label(section(157., 20.), "Destination folder");
        state.draw_space(&mut ui, section(157., 21.));
        let folder = state
            .destination()
            .unwrap_or(if state.rows.len() > 1 {
                "Automatic by category or Host folder"
            } else {
                "Host download folder"
            })
            .to_owned();
        ui.editor(
            state,
            DEST,
            Rect::new(x, top + 179. * s, w - 118., 30. * s),
            &folder,
        );
        ui.button(
            Rect::new(x + w - 110., top + 183. * s, 72., 26. * s),
            "add.browse",
            "Browse…",
            false,
        );
        let remember = Rect::new(x + w - 30., top + 183. * s, 30., 26. * s);
        ui.p.frame(remember, 6., pal.pane, pal.line);
        if state.choices.is_favorite(state.destination()) {
            ui.p.text_center(Face::Ui, 12., remember, "★", pal.text);
        } else {
            ui.p.icon(glyph::STAR, 14., remember.cx(), remember.cy(), pal.text);
        }
        ui.register(remember, "add.favorites");
        let picker = |left, width| Rect::new(x + left, top + 241. * s, width, 30. * s);
        ui.select(
            picker(0., 200.),
            "add.folders",
            "Folders",
            if state.single_folder || state.value(DEST).is_some() {
                "Single folder"
            } else {
                "Auto category folders"
            },
        );
        ui.select(
            picker(208., 150.),
            "add.mode",
            "Start",
            if state.later {
                "Download later"
            } else {
                "Start now"
            },
        );
        ui.select(
            picker(366., 150.),
            if state.queues.len() > 1 {
                "add.queue"
            } else {
                ""
            },
            "Queue",
            state
                .queues
                .get(state.queue)
                .map_or("Default queue", |q| q.name.as_str()),
        );
        // Keep the action strip free for pagination and never hide edited fields.
        let simple = multi
            && bottom_sizes
            && state.category == 0
            && state.value(DESCRIPTION).is_none()
            && state.value(PACKAGE).is_none()
            && state.package;
        let details = !simple || state.advanced;
        if multi && details {
            ui.check(
                Rect::new(x + 524., top + 241. * s, w - 524., 30. * s),
                "add.package",
                if compact { "Package" } else { "One package" },
                state.package,
            );
        }
        let policy = Rect::new(x, top + 299. * s, 220., 30. * s);
        ui.select(
            policy,
            "add.policy",
            "If a file exists",
            [
                "Rename the new file",
                "Overwrite existing file",
                "Fail the new download",
            ][state.policy],
        );
        if details {
            ui.select(
                Rect::new(x + 228., policy.y, 116., policy.h),
                "add.category",
                "Category",
                &state.categories[state.category].1,
            );
            ui.button(
                Rect::new(x + 348., policy.y, 30., policy.h),
                "add.review.category",
                "+",
                false,
            );
            ui.editor(
                state,
                DESCRIPTION,
                Rect::new(x + 386., policy.y, w - 386., policy.h),
                "Description (optional)",
            );
        }
        ui.check(
            Rect::new(x, top + 338. * s, 246., 24. * s),
            "add.skip",
            if state.rows.iter().any(|r| r.allow_duplicate) {
                "Skip other URLs already in the list"
            } else {
                "Skip URLs that are already in the list"
            },
            state.skip,
        );
        if simple {
            ui.button(
                Rect::new(x + w - 196., top + 338. * s, 90., 24. * s),
                "add.advanced",
                if state.advanced { "Less" } else { "More…" },
                false,
            );
        }
        if !state.expanded
            && state.review_state.panel == Panel::Closed
            && (multi || state.rows.first().is_none_or(|r| r.via.direct()))
        {
            ui.button(
                Rect::new(
                    x + 248.,
                    top + 338. * s,
                    if simple {
                        (w - 450.).clamp(95., 195.)
                    } else {
                        (w - 420.).clamp(100., 210.)
                    },
                    24. * s,
                ),
                "add.review.open",
                "Provider / passwords…",
                false,
            );
        }
        if let Some((id, text)) = size_button.filter(|_| bottom_sizes) {
            ui.button(
                Rect::new(x + w - 100., top + 338. * s, 100., 24. * s),
                id,
                text,
                false,
            );
        }
    }
    let selected = state.rows.iter().filter(|r| r.selected).count();
    let stopping = state.submission.as_ref().is_some_and(|b| b.stopping);
    let status = if stopping {
        "Stopping after the current download request…".into()
    } else if state.uncertain.is_some() {
        "The Host may have added this download. Refresh the download list before retrying.".into()
    } else if let Some(batch) = &state.submission {
        format!(
            "Adding downloads · {} remaining",
            batch.remaining.len() + usize::from(batch.current.is_some())
        )
    } else if let Some(name) = state.managed.as_deref()
        && (multi || !state.single())
        && state.review_state.panel == Panel::Closed
        && selected > 0
    {
        format!("Start or Queue sends full URLs and queries to {name}.")
    } else if !state.notice.is_empty() {
        state.notice.clone()
    } else if state.single() && state.rows[0].duplicate && !state.rows[0].selected {
        "Already in the list. Select the link to download again.".into()
    } else if state.needs_classification() {
        "Start or Queue checks provider routes first.".into()
    } else if state.remember {
        "Use this folder next time too".into()
    } else {
        String::new()
    };
    let footer = foot + 13. * s;
    let right = x + w;
    let ok = selected > 0
        && !matches!(state.review_state.panel, Panel::Category | Panel::Files)
        && !state.refused
        && state.probe != Some(state.revision)
        && state.uncertain.is_none()
        && !state.complete;
    let start = if selected == 0 {
        "Add".into()
    } else if state.needs_classification() {
        "Check links".into()
    } else if state.submission_mode(false, selected) == "queue"
        && !state.rows.iter().any(|r| r.selected && r.duplicate)
    {
        let queue = &state.queues[state.queue].name;
        let name =
            ui.p.elide(Face::Semibold, 12.5, queue, (w - 400.).clamp(52., 140.));
        let suffix = if selected > 1 {
            format!(" ({selected})")
        } else if state.rows.iter().any(|r| r.selected && r.via.remote()) {
            " via TorBox".into()
        } else {
            String::new()
        };
        format!("Add to {name}{suffix}")
    } else if multi {
        format!(
            "Start {}{selected}",
            if state.rows.iter().all(|r| r.selected) {
                "all "
            } else {
                ""
            }
        )
    } else if state.rows.len() == 1 && state.rows[0].via.remote() {
        let provider = state.rows[0]
            .torrent_badge
            .as_ref()
            .map_or("TorBox", |b| b.provider.as_str());
        if state.rows[0].duplicate {
            format!("Download again via {provider}")
        } else {
            format!("Start now via {provider}")
        }
    } else if state.single() && state.rows[0].duplicate {
        "Download again".into()
    } else {
        "Start now".into()
    };
    let cancel_width = if state.submission.is_some() {
        100.
    } else {
        65.
    };
    let start_width = ui.p.measure(Face::Semibold, 12.5, &start).ceil().max(54.) + 28.;
    let later_x = right - cancel_width - 117.;
    let start_x = if state.later {
        later_x
    } else {
        later_x - start_width - 8.
    };
    ui.label(Rect::new(x, footer, start_x - x - 8., 30. * s), &status);
    if !state.later {
        ui.button(
            Rect::new(start_x, footer, start_width, 30. * s),
            if ok { "add.start" } else { "" },
            &start,
            true,
        );
    }
    ui.button(
        Rect::new(later_x, footer, 109., 30. * s),
        if ok { "add.later" } else { "" },
        if state.rows.iter().any(|r| r.selected && r.via.remote()) {
            "Pause local"
        } else {
            "Add paused"
        },
        state.later,
    );
    let cancel = Rect::new(right - cancel_width, footer, cancel_width, 30. * s);
    ui.button(
        cancel,
        if stopping || state.picking {
            ""
        } else {
            "add.cancel"
        },
        if state.submission.is_some() {
            "Stop adding"
        } else {
            "Cancel"
        },
        false,
    );
    state.tab_order = ui.order;
    if let Some(id) = &state.control {
        if let Some((_, rect)) = state
            .tab_order
            .iter()
            .find(|(t, _)| matches!(t,Target::Control(name) if name==id))
        {
            if !crate::feedback::keyboard() {
                ui.p.restore(clip);
                return;
            }
            if id == "add.cancel" || size_button.is_some_and(|(action, _)| action == id) {
                // Check sizes retains focus after a metadata pass. Match
                // the footer ring without painting over the button.
                let outset = if id == "add.cancel" { 4. } else { 3. };
                let color = if dark { DARK.accent } else { LIGHT.accent };
                for px in 0..(2. * ui.p.scale).round().max(1.) as usize {
                    let offset = outset - px as f32 / ui.p.scale;
                    ui.p.outline(rect.inset(-offset), 6. + offset, color);
                }
            } else {
                let r = rect.inset(-2.);
                for edge in [
                    Rect::new(r.x, r.y, r.w, 1.5),
                    Rect::new(r.x, r.bottom() - 1.5, r.w, 1.5),
                    Rect::new(r.x, r.y, 1.5, r.h),
                    Rect::new(r.right() - 1.5, r.y, 1.5, r.h),
                ] {
                    ui.p.fill(edge, pal.accent);
                }
            }
        } else if !busy {
            state.control = None;
            state.focus = 0;
        }
    }
    ui.p.restore(clip);
    if state.control.is_some() {
        return;
    }
    if state.focus == 0 {
        crate::menu_bar::draw_textarea_menu(&mut state.links, ui.p, &pal, bounds);
    } else {
        state.fields[state.focus]
            .input
            .draw_menu(ui.p, &pal, bounds);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn managed_signed_draft_requires_explicit_check_even_after_stale_wake() {
        let mut add = Add::default();
        add.set_managed("Office NAS");
        add.reply("jobs.snapshot", &json!({"jobs":[]}));
        add.set_links("https://example.org/file?sig=first");
        assert!(add.due.is_none());
        assert!(add.action("add.next").is_none());
        let edited = "https://example.org/file?sig=second&expires=123";
        add.links.set_text(edited);
        add.changed();
        assert!(add.due.is_none());
        add.due = Some(Instant::now());
        assert!(add.action("add.next").is_none());
        let (kind, payload) = add.action("add.check").unwrap();
        assert_eq!(kind, "file.metadata");
        assert_eq!(payload["url"], edited);
        assert_eq!(payload["headers"], json!({}));
        add.links.set_text("https://example.org/file?sig=third");
        add.changed();
        add.reply(
            "file.metadataResult",
            &json!({"ok":true,"fileName":"previous"}),
        );
        assert!(add.preview.is_empty());
        assert!(add.due.is_none());
        assert!(add.action("add.next").is_none());
    }

    #[test]
    fn redownload_review_preserves_managed_destination_and_never_expands_a_batch() {
        let mut add = Add::default();
        add.set_managed("Office");
        add.set_provider_configured(true);
        for (url, valid) in [
            ("https://example.org/[1-3]", false),
            ("https://example.org/file", true),
        ] {
            add.set_links(url);
            assert_eq!(
                add.redownload_destination(&json!({"url":url,"destinationDirectory":"/original"})),
                valid
            );
        }
        assert_eq!(add.destination(), Some("/original"));
        assert!(add.action("add.next").is_none());
    }

    #[test]
    fn managed_start_and_queue_send_the_signed_url_directly_without_a_probe() {
        let url = "https://example.org/file?X-Amz-Signature=AbC%2F9";
        for (action, mode) in [("add.start", "now"), ("add.later", "later")] {
            let mut add = Add::default();
            add.set_managed("Office NAS");
            add.set_links(url);
            assert!(add.action("add.next").is_none());
            let (kind, payload) = add.action(action).unwrap();
            assert_eq!(kind, "job.add");
            assert_eq!(payload["url"], url);
            assert_eq!(payload["startMode"], mode);
            assert!(add.probe.is_none());
            add.reply("job.addResult", &json!({"accepted":true}));
            assert!(add.action("add.next").is_none());
        }
    }

    #[test]
    fn local_prefill_still_previews_but_switching_hosts_cancels_the_pending_preview() {
        let mut add = Add::default();
        add.set_links("https://example.org/local");
        assert_eq!(add.action("add.next").unwrap().0, "file.metadata");
        add.reply("file.metadataResult", &json!({"ok":true}));
        add.set_links("https://example.org/file?sig=local");
        assert!(add.due.is_some());
        add.set_managed("Office NAS");
        assert!(add.action("add.next").is_none());
    }

    #[test]
    fn managed_target_survives_snapshot_and_clears_local_basic_auth() {
        let mut add = Add::default();
        add.set_links("https://example.org/file");
        add.action("add.auth");
        add.fields[USER].field.field_mut().set_text("local-user");
        add.fields[PASSWORD]
            .field
            .field_mut()
            .set_text("local-password");
        assert!(add.action("add.check").is_some());
        add.set_managed("  Office NAS  ");
        add.reply("jobs.snapshot", &json!({"jobs":[],"settings":{}}));
        add.reply(
            "file.metadataResult",
            &json!({"ok":true,"fileName":"old private preview"}),
        );
        assert!(add.preview.is_empty());
        assert!(add.action("add.next").is_none());
        assert_eq!(add.target_name(), "Office NAS");
        assert!(!add.can_auth());
        add.action("add.auth");
        assert!(!add.auth);
        assert!(add.fields[USER].field.is_empty() && add.fields[PASSWORD].field.is_empty());
        let (_, probe) = add.action("add.check").unwrap();
        assert_eq!(probe["headers"], json!({}));
        add.reply("file.metadataResult", &json!({"ok":true}));
        let (_, request) = add.action("add.start").unwrap();
        assert_eq!(request["headers"], json!({}));
        assert!(!request.to_string().contains("local-"));
    }

    #[test]
    fn managed_credentials_never_reach_preview_add_or_handoff() {
        let mut add = Add::default();
        add.set_managed("");
        assert_eq!(add.target_name(), "Managed server");
        for input in [
            "https://user:private@example.org/file",
            "https://user%3Aprivate%40example.org/file",
            "https://example.org/file?access_token=private",
        ] {
            add.set_links(input);
            assert!(!add.input_text().contains("private"));
            assert!(add.action("add.next").is_none());
            assert!(add.action("add.check").is_none());
            add.action("add.row.0");
            assert!(add.action("add.later").is_none());
        }
    }

    #[test]
    fn managed_batch_keeps_public_links_and_never_sends_authenticated_rows() {
        let mut add = Add::default();
        add.set_managed("https://user:private@nas.example:443/session?token=private");
        add.reply("jobs.snapshot", &json!({"jobs":[]}));
        add.set_links("https://user:private@example.org/bad\nhttps://example.org/@files/[1-2]");
        assert_eq!(add.target_name(), "nas.example:443");
        assert!(!add.input_text().contains("private"));
        assert!(!add.can_auth());
        for (id, url) in [
            ("add.start", "https://example.org/@files/1"),
            ("add.next", "https://example.org/@files/2"),
        ] {
            let (_, payload) = add.action(id).unwrap();
            assert_eq!(payload["url"], url);
            assert_eq!(payload["headers"], json!({}));
            add.reply("job.addResult", &json!({"accepted":true}));
        }
        assert!(add.action("add.next").is_none());
    }

    #[test]
    fn mixed_handoffs_use_only_the_clicked_row_after_extraction_and_expansion() {
        let mut add = Add::default();
        let magnet = "magnet:?xt=urn:btih:abc&dn=[test]&tr=https://tracker.test/a";
        add.set_links(&format!(
            "Get <https://files.test/f[01-02]>, then ({magnet}).\n\"C:\\data\\two files.dlc\"\nD:\\one.torrent\nhttps://x.test/b.torrent"
        ));
        assert_eq!(add.review(), [(0, 2), (2, 1), (3, 1), (4, 1), (5, 1)]);
        assert_eq!(add.rows[1].url, "https://files.test/f02");
        assert_eq!(add.handoff("add.torrent.2"), Some(("torrent-add", magnet)));
        assert_eq!(
            add.handoff("add.container.3"),
            Some(("container-import", r"C:\data\two files.dlc"))
        );
        assert_eq!(
            add.handoff("add.torrent.4"),
            Some(("torrent-add", r"D:\one.torrent"))
        );
        assert_eq!(add.handoff("add.container"), Some(("container-import", "")));
        for id in [
            "add.torrent.3",
            "add.torrent.5",
            "add.container.9",
            "add.torrent.bad",
        ] {
            assert!(add.handoff(id).is_none());
        }
        add.set_managed("Server");
        add.set_links("See https://public.test/a or https://user:secret@files.test/b\nmagnet:?xt=abc&token=secret");
        assert!(!add.input_text().contains("secret"));
        assert!(add.handoff("add.torrent.1").is_none());
        assert!(add.action("add.next").is_none());
    }

    #[test]
    fn bare_hosts_in_batches_require_opt_in_even_after_refresh() {
        let mut add = Add::default();
        add.set_links(
            "https://a.test https://b.test/#fragment https://c.test/?id=1 https://d.test/dir/",
        );
        add.update_jobs(&[]);
        assert_eq!(
            add.rows.iter().map(|r| r.selected).collect::<Vec<_>>(),
            [false, false, true, true]
        );
        add.action("add.row.1");
        add.update_jobs(&[]);
        assert_eq!(
            add.action("add.start").unwrap().1["url"],
            "https://b.test/#fragment"
        );
    }

    #[test]
    fn basic_auth_is_retained_only_for_a_single_validated_https_origin() {
        for input in [
            "https://files.test:8443/b",
            "https://files.test:bad/b",
            "http://files.test/b",
            "https://files.test@other.test/b",
            "https://files.test/b\nhttps://files.test/c",
            "https://files.test/[1-999999]",
            "https://files.test]/broken",
            "https://files.test/b extra",
        ] {
            let mut add = Add::default();
            add.set_links("https://FILES.test:443/a");
            add.action("add.auth");
            add.fields[USER].field.field_mut().set_text("user");
            add.fields[PASSWORD].field.field_mut().set_text("pass");
            add.set_links("https://files.test/b");
            assert!(add.credentials_valid());
            assert!(add.action("add.next").is_none());
            assert!(add.action("add.check").unwrap().1["headers"]["Authorization"].is_string());
            add.set_links(input);
            assert!(
                !add.auth
                    && add.fields[USER].field.is_empty()
                    && add.fields[PASSWORD].field.is_empty()
            );
            assert!(add.take_retired_probe());
        }
    }

    #[test]
    fn category_space_follows_metadata_and_manual_destination_wins() {
        let mut add = Add::default();
        add.update_settings(&json!({
            "categoryFolders":{"Compressed":"/zip","books":"/fallback"},
            "customCategories":[{"id":"books","name":"Books","extensions":["pdf"],"destinationDirectory":"/books"}]
        }));
        add.set_links("https://files.test/book.zip");
        assert_eq!(add.destination(), Some("/zip"));
        assert_eq!(add.action("add.next").unwrap().0, "file.metadata");
        assert_eq!(add.action("add.next").unwrap().1["paths"][0], "/zip");
        add.reply(
            "file.metadataResult",
            &json!({"ok":true,"fileName":"book.PDF"}),
        );
        assert_eq!(add.destination(), Some("/books"));
        add.reply(
            "folders.spaceResult",
            &json!({"ok":true,"folders":[{"path":"/zip","freeBytes":1}]}),
        );
        assert!(add.choices.measured.is_none());
        assert_eq!(add.action("add.next").unwrap().1["paths"][0], "/books");
        add.action("add.browse");
        add.reply("host.folderPicked", &json!({"ok":true,"path":"/manual"}));
        add.action("add.category");
        assert_eq!(
            add.action("add.start").unwrap().1["destinationDirectory"],
            "/manual"
        );
    }

    #[test]
    fn mixed_review_keeps_original_input_and_expands_without_resetting_picks() {
        let mut state = Add::default();
        let text = "https://example.org/a\nmagnet:?xt=urn:btih:abc&dn=sample\nhttps://example.org/[01-06].zip";
        state.set_links(text);
        assert_eq!(state.input_text(), text);
        assert_eq!(state.review(), [(0, 1), (1, 1), (2, 6)]);
        assert_eq!(state.rows[1].route(), Some(("Magnet", "add.torrent")));
        assert_eq!(state.focus_id(), "add.cancel");
        state.action("add.expand.2");
        assert_eq!(state.review().len(), 8);
        state.action("add.row.3");
        state.action("add.expand");
        assert!(!state.rows[3].selected);
        state.action("add.range.2");
        assert!(state.rows[2..].iter().all(|r| !r.selected));
        assert_eq!(
            state.action("add.start").unwrap().1["url"],
            "https://example.org/a"
        );
        state.reply("job.add", &json!({"accepted":true}));
        assert!(state.action("add.next").is_none());
        assert!(!state.complete());
        state.set_links(r"C:\Downloads\links.dlc");
        assert_eq!(state.rows[0].route(), Some(("Container", "add.container")));
    }

    #[test]
    fn queue_admission_tracks_the_target_and_freezes_mode_for_the_batch() {
        for (running, occupied, action, expected) in [
            (true, false, "add.start", "now"),
            (true, true, "add.start", "queue"),
            (false, false, "add.start", "queue"),
            (false, true, "add.later", "later"),
        ] {
            let mut add = Add::default();
            add.update_settings(&json!({"defaultQueueId":4,"queues":[
                {"id":4,"name":"Studio","isRunning":running,"maxConcurrentDownloads":2}
            ]}));
            add.update_jobs(&[json!({"id":"existing","queueId":if occupied {4} else {5},
                "isQueued":true,"state":"downloading"})]);
            add.set_links("https://example.org/first.zip\nhttps://example.org/second.zip");
            let (_, first) = add.action(action).unwrap();
            assert_eq!(first["queueId"], 4);
            assert_eq!(first["startMode"], expected);
            add.update_jobs(&[]);
            add.reply(
                "job.addResult",
                &json!({"accepted":true,"job":{"id":"first"}}),
            );
            assert_eq!(add.action("add.next").unwrap().1["startMode"], expected);
        }
    }

    #[test]
    fn settings_determine_single_folder_and_later_mode() {
        let mut state = Add::default();
        state.reply(
            "jobs.snapshot",
            &json!({"settings":{"defaultDownloadDirectory":r"C:\Downloads"}}),
        );
        state.set_links("https://example.org/file");
        assert_eq!(state.destination(), Some(r"C:\Downloads"));
        state.action("add.folders");
        state.action("add.mode");
        let (_, request) = state.action("add.start").unwrap();
        assert_eq!(request["destinationDirectory"], r"C:\Downloads");
        assert_eq!(request["startMode"], "later");
    }

    #[test]
    fn overwrite_never_delegates_the_reviewed_folder_to_host_memory() {
        let mut state = Add::default();
        state.update_settings(&json!({"defaultDownloadDirectory":r"C:\Shown",
            "lastDestinationDirectory":r"D:\Previous","useCategoryFolders":false}));
        state.set_links("https://example.org/a.bin\nhttps://example.org/b.bin");
        state.policy = 1;
        assert!(state.action("add.start").is_none());
        assert!(state.notice.contains("destination"));
        state.set_links("https://example.org/a.bin");
        let (_, request) = state.action("add.start").unwrap();
        assert_eq!(request["conflictPolicy"], "overwrite");
        assert_eq!(request["destinationDirectory"], r"C:\Shown");
    }

    #[test]
    fn modal_reserves_shell_bars_and_fits_at_minimum_size() {
        let (_, panel, _, _) = layout(Rect::new(0., 0., 1600., 1000.));
        assert_eq!(panel, Rect::new(450., 206., 700., 606.));
        let (workspace, panel, paste, scale) = layout(Rect::new(0., 32., 700., 528.));
        assert!(panel.y >= workspace.y && panel.bottom() <= workspace.bottom());
        assert!(paste >= 42. && 30. * scale >= 22.);
    }

    #[test]
    fn duplicate_keys_preserve_path_and_signed_query() {
        let mut add = Add::default();
        add.set_links(
            "https://example.org/A?sig=X\nhttps://example.org/a?sig=X\nhttps://example.org/A?sig=x",
        );
        add.update_jobs(&[json!({"id":"1","url":"HTTPS://EXAMPLE.ORG:443/A?sig=X"})]);
        assert_eq!(
            add.rows.iter().map(|r| r.selected).collect::<Vec<_>>(),
            [false, true, true]
        );
        assert_eq!(
            add.action("add.start").unwrap().1["url"],
            "https://example.org/a?sig=X"
        );
        assert_eq!(url_key("HTTP://[::1]:80?q=X"), "http://[::1]/?q=X");
    }

    #[test]
    fn live_refresh_keeps_manual_exclusions_and_one_duplicate_override() {
        let mut add = Add::default();
        add.set_links("https://example.org/[1-3]");
        add.action("add.row.0");
        let jobs = [
            json!({"id":"2","url":"https://example.org/2"}),
            json!({"id":"3","url":"https://example.org/3"}),
        ];
        add.update_jobs(&jobs);
        assert!(add.rows.iter().all(|r| !r.selected));
        add.action("add.row.1");
        add.update_jobs(&jobs);
        assert!(!add.rows[0].selected && add.rows[1].selected && !add.rows[2].selected);
        add.update_jobs(&[json!({"id":"3","url":"https://example.org/3","state":"cancelled"})]);
        assert!(!add.rows[0].selected && add.rows[1].selected && add.rows[2].selected);
    }

    #[test]
    fn live_duplicate_before_next_dispatch_is_skipped_including_last_item() {
        let mut add = Add::default();
        add.set_links("https://example.org/[1-4]");
        assert_eq!(
            add.action("add.start").unwrap().1["url"],
            "https://example.org/1"
        );
        add.reply("job.add", &json!({"accepted":true}));
        let mut jobs = vec![json!({"id":"2","url":"https://example.org/2"})];
        add.update_jobs(&jobs);
        assert_eq!(
            add.action("add.next").unwrap().1["url"],
            "https://example.org/3"
        );
        jobs.push(json!({"id":"4","url":"https://example.org/4"}));
        add.update_jobs(&jobs);
        add.reply("job.add", &json!({"accepted":true}));
        assert!(add.complete());
        assert!(add.action("add.next").is_none());
    }

    #[test]
    fn cancel_batch_settles_only_the_inflight_request() {
        let mut add = Add::default();
        add.set_links("https://example.invalid/1\nhttps://example.invalid/2");
        let (kind, _) = add.action("add.start").unwrap();
        assert_eq!(kind, "job.add");
        assert!(add.stop_after_current());
        add.reply("job.addResult", &json!({"accepted":true}));
        assert!(add.action("add.next").is_none());
        assert!(add.rows[0].accepted && !add.rows[1].accepted);
    }
    #[test]
    fn send_failures_release_only_the_affected_request() {
        let mut add = Add::default();
        add.set_links("https://example.org/file");
        add.action("add.check").unwrap();
        add.action("add.browse").unwrap();
        add.failed("file.metadata", "private", false);
        assert!(add.probe.is_none() && add.picking);
        add.failed("host.pickFolder", "private", false);
        assert!(!add.picking);
        assert!(!add.notice.contains("private"));
        add.action("add.start").unwrap();
        add.failed("job.add", "not sent", false);
        assert!(add.action("add.start").is_some());
    }

    #[test]
    fn uncertain_write_needs_verification_and_retry_omits_accepted_rows() {
        let mut add = Add::default();
        add.set_links("https://example.org/[1-3]");
        add.action("add.start").unwrap();
        add.reply("job.add", &json!({"accepted":true}));
        add.action("add.next").unwrap();
        add.failed("job.add", "lost reply", true);
        assert!(add.action("add.next").is_none());
        add.update_jobs(&[]);
        assert!(add.action("add.later").is_none());
        add.reply("jobs.snapshot", &json!({"jobs":[]}));
        assert_eq!(
            add.action("add.start").unwrap().1["url"],
            "https://example.org/2"
        );
        add.failed("job.add", "lost reply", true);
        add.update_jobs(&[json!({"id":"2","url":"https://example.org/2"})]);
        assert_eq!(
            add.action("add.start").unwrap().1["url"],
            "https://example.org/3"
        );
    }

    #[test]
    fn keyboard_wraps_and_dispatches_controls_once_without_eating_editor_keys() {
        let mut add = Add::default();
        let check = Target::Control("add.row.0".into());
        let cancel = Target::Control("add.cancel".into());
        add.tab_order = [
            Target::Editor(0),
            check.clone(),
            Target::Editor(DEST),
            cancel.clone(),
        ]
        .into_iter()
        .map(|t| (t, Rect::default()))
        .collect();
        assert_eq!(add.tab_target(false), Some(check));
        assert_eq!(add.tab_target(true), Some(cancel));
        assert!(!add.activate_key(&KeyName::Space, false));
        add.control = Some("add.cancel".into());
        assert_eq!(add.tab_target(false), Some(Target::Editor(0)));
        assert_eq!(add.tab_target(true), Some(Target::Editor(DEST)));
        for key in [KeyName::Enter, KeyName::Space] {
            assert!(add.activate_key(&key, false));
            assert_eq!(add.take_action().as_deref(), Some("add.cancel"));
            assert!(add.activate_key(&key, true));
            assert!(add.take_action().is_none());
        }
    }

    #[test]
    fn bounded_cartesian_ranges_and_ipv6() {
        assert_eq!(
            expand("https://[::1]/[02-01].[a,b]", 4).unwrap(),
            [
                "https://[::1]/02.a",
                "https://[::1]/02.b",
                "https://[::1]/01.a",
                "https://[::1]/01.b"
            ]
        );
        assert_eq!(
            expand("[b-a][9-10]", 4).unwrap(),
            ["b9", "b10", "a9", "a10"]
        );
        for bad in ["[1-2000000000]", "[1-50][1-21]", "[1-", "[A-z]", "[a,,b]"] {
            assert!(expand(bad, LIMIT).is_err());
        }
    }

    #[test]
    fn snapshot_duplicate_and_explicit_queue_contract() {
        let mut add = Add::default();
        add.reply("jobs.snapshot",&json!({
            "jobs":[{"url":"https://EXAMPLE.org/a","state":"completed","id":"old"}],
            "settings":{"defaultQueueId":8,"queues":[{"name":"Night","id":8,"generation":"revision"}]}
        }));
        add.set_links("https://example.org/a");
        assert_eq!(add.existing_id(), Some("old"));
        assert!(add.action("add.start").is_none());
        add.action("add.row.0");
        add.action("add.category");
        add.action("add.remember");
        add.action("add.policy");
        for (i, text) in [
            (NAME, "新しい.zip"),
            (DEST, r"D:\test"),
            (DESCRIPTION, " résumé "),
        ] {
            add.fields[i].field.field_mut().set_text(text);
        }
        let (kind, p) = add.action("add.later").unwrap();
        assert_eq!(kind, "job.add");
        assert_eq!(p["fileName"], "新しい.zip");
        assert_eq!(p["destinationDirectory"], r"D:\test");
        assert_eq!(p["rememberDestination"], true);
        assert_eq!(p["description"], "résumé");
        assert_eq!(p["queueId"], 8);
        assert_eq!(p["expectedQueueGeneration"], "revision");
        assert_eq!(p["requireQueue"], true);
        assert_eq!(p["categoryId"], "compressed");
        assert_eq!(p["startMode"], "later");
        assert_eq!(p["conflictPolicy"], "overwrite");
    }

    #[test]
    fn explicit_only_auth_and_stale_probe() {
        let mut add = Add::default();
        add.set_links("https://example.org/secret");
        add.action("add.auth");
        assert!(add.fields[PASSWORD].field.field().is_secret());
        add.fields[USER].field.field_mut().set_text("Aladdin");
        add.fields[PASSWORD]
            .field
            .field_mut()
            .set_text("open sesame");
        assert!(add.action("add.next").is_none());
        let (kind, p) = add.action("add.check").unwrap();
        assert_eq!(kind, "file.metadata");
        assert_eq!(
            p["headers"]["Authorization"],
            "Basic QWxhZGRpbjpvcGVuIHNlc2FtZQ=="
        );
        add.set_links("https://other.example/file");
        assert!(add.fields[PASSWORD].field.is_empty());
        add.reply("file.metadataResult", &json!({"addRefused":true}));
        let (_, p) = add.action("add.start").unwrap();
        assert_eq!(p["headers"], json!({}));
        assert!(address("https://user:password@example.org/file").is_err());
    }

    #[test]
    fn review_skips_duplicates_and_retries_only_rejected_rows() {
        let mut add = Add::default();
        add.set_links("http://example.org/[01-03]\nhttp://example.org/01");
        add.action("add.row.1");
        let (_, first) = add.action("add.start").unwrap();
        assert!(add.action("add.next").is_none());
        add.reply("job.addResult", &json!({"accepted":true}));
        let (_, last) = add.action("add.next").unwrap();
        assert_eq!(last["url"], "http://example.org/03");
        assert!(last["packageKey"].is_string());
        assert_eq!(last["packageKey"], first["packageKey"]);
        add.reply("job.addResult", &json!({"accepted":false}));
        assert!(!add.complete());
        assert_eq!(add.action("add.start").unwrap().1["url"], last["url"]);
        add.reply("job.addResult", &json!({"accepted":true}));
        assert!(add.complete());
    }

    #[test]
    fn edited_batch_keeps_accepted_keys_and_waits_for_direct_reconciliation() {
        let mut add = Add::default();
        add.set_links("https://example.org/[1-2]?sig=A");
        add.action("add.start").unwrap();
        add.reply("job.addResult", &json!({"accepted":true}));
        add.action("add.next").unwrap();
        add.failed("job.add", "lost reply", true);
        add.set_links("");
        add.update_jobs(&[]);
        add.set_links("https://example.org/2?sig=A");
        assert!(add.action("add.next").is_none());
        assert!(add.action("add.start").is_none());
        add.set_links("https://EXAMPLE.org:443/1?sig=A\nhttps://example.org/1?sig=a");
        assert!(add.action("add.later").is_none());
        add.reply("jobs.snapshot", &json!({"jobs":[]}));
        assert!(add.rows[0].accepted && !add.rows[0].selected);
        assert_eq!(
            add.action("add.start").unwrap().1["url"],
            "https://example.org/1?sig=a"
        );
    }

    #[test]
    fn unconfirmed_route_survives_invalid_edit_and_repasting_multiple_copies() {
        let mut add = Add::default();
        add.set_provider_configured(true);
        add.set_route_capabilities(&json!({"capabilities":["remoteOrdinaryWeb"]}));
        add.set_links("https://example.org/file");
        add.rows[0].via = Route::TorBoxWeb;
        assert_eq!(add.action("add.start").unwrap().0, "remote.add");
        add.failed("remote.add", "lost reply", true);
        add.set_links("https://example.org/[1-9999]");
        assert!(add.rows.is_empty());
        add.reply("jobs.snapshot", &json!({"jobs":[]}));
        add.set_links("https://EXAMPLE.org:443/file\nhttps://example.org/file");
        assert_eq!(add.rows.len(), 2);
        assert!(
            add.rows
                .iter()
                .all(|r| r.via == Route::Unconfirmed && !r.selected)
        );
        assert!(add.action("add.start").is_none());
        assert!(add.action("add.later").is_none());
    }
}
