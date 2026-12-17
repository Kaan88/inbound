//! Download dialogs. The shell correlates replies and drains take_action
//! after keyboard events. A changed job.refreshUrl belongs on the slow connection.
use crate::field_input::FieldInput;
use mdshared_ui::{
    controls::field::{self, FramedField},
    gfx::{Face, Painter, Path, Rect},
    host::{Cx, Event},
    keys::KeyName,
    platform,
    textarea::{Area, AreaColors, Outcome, TabKey, TextArea},
    textfield::{FieldColors, FieldOutcome},
    theme::{DARK, LIGHT, Palette},
};
use serde_json::{Value, json};
mod package;
mod scope;
use package::Package;
use scope::Scope;

type Request = (String, Value);
const PROGRAMS: [&str; 3] = [
    "Use global program",
    "No completion program",
    "Run a program",
];
const ACTIONS: [(&str, &str); 5] = [
    ("none", "No computer action"),
    ("exit", "Exit application"),
    ("shutdown", "Shut down"),
    ("restart", "Restart"),
    ("logoff", "Log off"),
];
const FIELD: &str = "properties.input";
const DESC: &str = "properties.description";
const CANCEL: &str = "properties.cancel";

#[derive(Default, PartialEq, Eq, Clone, Copy)]
enum Page {
    #[default]
    Closed,
    Edit,
    Refresh,
    Complete,
    Package,
    Delete,
}

#[derive(Default)]
struct Form {
    categories: Vec<(String, String)>,
    original: usize,
    category: usize,
    program: usize,
    system: usize,
    open_file: bool,
    force: bool,
    direct: bool,
}

pub struct Properties {
    page: Page,
    // Frozen when opened: confirmation and the Host guard must describe the same file.
    job: Value,
    package: Option<Package>,
    scope: Scope,
    settings: Value,
    groups: Vec<Value>,
    form: Form,
    description: TextArea,
    description_menu_bar: crate::menu_bar::MenuBar,
    area: Area,
    field: FramedField,
    input: FieldInput,
    rect: Rect,
    focus: String,
    order: Vec<(String, Rect)>,
    menu: Option<&'static str>,
    menu_start: usize,
    scroll: f32,
    max_scroll: f32,
    scrollbar: crate::scrollbar::Bar,
    view: Rect,
    caret: Option<Rect>,
    pending: Option<&'static str>,
    key_action: Option<String>,
    notice: String,
}

impl Default for Properties {
    fn default() -> Self {
        let mut field = FramedField::new().with_undo();
        field.set_escape_clears(false);
        Self {
            page: Page::Closed,
            job: Value::Null,
            package: None,
            scope: Scope::default(),
            settings: Value::Null,
            groups: vec![],
            form: Form::default(),
            description: TextArea::new().tab_key(TabKey::MoveFocus),
            description_menu_bar: Default::default(),
            area: Area::new(Rect::default(), Face::Ui, 12., 1.),
            field,
            input: FieldInput::new(),
            rect: Rect::default(),
            focus: String::new(),
            order: vec![],
            menu: None,
            menu_start: 0,
            scroll: 0.,
            max_scroll: 0.,
            scrollbar: Default::default(),
            view: Rect::default(),
            caret: None,
            pending: None,
            key_action: None,
            notice: String::new(),
        }
    }
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or_default()
}

fn site(url: &str) -> &str {
    let auth = url
        .trim()
        .split_once("://")
        .map_or("", |(_, rest)| rest)
        .split(['/', '?', '#', '\\'])
        .next()
        .unwrap_or_default()
        .rsplit('@')
        .next()
        .unwrap_or_default();
    if auth.starts_with('[') {
        auth.split(']')
            .next()
            .unwrap_or_default()
            .trim_start_matches('[')
    } else {
        auth.split(':').next().unwrap_or_default()
    }
}

fn hidden(job: &Value) -> bool {
    let url = text(job, "url");
    let host = site(url).trim_end_matches('.').to_ascii_lowercase();
    job["addressHidden"] == true
        || host == "torbox.app"
        || host.ends_with(".torbox.app")
        || host.split('.').any(|s| s == "tb-cdn")
        || host.contains('%')
}

fn provider(job: &Value) -> bool {
    job["isRemote"] == true
        || !job["remoteSource"].is_null()
        || text(job, "url")
            .get(..9)
            .is_some_and(|s| s.eq_ignore_ascii_case("remote://"))
}

fn address(job: &Value) -> (&'static str, String) {
    if provider(job) {
        return ("Provider", text(job, "remoteProvider").into());
    }
    if !job["torrent"].is_null() {
        return ("Info hash", text(&job["torrent"], "infoHash").into());
    }
    let url = text(job, "url");
    if hidden(job) {
        let host = site(url);
        (
            "Site",
            if host.is_empty() || host.contains('%') {
                "A direct link"
            } else {
                host
            }
            .into(),
        )
    } else {
        ("Address", url.into())
    }
}

fn bytes(mut n: f64) -> String {
    for unit in ["B", "KB", "MB", "GB", "TB", "PB", "EB"] {
        if n < 1024. || unit == "EB" {
            return if n >= 100. || n.fract() < 0.05 {
                format!("{n:.0} {unit}")
            } else {
                format!("{n:.1} {unit}")
            };
        }
        n /= 1024.;
    }
    unreachable!()
}

// DateTimeOffset timestamps can straddle midnight or a DST change.
fn seconds(s: &str) -> Option<f64> {
    let part = |a, b| s.get(a..b)?.parse::<i64>().ok();
    let year = part(0, 4)?;
    let month = part(5, 7)?;
    let y = year - i64::from(month <= 2);
    let m = if month <= 2 { month + 9 } else { month - 3 };
    let days = 365 * y + y / 4 - y / 100 + y / 400 + (153 * m + 2) / 5 + part(8, 10)?;
    let rest = s.get(17..)?;
    let end = rest.find(['Z', '+', '-']).unwrap_or(rest.len());
    let offset = match rest.as_bytes().get(end) {
        Some(sign @ (b'+' | b'-')) => {
            (part(18 + end, 20 + end)? * 60 + part(21 + end, 23 + end)?)
                * if *sign == b'-' { -1 } else { 1 }
        }
        _ => 0,
    };
    Some(
        ((days * 1440 + part(11, 13)? * 60 + part(14, 16)? - offset) * 60) as f64
            + rest[..end].parse::<f64>().ok()?,
    )
}

