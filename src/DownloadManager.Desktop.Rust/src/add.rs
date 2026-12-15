//! Direct HTTP Smart Add. The shell owns the modal, command transport and reply correlation.
use mdshared_ui::{
    controls::field::{self, FramedField},
    gfx::{Face, Painter, Rect},
    host::{Cx, Event},
    keys::KeyName,
    textarea::{Area, AreaColors, Outcome, TabKey, TextArea},
    textfield::{FieldColors, FieldInput, FieldOutcome},
    theme::{DARK, LIGHT, Palette},
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    time::{Duration, Instant},
};
use uuid::Uuid;

const LIMIT: usize = 1000;
const POLICIES: [&str; 3] = ["rename", "overwrite", "fail"];
const DEST: usize = 1;
const NAME: usize = 2;
const DESCRIPTION: usize = 3;
const USER: usize = 4;
const PASSWORD: usize = 5;

struct Editor {
    field: FramedField,
    input: FieldInput,
    bounds: Rect,
}

impl Editor {
    fn new(index: usize) -> Self {
        let mut field = FramedField::new();
        field.set_escape_clears(false);
        if index == PASSWORD {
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
    url: String,
    key: String,
    label: String,
    problem: Option<&'static str>,
    duplicate: bool,
    selected: bool,
    excluded: bool,
    allow_duplicate: bool,
    accepted: bool,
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
    name: String,
    generation: Option<String>,
}

struct Submission {
    stopping: bool,
    remaining: VecDeque<usize>,
    current: Option<usize>,
    later: bool,
    package: Option<String>,
    failed: usize,
}

pub struct Add {
    links: TextArea,
    area: Area,
    fields: [Editor; 6],
    focus: usize,
    control: Option<String>,
    tab_order: Vec<(Target, Rect)>,
    pending_action: Option<String>,
    caret: Option<Rect>,
    rows: Vec<Row>,
    page: usize,
    existing: HashMap<String, String>,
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
    ]
    .into_iter()
    .map(|name| (name.to_ascii_lowercase(), name.to_owned()))
    .collect()
}

impl Default for Add {
    fn default() -> Self {
        Self {
            links: TextArea::new()
                .tab_key(TabKey::MoveFocus)
                .placeholder("Paste HTTP or HTTPS links, one per line. Try file-[01-24].zip"),
            area: Area::new(Rect::default(), Face::Mono, 12., 1.),
            fields: std::array::from_fn(Editor::new),
            focus: 0,
            control: None,
            tab_order: vec![],
            pending_action: None,
            caret: None,
            rows: vec![],
            page: 0,
            existing: HashMap::new(),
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

// A conservative input guard. The Host still applies its own URL and network policies.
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
        if self.submission.is_some() || self.picking {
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
                if !focused && e.bounds.w == 0. {
                    continue;
                }
                let result = e.field.on_event(cx, &mut e.input, e.bounds, focused, event);
                if result == FieldOutcome::Focus {
                    self.focus(cx, Target::Editor(i));
                }
                if result == FieldOutcome::Edited {
                    self.notice.clear();
                    if i >= USER {
                        self.invalidate();
                    }
                    cx.request_redraw_all();
                }
                if result.taken() {
                    return true;
                }
            }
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
        self.picking
    }
    pub fn focus_id(&self) -> &str {
        self.control.as_deref().unwrap_or("add.links")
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
        if self.submission.is_none() {
            self.links.set_text(text);
            self.changed();
            // The shell may prefill without a subsequent keystroke or wake.
            if self.due.is_some() {
                self.due = Some(Instant::now());
            }
        }
    }
    fn value(&self, i: usize) -> Option<&str> {
        let text = self.fields[i].field.text().trim();
        (!text.is_empty()).then_some(text)
    }
    fn single(&self) -> bool {
        self.rows.len() == 1 && self.rows[0].problem.is_none()
    }
    fn can_auth(&self) -> bool {
        self.single()
            && self.rows[0]
                .url
                .get(..8)
                .is_some_and(|s| s.eq_ignore_ascii_case("https://"))
    }
    fn invalidate(&mut self) {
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
        self.invalidate();
        self.forget_auth();
        self.page = 0;
        self.rows.clear();
        let mut seen = HashSet::new();
        let mut bytes = 0;
        for (index, line) in self.links.text().lines().enumerate() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let urls = match expand(line, LIMIT - self.rows.len()) {
                Ok(urls) => urls,
                Err(reason) => {
                    self.rows.clear();
                    self.notice = format!("Line {}: {reason} (limit {LIMIT}).", index + 1);
                    return;
                }
            };
            for url in urls {
                bytes += url.len();
                if bytes > 4 * 1024 * 1024 {
                    self.rows.clear();
                    self.notice = "Expanded links exceed 4 MB.".into();
                    return;
                }
                let key = url_key(&url);
                let duplicate = !seen.insert(key.clone()) || self.existing.contains_key(&key);
                let (label, problem) = match address(&url) {
                    Ok((host, "")) => (format!("{host} · No file path"), None),
                    Ok((host, file)) => (format!("{file} · {host}"), None),
                    Err(reason) => (format!("Line {}: {reason}", index + 1), Some(reason)),
                };
                self.rows.push(Row {
                    url,
                    key,
                    label,
                    problem,
                    duplicate,
                    selected: problem.is_none() && !(duplicate && self.skip),
                    excluded: false,
                    allow_duplicate: false,
                    accepted: false,
                });
            }
        }
        if self.single() && self.rows[0].selected {
            self.due = Some(Instant::now() + Duration::from_millis(550));
        }
    }
    fn credentials_valid(&self) -> bool {
        let user = self.fields[USER].field.text();
        self.can_auth()
            && !user.trim().is_empty()
            && !user.contains(':')
            && !self.fields[PASSWORD].field.is_empty()
    }
    fn headers(&self) -> Option<Value> {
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
        let Some(headers) = self.headers() else {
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
                && row.problem.is_none()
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
        batch.remaining.retain(|&i| self.rows[i].selected);
        if batch.current.is_some() || !batch.remaining.is_empty() {
            return;
        }
        let failed = batch.failed;
        self.submission = None;
        self.complete = failed == 0 && self.rows.iter().all(|r| r.problem.is_none());
        self.notice = if failed > 0 {
            format!("{failed} not added. Review the selected links and retry.")
        } else if self.complete {
            "Added to downloads.".into()
        } else {
            "Selected links added. Unsupported lines were skipped.".into()
        };
        self.forget_auth();
    }
    /// Transport diagnostics may contain private URLs or headers; present a local message.
    pub fn failed(&mut self, kind: &str, _message: &str, uncertain: bool) {
        match kind {
            "file.metadata" | "file.metadataResult" => {
                if self.probe.take() == Some(self.revision) {
                    self.preview = "File check failed. Check again or try downloading.".into();
                }
            }
            "host.pickFolder" | "host.folderPicked" => {
                self.picking = false;
                self.notice = "Folder picker unavailable. Enter the destination directly.".into();
            }
            "job.add" | "job.addResult" => {
                let Some(batch) = self.submission.take() else {
                    return;
                };
                self.complete = false;
                if uncertain && let Some(index) = batch.current {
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
        let batch = self.submission.as_mut()?;
        if batch.current.is_some() {
            return None;
        }
        let index = batch.remaining.pop_front()?;
        batch.current = Some(index);
        let later = batch.later;
        let package = batch.package.clone();
        let queue = self.queues.get(self.queue);
        let multiple = self.rows.len() > 1;
        Some((
            "job.add".into(),
            json!({
                "url":self.rows[index].url,"source":if multiple {"batch"} else {"api"},
                "startMode":if later {"later"} else {"now"},
                "destinationDirectory":self.value(DEST),"rememberDestination":self.remember,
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
    pub fn action(&mut self, id: &str) -> Option<(String, Value)> {
        if id == "add.next" {
            if self.submission.is_some() {
                return self.next();
            }
            if self.due.is_some_and(|t| Instant::now() >= t)
                && self.probe.is_none()
                && !self.auth
                && self.single()
                && self.rows[0].selected
                && !self.picking
            {
                return self.check();
            }
            return None;
        }
        if self.submission.is_some() || self.picking {
            return None;
        }
        match id {
            "add.check" => return self.check(),
            "add.browse" => {
                self.picking = true;
                return Some((
                    "host.pickFolder".into(),
                    json!({"initialPath":self.value(DEST)}),
                ));
            }
            "add.auth" if self.can_auth() => {
                self.invalidate();
                if self.auth {
                    self.forget_auth();
                } else {
                    self.auth = true;
                }
            }
            "add.category" => self.category = (self.category + 1) % self.categories.len(),
            "add.queue" if !self.queues.is_empty() => {
                self.queue = (self.queue + 1) % self.queues.len()
            }
            "add.policy" => self.policy = (self.policy + 1) % POLICIES.len(),
            "add.remember" => self.remember = !self.remember,
            "add.package" => self.package = !self.package,
            "add.skip" => {
                self.skip = !self.skip;
                for row in &mut self.rows {
                    if row.duplicate && !row.accepted && row.problem.is_none() {
                        row.allow_duplicate = false;
                        row.selected = !self.skip && !row.excluded;
                    }
                }
            }
            "add.prev" => self.page = self.page.saturating_sub(1),
            "add.more" if (self.page + 1) * 4 < self.rows.len() => self.page += 1,
            "add.start" | "add.later" => {
                if self.refused
                    || self.probe == Some(self.revision)
                    || self.complete
                    || self.uncertain.is_some()
                {
                    return None;
                }
                if self.auth && !self.credentials_valid() {
                    self.notice = "Enter a user name without a colon and a password.".into();
                    return None;
                }
                let remaining: VecDeque<_> = self
                    .rows
                    .iter()
                    .enumerate()
                    .filter(|(_, r)| r.selected && !r.accepted && r.problem.is_none())
                    .map(|(i, _)| i)
                    .collect();
                if remaining.is_empty() {
                    self.notice = "Select a link to download.".into();
                    return None;
                }
                self.due = None;
                self.notice.clear();
                self.submission = Some(Submission {
                    stopping: false,
                    package: (remaining.len() > 1 && self.package)
                        .then(|| Uuid::new_v4().to_string()),
                    remaining,
                    current: None,
                    later: id == "add.later",
                    failed: 0,
                });
                return self.next();
            }
            _ => {
                if let Some(index) = id
                    .strip_prefix("add.row.")
                    .and_then(|s| s.parse::<usize>().ok())
                    && let Some(row) = self.rows.get_mut(index)
                    && row.problem.is_none()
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
            "jobs.snapshot" | "settings.result" | "settings.changed"
                if self.submission.is_none() =>
            {
                let settings = payload.get("settings").unwrap_or(payload);
                if let Some(queues) = settings["queues"].as_array() {
                    self.queues = queues
                        .iter()
                        .filter_map(|q| {
                            Some(Queue {
                                id: q["id"].as_i64()?,
                                name: q["name"].as_str()?.into(),
                                generation: q["generation"].as_str().map(str::to_owned),
                            })
                        })
                        .collect();
                    self.queue = self
                        .queues
                        .iter()
                        .position(|q| Some(q.id) == settings["defaultQueueId"].as_i64())
                        .unwrap_or(0);
                }
                if let Some(custom) = settings["customCategories"].as_array() {
                    self.categories = categories();
                    self.categories.extend(custom.iter().filter_map(|c| {
                        Some((c["id"].as_str()?.to_owned(), c["name"].as_str()?.to_owned()))
                    }));
                    self.category = 0;
                }
            }
            "host.folderPicked" | "host.pickFolder" if self.picking => {
                self.picking = false;
                if payload["ok"] == true
                    && let Some(path) = payload["path"].as_str()
                {
                    self.fields[DEST].field.field_mut().set_text(path);
                } else if payload["cancelled"] != true {
                    self.notice =
                        "Folder picker unavailable. Enter the destination directly.".into();
                }
            }
            "file.metadataResult" | "file.metadata" => {
                if self.probe.take() != Some(self.revision) {
                    return;
                }
                self.refused = payload["addRefused"] == true;
                self.preview = if self.refused {
                    "The Host refused this address.".into()
                } else if payload["ok"] == true {
                    let name = payload["fileName"].as_str().unwrap_or("File available");
                    match payload["totalBytes"].as_u64() {
                        Some(n) => format!("{name} · {n} bytes"),
                        None => name.to_owned(),
                    }
                } else {
                    "Preview unavailable. You can still try downloading.".into()
                };
            }
            "job.addResult" | "job.add" => {
                let Some(batch) = self.submission.as_mut() else {
                    return;
                };
                let Some(i) = batch.current.take() else {
                    return;
                };
                if payload["accepted"] == true {
                    self.rows[i].accepted = true;
                    self.rows[i].selected = false;
                    self.existing.insert(
                        self.rows[i].key.clone(),
                        payload["job"]["id"].as_str().unwrap_or_default().to_owned(),
                    );
                } else {
                    batch.failed += 1;
                }
                self.finish_if_done();
            }
            "error" => {
                self.failed("job.add", "", true);
                self.probe = None;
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
            self.p.rbox(r, 5., pal.accent);
        } else {
            self.p
                .frame(r, 5., if enabled { pal.field } else { pal.pane }, pal.line);
        }
        let clip = self.p.clip(r.inset(3.));
        self.p.text_center(Face::Ui, 12., r, text, ink);
        self.p.restore(clip);
        if enabled {
            (self.hit)(r, id);
            self.order.push((Target::Control(id.to_owned()), r));
        }
    }
    fn check(&mut self, r: Rect, id: &str, text: &str, on: bool) {
        let b = Rect::new(r.x, r.cy() - 7., 14., 14.);
        if on {
            self.p.rbox(b, 3., self.pal.accent);
            self.p
                .text_center(Face::Semibold, 12., b, "✓", self.pal.on_accent);
        } else {
            self.p.frame(b, 3., self.pal.field, self.pal.faint);
        }
        self.p.text(
            Face::Ui,
            12.,
            r.x + 21.,
            r.cy(),
            text,
            self.pal.text,
            r.w - 24.,
        );
        if !self.busy && !id.is_empty() {
            (self.hit)(r, id);
            self.order.push((Target::Control(id.to_owned()), r));
        }
    }
    fn frame(&mut self, r: Rect, focused: bool) {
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

pub fn draw(
    p: &mut Painter<'_>,
    bounds: Rect,
    state: &mut Add,
    dark: bool,
    hit: &mut dyn FnMut(Rect, &str),
) {
    let pal = if dark { DARK } else { LIGHT };
    let busy = state.submission.is_some() || state.picking;
    let mut ui = Form {
        p,
        pal,
        hit,
        busy,
        order: Vec::new(),
    };
    let width = bounds.w.min(700.);
    let height = bounds.h.min(538.);
    let panel = Rect::new(
        bounds.cx() - width / 2.,
        bounds.cy() - height / 2.,
        width,
        height,
    );
    let x = panel.x + 20.;
    let w = width - 40.;
    let half = (w - 10.) / 2.;
    let y = panel.y;
    let row = |top, h| Rect::new(x, y + top, w, h);
    ui.p.shadow(panel, 10., dark);
    ui.p.frame(panel, 10., pal.popup, pal.popup_line);
    ui.p.text(
        Face::Semibold,
        16.,
        x,
        y + 24.,
        "Add anything — URLs and numbered ranges",
        pal.text,
        w,
    );
    state.caret = None;
    for e in &mut state.fields {
        e.bounds = Rect::default();
    }
    let multi = state.rows.len() > 1;
    let first = state.page * 4;
    let focused = state.control.is_none() && state.focus == 0 && !busy;
    let box_rect = row(46., (height - 436.).clamp(40., 102.));
    if !busy {
        ui.order.push((Target::Editor(0), box_rect));
    }
    ui.frame(box_rect, focused);
    state.area = Area::new(box_rect.inset(6.), Face::Mono, 12., ui.p.scale);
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
    let top = box_rect.bottom() + 10.;
    let section = |dy, h| Rect::new(x, top + dy, w, h);
    let card = section(0., 124.);
    ui.p.frame(card, 6., pal.pane, pal.line);
    if multi {
        for (i, item) in state.rows.iter().enumerate().skip(first).take(4) {
            let r = Rect::new(x + 10., top + 4. + (i - first) as f32 * 23., w - 20., 23.);
            let id = format!("add.row.{i}");
            let kind = if item.accepted {
                "Added"
            } else if item.problem.is_some() {
                "Unsupported"
            } else if item.duplicate {
                "Duplicate"
            } else {
                "Ordinary link · This PC"
            };
            ui.check(
                Rect::new(r.x, r.y, r.w - 146., r.h),
                if item.problem.is_none() && !item.accepted {
                    &id
                } else {
                    ""
                },
                &item.label,
                item.selected,
            );
            ui.label(Rect::new(r.right() - 140., r.y, 140., r.h), kind);
        }
        ui.check(
            Rect::new(x + 10., top + 98., half, 23.),
            "add.package",
            "Keep as one package",
            state.package,
        );
        if state.rows.len() > 4 {
            ui.label(
                Rect::new(x + w - 180., top + 98., 110., 22.),
                &format!(
                    "{}–{} of {}",
                    first + 1,
                    (first + 4).min(state.rows.len()),
                    state.rows.len()
                ),
            );
            if first > 0 {
                ui.button(
                    Rect::new(x + w - 66., top + 98., 26., 22.),
                    "add.prev",
                    "‹",
                    false,
                );
            }
            if first + 4 < state.rows.len() {
                ui.button(
                    Rect::new(x + w - 36., top + 98., 26., 22.),
                    "add.more",
                    "›",
                    false,
                );
            }
        }
    } else {
        if let Some(item) = state.rows.first() {
            let label = if item.duplicate {
                format!("Already in list · {}", item.label)
            } else {
                item.label.clone()
            };
            if item.problem.is_some() {
                ui.label(card.inset(12.), &label);
            } else {
                ui.check(
                    Rect::new(x + 12., top + 5., w - 140., 24.),
                    "add.row.0",
                    &label,
                    item.selected,
                );
                ui.label(
                    Rect::new(x + w - 125., top + 5., 120., 24.),
                    "Ordinary link · This PC",
                );
                let checking = state.probe == Some(state.revision);
                ui.label(
                    Rect::new(x + 12., top + 32., w - 144., 27.),
                    if checking {
                        "Checking file information…"
                    } else if state.preview.is_empty() {
                        "Check the file name and size before adding."
                    } else {
                        &state.preview
                    },
                );
                ui.button(
                    Rect::new(x + w - 118., top + 32., 106., 27.),
                    if state.probe.is_none() {
                        "add.check"
                    } else {
                        ""
                    },
                    "Check again",
                    false,
                );
            }
        } else {
            ui.label(
                Rect::new(x + 12., top + 7., w - 24., 30.),
                "Enter a direct link, paste a list or expand a range such as [01-24].",
            );
        }
        if state.can_auth() {
            ui.check(
                Rect::new(x + 12., top + 62., w - 24., 22.),
                "add.auth",
                "Use HTTP Basic authentication for this HTTPS address",
                state.auth,
            );
        }
        if state.auth {
            let third = (w - 36.) / 3.;
            ui.editor(
                state,
                NAME,
                Rect::new(x + 10., top + 85., third, 32.),
                "File name (optional)",
            );
            ui.editor(
                state,
                USER,
                Rect::new(x + 18. + third, top + 85., third, 32.),
                "User name",
            );
            ui.editor(
                state,
                PASSWORD,
                Rect::new(x + 26. + 2. * third, top + 85., third, 32.),
                "Password",
            );
        } else {
            ui.editor(
                state,
                NAME,
                Rect::new(x + 10., top + 85., w - 20., 32.),
                "File name (optional)",
            );
        }
    }
    ui.label(section(129., 20.), "Destination folder");
    ui.editor(
        state,
        DEST,
        Rect::new(x, top + 150., w - 98., 32.),
        "Automatic · use Host folder settings",
    );
    ui.button(
        Rect::new(x + w - 90., top + 150., 90., 32.),
        "add.browse",
        "Browse…",
        false,
    );
    ui.editor(
        state,
        DESCRIPTION,
        section(190., 32.),
        "Description (optional)",
    );
    let third = (w - 16.) / 3.;
    for (i, (title, id, value)) in [
        (
            "Category",
            "add.category",
            state.categories[state.category].1.as_str(),
        ),
        (
            "Queue",
            if state.queues.len() > 1 {
                "add.queue"
            } else {
                ""
            },
            state
                .queues
                .get(state.queue)
                .map_or("Default queue", |q| q.name.as_str()),
        ),
        (
            "If a file exists",
            "add.policy",
            [
                "Rename the new file",
                "Overwrite existing file",
                "Fail the new download",
            ][state.policy],
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let left = x + i as f32 * (third + 8.);
        ui.label(Rect::new(left, top + 228., third, 20.), title);
        if id.is_empty() {
            ui.label(Rect::new(left, top + 249., third, 30.), value);
        } else {
            ui.button(
                Rect::new(left, top + 249., third, 30.),
                id,
                &format!("{value}  ›"),
                false,
            );
        }
    }
    ui.check(
        Rect::new(x, top + 285., half, 24.),
        "add.skip",
        if state.rows.iter().any(|r| r.allow_duplicate) {
            "Skip other URLs already in the list"
        } else {
            "Skip URLs already in the list"
        },
        state.skip,
    );
    ui.check(
        Rect::new(x + half + 10., top + 285., half, 24.),
        "add.remember",
        "Use this folder next time too",
        state.remember,
    );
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
    } else if !state.notice.is_empty() {
        state.notice.clone()
    } else if state.single() && state.rows[0].duplicate && !state.rows[0].selected {
        "Already in the list. Select the link to download again.".into()
    } else {
        format!("{selected} selected · Direct HTTP and HTTPS only")
    };
    ui.label(section(310., 23.), &status);
    let footer = top + 338.;
    let button_width = ((w - 16.) / 3.).min(132.);
    let right = x + w;
    let ok = selected > 0
        && !state.refused
        && state.probe != Some(state.revision)
        && state.uncertain.is_none()
        && !state.complete;
    let start = if multi {
        format!("Start all {selected}")
    } else if state.single() && state.rows[0].duplicate {
        "Download again".into()
    } else {
        "Start now".into()
    };
    ui.button(
        Rect::new(right - 3. * button_width - 16., footer, button_width, 32.),
        if ok { "add.start" } else { "" },
        &start,
        true,
    );
    ui.button(
        Rect::new(right - 2. * button_width - 8., footer, button_width, 32.),
        if ok { "add.later" } else { "" },
        "Queue for later",
        false,
    );
    ui.button(
        Rect::new(right - button_width, footer, button_width, 32.),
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
            let r = rect.inset(-2.);
            for edge in [
                Rect::new(r.x, r.y, r.w, 1.5),
                Rect::new(r.x, r.bottom() - 1.5, r.w, 1.5),
                Rect::new(r.x, r.y, 1.5, r.h),
                Rect::new(r.right() - 1.5, r.y, 1.5, r.h),
            ] {
                ui.p.fill(edge, pal.accent);
            }
        } else if !busy {
            state.control = None;
            state.focus = 0;
        }
    } else if state.focus == 0 {
        state.links.draw_menu(ui.p, &pal, bounds);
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
}