fn metrics(job: &Value) -> [(&'static str, String); 4] {
    let size = job["totalBytes"]
        .as_f64()
        .or_else(|| job["receivedBytes"].as_f64());
    let elapsed = seconds(text(job, "completedAt"))
        .zip(seconds(text(job, "startedAt")))
        .map(|(end, start)| end - start)
        .filter(|s| *s > 0.);
    let took = elapsed.map(|s| match s.round() as u64 {
        0 => "<1s".into(),
        n @ 1..=59 => format!("{n}s"),
        n @ 60..=3599 => format!("{}m {}s", n / 60, n % 60),
        n => format!("{}h {}m", n / 3600, n / 60 % 60),
    });
    let rate = elapsed
        .zip(size)
        .filter(|(_, n)| *n > 0.)
        .map(|(s, n)| format!("{}/s", bytes(n / s)));
    let (label, count) = if job["torrent"].is_object() {
        ("Files", &job["torrent"]["fileCount"])
    } else {
        ("Connections", &job["requestedConnections"])
    };
    [
        ("Size", size.map(bytes).unwrap_or("—".into())),
        ("Took", took.unwrap_or("—".into())),
        ("Average speed", rate.unwrap_or("—".into())),
        (
            label,
            count
                .as_u64()
                .filter(|n| *n > 0)
                .map_or("—".into(), |n| n.to_string()),
        ),
    ]
}

impl Properties {
    pub fn visible(&self) -> bool {
        self.page != Page::Closed
    }
    pub fn caret(&self) -> Option<Rect> {
        self.caret
    }
    pub fn take_action(&mut self) -> Option<String> {
        self.key_action.take()
    }

    pub fn open(&mut self, id: &str, job: &Value, settings: &Value) -> Option<Request> {
        self.open_for(id, job, settings, &Value::Null)
    }

    pub fn open_for(
        &mut self,
        id: &str,
        job: &Value,
        settings: &Value,
        hello: &Value,
    ) -> Option<Request> {
        let page = match id {
            "properties" => Page::Edit,
            "completion" if job["state"] == "completed" => Page::Complete,
            "refreshUrl" if !provider(job) && job["torrent"].is_null() => Page::Refresh,
            _ => return None,
        };
        if text(job, "id").is_empty() || self.visible() {
            return None;
        }
        *self = Self {
            page,
            job: job.clone(),
            scope: Scope::new(hello, settings),
            settings: settings.clone(),
            groups: settings["downloadGroups"]
                .as_array()
                .cloned()
                .unwrap_or_default(),
            ..Self::default()
        };
        self.focus = match page {
            Page::Edit => CANCEL,
            Page::Refresh => FIELD,
            // Automatic completion can arrive between key events. Opening
            // the downloaded file always requires an explicit choice.
            _ => CANCEL,
        }
        .into();
        if page == Page::Refresh && !hidden(job) {
            self.field.field_mut().set_text(text(job, "url"));
        }
        if page == Page::Edit {
            self.description.set_text(text(job, "description"));
            let f = &mut self.form;
            f.categories
                .push(("".into(), "Automatic (file extension)".into()));
            for name in [
                "Compressed",
                "Documents",
                "Music",
                "Programs",
                "Video",
                "Other",
            ] {
                f.categories.push((name.to_ascii_lowercase(), name.into()));
            }
            for cat in settings["customCategories"]
                .as_array()
                .into_iter()
                .flatten()
            {
                f.categories
                    .push((text(cat, "id").into(), text(cat, "name").into()));
            }
            if job["categoryIsAutomatic"] == false {
                f.original = f
                    .categories
                    .iter()
                    .position(|(id, _)| id == text(job, "categoryId"))
                    .unwrap_or(0);
                f.category = f.original;
            }
            let opt = &job["completionOptions"];
            f.program = match opt["programPath"].as_str() {
                None => 0,
                Some("") => 1,
                Some(path) => {
                    self.field.field_mut().set_text(path);
                    2
                }
            };
            f.system = ACTIONS
                .iter()
                .position(|(id, _)| id.eq_ignore_ascii_case(text(opt, "systemAction")))
                .unwrap_or(0);
            f.force = opt["forceSystemAction"] == true && f.system >= 2;
            f.open_file = opt["openFile"] == true;
        }
        None
    }

    fn can_open(&self) -> bool {
        !self.scope.managed
            && self.job["state"] == "completed"
            && self.job["fileRemovedAfterExtraction"] != true
    }
    fn editable(&self) -> bool {
        self.page == Page::Edit && self.job["state"] != "completed"
    }

    fn update(&self) -> Result<Value, &'static str> {
        let f = &self.form;
        let mut body = json!({"jobId":self.job["id"],"description":self.description.text()});
        if f.original != f.category {
            body["categoryId"] = json!(f.categories[f.category].0);
        }
        if self.editable() {
            let original = &self.job["completionOptions"];
            let mut options = if original.is_object() {
                original.clone()
            } else {
                json!({})
            };
            if self.scope.program {
                options["programPath"] = match f.program {
                    0 => Value::Null,
                    1 => json!(""),
                    _ => {
                        let value = self.field.text().trim();
                        self.scope.validate(value)?;
                        json!(value)
                    }
                };
            }
            if self.scope.actions {
                if f.system != 0 && self.settings["allowSystemCompletionActions"] != true {
                    return Err("Allow computer actions in the Scheduler before choosing one.");
                }
                options["openFile"] = json!(f.open_file);
                options["systemAction"] = json!(ACTIONS[f.system].0);
                options["forceSystemAction"] = json!(f.system >= 2 && f.force);
            }
            // A sparse DTO can omit null/false/default fields. Do not turn
            // those defaults into a completion write on a metadata-only edit.
            let changed = options["programPath"] != original["programPath"]
                || (options["openFile"] == true) != (original["openFile"] == true)
                || (options["forceSystemAction"] == true)
                    != (original["forceSystemAction"] == true)
                || options["systemAction"].as_str().unwrap_or("none")
                    != original["systemAction"].as_str().unwrap_or("none");
            if !self.scope.managed || changed {
                body["completionOptions"] = options;
            }
        }
        Ok(body)
    }

    fn send(&mut self, kind: &'static str, body: Value) -> Option<Request> {
        self.pending = Some(kind);
        self.caret = None;
        self.notice.clear();
        Some((kind.into(), body))
    }

    pub fn action(&mut self, id: &str) -> Option<Request> {
        if !self.visible() {
            return None;
        }
        if id == CANCEL {
            if let Some(menu) = self.menu.take() {
                self.focus = menu.into();
                return None;
            }
            if self.page == Page::Delete && self.pending.is_none() {
                self.page = Page::Complete;
                self.notice.clear();
            } else {
                *self = Self::default();
            }
            return None;
        }
        if self.pending.is_some() {
            return None;
        }
        if let Some(menu) = self.menu.take() {
            if let Some(n) = id
                .strip_prefix("properties.pick.")
                .and_then(|s| s.parse::<usize>().ok())
            {
                match menu {
                    "properties.category" if n < self.form.categories.len() => {
                        self.form.category = n
                    }
                    "properties.program" if n < PROGRAMS.len() => self.form.program = n,
                    "properties.system" if n < ACTIONS.len() => {
                        self.form.system = n;
                        if n < 2 {
                            self.form.force = false;
                        }
                    }
                    _ => {}
                }
            }
            self.focus = menu.into();
            return None;
        }
        let job = &self.job;
        let target = json!({"jobId":job["id"]});
        self.notice.clear();
        match (self.page, id) {
            (Page::Package, "properties.folder") if !self.scope.managed => {
                let id = self.package.as_ref()?.target()?;
                return self.send("job.reveal", json!({"jobId":id}));
            }
            (Page::Edit, "properties.save") => match self.update() {
                Ok(body) => return self.send("job.update", body),
                Err(error) => self.notice = error.into(),
            },
            (Page::Edit, "properties.category") => self.menu = Some("properties.category"),
            (Page::Edit, "properties.program") if self.editable() && self.scope.program => {
                self.menu = Some("properties.program")
            }
            (Page::Edit, "properties.system") if self.editable() && self.scope.actions => {
                self.menu = Some("properties.system")
            }
            (Page::Edit, "properties.force")
                if self.editable() && self.scope.actions && self.form.system >= 2 =>
            {
                self.form.force ^= true
            }
            (Page::Edit, "properties.openFile") if self.editable() && self.scope.actions => {
                self.form.open_file ^= true
            }
            (Page::Edit, "properties.browse")
                if self.editable() && !self.scope.managed && self.form.program == 2 =>
            {
                let files = platform::pick_files(
                    None,
                    "Executable",
                    if cfg!(windows) { &["exe"] } else { &["*"] },
                );
                if let [file] = files.as_slice() {
                    self.field.field_mut().set_text(&file.to_string_lossy());
                } else if files.len() > 1 {
                    self.notice = "Choose one executable.".into();
                }
            }
            (Page::Refresh, "properties.direct") => self.form.direct ^= true,
            (Page::Refresh, "properties.refresh") => {
                let input = self.field.text().trim();
                let saved = text(job, "url");
                let url = if input.is_empty() && hidden(job) {
                    saved
                } else {
                    input
                };
                if !url.split_once("://").is_some_and(|(scheme, _)| {
                    scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http")
                }) || site(url).is_empty()
                    || url.contains(char::is_whitespace)
                {
                    self.notice = "Enter a valid HTTP or HTTPS address.".into();
                    return None;
                }
                let body = json!({"jobId":job["id"],"url":url,"explicitDirect":url!=saved && self.form.direct});
                return self.send("job.refreshUrl", body);
            }
            (Page::Complete, "properties.open") if self.can_open() => {
                return self.send("job.open", target);
            }
            (Page::Complete, "properties.folder") if self.can_open() => {
                return self.send("job.reveal", target);
            }
            #[cfg(windows)]
            (Page::Complete, "properties.openWith")
                if self.can_open() && job["torrent"]["fileCount"].as_u64().unwrap_or(0) <= 1 =>
            {
                use windows::{
                    Win32::UI::Shell::{OAIF_EXEC, OPENASINFO, SHOpenWithDialog},
                    core::PCWSTR,
                };
                let file = text(job, "finalFilePath");
                if !std::path::Path::new(file).is_file() {
                    self.notice = "The downloaded file could not be found.".into();
                    return None;
                }
                let wide: Vec<_> = file.encode_utf16().chain([0]).collect();
                let info = OPENASINFO {
                    pcszFile: PCWSTR(wide.as_ptr()),
                    pcszClass: PCWSTR::null(),
                    oaifInFlags: OAIF_EXEC,
                };
                // The UTF-16 buffer lives through the synchronous Windows chooser.
                if let Err(e) = unsafe { SHOpenWithDialog(None, &info) }
                    && e.code().0 != 0x800704c7u32 as i32
                {
                    self.notice = "Could not open the application chooser.".into();
                }
            }
            (Page::Complete, "properties.hide") if !self.scope.managed => {
                let Some(rev) = self.settings["revision"].as_i64() else {
                    self.notice = "Refresh settings first.".into();
                    return None;
                };
                let mut settings = self.settings.clone();
                settings["showCompletionDialog"] = json!(settings["showCompletionDialog"] == false);
                return self.send(
                    "settings.update",
                    json!({"settings":settings,"expectedRevision":rev}),
                );
            }
            (Page::Complete, "properties.delete") if !self.scope.managed => {
                self.page = Page::Delete;
                self.focus = CANCEL.into();
                self.scroll = 0.;
            }
            (Page::Delete, "properties.confirm") if !self.scope.managed => {
                let body = json!({
                    "jobId": job["id"], "jobIds": [job["id"]], "deleteFile": true,
                    "expectedJobs": [{
                        "jobId": job["id"], "fileName": job["fileName"],
                        "finalFilePath": job["finalFilePath"]
                    }]
                });
                return self.send("job.remove", body);
            }
            (Page::Edit | Page::Complete, "properties.copyAddress" | "properties.copyPath") => {
                let value = if id == "properties.copyAddress" {
                    address(job).1
                } else if self.page == Page::Edit && text(job, "finalFilePath").is_empty() {
                    self.saved_to().into()
                } else {
                    text(job, "finalFilePath").into()
                };
                self.notice = if platform::set_clipboard_text(&value) {
                    "Copied."
                } else {
                    "Clipboard unavailable."
                }
                .into();
            }
            _ => {}
        }
        if let Some(menu) = self.menu {
            let selected = match menu {
                "properties.category" => self.form.category,
                "properties.system" => self.form.system,
                _ => self.form.program,
            };
            self.menu_start = selected.saturating_sub(3);
            self.focus = format!("properties.pick.{selected}");
        }
        None
    }

    pub(crate) fn set_groups(&mut self, groups: &[Value]) {
        self.groups = groups.to_vec();
    }

    pub fn reply(&mut self, kind: &str, body: &Value) {
        if kind == "groups.changed" {
            self.set_groups(body.as_array().map(Vec::as_slice).unwrap_or_default());
            return;
        }
        if kind == "settings.changed" && self.page == Page::Complete && body["revision"].is_number()
        {
            self.settings = body.clone();
            return;
        }
        let Some(request) = self.pending else { return };
        let expected = match request {
            "settings.update" => "settings.result",
            "job.open" | "job.reveal" => "host.actionResult",
            _ => "job.actionResult",
        };
        if kind != expected && kind != request && kind != "error" {
            return;
        }
        let target = match &self.package {
            Some(package) => package.target(),
            None => self.job["id"].as_str(),
        };
        if body["job"]["id"].is_string() && body["job"]["id"].as_str() != target {
            return;
        }
        self.pending = None;
        if request == "settings.update" && body["settings"]["revision"].is_number() {
            self.settings = body["settings"].clone();
        }
        if kind == "error" || body["ok"] != true {
            self.notice = body["error"]
                .as_str()
                .or_else(|| body["message"].as_str())
                .unwrap_or("The Host could not complete this request.")
                .into();
        } else if expected == "job.actionResult" {
            *self = Self::default();
        }
    }

    pub fn timer<M: 'static>(&mut self, cx: &mut Cx<'_, M>, name: &str) {
        match self.focus.as_str() {
            DESC => {
                self.description.on_timer(cx, self.area, name);
            }
            FIELD => {
                self.field.on_timer(cx, &mut self.input, self.rect, name);
            }
            _ => (),
        }
    }

    fn focus<M: 'static>(&mut self, cx: &mut Cx<'_, M>, id: String) {
        if self.focus == id {
            return;
        }
        if matches!(self.focus.as_str(), DESC | FIELD) {
            cx.cancel_ime_composition();
        }
        self.change_focus(id);
        cx.request_redraw_all();
    }

    fn change_focus(&mut self, id: String) {
        // The incoming editor already started its drag or opened its menu before requesting focus.
        match self.focus.as_str() {
            DESC => {
                self.description.set_preedit(None);
                self.description.cancel();
                self.description_menu_bar.clear();
            }
            FIELD => {
                self.field.field_mut().set_preedit(None);
                self.field.cancel_press();
                self.input.cancel();
            }
            _ => {}
        }
        self.focus = id;
        self.caret = None;
    }

    fn scroll_event(&mut self, event: &Event) -> bool {
        self.menu.is_none()
            && !self.input.menu_open()
            && !self.description.menu_open()
            && self
                .scrollbar
                .event(event, &mut self.scroll, self.max_scroll, self.view.h)
    }

    pub fn event<M: 'static>(&mut self, cx: &mut Cx<'_, M>, event: &Event) -> bool {
        if !self.visible() {
            return false;
        }
        if self.scroll_event(event) {
            cx.request_redraw_all();
            return true;
        }
        if let Event::Key(k) = event
            && !self.input.menu_open()
            && !self.description.menu_open()
        {
            if k.name == Some(KeyName::Escape) {
                if !k.repeat {
                    self.action(CANCEL);
                    cx.request_redraw_all();
                }
                return true;
            }
            if k.name == Some(KeyName::Tab) && !self.order.is_empty() {
                let n = self.order.len();
                let index = self
                    .order
                    .iter()
                    .position(|(id, _)| id == &self.focus)
                    .unwrap_or(n - 1);
                let (id, r) =
                    self.order[(index + if k.mods.shift { n - 1 } else { 1 }) % n].clone();
                if self.menu.is_none() && r.h > 0. {
                    self.scroll = (self.scroll
                        + (r.bottom() - self.view.bottom()).max(0.)
                        + (r.y - self.view.y).min(0.))
                    .clamp(0., self.max_scroll);
                }
                self.focus(cx, id);
                return true;
            }
            let editor = matches!(self.focus.as_str(), FIELD | DESC);
            if (k.name == Some(KeyName::Enter) && (self.focus != DESC || k.mods.ctrl))
                || (k.name == Some(KeyName::Space) && !editor)
            {
                if !k.repeat {
                    self.key_action = Some(if editor {
                        if self.page == Page::Edit {
                            "properties.save"
                        } else {
                            "properties.refresh"
                        }
                        .into()
                    } else {
                        self.focus.clone()
                    });
                }
                return true;
            }
        }
        if self.pending.is_some() {
            return false;
        }
        if self.menu.is_none() {
            cx.set_ime_focus(self.caret);
            let outside =
                matches!(event,Event::Press{y,..} if *y<self.view.y || *y>=self.view.bottom());
            if self.page == Page::Edit && (!outside || self.description.menu_open()) {
                if let Some(menu) = self.description.menu_mut() {
                    if self.description_menu_bar.event(menu, event) {
                        cx.request_redraw_all();
                        return true;
                    }
                } else {
                    self.description_menu_bar.clear();
                }
                let result = self
                    .description
                    .on_event(cx, self.area, self.focus == DESC, event);
                if result == Outcome::Focus {
                    self.focus(cx, DESC.into());
                }
                if result == Outcome::Edited {
                    self.notice.clear();
                    cx.request_redraw_all();
                }
                if result.taken() {
                    return true;
                }
            }
            if self.rect.w > 0. && (!outside || self.input.menu_open()) {
                let result = self.input.framed_event(
                    cx,
                    &mut self.field,
                    self.rect,
                    self.focus == FIELD,
                    event,
                );
                if result == FieldOutcome::Focus {
                    self.focus(cx, FIELD.into());
                }
                if result == FieldOutcome::Edited {
                    self.notice.clear();
                    self.form.direct = false;
                    cx.request_redraw_all();
                }
                if result.taken() {
                    return true;
                }
            }
        }
        if let Event::Wheel { dy, .. } = event {
            if self.menu.is_some() {
                self.menu_start =
                    self.menu_start
                        .saturating_add_signed(if *dy < 0. { 1 } else { -1 });
            } else {
                self.scroll = (self.scroll - dy).clamp(0., self.max_scroll);
            }
            cx.request_redraw_all();
            return true;
        }
        false
    }
}

fn copy_action(label: &str) -> &'static str {
    match label {
        "Address" | "Site" | "Info hash" => "properties.copyAddress",
        "Saved to" | "Saved as" => "properties.copyPath",
        _ => "",
    }
}

// Bound measurement work for long signed URLs, and split only at UTF-8 boundaries.
fn wrap_at(p: &mut Painter<'_>, value: &str, width: f32) -> usize {
    let ends: Vec<_> = value
        .char_indices()
        .take(256)
        .map(|(i, c)| i + c.len_utf8())
        .collect();
    let fit = ends.partition_point(|&i| p.measure(Face::Mono, 11.5, &value[..i]) <= width - 120.);
    ends.get(fit.saturating_sub(1)).copied().unwrap_or(0)
}

struct Ui<'a, 'p> {
    p: &'a mut Painter<'p>,
    c: Palette,
    hit: &'a mut dyn FnMut(Rect, &str),
    order: Vec<(String, Rect)>,
    focus: &'a str,
    view: Option<Rect>,
    busy: bool,
    menu: Option<&'static str>,
    anchor: Rect,
}

impl Ui<'_, '_> {
    fn target(&mut self, r: Rect, id: &str) {
        if id.is_empty() || self.busy && id != CANCEL {
            return;
        }
        if self.menu == Some(id) {
            self.anchor = r;
        }
        if self.menu.is_some() {
            return;
        }
        self.order.push((
            id.into(),
            if self.view.is_some() {
                r
            } else {
                Rect::default()
            },
        ));
        let mut hit = r;
        if let Some(view) = self.view {
            hit.y = r.y.max(view.y);
            hit.h = r.bottom().min(view.bottom()) - hit.y;
        }
        if hit.h > 0. && hit.w > 0. {
            (self.hit)(hit, id);
        }
        if self.focus == id
            && !matches!(id, CANCEL | "properties.open")
            && crate::feedback::keyboard()
        {
            let c = self.c.accent;
            for x in [r.x, r.right() - 1.] {
                self.p.fill(Rect::new(x, r.y, 1., r.h), c);
            }
            for y in [r.y, r.bottom() - 1.] {
                self.p.fill(Rect::new(r.x, y, r.w, 1.), c);
            }
        }
    }
    fn label(&mut self, r: Rect, s: &str) {
        self.p
            .text(Face::Ui, 12., r.x, r.cy(), s, self.c.muted, r.w);
    }
    fn button(&mut self, r: Rect, id: &str, s: &str, primary: bool) {
        let enabled = !id.is_empty() && (!self.busy || id == CANCEL);
        let c = self.c;
        if enabled
            && self.focus == id
            && matches!(id, CANCEL | "properties.open")
            && crate::feedback::keyboard()
        {
            self.p.rbox(r.inset(-4.), 9., c.accent);
            self.p.rbox(
                r.inset(-2.),
                7.,
                if self.view.is_some() {
                    c.popup
                } else if c.dark {
                    [38; 3]
                } else {
                    c.bar
                },
            );
        }
        let ink = if primary && enabled {
            self.p.rbox(r, 5., c.accent);
            c.on_accent
        } else {
            self.p.frame(r, 5., c.bar, c.line);
            if enabled { c.text } else { c.muted }
        };
        let clip = self.p.clip(r.inset(2.));
        self.p.text_center(Face::Ui, 13., r, s, ink);
        self.p.restore(clip);
        self.target(r, id);
    }
    fn check(&mut self, r: Rect, id: &str, s: &str, on: bool) {
        let b = Rect::new(r.x + 4., r.cy() - 6.5, 13., 13.);
        let c = self.c;
        if on {
            self.p.rbox(b, 3., c.accent);
            self.p.text_center(Face::Semibold, 12., b, "✓", c.on_accent);
        } else {
            self.p.frame(
                b,
                2.,
                if c.dark {
                    if id.is_empty() { [110; 3] } else { [255; 3] }
                } else {
                    c.field
                },
                c.faint,
            );
        }
        self.p.text(
            Face::Ui,
            13.,
            r.x + 26.,
            r.cy(),
            s,
            if id.is_empty() { c.faint } else { c.text },
            r.w - 26.,
        );
        self.target(r, id);
    }
    fn select(&mut self, r: Rect, id: &str, s: &str) {
        self.p.frame(r, 5., self.c.field, self.c.line);
        self.p.text(
            Face::Ui,
            13.,
            r.x + 14.,
            r.cy(),
            s,
            if id.is_empty() {
                self.c.muted
            } else {
                self.c.text
            },
            r.w - 36.,
        );
        let x = r.right() - 9.;
        let y = r.cy();
        let arrow = Path::new()
            .move_to(x - 4., y - 2.)
            .line_to(x, y + 2.)
            .line_to(x + 4., y - 2.);
        self.p.stroke_path(&arrow, 1.6, self.c.text, 1.);
        self.target(r, id);
    }
    fn kv(&mut self, r: Rect, label: &str, value: &str, copy: &str) -> f32 {
        self.label(Rect { w: 74., ..r }, label);
        let mono = !copy.is_empty();
        let split = if mono {
            wrap_at(self.p, value, r.w)
        } else {
            value.len()
        };
        let (first, second) = value.split_at(split);
        for (line, dy) in [(first, 0.), (second, 14.)] {
            if !line.is_empty() {
                self.p.text(
                    if mono { Face::Mono } else { Face::Ui },
                    if mono { 11.5 } else { 12. },
                    r.x + 120.,
                    r.cy() + dy,
                    line,
                    self.c.text,
                    (r.w - 120.).max(0.),
                );
            }
        }
        if mono && !value.is_empty() {
            let (width, caption) = if label == "Saved to" {
                (60., "Copy path")
            } else {
                (40., "Copy")
            };
            let b = Rect::new(r.x + 114. - width, r.y, width, r.h);
            self.p.text_center(Face::Ui, 11., b, caption, self.c.accent);
            self.target(b, copy);
        }
        if second.is_empty() { 0. } else { 14. }
    }
    fn frame(&mut self, r: Rect, focused: bool, disabled: bool) {
        field::draw_frame(
            self.p,
            &self.c,
            r,
            field::FrameStyle::Toolkit,
            field::FrameState {
                focused,
                disabled,
                ..Default::default()
            },
        );
    }
}

impl Properties {
    fn input(&mut self, ui: &mut Ui<'_, '_>, r: Rect, hint: &str, enabled: bool) {
        let focused = enabled && self.focus == FIELD && !ui.busy && self.menu.is_none();
        ui.frame(r, focused, !enabled || ui.busy);
        if enabled {
            self.rect = r;
            if !ui.busy && self.menu.is_none() {
                ui.order.push((FIELD.into(), r));
            }
        }
        if let Some(clear) = self.field.clear_rect(r)
            && enabled
        {
            ui.p.text_center(Face::Ui, 14., clear, "×", ui.c.muted);
        }
        let rect = self.field.text_rect(r);
        let face = self.field.face();
        let caret = self.field.field_mut().draw_with_caret(
            ui.p,
            rect,
            face,
            field::TEXT,
            &FieldColors {
                text: if enabled { ui.c.text } else { ui.c.muted },
                placeholder: ui.c.muted,
                selection: ui.c.selection,
                caret: ui.c.text,
            },
            hint,
            focused,
            true,
        );
        if focused {
            self.caret = Some(caret);
        }
    }

    fn saved_to(&self) -> &str {
        let folder = text(&self.job, "destinationDirectory");
        if folder.is_empty() {
            text(&self.job, "finalFilePath")
        } else {
            folder
        }
    }

    fn info(&self) -> Vec<(&'static str, String)> {
        let j = &self.job;
        let mut status = text(j, "state").to_owned();
        if let Some(first) = status.get_mut(..1) {
            first.make_ascii_uppercase();
        }
        if j["state"] == "downloading"
            && let Some(p) = j["progress"].as_f64()
        {
            status.push_str(&format!(" {:.1}%", p * 100.));
        }
        let mut rows = vec![("File", text(j, "fileName").into()), ("Status", status)];
        if let Some(note) = [text(&j["failure"], "message"), text(j, "statusNote")]
            .into_iter()
            .find(|s| !s.is_empty())
        {
            rows.push(("Note", note.into()));
        } else if j["state"] == "downloading"
            && j["torrent"].is_null()
            && let (Some(active), Some(requested)) = (
                j["activeConnections"].as_u64(),
                j["requestedConnections"].as_u64(),
            )
            && requested > 0
        {
            rows.push(("Note", format!("{active} of {requested} connections")));
        }
        rows.push((
            "Size",
            j["totalBytes"]
                .as_f64()
                .map(bytes)
                .unwrap_or("Unknown".into()),
        ));
        let queue = text(j, "queueName");
        rows.push((
            "Queue",
            if queue.is_empty() { "None" } else { queue }.into(),
        ));
        if provider(j) {
            if let Some(group) = self.groups.iter().find(|g| {
                g["jobIds"]
                    .as_array()
                    .is_some_and(|ids| ids.contains(&j["id"]))
            }) {
                rows.push(("Package", text(group, "name").into()));
            }
        } else if !text(j, "source").is_empty() {
            rows.push(("Source", text(j, "source").into()));
        }
        rows.push(address(j));
        rows.push(("Saved to", self.saved_to().into()));
        let last = j["runStartedAt"]
            .as_str()
            .or_else(|| j["startedAt"].as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("—");
        rows.push(("Last try", last.get(..16).unwrap_or(last).replace('T', " ")));
        rows
    }

    fn edit(&mut self, ui: &mut Ui<'_, '_>, r: Rect, rows: &[(&str, String)]) {
        let mut y = r.y;
        for (key, value) in rows {
            y += 21. + ui.kv(Rect::new(r.x, y, r.w, 20.), key, value, copy_action(key));
        }
        let row = |dy, h| Rect::new(r.x, y + dy, r.w, h);
        ui.label(row(6., 20.), "Description");
        let box_rect = row(26., 72.);
        let focused = self.focus == DESC && !ui.busy && self.menu.is_none();
        ui.frame(box_rect, focused, ui.busy);
        if !ui.busy && self.menu.is_none() {
            ui.order.push((DESC.into(), box_rect));
        }
        self.area = Area::new(box_rect.inset(10.), Face::Ui, 13., ui.p.scale);
        let anchor = self.description.draw(
            ui.p,
            self.area,
            &AreaColors::from_palette(&ui.c),
            focused,
            true,
        );
        if focused {
            self.caret = anchor;
        }
        self.description.draw_bars(ui.p, &ui.c, self.area, true);
        ui.label(row(109., 20.), "Category");
        ui.select(
            row(130., 30.),
            "properties.category",
            &self.form.categories[self.form.category].1,
        );
        let card = row(172., 255.);
        ui.p.frame(card, 7., ui.c.bar, ui.c.line);
        let program = self.editable() && self.scope.program;
        let enabled = self.editable() && self.scope.actions;
        let inner = |top, h| Rect::new(card.x + 12., card.y + top, card.w - 24., h);
        ui.label(
            inner(11., 19.),
            if self.scope.program {
                "When this download completes"
            } else {
                "This server doesn’t allow changes to completion programs."
            },
        );
        ui.select(
            inner(32., 30.),
            if program { "properties.program" } else { "" },
            PROGRAMS[self.form.program],
        );
        let path = inner(71., 30.);
        let run = program && self.form.program == 2;
        if self.scope.managed {
            self.input(
                ui,
                path,
                &format!("Full path of the program on {}", self.scope.name),
                run,
            );
        } else {
            self.input(
                ui,
                Rect {
                    w: path.w - 80.,
                    ..path
                },
                "Select an executable",
                run,
            );
            ui.button(
                Rect {
                    x: path.right() - 72.,
                    w: 72.,
                    ..path
                },
                if run { "properties.browse" } else { "" },
                "Browse…",
                false,
            );
        }
        ui.check(
            inner(108., 22.),
            if enabled { "properties.openFile" } else { "" },
            "Open the downloaded file when complete",
            self.form.open_file,
        );
        ui.label(inner(138., 18.), "Computer action");
        ui.select(
            inner(158., 30.),
            if enabled { "properties.system" } else { "" },
            ACTIONS[self.form.system].1,
        );
        ui.label(
            inner(195., 19.),
            if !self.scope.actions {
                "This server doesn’t allow changes to file opening or computer actions."
            } else if self.settings["allowSystemCompletionActions"] == true {
                "A computer action runs only when no other downloads are unfinished."
            } else {
                "Allow computer actions in the Scheduler to use this option."
            },
        );
        ui.check(
            inner(222., 22.),
            if enabled && self.form.system >= 2 {
                "properties.force"
            } else {
                ""
            },
            "Force the computer action",
            self.form.force,
        );
    }

    fn completion(&self, ui: &mut Ui<'_, '_>, r: Rect, rows: &[(&str, String)]) {
        let j = &self.job;
        let package = self.package.as_ref();
        let c = ui.c;
        let good = if c.dark {
            [93, 200, 121]
        } else {
            [21, 123, 68]
        };
        let row = |y, h| Rect::new(r.x, r.y + y, r.w, h);
        let icon = if package.is_some() {
            "▤"
        } else {
            match text(j, "fileName")
                .rsplit('.')
                .next()
                .unwrap_or_default()
                .to_ascii_lowercase()
                .as_str()
            {
                "mov" | "mp4" | "avi" | "mkv" | "webm" => "🎞",
                _ => "▤",
            }
        };
        ui.p.text(Face::Ui, 26., r.x, r.y + 19., icon, c.text, 32.);
        ui.p.text(
            Face::Semibold,
            15.,
            r.x + 36.,
            r.y + 11.,
            package.map_or_else(|| text(j, "fileName"), |p| p.name.as_str()),
            c.text,
            r.w - 130.,
        );
        ui.p.text(
            Face::Mono,
            11.,
            r.x + 36.,
            r.y + 29.,
            package.map_or_else(|| text(j, "destinationDirectory"), |p| p.folder.as_str()),
            c.muted,
            r.w - 130.,
        );
        let chip = Rect::new(r.right() - 72., r.y + 8., 72., 21.);
        let (status, ink) = match package {
            Some(p) if p.failed > 0 => ("Failed", c.danger),
            Some(p) if p.cancelled > 0 => ("Stopped", c.muted),
            _ => ("Completed", good),
        };
        ui.p.frame(chip, 10., c.bar, ink);
        ui.p.text_center(Face::Ui, 11., chip, status, ink);
        let (x, y) = (r.x + 52., r.y + 107.);
        if let Some(p) = package.filter(|p| p.failed + p.cancelled > 0) {
            crate::charts::ring(
                ui.p,
                Rect::new(x - 52., y - 52., 104., 104.),
                p.fraction(),
                ink,
                c.dark,
            );
        } else {
            ui.p.ring(x, y, 43., 7.8, good, 1.);
            let tick = Path::new()
                .move_to(x - 17., y + 1.)
                .line_to(x - 5., y + 14.)
                .line_to(x + 18., y - 12.);
            ui.p.stroke_path(&tick, 6.8, good, 1.);
        }
        let cards = package.map_or_else(|| metrics(j), Package::metrics);
        let w = cards
            .iter()
            .fold(94_f32, |w, (_, value)| {
                w.max(ui.p.measure(Face::Semibold, 15., value) + 22.)
            })
            .min((r.w - 128.) / 2.);
        for (i, (label, value)) in cards.iter().enumerate() {
            let b = Rect::new(
                r.x + 120. + (i % 2) as f32 * (w + 8.),
                r.y + 49. + (i / 2) as f32 * 62.,
                w,
                54.,
            );
            ui.p.frame(b, 7., c.bar, c.line);
            ui.p.text(Face::Ui, 11., b.x + 11., b.y + 16., label, c.muted, w - 20.);
            let (number, unit) = if matches!(*label, "Size" | "Average speed") {
                value.split_once(' ').unwrap_or((value.as_str(), ""))
            } else {
                (value.as_str(), "")
            };
            let advance = ui.p.measure(Face::Semibold, 15., number) + 4.;
            ui.p.text(
                Face::Semibold,
                15.,
                b.x + 11.,
                b.y + 35.,
                number,
                c.text,
                w - 20.,
            );
            if !unit.is_empty() && advance < w - 20. {
                ui.p.text(
                    Face::Ui,
                    11.5,
                    b.x + 11. + advance,
                    b.y + 37.,
                    unit,
                    c.muted,
                    w - 20. - advance,
                );
            }
        }
        if let Some(p) = package {
            ui.label(row(178., 23.), &p.summary());
            if self.scope.managed {
                ui.label(row(213., 31.), &format!("Package on {}", self.scope.name));
            } else if p.target().is_some() {
                ui.button(
                    Rect::new(r.x, r.y + 213., 110., 31.),
                    "properties.folder",
                    "Open Folder",
                    true,
                );
            } else {
                ui.label(
                    row(213., 31.),
                    "The archives were removed after extraction.",
                );
            }
            return;
        }
        let mut actions = 175.;
        for (label, value) in rows {
            actions += 19. + ui.kv(row(actions, 20.), label, value, copy_action(label));
        }
        actions += 12.;
        if self.scope.managed {
            ui.label(
                row(actions, 31.),
                &format!("Download completed on {}", self.scope.name),
            );
        } else if self.can_open() {
            let mut left = r.x;
            for (i, (id, s, width)) in [
                ("properties.open", "▶ Open", 110.),
                ("properties.folder", "📁 Open Folder", 114.),
                ("properties.openWith", "Open With…", 96.),
            ]
            .into_iter()
            .enumerate()
            {
                if i == 2 && (!cfg!(windows) || j["torrent"]["fileCount"].as_u64().unwrap_or(0) > 1)
                {
                    continue;
                }
                let w = ((r.w - 16.) / 3.).min(width);
                ui.button(Rect::new(left, r.y + actions, w, 30.), id, s, i == 0);
                left += w + 8.;
            }
            ui.label(
                row(actions + 41., 21.),
                "The file has been saved. Open it, or show it in its folder.",
            );
        } else {
            ui.label(
                row(actions, 31.),
                "The archive was removed after extraction.",
            );
        }
    }

    pub fn draw(
        &mut self,
        p: &mut Painter<'_>,
        bounds: Rect,
        dark: bool,
        hit: &mut dyn FnMut(Rect, &str),
    ) {
        if !self.visible() {
            return;
        }
        self.caret = None;
        self.rect = Rect::default();
        let mut c = if dark { DARK } else { LIGHT };
        if dark {
            c.accent = [74, 163, 240];
            c.popup_line = [68; 3];
        }
        let rows = if self.page == Page::Edit {
            self.info()
        } else if self.page == Page::Complete {
            vec![
                address(&self.job),
                ("Saved as", text(&self.job, "finalFilePath").into()),
            ]
        } else {
            vec![]
        };
        let detail = matches!(self.page, Page::Edit | Page::Complete);
        let inset = if detail { 19. } else { 20. };
        let header = if detail { 71. } else { 50. };
        let footer_height = if detail { 56. } else { 62. };
        let (width, content, title) = match self.page {
            Page::Edit => (
                620.,
                rows.len() as f32 * 21. + 443.,
                "Download properties".into(),
            ),
            Page::Complete => (
                560.,
                301.,
                format!("Download complete — {}", text(&self.job, "fileName")),
            ),
            Page::Refresh => (520., 106., "Refresh download address".into()),
            Page::Package => (560., 254., self.package.as_ref().unwrap().title()),
            Page::Delete => (440., 90., "Delete this download and its file?".into()),
            Page::Closed => return,
        };
        let busy = self.pending.is_some();
        let extra = if !busy && self.notice.is_empty() {
            0.
        } else {
            24.
        };
        let w = bounds.w.min(width);
        let content = content
            + 14.
                * rows
                    .iter()
                    .filter(|(key, value)| {
                        !copy_action(key).is_empty()
                            && wrap_at(p, value, w - inset * 2.) < value.len()
                    })
                    .count() as f32;
        let h = bounds.h.min(content + header + footer_height + extra);
        let panel = Rect::new(bounds.cx() - w / 2., bounds.cy() - h / 2., w, h);
        crate::overlay::modal_shadow(p, panel, dark);
        p.frame(panel, 10., c.popup, c.popup_line);
        let x = panel.x + inset;
        let right = panel.right() - inset;
        if detail {
            p.fill(Rect::new(panel.x + 1., panel.y + 55., w - 2., 1.), c.line);
            let close = Rect::new(right - 28., panel.y + 14., 28., 28.);
            p.text_center(Face::Ui, 18., close, "×", c.text);
            if self.menu.is_none() {
                hit(close, CANCEL);
            }
        }
        p.text(
            Face::Semibold,
            16.,
            x,
            panel.y + if detail { 29. } else { 25. },
            &title,
            c.text,
            w - if detail { 74. } else { 40. },
        );
        self.view = Rect::new(
            x,
            panel.y + header,
            w - inset * 2.,
            (h - header - footer_height - extra).max(0.),
        );
        self.max_scroll = (content - self.view.h).max(0.);
        self.scroll = self.scroll.clamp(0., self.max_scroll);
        let focus = self.focus.clone();
        let mut ui = Ui {
            p,
            c,
            hit,
            order: vec![],
            focus: &focus,
            view: Some(self.view),
            busy,
            menu: self.menu,
            anchor: Rect::default(),
        };
        let clip = ui.p.clip(Rect {
            x: x - 4.,
            w: self.view.w + 8.,
            ..self.view
        });
        let r = Rect {
            y: self.view.y - self.scroll,
            ..self.view
        };
        match self.page {
            Page::Edit => self.edit(&mut ui, r, &rows),
            Page::Complete | Page::Package => self.completion(&mut ui, r, &rows),
            Page::Delete => {
                ui.p.text(
                    Face::Semibold,
                    13.,
                    x,
                    r.y + 12.,
                    text(&self.job, "fileName"),
                    c.text,
                    r.w,
                );
                ui.label(
                    Rect::new(x, r.y + 28., r.w, 24.),
                    text(&self.job, "finalFilePath"),
                );
                ui.label(
                    Rect::new(x, r.y + 52., r.w, 24.),
                    "This removes the download from the list and deletes the saved file.",
                );
            }
            Page::Refresh => {
                ui.label(Rect::new(x, r.y, r.w, 20.), "New download address");
                let hint = if hidden(&self.job) {
                    "Paste the new link, or leave empty to try the saved one"
                } else {
                    "https://"
                };
                self.input(&mut ui, Rect::new(x, r.y + 24., r.w, 32.), hint, true);
                if !self.field.text().trim().is_empty()
                    && self.field.text().trim() != text(&self.job, "url")
                {
                    ui.check(
                        Rect::new(x, r.y + 67., r.w, 23.),
                        "properties.direct",
                        "Try a direct request if the provider check is inconclusive",
                        self.form.direct,
                    );
                }
            }
            _ => {}
        }
        ui.p.restore(clip);
        if self.max_scroll > 0. && self.view.h > 0. {
            let h = (self.view.h * self.view.h / content).max(12_f32.min(self.view.h / 2.));
            self.scrollbar.draw(
                ui.p,
                Rect::new(panel.right() - 18., self.view.y, 18., self.view.h),
                Rect::new(
                    panel.right() - 11.,
                    self.view.y + (self.view.h - h) * self.scroll / self.max_scroll,
                    4.,
                    h,
                ),
                c.thumb,
            );
        } else {
            self.scrollbar.clear();
        }
        ui.view = None;
        let notice = if busy {
            "Waiting for the Host…"
        } else {
            &self.notice
        };
        if extra > 0. {
            ui.p.text(
                Face::Ui,
                12.,
                x,
                self.view.bottom() + 10.,
                notice,
                if busy || notice == "Copied." {
                    c.muted
                } else {
                    c.danger
                },
                r.w,
            );
        }
        let footer = Rect::new(
            panel.x + 1.,
            panel.bottom() - footer_height,
            w - 2.,
            footer_height - 1.,
        );
        let bar = if dark { [38; 3] } else { c.bar };
        ui.p.rbox(footer, 9., bar);
        ui.p.fill(Rect { h: 10., ..footer }, bar);
        ui.p.fill(Rect { h: 1., ..footer }, c.line);
        let (last, first) = match self.page {
            Page::Edit => (64., 56.),
            Page::Complete => (58., 76.),
            _ => (84., 84.),
        };
        let button = |n: f32| {
            Rect::new(
                right - last - n * (first + 8.),
                footer.y + footer_height / 2. - 15.,
                if n == 0. { last } else { first },
                30.,
            )
        };
        match self.page {
            Page::Edit => ui.button(button(1.), "properties.save", "Save", true),
            Page::Refresh => ui.button(button(1.), "properties.refresh", "Refresh", true),
            Page::Delete => ui.button(button(1.), "properties.confirm", "Delete", true),
            Page::Complete if !self.scope.managed => {
                ui.check(
                    Rect::new(x, button(0.).y, r.w - first - last - 16., 30.),
                    "properties.hide",
                    "Don't show this window again",
                    self.settings["showCompletionDialog"] == false,
                );
                ui.button(button(1.), "properties.delete", "🗑 Delete", false);
            }
            _ => {}
        }
        ui.button(
            button(0.),
            CANCEL,
            if matches!(self.page, Page::Complete | Page::Package) || busy {
                "Close"
            } else {
                "Cancel"
            },
            false,
        );
        if let Some(menu) = self.menu {
            let labels: Vec<&str> = match menu {
                "properties.category" => self
                    .form
                    .categories
                    .iter()
                    .map(|(_, name)| name.as_str())
                    .collect(),
                "properties.system" => ACTIONS.iter().map(|(_, s)| *s).collect(),
                _ => PROGRAMS.to_vec(),
            };
            let count = labels.len().min((bounds.h / 28.).clamp(1., 10.) as usize);
            self.menu_start = self.menu_start.min(labels.len() - count);
            let h = count as f32 * 27. + 8.;
            let a = ui.anchor;
            let y = if a.bottom() + h <= bounds.bottom() {
                a.bottom()
            } else {
                (a.y - h).max(bounds.y)
            };
            let popup = Rect::new(a.x, y, a.w, h);
            (ui.hit)(bounds, "properties.dismiss");
            if let Some(tab) = crate::overlay::MenuSurface::default().draw(ui.p, popup, &c, Some(a))
            {
                let current = match menu {
                    "properties.category" => self.form.category,
                    "properties.system" => self.form.system,
                    _ => self.form.program,
                };
                if let Some(label) = labels.get(current) {
                    ui.p.text(
                        Face::Ui,
                        13.,
                        tab.x + 14.,
                        tab.cy(),
                        label,
                        c.text,
                        tab.w - 36.,
                    );
                }
                ui.p.icon(
                    mdshared_ui::glyph::UP,
                    11.,
                    tab.right() - 9.,
                    tab.cy(),
                    c.text,
                );
            }
            ui.menu = None;
            for (i, s) in labels.iter().enumerate().skip(self.menu_start).take(count) {
                let cell = Rect::new(
                    a.x + 4.,
                    y + 4. + 27. * (i - self.menu_start) as f32,
                    a.w - 8.,
                    27.,
                );
                let id = format!("properties.pick.{i}");
                if focus == id {
                    ui.p.rbox(cell, 4., c.hover);
                }
                ui.p.text(
                    Face::Ui,
                    12.,
                    cell.x + 7.,
                    cell.cy(),
                    s,
                    c.text,
                    cell.w - 14.,
                );
                ui.target(cell, &id);
            }
        } else if self.focus == DESC {
            crate::menu_bar::draw_textarea_menu(&mut self.description, ui.p, &c, bounds);
        } else if self.focus == FIELD {
            self.input.draw_menu(ui.p, &c, bounds);
        }
        self.order = ui.order;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_push_updates_provider_facts_without_replacing_a_draft() {
        let mut d = Properties::default();
        d.open("properties", &json!({"id":"a","isRemote":true}), &json!({}));
        d.description.set_text("unsaved");
        d.set_groups(&[json!({"name":"first","jobIds":["a"]})]);
        assert!(d.info().contains(&("Package", "first".into())));
        d.reply("groups.changed", &json!([{"name":"second","jobIds":["a"]}]));
        assert!(d.info().contains(&("Package", "second".into())));
        d.reply("groups.changed", &json!([]));
        assert!(!d.info().iter().any(|(k, _)| *k == "Package"));
        assert_eq!(d.description.text(), "unsaved");
    }

    #[test]
    fn first_editor_gesture_survives_focus_until_blur() {
        let mut d = Properties::default();
        d.open("properties", &json!({"id":"a"}), &json!({}));
        assert_eq!(d.focus, CANCEL);
        let mut gfx = mdshared_ui::gfx::Gfx::new();
        let rect = Rect::new(0., 0., 240., 36.);
        let at = (16., 16.);
        let area = Area::new(rect, Face::Ui, 12., 1.);
        assert!(d.description.secondary_press(&mut gfx, area, at) == Outcome::Focus);
        d.change_focus(DESC.into());
        assert!(d.description.menu_open());
        d.change_focus(CANCEL.into());
        assert!(!d.description.menu_open());

        let area = d.field.input_area(rect, 1.);
        let result = d.input.press(
            d.field.field_mut(),
            &mut gfx,
            area,
            at,
            Default::default(),
            std::time::Instant::now(),
        );
        assert!(result == FieldOutcome::Focus);
        d.change_focus(FIELD.into());
        assert!(d.input.is_dragging());
        d.change_focus(DESC.into());
        assert!(!d.input.is_dragging());
    }

    #[test]
    fn outer_track_pages_and_consumes_release_over_content() {
        use mdshared_text::Bitmap;
        use mdshared_ui::{gfx::Gfx, host::Button};
        let mut d = Properties::default();
        d.open("properties", &json!({"id":"a"}), &json!({}));
        let mut bitmap = Bitmap::new(620, 320);
        let mut gfx = Gfx::new();
        d.draw(
            &mut Painter::new(&mut bitmap, &mut gfx, 1.),
            Rect::new(0., 0., 620., 320.),
            false,
            &mut |_, _| {},
        );
        let press = Event::Press {
            x: 604.,
            y: d.view.bottom() - 1.,
            button: Button::Left,
            clicks: 1,
        };
        d.menu = Some("properties.category");
        assert!(!d.scroll_event(&press));
        d.menu = None;
        assert!(d.scroll_event(&press));
        assert_eq!(d.scroll, d.view.h);
        let release = Event::Release {
            x: 150.,
            y: 130.,
            button: Button::Left,
        };
        assert!(d.scroll_event(&release));
        assert!(!d.scroll_event(&release));
    }

    #[test]
    fn edit_keeps_category_unless_changed_and_distinguishes_disabled_from_inherited() {
        let mut d = Properties::default();
        let job = json!({"id":"a","categoryIsAutomatic":false,"categoryId":"custom","description":"note","completionOptions":{"programPath":""}});
        let settings = json!({"customCategories":[{"id":"custom","name":"Custom"}]});
        d.open("properties", &job, &settings);
        let (kind, body) = d.action("properties.save").unwrap();
        assert_eq!(kind, "job.update");
        assert!(body.get("categoryId").is_none());
        assert_eq!(body["completionOptions"]["programPath"], "");
        assert!(d.action("properties.save").is_none());
        d.reply("job.actionResult", &json!({"ok":false,"error":"Try again"}));
        assert_eq!(d.notice, "Try again");
        for menu in ["properties.category", "properties.program"] {
            d.action(menu);
            d.action("properties.pick.0");
        }
        let (_, body) = d.action("properties.save").unwrap();
        assert_eq!(body["description"], "note");
        assert_eq!(body["categoryId"], "");
        assert_eq!(
            body["completionOptions"].get("programPath"),
            Some(&Value::Null)
        );
        d.reply("job.actionResult", &json!({"ok":true,"job":{"id":"other"}}));
        assert!(d.visible());
        d.reply("job.actionResult", &json!({"ok":true,"job":{"id":"a"}}));
        assert!(!d.visible());
    }

    #[test]
    fn actions_are_gated_and_completed_jobs_only_edit_metadata() {
        let mut d = Properties::default();
        let mut job = json!({"id":"a","state":"paused","completionOptions":{"systemAction":"shutdown","forceSystemAction":true}});
        d.open("properties", &job, &json!({}));
        assert!(d.action("properties.save").is_none());
        d.action("properties.system");
        d.action("properties.pick.0");
        assert_eq!(
            d.update().unwrap()["completionOptions"]["forceSystemAction"],
            false
        );
        d.action(CANCEL);
        job["state"] = json!("completed");
        d.open("properties", &job, &json!({}));
        assert!(d.update().unwrap().get("completionOptions").is_none());
    }

    #[test]
    fn provider_source_cannot_be_refreshed_as_a_direct_job() {
        let mut d = Properties::default();
        let job =
            json!({"id":"a","url":"https://example.org/file","remoteSource":{"provider":"torbox"}});
        d.open("refreshUrl", &job, &Value::Null);
        assert!(!d.visible());
        assert_eq!(address(&job).0, "Provider");
    }

    #[test]
    fn hidden_address_can_retry_but_is_not_prefilled_or_displayed() {
        let mut d = Properties::default();
        for host in ["api.torbox.app", "eu.tb-cdn.example", "hidden.example"] {
            let url = format!("https://{host}/private?token=masked");
            let job = json!({"id":"a","url":url,"addressHidden":host=="hidden.example"});
            d.open("refreshUrl", &job, &Value::Null);
            assert_eq!(d.field.text(), "");
            assert_eq!(address(&job), ("Site", host.into()));
            let (kind, body) = d.action("properties.refresh").unwrap();
            assert_eq!(kind, "job.refreshUrl");
            assert_eq!(body["url"], url);
            assert_eq!(body["explicitDirect"], false);
            d.reply("job.actionResult", &json!({"ok":true}));
        }
        d.open(
            "refreshUrl",
            &json!({"id":"a","isRemote":true}),
            &Value::Null,
        );
        assert!(!d.visible());
    }

    #[test]
    fn changed_url_preserves_signed_query_and_requires_opt_in_for_direct() {
        let mut d = Properties::default();
        d.open(
            "refreshUrl",
            &json!({"id":"a","url":"https://example.org/old"}),
            &Value::Null,
        );
        d.field.field_mut().set_text("file:///tmp");
        assert!(d.action("properties.refresh").is_none());
        d.field
            .field_mut()
            .set_text(" https://example.org/New?Signature=AbC ");
        let (_, body) = d.action("properties.refresh").unwrap();
        assert_eq!(body["url"], "https://example.org/New?Signature=AbC");
        assert_eq!(body["explicitDirect"], false);
        d.reply("job.actionResult", &json!({"ok":false}));
        d.action("properties.direct");
        assert_eq!(
            d.action("properties.refresh").unwrap().1["explicitDirect"],
            true
        );
    }

    #[test]
    fn completion_uses_revision_and_requires_confirmation_for_file_removal() {
        let mut d = Properties::default();
        let job = json!({"id":"a","state":"completed","fileName":"a.zip","finalFilePath":"C:/a.zip","startedAt":"2026-12-15T23:59:58+01:00","completedAt":"2026-12-16T00:00:02+01:00","totalBytes":4096});
        assert_eq!(metrics(&job)[2].1, "1 KB/s");
        d.open(
            "completion",
            &job,
            &json!({"revision":4,"showCompletionDialog":true,"other":7}),
        );
        let (kind, body) = d.action("properties.hide").unwrap();
        assert_eq!(kind, "settings.update");
        assert_eq!(
            body,
            json!({"expectedRevision":4,"settings":{"revision":4,"showCompletionDialog":false,"other":7}})
        );
        d.reply(
            "settings.result",
            &json!({"ok":true,"settings":{"revision":5,"showCompletionDialog":false}}),
        );
        assert!(d.action("properties.confirm").is_none());
        assert!(d.action("properties.delete").is_none());
        d.action(CANCEL);
        assert!(d.action("properties.confirm").is_none());
        d.action("properties.delete");
        assert_eq!(
            d.action("properties.confirm"),
            Some((
                "job.remove".into(),
                json!({"jobId":"a","jobIds":["a"],"deleteFile":true,
                    "expectedJobs":[{"jobId":"a","fileName":"a.zip","finalFilePath":"C:/a.zip"}]})
            ))
        );
    }
}
