//! Extraction notices, inline password entry and archive sheets. The shell owns
//! request correlation, host changes, file picking and local folder activation.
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
use std::collections::HashSet;
#[cfg(test)]
mod notice_tests;
mod selection;
mod server_files;
mod standalone;
pub use standalone::StandaloneKey;

pub(super) fn is_full_path(path: &str) -> bool {
    let path = path.trim();
    if path.is_empty()
        || path.chars().any(char::is_control)
        || path.starts_with(r"\\")
        || path.starts_with("//")
    {
        return false;
    }
    let tail = if let Some(rest) = path.strip_prefix('/') {
        rest
    } else {
        let bytes = path.as_bytes();
        if bytes.len() < 3
            || !bytes[0].is_ascii_alphabetic()
            || bytes[1] != b':'
            || !matches!(bytes[2], b'\\' | b'/')
        {
            return false;
        }
        &path[3..]
    };
    !tail.trim_matches(['/', '\\']).is_empty()
}

pub(super) fn file_name_of(path: &str) -> Option<&str> {
    let path = path.trim();
    if !is_full_path(path) || path.ends_with(['/', '\\']) {
        return None;
    }
    path.rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty() && *s != "." && *s != "..")
}

fn text<'a>(set: &'a Value, key: &str) -> &'a str {
    set[key].as_str().unwrap_or_default()
}

fn count(set: &Value, key: &str) -> usize {
    set[key].as_array().map_or(0, Vec::len)
}

/// The list uses these display labels (including "Not extracted" for its row action).
pub fn label(set: &Value) -> String {
    if set["needsPassword"] == true {
        return "Password needed".into();
    }
    let missing = count(set, "missingVolumes") + count(set, "failedVolumes");
    let downloading = count(set, "downloadingVolumes");
    match text(set, "state") {
        "waiting" if downloading > 0 => {
            let has = |key: &str, name: &str| {
                set[key]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .any(|item| item.eq_ignore_ascii_case(name))
            };
            let (mut paused, mut held, mut queued) = (0usize, 0usize, 0usize);
            for name in set["downloadingVolumes"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                if has("pausedVolumes", name) {
                    paused += 1;
                } else if has("heldVolumes", name) {
                    held += 1;
                } else if has("queuedVolumes", name) {
                    queued += 1;
                }
            }
            let reason = if paused + held + queued < downloading {
                "downloading".to_owned()
            } else {
                let mut words = Vec::with_capacity(3);
                if paused > 0 {
                    words.push("paused");
                }
                if held > 0 {
                    words.push("held");
                }
                if queued > 0 {
                    words.push("queued");
                }
                words.join(" or ")
            };
            format!("Waiting: {downloading} {reason}")
        }
        "waiting" | "downloaded" | "downloading" if missing > 0 => format!("Missing: {missing}"),
        "waiting" => "Queued".into(),
        "downloaded" => "Not extracted".into(),
        "downloading" => "Downloading".into(),
        "completed" => "Extracted".into(),
        "extracting" => match text(set, "phase") {
            "verifying" => "Checking files".into(),
            "finalizing" => match (
                set["filesFinalized"].as_u64(),
                set["filesTotal"].as_u64().filter(|&n| n > 0),
            ) {
                (Some(done), Some(total)) => format!("Moving files: {done}/{total}"),
                _ => "Moving files".into(),
            },
            _ => set["percent"]
                .as_u64()
                .map_or_else(|| "Extracting".into(), |n| format!("Extracting {n}%")),
        },
        "failed" if set["failureKind"] == "cancelled" => "Cancelled".into(),
        "failed" if text(set, "stateText").is_empty() => match text(set, "failureKind") {
            "missingVolume" if missing > 0 => format!("Missing: {missing}"),
            "missingVolume" => "Missing volume".into(),
            "corrupted" => "Corrupted archive".into(),
            "unsupportedVersion" => "Unsupported archive version".into(),
            "toolUnavailable" => "7-Zip missing".into(),
            "diskSpace" => "Not enough disk space".into(),
            "permission" => "Permission refused".into(),
            "unsafePath" => "Unsafe archive".into(),
            _ => "Extraction failed".into(),
        },
        _ => text(set, "stateText").to_owned(),
    }
}

fn editable(set: &Value) -> bool {
    set["archivesDeleted"] != true && !matches!(text(set, "state"), "completed" | "extracting")
}

fn attempt(set: &Value) -> String {
    format!(
        "{}:{}:{}:{}",
        text(set, "id"),
        set["attempts"],
        text(set, "state"),
        text(set, "failureKind")
    )
}

fn working(set: &Value) -> bool {
    match text(set, "state") {
        "extracting" => true,
        "waiting" => {
            count(set, "downloadingVolumes") > 0
                || count(set, "failedVolumes") + count(set, "missingVolumes") == 0
        }
        "downloading" => count(set, "downloadingVolumes") > 0,
        _ => false,
    }
}

fn can_run(set: &Value) -> bool {
    set["archivesDeleted"] != true
        && match text(set, "state") {
            "downloaded" | "downloading" | "completed" => true,
            "failed" => set["needsPassword"] != true || set["hasPassword"] == true,
            _ => false,
        }
}

#[derive(Default, PartialEq, Eq, Clone, Copy)]
enum View {
    #[default]
    Closed,
    Inline,
    Password,
    File,
    ServerFiles,
    Details,
    Again,
    Remove,
}

impl View {
    fn editor(self) -> bool {
        matches!(self, Self::Inline | Self::Password | Self::File)
    }
}

enum KeyEffect {
    None,
    Focus(&'static str),
    Close,
    Action,
}

// Group and archive snapshots arrive separately. Compare IDs, not row order
// or changing progress fields, and include sets not currently asking.
#[derive(PartialEq, Eq)]
struct PackageScope {
    name: String,
    jobs: HashSet<String>,
    sets: std::collections::HashMap<String, (HashSet<String>, bool)>,
}

impl PackageScope {
    fn capture(id: &str, groups: &[Value], sets: &[Value]) -> Option<Self> {
        fn jobs(row: &Value) -> Option<HashSet<String>> {
            let mut ids = HashSet::new();
            for value in row["jobIds"].as_array()? {
                let id = value.as_str()?;
                if id.trim().is_empty() || !ids.insert(id.to_owned()) {
                    return None;
                }
            }
            Some(ids)
        }

        let mut matching = groups.iter().filter(|g| g["id"] == id);
        let group = matching.next()?;
        let name = text(group, "name");
        let members = jobs(group)?;
        if id.trim().is_empty()
            || name.trim().is_empty()
            || members.is_empty()
            || matching.next().is_some()
        {
            return None;
        }
        let mut archives = std::collections::HashMap::new();
        for set in sets.iter().filter(|s| s["packageId"] == id) {
            let key = text(set, "id");
            let linked = jobs(set)?;
            let locked = set["needsPassword"] == true && editable(set);
            if key.trim().is_empty()
                || !linked.is_subset(&members)
                || archives.insert(key.to_owned(), (linked, locked)).is_some()
            {
                return None;
            }
        }
        Some(Self {
            name: name.to_owned(),
            jobs: members,
            sets: archives,
        })
    }
}

// Never put editor contents in command IDs, notices, debug output or pending state.
#[derive(Default)]
pub struct Archive {
    sets: Vec<Value>,
    dismissed: HashSet<String>,
    completed: Vec<String>,
    view: View,
    target: String,
    field: FramedField,
    input: FieldInput,
    rect: Rect,
    caret: Option<Rect>,
    focus: &'static str,
    controls: Vec<(&'static str, Rect)>,
    key_action: Option<&'static str>,
    pending: Option<&'static str>,
    notice: String,
    folder: Option<String>,
    bar_bounds: Option<Rect>,
    scroll: f32,
    scroll_max: f32,
    scroll_page: f32,
    scrollbar: crate::scrollbar::Bar,
    notifications_off: bool,
    remote: bool,
    initialized: bool,
    saved_packages: Option<std::collections::HashSet<String>>,
    password_target: Option<Value>,
    package_scope: Option<PackageScope>,
    file_job: Option<(String, String)>,
    record_page: usize,
    record_page_size: usize,
    picker: server_files::Picker,
    review: Option<selection::Review>,
    retries: std::collections::VecDeque<(String, String)>,
}

const FIELD: &str = "archive.field";
const SUBMIT: &str = "archive.submit";
const CLOSE: &str = "archive.close";
const CONFIRM_SELECTION: &str = "archive.confirmSelection";
const FORGET: &str = "archive.forget";
const PASSWORD_FILE: &str = "archive.passwordFile";

impl Archive {
    /// Call before updating the snapshot. Remote paths are display-only.
    pub fn configure(&mut self, remote: bool, notify_on_completion: bool) {
        if remote != self.remote {
            *self = Self::default();
        }
        self.remote = remote;
        self.notifications_off = !notify_on_completion;
        if remote {
            self.folder = None;
        }
        if !notify_on_completion {
            self.completed.clear();
        }
    }

    /// Record rows are not jobs. Route activation to archive.primary:<id> and
    /// the context menu to archive.details:<id>, never to job commands.
    pub fn records<'a>(
        &'a self,
        jobs: &'a [Value],
        all_records: bool,
    ) -> impl Iterator<Item = &'a Value> {
        let ids = std::cell::LazyCell::new(|| {
            jobs.iter()
                .filter_map(|j| j["id"].as_str())
                .collect::<HashSet<_>>()
        });
        self.sets.iter().filter(move |set| {
            all_records
                || !set["jobIds"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .any(|id| ids.contains(id))
        })
    }

    pub fn inline(&self) -> bool {
        self.view == View::Inline
    }
    pub fn visible(&self) -> bool {
        !matches!(self.view, View::Closed | View::Inline)
    }

    /// Password prompts apply across views, independently of completion preferences.
    pub fn has_notice(&self) -> bool {
        self.inline()
            || (!self.visible() && (!self.notice.is_empty() || self.pending.is_some()))
            || self.sets.iter().any(|s| self.asking_for_password(s))
            || !self.ready().is_empty()
    }

    fn set(&self, id: &str) -> Option<&Value> {
        self.sets.iter().find(|s| s["id"] == id)
    }

    pub(crate) fn package_passwords(&mut self, ids: &Value) {
        self.saved_packages = ids.as_array().map(|rows| {
            rows.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        });
    }

    pub fn update(&mut self, sets: &[Value]) {
        self.completed.retain(|id| {
            sets.iter()
                .any(|s| s["id"] == *id && s["state"] == "completed")
        });
        self.dismissed.retain(|key| {
            sets.iter()
                .any(|s| s["needsPassword"] == true && attempt(s) == *key)
        });
        for s in sets {
            let id = text(s, "id");
            let is_news = match self.set(id) {
                Some(old) => attempt(old) != attempt(s),
                None => self.initialized,
            };
            if !self.notifications_off
                && s["state"] == "completed"
                && is_news
                && !self.completed.iter().any(|other| other == id)
            {
                self.completed.push(id.to_owned());
            }
        }
        self.initialized = true;
        sets.clone_into(&mut self.sets);
        if let Some(target) = &mut self.password_target {
            if let Some(package) = target["packageId"].as_str() {
                let members = sets.iter().filter(|s| s["packageId"] == package);
                let mut asking = members
                    .clone()
                    .filter(|s| s["needsPassword"] == true && editable(s))
                    .peekable();
                let needed = asking.peek().is_some();
                let wrong = needed && asking.all(|s| s["failureKind"] == "wrongPassword");
                let saved = self
                    .saved_packages
                    .as_ref()
                    .map_or(target["packageSaved"] == true, |ids| ids.contains(package))
                    || members.clone().any(|s| s["hasPassword"] == true);
                target["needsPassword"] = json!(needed);
                target["failureKind"] = json!(if wrong { "wrongPassword" } else { "" });
                target["hasPassword"] = json!(saved);
            } else if let Some((job_id, _)) = &self.file_job
                && sets.iter().any(|s| {
                    !editable(s)
                        && s["jobIds"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(Value::as_str)
                            .any(|id| id == job_id)
                })
            {
                self.show(View::Closed, "");
                self.notice = "That archive can no longer take a password.".into();
            }
        } else if !self.target.is_empty()
            && self.set(&self.target).is_none_or(|s| {
                (self.view == View::Inline && s["needsPassword"] != true)
                    || (self.view.editor() && !editable(s))
            })
        {
            self.show(View::Closed, "");
        } else if self.pending.is_none()
            && !self.target.is_empty()
            && matches!(self.view, View::Remove | View::Again)
            && self.set(&self.target).is_some_and(|s| {
                s["state"] == "extracting"
                    || (self.view == View::Again && (s["state"] != "completed" || !can_run(s)))
            })
        {
            let id = self.target.clone();
            self.show(View::Details, &id);
            self.notice = "The extraction changed. Check its current state.".into();
        } else if self.pending.is_none()
            && self.view == View::Again
            && self.target.is_empty()
            && self.review.is_none()
            && !self.retries.iter().all(|(id, key)| {
                self.set(id)
                    .is_some_and(|s| can_run(s) && attempt(s) == *key)
            })
        {
            self.show(View::Closed, "");
            self.notice = "The selection changed. Review the archives and try again.".into();
        }
    }

    fn asking_for_password(&self, set: &Value) -> bool {
        set["needsPassword"] == true && editable(set) && !self.dismissed.contains(&attempt(set))
    }

    fn asking(&self) -> Vec<&Value> {
        let mut sets: Vec<_> = self
            .sets
            .iter()
            .filter(|s| self.asking_for_password(s))
            .collect();
        sets.sort_by_key(|s| text(s, "updatedAt"));
        sets
    }

    fn ready(&self) -> Vec<&Value> {
        self.completed
            .iter()
            .filter_map(|id| self.set(id))
            .filter(|s| {
                s["packageId"].is_null()
                    || !self
                        .sets
                        .iter()
                        .any(|other| other["packageId"] == s["packageId"] && working(other))
            })
            .collect()
    }

    fn show(&mut self, view: View, id: &str) {
        self.picker = Default::default();
        self.review = None;
        if self.view == View::Again && self.pending.is_none() {
            self.retries.clear();
        }
        self.password_target = None;
        self.package_scope = None;
        self.file_job = None;
        self.scroll = 0.;
        self.scroll_max = 0.;
        self.scrollbar.clear();
        self.view = view;
        self.target = id.to_owned();
        self.field = FramedField::new();
        self.field.set_escape_clears(false);
        self.field.field_mut().set_secret(view != View::File);
        self.input = FieldInput::new();
        self.focus = if view.editor() { FIELD } else { CLOSE };
        self.rect = Rect::default();
        self.controls.clear();
        self.caret = None;
        self.key_action = None;
    }

    pub fn open(&mut self, id: &str) {
        if self.pending.is_none() && self.set(id).is_some_and(editable) {
            self.notice.clear();
            self.show(View::Password, id);
        }
    }

    /// Revalidate an open job-originated advance-file password against the live jobs list.
    pub fn sync_jobs(&mut self, jobs: &[Value]) {
        let Some((job_id, path)) = &self.file_job else {
            return;
        };
        let still_valid = jobs.iter().any(|job| {
            job["id"] == *job_id
                && job["fileRemovedAfterExtraction"] != true
                && text(job, "finalFilePath").trim() == path
        });
        if !still_valid {
            self.show(View::Closed, "");
            self.notice = "The download changed. Select the archive and try again.".into();
        }
    }

    pub(super) fn open_file_password(
        &mut self,
        path: String,
        name: Option<String>,
        job_id: Option<String>,
    ) -> bool {
        let path = path.trim().to_owned();
        let Some(file_name) = file_name_of(&path) else {
            self.notice = "Enter a full archive file path first.".into();
            return false;
        };
        if !selection::archive_name(file_name) {
            self.notice = "Choose an archive volume (RAR, 7z, ZIP, TAR or split .001).".into();
            return false;
        }
        let display = name
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| file_name.to_owned());
        self.notice.clear();
        self.show(View::Password, "");
        self.file_job = job_id.map(|id| (id, path.clone()));
        self.password_target = Some(json!({"filePath":path,"name":display}));
        true
    }

    fn package_changed(&mut self) {
        self.show(View::Closed, "");
        self.notice = "The package changed. Review its archives and try again.".into();
    }

    pub fn open_package(&mut self, id: &str, groups: &[Value], saved: bool) {
        let saved = self
            .saved_packages
            .as_ref()
            .map_or(saved, |ids| ids.contains(id));
        if self.pending.is_some() {
            return;
        }
        let Some(scope) = PackageScope::capture(id, groups, &self.sets) else {
            self.package_changed();
            return;
        };
        self.notice.clear();
        self.show(View::Password, "");
        let members = self.sets.iter().filter(|s| s["packageId"] == id);
        let asking: Vec<_> = members
            .clone()
            .filter(|s| s["needsPassword"] == true && editable(s))
            .collect();
        let wrong =
            !asking.is_empty() && asking.iter().all(|s| s["failureKind"] == "wrongPassword");
        self.password_target = Some(
            json!({"packageId":id,"name":scope.name,"needsPassword":!asking.is_empty(),
            "failureKind":if wrong {"wrongPassword"} else {""},
            "packageSaved":saved, "hasPassword":saved || members.clone().any(|s| s["hasPassword"] == true)}),
        );
        self.package_scope = Some(scope);
    }

    fn password_set(&self) -> Option<&Value> {
        self.password_target
            .as_ref()
            .or_else(|| self.set(&self.target))
    }

    pub fn caret(&self) -> Option<Rect> {
        self.caret
    }

    /// Drain after a handled key, using the same action route as pointer hits.
    pub fn take_action(&mut self) -> Option<&'static str> {
        self.key_action.take()
    }

    /// Open only on the local host. Remote paths name folders on another machine.
    pub fn take_folder(&mut self) -> Option<String> {
        self.folder.take()
    }

    pub fn timer<M: 'static>(&mut self, cx: &mut Cx<'_, M>, name: &str) {
        if self.focus == FIELD && self.view.editor() {
            self.field.on_timer(cx, &mut self.input, self.rect, name);
        }
    }

    fn focus<M: 'static>(&mut self, cx: &mut Cx<'_, M>, id: &'static str) {
        if self.focus == FIELD && id != FIELD {
            cx.cancel_ime_composition();
            cx.set_ime_focus(None);
            self.field.field_mut().set_preedit(None);
            self.field.cancel_press();
            self.input.cancel();
        }
        self.focus = id;
        self.caret = None;
        cx.request_redraw_all();
    }

    fn scroll_event(&mut self, event: &Event) -> bool {
        self.visible()
            && !self.input.menu_open()
            && self
                .scrollbar
                .event(event, &mut self.scroll, self.scroll_max, self.scroll_page)
    }

    pub fn event<M: 'static>(&mut self, cx: &mut Cx<'_, M>, event: &Event) -> bool {
        if self.view == View::Closed {
            return false;
        }
        if self.scroll_event(event) {
            cx.request_redraw_all();
            return true;
        }
        if self.visible()
            && let Event::Wheel { dy, .. } = event
        {
            self.scroll = (self.scroll - dy).clamp(0., self.scroll_max);
            cx.request_redraw_all();
            return true;
        }
        if self.view.editor() && self.pending.is_none() {
            let focused = self.focus == FIELD;
            if focused {
                cx.set_ime_focus(Some(self.caret.unwrap_or(Rect::new(0., 0., -1., -1.))));
            }
            let result = self
                .input
                .framed_event(cx, &mut self.field, self.rect, focused, event);
            if result == FieldOutcome::Focus {
                self.focus(cx, FIELD);
            } else if result == FieldOutcome::Edited {
                self.notice.clear();
                cx.request_redraw_all();
            }
            if result.taken() {
                return true;
            }
        }
        if let Event::Press { x, y, .. } = event {
            if let Some(&(id, _)) = self.controls.iter().find(|(_, r)| r.contains(*x, *y)) {
                self.focus(cx, id);
            } else if !self.visible() {
                self.focus(cx, "");
            }
        }
        if !self.visible() && self.focus.is_empty() {
            return false;
        }
        if let Event::Key(k) = event {
            match self.apply_key(k) {
                KeyEffect::Close => {
                    self.focus(cx, "");
                    self.show(View::Closed, "");
                }
                KeyEffect::Focus(next) => self.focus(cx, next),
                KeyEffect::Action => cx.request_redraw_all(),
                KeyEffect::None => {}
            }
            return true;
        }
        matches!(event, Event::Text(_)) || self.visible() && matches!(event, Event::Wheel { .. })
    }

    /// Current keyboard focus target ID (never editor contents).
    pub fn focused(&self) -> &'static str {
        self.focus
    }

    /// Drive keyboard navigation and confirmation rules without a window host.
    pub fn key_event(&mut self, k: &mdshared_ui::host::KeyPress) -> bool {
        if self.view == View::Closed || (!self.visible() && self.focus.is_empty()) {
            return false;
        }
        match self.apply_key(k) {
            KeyEffect::Close => self.show(View::Closed, ""),
            KeyEffect::Focus(next) => {
                if self.focus == FIELD && next != FIELD {
                    self.field.field_mut().set_preedit(None);
                    self.field.cancel_press();
                    self.input.cancel();
                }
                self.focus = next;
                self.caret = None;
            }
            KeyEffect::Action | KeyEffect::None => {}
        }
        true
    }

    /// Insert text into the focused editor field (never returns editor contents).
    pub fn type_text(&mut self, text: &str) -> bool {
        if !self.view.editor() || self.pending.is_some() || self.focus != FIELD {
            return false;
        }
        let next = format!("{}{}", self.field.text(), text);
        self.field.field_mut().set_text(&next);
        self.notice.clear();
        true
    }

    fn apply_key(&mut self, k: &mdshared_ui::host::KeyPress) -> KeyEffect {
        let modified = k.mods.ctrl || k.mods.control || k.mods.alt;
        match k.name {
            Some(KeyName::Escape) => KeyEffect::Close,
            Some(KeyName::Tab) if !modified && !self.controls.is_empty() => {
                let n = self.controls.len();
                let i = self
                    .controls
                    .iter()
                    .position(|(id, _)| *id == self.focus)
                    .unwrap_or(0);
                let next = (i + if k.mods.shift { n - 1 } else { 1 }) % n;
                KeyEffect::Focus(self.controls[next].0)
            }
            Some(KeyName::Left | KeyName::Right)
                if matches!(self.view, View::Again | View::Remove)
                    && !modified
                    && !k.mods.shift
                    && !self.controls.is_empty() =>
            {
                let n = self.controls.len();
                let i = self
                    .controls
                    .iter()
                    .position(|(id, _)| *id == self.focus)
                    .unwrap_or(n - 1);
                let next = if k.name == Some(KeyName::Left) {
                    i.saturating_sub(1)
                } else {
                    (i + 1).min(n - 1)
                };
                KeyEffect::Focus(self.controls[next].0)
            }
            Some(KeyName::Enter | KeyName::Space)
                if !k.repeat
                    && !modified
                    && !k.mods.shift
                    && (self.focus != FIELD
                        || (k.name == Some(KeyName::Enter)
                            && self.field.field().preedit().is_none())) =>
            {
                let id = if self.focus == FIELD {
                    SUBMIT
                } else {
                    self.focus
                };
                if self.controls.iter().any(|(control, _)| *control == id) {
                    self.key_action = Some(id);
                    KeyEffect::Action
                } else {
                    KeyEffect::None
                }
            }
            _ => KeyEffect::None,
        }
    }

    /// Set actions take `archive.<verb>:<setId>`. `archive.extract:<jobId>,…`
    /// is for downloads without records; `archive.file` asks for a full path.
    pub fn action(&mut self, id: &str) -> Option<(String, Value)> {
        self.action_with_groups(id, &[])
    }

    /// Only a notice can widen a single-set prompt to a known package. Resolve
    /// the group at activation so a removed package falls back to its set.
    pub fn action_with_groups(&mut self, id: &str, groups: &[Value]) -> Option<(String, Value)> {
        let (verb, arg) = id.split_once(':').unwrap_or((id, ""));
        match verb {
            CLOSE => self.show(View::Closed, ""),
            // Only the shell can confirm a review with the live jobs and selection.
            _ if self.review.is_some() => return None,
            "archive.dismiss" => {
                if let Some(s) = self.set(arg) {
                    self.dismissed.insert(attempt(s));
                }
                if self.view == View::Inline && self.target == arg {
                    self.show(View::Closed, "");
                }
            }
            "archive.dismissReady" => self.completed.clear(),
            "archive.dismissMessage" => self.notice.clear(),
            _ if self.pending.is_some() => {}
            "archive.noticePassword" => {
                let set = self.set(arg).filter(|s| self.asking_for_password(s))?;
                let package = text(set, "packageId");
                if !package.is_empty()
                    && let Some(group) = groups.iter().find(|g| g["id"] == package)
                    && !text(group, "name").trim().is_empty()
                    && self.sets.iter().any(|other| {
                        other["id"] != arg
                            && other["packageId"] == package
                            && other["needsPassword"] == true
                            && editable(other)
                    })
                {
                    self.open_package(
                        text(group, "id"),
                        groups,
                        group["hasArchivePassword"] == true,
                    );
                } else {
                    return self.action(&format!("archive.inline:{arg}"));
                }
            }
            "archive.file" if self.remote && arg.is_empty() => {
                self.show(View::ServerFiles, "");
                return self.browse(None);
            }
            "archive.file" if !self.remote => {
                self.notice.clear();
                self.show(View::File, "");
                self.field.field_mut().set_text(arg);
            }
            #[cfg(not(test))]
            "archive.browseLocal" if !self.remote && self.view == View::File => {
                let paths = mdshared_ui::platform::pick_files(
                    None,
                    "Archive volumes",
                    &[
                        "zip", "rar", "7z", "tar", "gz", "bz2", "xz", "zst", "tgz", "tbz", "tbz2",
                        "txz", "tzst", "001",
                    ],
                );
                match paths.as_slice() {
                    [] => {}
                    [path] if path.to_str().is_some() => {
                        self.field.field_mut().set_text(path.to_str().unwrap());
                        self.focus = FIELD;
                        self.notice.clear();
                    }
                    _ => self.notice = "Choose one archive or its first volume.".into(),
                }
            }
            PASSWORD_FILE if !self.remote => {
                let path = if !arg.is_empty() {
                    arg.trim().to_owned()
                } else if self.view == View::File {
                    self.field.text().trim().to_owned()
                } else {
                    return None;
                };
                self.open_file_password(path, None, None);
            }
            "archive.previous" => self.record_page = self.record_page.saturating_sub(1),
            "archive.next" => self.record_page = self.record_page.saturating_add(1),
            "archive.extract" if !arg.is_empty() => {
                return self.plan(None, arg.split(','));
            }
            "archive.confirm" if self.view == View::Again && self.target.is_empty() => {
                if !self.retries.iter().all(|(id, key)| {
                    self.set(id)
                        .is_some_and(|s| can_run(s) && attempt(s) == *key)
                }) {
                    self.show(View::Closed, "");
                    self.notice =
                        "The selection changed. Review the archives and try again.".into();
                    return None;
                }
                self.view = View::Closed;
                return self.next_request();
            }
            _ if self.remote && self.view == View::ServerFiles => {
                return self.picker_action(id);
            }
            "archive.more" if self.view == View::Inline => {
                self.view = View::Password;
                self.focus = FIELD;
                self.controls.clear();
                self.caret = None;
            }
            SUBMIT
                if !self.remote
                    && self.view == View::File
                    && !self.field.text().trim().is_empty() =>
            {
                let path = self.field.text().trim().to_owned();
                if file_name_of(&path).is_none() {
                    self.notice = "Enter a full archive file path first.".into();
                    return None;
                }
                return self.send("archive.extract", json!({"filePath":path}));
            }
            SUBMIT | FORGET if matches!(self.view, View::Password | View::Inline) => {
                if let Some(id) = self
                    .password_target
                    .as_ref()
                    .and_then(|t| t["packageId"].as_str())
                    && self.package_scope.as_ref().is_none_or(|scope| {
                        PackageScope::capture(id, groups, &self.sets).as_ref() != Some(scope)
                    })
                {
                    self.package_changed();
                    return None;
                }
                let set = self.password_set()?;
                if !editable(set) {
                    return None;
                }
                let password = if verb == FORGET && set["hasPassword"] == true {
                    ""
                } else if verb == SUBMIT && !self.field.is_empty() {
                    self.field.text()
                } else {
                    return None;
                };
                let mut body = json!({"password":password});
                if self.password_target.is_some() {
                    let key = if set["packageId"].is_string() {
                        "packageId"
                    } else {
                        "filePath"
                    };
                    body[key] = set[key].clone();
                } else {
                    body["setId"] = json!(self.target);
                }
                return self.send("archive.setPassword", body);
            }
            _ => {
                let id = if arg.is_empty() {
                    self.target.clone()
                } else {
                    arg.to_owned()
                };
                let set = self.set(&id)?;
                let state = text(set, "state");
                match verb {
                    "archive.password" => self.open(&id),
                    "archive.primary" => {
                        let action = if set["needsPassword"] == true {
                            "password"
                        } else if state == "completed"
                            && !self.remote
                            && !text(set, "destination").is_empty()
                        {
                            "output"
                        } else if matches!(state, "failed" | "completed") && can_run(set) {
                            "retry"
                        } else {
                            "details"
                        };
                        return self.action(&format!("archive.{action}:{id}"));
                    }
                    "archive.inline" if set["needsPassword"] == true && editable(set) => {
                        if self.inline() && self.target == id {
                            self.focus = FIELD;
                            return None;
                        }
                        self.notice.clear();
                        self.show(View::Inline, &id);
                    }
                    "archive.details" => self.show(View::Details, &id),
                    "archive.output" | "archive.source"
                        if !self.remote && (verb == "archive.source" || state == "completed") =>
                    {
                        let key = if verb == "archive.output" {
                            "destination"
                        } else {
                            "directory"
                        };
                        let path = text(set, key);
                        if !path.is_empty() {
                            self.folder = Some(path.to_owned());
                            self.completed.retain(|other| other != &id);
                        }
                    }
                    "archive.cancel" if matches!(state, "waiting" | "extracting") => {
                        return self.send("archive.cancel", json!({"setId":id}));
                    }
                    "archive.retry" if can_run(set) => {
                        if state == "completed" {
                            self.show(View::Again, &id);
                        } else {
                            return self.send("archive.retry", json!({"setId":id}));
                        }
                    }
                    "archive.remove" if state != "extracting" => self.show(View::Remove, &id),
                    "archive.confirm" if self.target == id => match self.view {
                        View::Again if state == "completed" && can_run(set) => {
                            return self.send("archive.retry", json!({"setId":id}));
                        }
                        View::Remove if state != "extracting" => {
                            return self.send("archive.remove", json!({"setId":id}));
                        }
                        _ => {
                            self.notice = "The extraction changed. Check its current state.".into()
                        }
                    },
                    _ => {}
                }
            }
        }
        None
    }

    fn send(&mut self, kind: &'static str, body: Value) -> Option<(String, Value)> {
        self.pending = Some(kind);
        self.notice.clear();
        if self.view != View::File {
            self.field.clear();
        }
        self.input.cancel();
        self.field.cancel_press();
        self.field.field_mut().set_preedit(None);
        self.caret = None;
        self.controls.clear();
        self.focus = CLOSE;
        Some((kind.to_owned(), body))
    }

    pub(crate) fn refresh_before_retry(&mut self) -> Option<(String, Value)> {
        if self.pending.is_none() && !self.retries.is_empty() {
            self.send("archive.list", json!({}))
        } else {
            None
        }
    }

    pub(crate) fn refreshing_retries(&self) -> bool {
        self.pending == Some("archive.list")
    }

    /// The shell has already matched replyTo. Even a malformed reply ends the request.
    pub fn reply(&mut self, kind: &str, payload: &Value) {
        let Some(expected) = self.pending.take() else {
            return;
        };
        if expected == "archive.list" {
            if kind != "archive.listResult" || !payload["sets"].is_array() || payload["ok"] == false
            {
                self.retries.clear();
                self.notice = "Couldn't refresh extraction records. Review remaining archives before retrying.".into();
            }
            return;
        }
        let response = match expected {
            "folders.browse" => "folders.browseResult",
            "archive.extract" => "archive.extractResult",
            _ => "archive.actionResult",
        };
        if kind != "error" && kind != response && kind != expected {
            self.retries.clear();
            self.notice = "Unexpected Host reply. Check the archive before retrying.".into();
            if self.view.editor() {
                self.focus = FIELD;
            }
            return;
        }
        if expected == "folders.browse" {
            self.browse_reply(kind, payload);
            return;
        }
        let extract = expected == "archive.extract";
        let ignored = payload["ignored"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let accepted = count(payload, "sets");
        if kind == "error" || payload["ok"] != true || (extract && accepted == 0) {
            self.retries.clear();
            self.notice = [
                text(payload, "error"),
                text(payload, "message"),
                ignored.first().map_or("", |i| text(i, "reason")),
            ]
            .into_iter()
            .find(|msg| !msg.is_empty())
            .unwrap_or(
                "The Host did not confirm the request. Check the extraction before retrying.",
            )
            .to_owned();
            if self.view.editor() {
                self.focus = FIELD;
            }
            return;
        }
        self.show(View::Closed, "");
        self.notice = if !ignored.is_empty() {
            format!(
                "Extraction requested for {accepted}; {} skipped. {}: {}",
                ignored.len(),
                text(&ignored[0], "item"),
                text(&ignored[0], "reason")
            )
        } else {
            String::new()
        };
        if !ignored.is_empty() {
            self.retries.clear();
        }
    }

    fn editor(&mut self, ui: &mut Ui<'_, '_>, r: Rect) {
        self.rect = r;
        let focused = self.focus == FIELD && self.pending.is_none();
        let pal = ui.pal;
        field::draw_frame(
            ui.p,
            &pal,
            r,
            field::FrameStyle::Toolkit,
            field::FrameState {
                focused,
                disabled: self.pending.is_some(),
                ..Default::default()
            },
        );
        if self.pending.is_none() {
            self.controls.push((FIELD, r));
        }
        if let Some(clear) = self.field.clear_rect(r) {
            ui.p.text_center(Face::Ui, 15., clear, "×", pal.muted);
        }
        let rect = self.field.text_rect(r);
        let face = self.field.face();
        let placeholder = match self.view {
            View::File => "Full path to an archive volume",
            View::Inline => "Archive password",
            _ => "",
        };
        let caret = self.field.field_mut().draw_with_caret(
            ui.p,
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
        self.caret = focused.then_some(caret);
    }

    fn button(
        &mut self,
        ui: &mut Ui<'_, '_>,
        r: Rect,
        id: &'static str,
        label: &str,
        enabled: bool,
    ) {
        let enabled = enabled && (self.pending.is_none() || id == CLOSE);
        if enabled {
            self.controls.push((id, r));
        }
        ui.button(
            r,
            id,
            label,
            enabled,
            matches!(id, SUBMIT | "archive.confirm" | CONFIRM_SELECTION),
            self.focus == id,
        );
    }

    pub fn bar(
        &mut self,
        p: &mut Painter<'_>,
        area: Rect,
        dark: bool,
        hit: &mut dyn FnMut(Rect, &str),
    ) -> Rect {
        let pal = if dark { DARK } else { LIGHT };
        let mut ui = Ui { p, hit, pal, dark };
        let mut rest = area;
        self.bar_bounds = None;
        if !self.visible() && (!self.notice.is_empty() || self.pending.is_some()) {
            let waiting = self.pending.is_some();
            let msg = if waiting {
                "Waiting for the Host…"
            } else {
                &self.notice
            };
            let h =
                ui.p.paragraph_height(Face::Ui, 12.5, (rest.w - 105.).max(1.), msg);
            let r = ui.row(&mut rest, (h + 16.).clamp(43., 100.), !waiting);
            let clip = ui.p.clip(r);
            ui.p.paragraph(Face::Ui, 12.5, r.x, r.y, (r.w - 81.).max(1.), msg, pal.text);
            ui.p.restore(clip);
            if !waiting {
                ui.button(
                    Rect::new(r.right() - 70., r.y, 70., 26.),
                    "archive.dismissMessage",
                    "Dismiss",
                    true,
                    false,
                    false,
                );
            }
        }
        let asking = self.asking();
        let ready = self.ready();
        if let Some(s) = asking.first().or_else(|| ready.last()) {
            let pwd = !asking.is_empty();
            let name = text(s, "name");
            let id = text(s, "id");
            let mut message = if !pwd {
                format!("Extraction completed: \"{name}\".")
            } else if s["failureKind"] == "wrongPassword" {
                format!(
                    "The password for \"{name}\" was wrong, so it wasn't extracted. The download is fine."
                )
            } else {
                format!("\"{name}\" needs a password to extract. The download is fine.")
            };
            let n = if pwd { asking.len() } else { ready.len() };
            if n > 1 && pwd {
                if n == 2 {
                    message.push_str(" 1 more archive needs one too.");
                } else {
                    message.push_str(&format!(" {} more archives need one too.", n - 1));
                }
            } else if n > 1 {
                message = format!("Extraction completed: \"{name}\" and {} more.", n - 1);
            }
            let r = ui.row(&mut rest, 43., pwd);
            ui.p.text(
                Face::Ui,
                12.5,
                r.x,
                r.cy(),
                &message,
                pal.text,
                (r.w - 215.).max(0.),
            );
            let (action, label, dismiss) = if pwd {
                (
                    format!("archive.noticePassword:{id}"),
                    "Enter Password…",
                    format!("archive.dismiss:{id}"),
                )
            } else if self.remote || text(s, "destination").is_empty() {
                (
                    format!("archive.details:{id}"),
                    "Details",
                    "archive.dismissReady".into(),
                )
            } else {
                (
                    format!("archive.output:{id}"),
                    "Open Folder",
                    "archive.dismissReady".into(),
                )
            };
            ui.button(
                Rect::new(r.right() - 195., r.y, 123., 26.),
                &action,
                label,
                self.pending.is_none(),
                true,
                false,
            );
            ui.button(
                Rect::new(r.right() - 62., r.y, 62., 26.),
                &dismiss,
                "Dismiss",
                true,
                false,
                false,
            );
        }
        if self.view == View::Inline {
            self.controls.clear();
            let narrow = rest.w < 660.;
            let r = ui.row(&mut rest, if narrow { 78. } else { 43. }, false);
            let name = self.set(&self.target).map_or("", |s| text(s, "name"));
            let field_w = (r.w - 291.).clamp(70., 180.);
            let start = if narrow {
                r.x
            } else {
                r.right() - 291. - field_w
            };
            let cy = r.y + 13.;
            let key = if dark { [240, 179, 52] } else { [138, 90, 0] };
            ui.p.rbox(Rect::new(r.x + 7., cy - 6., 7., 7.), 3.5, key);
            for i in 0..8 {
                ui.p.fill(
                    Rect::new(r.x + 8. - i as f32, cy - 1. + i as f32, 2., 2.),
                    key,
                );
            }
            ui.p.fill(Rect::new(r.x + 3., cy + 4., 3., 2.), key);
            ui.p.text(Face::Ui, 12.5, r.x + 20., cy, "Password for", pal.text, 75.);
            ui.p.text(
                Face::Semibold,
                12.5,
                r.x + 95.,
                cy,
                &format!("{name}:"),
                pal.text,
                (if narrow { r.w } else { start - r.x - 10. } - 95.).max(0.),
            );
            let y = r.bottom() - 26.;
            self.editor(&mut ui, Rect::new(start, y, field_w, 26.));
            self.button(
                &mut ui,
                Rect::new(r.right() - 281., y, 172., 26.),
                SUBMIT,
                "Extract with this password",
                !self.field.is_empty(),
            );
            self.button(
                &mut ui,
                Rect::new(r.right() - 99., y, 59., 26.),
                "archive.more",
                "More…",
                true,
            );
            self.button(
                &mut ui,
                Rect::new(r.right() - 30., y, 30., 26.),
                CLOSE,
                "×",
                true,
            );
            self.input.draw_menu(ui.p, &pal, area);
        }
        if self.visible() && rest.y > area.y {
            self.bar_bounds = Some(Rect::new(area.x, area.y, area.w, rest.y - area.y));
        }
        rest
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
        self.controls.clear();
        let pal = if dark { DARK } else { LIGHT };
        // The shell scrims the workspace including notices. The approved sheet
        // leaves the notice lit but modal (no hit targets behind the sheet).
        let mut bounds = bounds;
        if let Some(bar) = self
            .bar_bounds
            .filter(|r| r.y == bounds.y && r.w == bounds.w)
        {
            self.bar(p, bar, dark, &mut |_, _| {});
            bounds.y += bar.h;
            bounds.h = (bounds.h - bar.h).max(0.);
        }
        let mut ui = Ui { p, hit, pal, dark };
        if self.view == View::ServerFiles {
            self.draw_picker(&mut ui, bounds);
            return;
        }
        let set = self.password_set().unwrap_or(&Value::Null);
        let name = text(set, "name");
        let state = text(set, "state");
        let needed = set["needsPassword"] == true;
        let wrong = set["failureKind"] == "wrongPassword";
        let saved = set["hasPassword"] == true;
        let mut actions = Vec::new();
        let (title, hint) = match self.view {
            View::Password => {
                let about = "This is for the archive itself, not for the download or the site it came from.";
                let hint = if self.password_target.is_some() && set["packageId"].is_string() {
                    if wrong {
                        format!(
                            "The password tried for \"{name}\" was wrong. {about} It is used for every archive in this package, including files that haven't downloaded yet."
                        )
                    } else if needed {
                        format!(
                            "An archive in \"{name}\" needs its password before it can be extracted. {about} It is used for every archive in this package."
                        )
                    } else {
                        format!(
                            "The password for the archives in \"{name}\". {about} It is used for every archive in this package, including ones still downloading."
                        )
                    }
                } else if wrong {
                    format!("The password tried for \"{name}\" was wrong. Enter the right one and extraction runs again. {about}")
                } else if needed {
                    format!("\"{name}\" needs its password before it can be extracted. {about}")
                } else {
                    format!("The password for \"{name}\". {about} It is saved for when this archive is extracted.")
                };
                (if wrong { "Wrong archive password" } else { "Archive password" }, hint)
            }
            View::File => ("Extract archive", "Enter the full path of an archive on the current Host. For multipart archives, choose the first volume.".to_owned()),
            View::Again => match &self.review {
                Some(review) => ("Review extraction", review.hint()),
                None if self.target.is_empty() => ("Extract again?", format!("Run extraction again for {} archives? The Extraction page in Options decides what happens to files that are already there.", self.retries.len())),
                None => ("Extract again?", format!("Extract \"{name}\" again? The Extraction page in Options decides what happens to files that are already there.")),
            },
            View::Remove => ("Delete extraction record?", format!("Forget the extraction record for \"{name}\", and any archive password saved for it? No file is deleted, neither the archive nor what was extracted.")),
            View::Details => {
                let status = label(set);
                let mut info = vec![format!("\"{name}\" — {status}")];
                for key in ["stateText", "failureMessage", "note", "destination","directory"] {
                    if !text(set,key).is_empty() {
                        let value = text(set,key);
                        match key {
                            "destination" => info.push(format!("Extracted to: {value}")),
                            "directory" => info.push(format!("Archive folder: {value}")),
                            _ if value != status && !info.iter().any(|s| s == value) => info.push(value.to_owned()),
                            _ => {}
                        }
                    }
                }
                for (key, label) in [("missingVolumes","Missing"), ("failedVolumes","Failed"),
                    ("downloadingVolumes","Downloading"), ("pausedVolumes","Paused"), ("heldVolumes","Held"), ("queuedVolumes","Queued")] {
                    if let Some(values) = set[key].as_array().filter(|v| !v.is_empty()) {
                        let names = values.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ");
                        info.push(format!("{label} ({}): {names}", values.len()));
                    }
                }
                if saved && state != "completed" && !needed {
                    info.push("A password is saved for this archive.".into());
                }
                if state == "failed" && !matches!(text(set, "failureKind"), "cancelled" | "missingVolume") {
                    info.push("The downloaded files are fine, and they are kept.".into());
                }
                if set["archivesDeleted"] == true {
                    info.push("Archive removed after extraction.".into());
                } else if editable(set) {
                    actions.push(("archive.password", if needed { "Enter password…" } else { "Archive password…" }));
                }
                if can_run(set) {
                    actions.push(("archive.retry", match state {
                        "completed" => "Extract again…",
                        "failed" => "Retry extraction",
                        _ => "Extract",
                    }));
                }
                if matches!(state, "extracting" | "waiting") {
                    actions.push(("archive.cancel", "Cancel extraction"));
                }
                if !self.remote && state == "completed" && !text(set,"destination").is_empty() {
                    actions.push(("archive.output", "Open extracted folder"));
                }
                if !self.remote
                    && !text(set, "directory").is_empty()
                    && (state != "completed"
                        || !text(set, "directory").eq_ignore_ascii_case(text(set, "destination")))
                {
                    actions.push(("archive.source", "Open archive folder"));
                }
                if state != "extracting" {
                    actions.push(("archive.remove", "Delete extraction record…"));
                }
                ("Extraction", info.join("\n"))
            }
            _ => return,
        };
        let width = bounds.w.min(520.);
        let w = (width - 38.).max(1.);
        let feedback = if self.pending.is_some() {
            "Waiting for the Host…"
        } else {
            &self.notice
        };
        let message_h = if feedback.is_empty() {
            0.
        } else {
            (ui.p.paragraph_height(Face::Ui, 12., w, feedback) + 12.).min(80.)
        };
        let extra = if self.view.editor() {
            50.
        } else {
            actions.len().div_ceil(2) as f32 * 38.
        };
        let full_h = ui.p.paragraph_height(Face::Ui, 12., w, &hint);
        let hint_h = full_h.min((bounds.h - 156. - message_h - extra).max(20.));
        self.scroll_max = (full_h - hint_h).max(0.);
        self.scroll_page = hint_h;
        self.scroll = self.scroll.min(self.scroll_max);
        let height = 156. + message_h + hint_h + extra;
        let panel = Rect::new(
            bounds.cx() - width / 2.,
            bounds.cy() - height / 2.,
            width,
            height,
        );
        let x = panel.x + 19.;
        let mut y = panel.y + 72.;
        ui.p.shadow(panel, 10., dark);
        ui.p.frame(
            panel,
            10.,
            if dark { [44; 3] } else { pal.popup },
            pal.popup_line,
        );
        ui.p.text(
            Face::Semibold,
            16.,
            x,
            panel.y + 28.,
            title,
            pal.text,
            w - 32.,
        );
        ui.p.fill(
            Rect::new(panel.x + 1., panel.y + 55., width - 2., 1.),
            pal.line,
        );
        ui.button(
            Rect::new(x + w - 30., panel.y + 15., 30., 26.),
            CLOSE,
            "×",
            true,
            false,
            false,
        );
        let clip = ui.p.clip(Rect::new(x, y, w, hint_h));
        ui.p.paragraph(Face::Ui, 12., x, y - self.scroll, w, &hint, pal.muted);
        ui.p.restore(clip);
        if self.scroll_max > 0. {
            let h = (hint_h * hint_h / full_h).max(12.);
            self.scrollbar.draw(
                ui.p,
                Rect::new(panel.right() - 18., y, 18., hint_h),
                Rect::new(
                    panel.right() - 10.,
                    y + (hint_h - h) * self.scroll / self.scroll_max,
                    4.,
                    h,
                ),
                pal.muted,
            );
        } else {
            self.scrollbar.clear();
        }
        y += hint_h + 12.;
        if message_h > 0. {
            let clip = ui.p.clip(Rect::new(x, y, w, message_h));
            ui.p.paragraph(Face::Ui, 12., x, y, w, feedback, pal.warn);
            ui.p.restore(clip);
            y += message_h;
        }
        if self.view.editor() {
            ui.p.text(
                Face::Ui,
                12.,
                x,
                y + 8.,
                if self.view == View::File {
                    "Archive path"
                } else {
                    "Archive password"
                },
                pal.muted,
                w,
            );
            if self.view == View::File && !self.remote && w >= 200. {
                self.editor(&mut ui, Rect::new(x, y + 20., w - 88., 30.));
                self.button(
                    &mut ui,
                    Rect::new(x + w - 80., y + 20., 80., 30.),
                    "archive.browseLocal",
                    "Browse…",
                    true,
                );
            } else {
                self.editor(&mut ui, Rect::new(x, y + 20., w, 30.));
            }
        }
        for (i, &(id, label)) in actions.iter().enumerate() {
            let r = Rect::new(
                x + (i % 2) as f32 * (w + 8.) / 2.,
                y + (i / 2) as f32 * 38.,
                (w - 8.) / 2.,
                30.,
            );
            self.button(&mut ui, r, id, label, true);
        }
        let y = panel.bottom() - 43.;
        if dark {
            ui.p.rbox(
                Rect::new(panel.x + 1., y - 13., width - 2., 55.),
                9.,
                [38; 3],
            );
            ui.p.fill(Rect::new(panel.x + 1., y - 13., width - 2., 12.), [38; 3]);
        }
        ui.p.fill(Rect::new(panel.x + 1., y - 13., width - 2., 1.), pal.line);
        let cancel = Rect::new(x + w - 65., y, 65., 30.);
        match self.view {
            View::Password => {
                let primary = if needed {
                    "Extract with this password"
                } else {
                    "Save password"
                };
                let left = ((w - 81.) * 0.54).min(if needed { 184. } else { 120. });
                let forget = (w - 81. - left).min(156.);
                self.button(
                    &mut ui,
                    Rect::new(cancel.x - 16. - forget - left, y, left, 30.),
                    SUBMIT,
                    primary,
                    !self.field.is_empty(),
                );
                self.button(
                    &mut ui,
                    Rect::new(cancel.x - 8. - forget, y, forget, 30.),
                    FORGET,
                    "Forget saved password",
                    saved,
                );
            }
            View::File => {
                let has_path = !self.field.text().trim().is_empty();
                let pwd = ((w - 81.) * 0.54).min(132.);
                let extract = (w - 81. - pwd).min(110.);
                self.button(
                    &mut ui,
                    Rect::new(cancel.x - 16. - pwd - extract, y, extract, 30.),
                    SUBMIT,
                    "Extract",
                    has_path,
                );
                self.button(
                    &mut ui,
                    Rect::new(cancel.x - 8. - pwd, y, pwd, 30.),
                    PASSWORD_FILE,
                    "Set password…",
                    has_path,
                );
            }
            View::Again | View::Remove => {
                let (id, label) = match self.view {
                    View::Again => match &self.review {
                        Some(review) => (CONFIRM_SELECTION, review.button()),
                        None => ("archive.confirm", "Extract again"),
                    },
                    _ => ("archive.confirm", "Delete"),
                };
                self.button(
                    &mut ui,
                    Rect::new(cancel.x - 158., y, 150., 30.),
                    id,
                    label,
                    true,
                );
            }
            _ => {}
        }
        let close = if self.view == View::Details || self.pending.is_some() {
            "Close"
        } else {
            "Cancel"
        };
        self.button(&mut ui, cancel, CLOSE, close, true);
        if self.view.editor() {
            self.input.draw_menu(ui.p, &pal, bounds);
        }
    }
}

struct Ui<'a, 'p> {
    p: &'a mut Painter<'p>,
    hit: &'a mut dyn FnMut(Rect, &str),
    pal: Palette,
    dark: bool,
}

impl Ui<'_, '_> {
    fn record_row(&mut self, rest: &mut Rect) -> Rect {
        let r = Rect::new(rest.x, rest.y, rest.w, 31.);
        self.p.fill(r, if self.dark { [24; 3] } else { [255; 3] });
        self.p
            .fill(Rect::new(r.x, r.bottom() - 1., r.w, 1.), self.pal.line);
        rest.y += r.h;
        rest.h -= r.h;
        Rect::new(r.x + 12., r.y + 3., r.w - 24., 24.)
    }

    fn row(&mut self, rest: &mut Rect, height: f32, warning: bool) -> Rect {
        let h = rest.h.min(height);
        let row = Rect::new(rest.x, rest.y, rest.w, h);
        self.p.fill(
            row,
            if warning {
                self.pal.warn_bg
            } else if self.dark {
                [27, 42, 51]
            } else {
                self.pal.on
            },
        );
        self.p.fill(
            Rect::new(row.x, row.bottom() - 1., row.w, 1.),
            self.pal.line,
        );
        rest.y += h;
        rest.h -= h;
        Rect::new(row.x + 12., row.y + 8., row.w - 24., h - 17.)
    }

    fn button(
        &mut self,
        r: Rect,
        id: &str,
        label: &str,
        enabled: bool,
        primary: bool,
        focused: bool,
    ) {
        let pal = self.pal;
        if focused && enabled && crate::feedback::keyboard() {
            self.p.rbox(r.inset(-2.), 6., pal.accent);
            self.p.rbox(r.inset(-1.), 5., pal.popup);
        }
        let color =
            if !enabled && (id != SUBMIT || label != "Extract with this password" || r.h > 26.) {
                self.p.frame(r, 4., pal.pane, pal.line);
                pal.muted
            } else if primary && self.dark {
                self.p.rbox(r, 5., [74, 163, 240]);
                [11, 26, 36]
            } else if primary {
                self.p.rbox(r, 4., pal.accent);
                pal.on_accent
            } else {
                if !matches!(label, "Dismiss" | "×") {
                    self.p.frame(r, 4., pal.field, pal.line);
                }
                pal.text
            };
        let clip = self.p.clip(r.inset(2.));
        self.p.text_center(
            if primary { Face::Semibold } else { Face::Ui },
            if r.h > 26. { 12.5 } else { 12. },
            r,
            label,
            color,
        );
        self.p.restore(clip);
        if enabled {
            (self.hit)(r, id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hint_thumb_drags_outside_the_track_and_consumes_release() {
        use mdshared_text::Bitmap;
        use mdshared_ui::{gfx::Gfx, host::Button};
        let mut a = Archive::default();
        a.show(View::File, "");
        let mut bitmap = Bitmap::new(320, 226);
        let mut gfx = Gfx::new();
        a.draw(
            &mut Painter::new(&mut bitmap, &mut gfx, 1.),
            Rect::new(0., 0., 320., 226.),
            false,
            &mut |_, _| {},
        );
        assert!(a.scroll_max > 0.);
        assert!(a.scroll_event(&Event::Press {
            x: 304.,
            y: 74.,
            button: Button::Left,
            clicks: 1,
        }));
        assert!(a.scroll_event(&Event::PointerMove { x: 100., y: 140. }));
        assert_eq!(a.scroll, a.scroll_max);
        let release = Event::Release {
            x: 100.,
            y: 60.,
            button: Button::Left,
        };
        assert!(a.scroll_event(&release));
        assert_eq!(a.scroll, 0.);
        assert!(!a.scroll_event(&release));
    }

    fn locked() -> Value {
        json!({"id":"a", "name":"secret.zip", "state":"failed", "needsPassword":true,
            "failureKind":"wrongPassword", "attempts":2, "hasPassword":true})
    }

    #[test]
    fn mismatched_reply_ends_batch_and_leaves_a_dismissible_notice() {
        let mut a = Archive::default();
        a.update(&[
            json!({"id":"s1","jobIds":["a"],"state":"failed"}),
            json!({"id":"s2","jobIds":["b"],"state":"failed"}),
        ]);
        assert!(!a.has_notice());
        assert!(a.action("archive.extract:a,b").is_some());
        assert!(a.has_notice());
        a.reply("archive.extractResult", &json!({"ok":true,"sets":[{}]}));
        assert!(a.pending.is_none() && a.next_request().is_none());
        assert!(a.has_notice());
        a.action("archive.dismissMessage");
        assert!(!a.has_notice());
        assert!(a.action("archive.extract:c").is_some());
        a.reply("unknown", &json!({"ok":true}));
        assert!(a.pending.is_none() && a.has_notice());
    }

    #[test]
    fn wrong_browse_result_cannot_supply_paths_or_block_refresh() {
        let mut a = Archive::default();
        a.configure(true, true);
        assert!(a.action("archive.file").is_some());
        a.reply(
            "archive.actionResult",
            &json!({"ok":true,"files":[{"path":"/wrong.zip"}]}),
        );
        assert!(a.pending.is_none() && !a.notice.is_empty());
        assert!(a.action("archive.row0").is_none());
        assert!(a.action(SUBMIT).is_none());
        assert_eq!(a.action("archive.refresh").unwrap().0, "folders.browse");
    }

    #[test]
    fn standalone_records_follow_job_membership_and_never_delete_files() {
        let mut a = Archive::default();
        a.update(&[
            json!({"id":"disk","state":"downloaded","jobIds":[]}),
            json!({"id":"linked","state":"waiting","jobIds":["gone","live"]}),
        ]);
        let jobs = [json!({"id":"live"})];
        assert_eq!(a.records(&jobs, false).count(), 1);
        assert_eq!(a.records(&jobs, true).count(), 2);
        assert_eq!(a.records(&[], false).count(), 2);
        assert!(a.action("archive.remove:disk").is_none());
        assert_eq!(
            a.action("archive.confirm"),
            Some(("archive.remove".into(), json!({"setId":"disk"})))
        );
    }

    #[cfg(windows)]
    #[test]
    fn linked_details_survive_source_removal_and_keep_inline_password_separate() {
        use mdshared_text::Bitmap;
        use mdshared_ui::gfx::Gfx;
        let mut gfx = Gfx::new();
        let mut bitmap = Bitmap::new(1600, 800);
        let mut p = Painter::new(&mut bitmap, &mut gfx, 1.);
        let bounds = Rect::new(0., 0., 1600., 800.);
        let mut a = Archive::default();
        let mut list = crate::list::List::default();
        list.show_extraction = true;
        list.archive_actions = true;
        let mut protected = locked();
        protected["jobIds"] = json!(["job1"]);
        let removed = json!({"id":"b","state":"completed","archivesDeleted":true,
            "jobIds":["job2"],"destination":"C:\\output","name":"done.zip"});
        a.update(&[protected.clone(), removed.clone()]);
        let jobs = [
            json!({"id":"job1","state":"completed","archive":protected}),
            json!({"id":"job2","state":"completed","archive":removed,
                "fileRemovedAfterExtraction":true}),
        ];
        let mut hits = Vec::new();
        let rest = a.standalone(&mut p, bounds, true, &jobs, "", &mut |_, _| {
            panic!("linked records should only appear in the job list")
        });
        crate::list::draw(&mut p, rest, &mut list, &jobs, true, &mut |r, id| {
            hits.push((r, id.to_owned()))
        });
        let target = |key: &str| hits.iter().find(|(_, id)| id == key).unwrap();
        let mut passwords = hits.iter().filter(|(_, id)| id == "password:job1");
        let status = passwords.next().unwrap();
        let lock = passwords.next().unwrap();
        assert!(status.0.right() < lock.0.x && lock.0.right() <= target("archive.details:a").0.x);
        a.action(&target("archive.details:b").1);
        assert!(a.view == View::Details && a.target == "b");
        let mut actions = Vec::new();
        a.draw(&mut p, bounds, true, &mut |_, id| {
            actions.push(id.to_owned())
        });
        assert!(actions.iter().any(|id| id == "archive.output"));
        assert!(actions.iter().any(|id| id == "archive.remove"));
        assert!(!actions.iter().any(|id| id == "archive.retry"));
    }

    #[test]
    fn selection_review_uses_live_confirmation_for_pointer_and_keyboard() {
        use mdshared_text::Bitmap;
        use mdshared_ui::gfx::Gfx;
        let mut gfx = Gfx::new();
        let mut bitmap = Bitmap::new(640, 480);
        let mut p = Painter::new(&mut bitmap, &mut gfx, 1.);
        let mut a = Archive::default();
        let jobs = [
            json!({"id":"a","fileName":"one.zip"}),
            json!({"id":"b","fileName":"note.txt"}),
        ];
        assert!(a.extract_selected(&jobs, ["a", "b"]).is_none());
        let mut hits = Vec::new();
        a.draw(&mut p, Rect::new(0., 0., 640., 480.), true, &mut |_, id| {
            hits.push(id.to_owned())
        });
        assert!(hits.iter().any(|id| id == CONFIRM_SELECTION));
        assert!(!hits.iter().any(|id| id == "archive.confirm"));
        assert_eq!(a.focus, CLOSE);
        assert_eq!(
            a.controls.iter().map(|&(id, _)| id).collect::<Vec<_>>(),
            [CONFIRM_SELECTION, CLOSE]
        );
        assert!(a.action("archive.confirm").is_none() && a.visible());
        a.key_action = Some(CONFIRM_SELECTION);
        a.action(CLOSE);
        assert!(a.take_action().is_none() && !a.visible());
        assert!(a.confirm_selection(&jobs, ["a", "b"]).is_none());
    }

    #[test]
    fn archived_selection_cannot_bypass_confirmation_or_duplicate_job_ids() {
        let mut a = Archive::default();
        a.update(&[
            json!({"id":"done","state":"completed","jobIds":["j1"]}),
            json!({"id":"gone","state":"completed","archivesDeleted":true,"jobIds":["j2"]}),
            json!({"id":"running","state":"extracting","jobIds":["j3"]}),
        ]);
        assert!(a.action("archive.extract:j1,j2,j3").is_none());
        assert!(a.action("archive.password:gone").is_none() && !a.visible());
        assert!(a.action("archive.extract:j1,j4,j4").is_none());
        assert_eq!(
            a.action("archive.extract:j4,j4").unwrap().1,
            json!({"jobIds":["j4"]})
        );
    }

    #[test]
    fn package_and_advance_password_use_exclusive_targets() {
        let mut a = Archive::default();
        let groups = [json!({"id":"pkg","name":"Example","jobIds":["j"]})];
        a.open_package("pkg", &groups, true);
        a.update(&[]);
        assert_eq!(
            a.action_with_groups(FORGET, &groups).unwrap().1,
            json!({"packageId":"pkg","password":""})
        );
        a.reply("archive.actionResult", &json!({"ok":true}));
        a.action("archive.passwordFile:/downloads/example.zip");
        a.field.field_mut().set_text("test");
        a.reply("archive.actionResult", &json!({"ok":true}));
        assert_eq!(
            a.action(SUBMIT).unwrap().1,
            json!({"filePath":"/downloads/example.zip","password":"test"})
        );
        assert!(a.field.is_empty());
    }

    #[test]
    fn remote_paths_are_display_only_and_notification_preference_is_respected() {
        let mut a = Archive::default();
        a.configure(true, false);
        a.update(&[json!({"id":"a","state":"extracting"})]);
        a.update(&[json!({"id":"a","state":"completed","directory":"/source","destination":"/out","archivesDeleted":true})]);
        assert!(a.ready().is_empty());
        for action in ["archive.output:a", "archive.source:a", "archive.primary:a"] {
            assert!(a.action(action).is_none());
            assert!(a.take_folder().is_none());
        }
        assert!(a.visible());
    }

    #[test]
    fn list_labels_distinguish_waiting_and_available_actions() {
        assert_eq!(label(&locked()), "Password needed");
        assert_eq!(label(&json!({"state":"downloaded"})), "Not extracted");
        assert_eq!(label(&json!({"state":"waiting"})), "Queued");
        assert_eq!(label(&json!({"state":"completed"})), "Extracted");
        assert_eq!(
            label(&json!({"state":"waiting","downloadingVolumes":["b"],"pausedVolumes":["b"]})),
            "Waiting: 1 paused"
        );
        assert_eq!(
            label(&json!({"state":"extracting","percent":32})),
            "Extracting 32%"
        );
    }

    #[cfg(windows)]
    #[test]
    fn notice_stays_above_the_modal_and_standalone_hits_are_archive_only() {
        use mdshared_text::Bitmap;
        use mdshared_ui::gfx::Gfx;
        let mut gfx = Gfx::new();
        let mut bitmap = Bitmap::new(1600, 1000);
        let mut p = Painter::new(&mut bitmap, &mut gfx, 1.);
        let bounds = Rect::new(0., 46., 1600., 926.);
        let mut a = Archive::default();
        let mut set = locked();
        set["name"] = json!("census-microdata-2025-protected.zip");
        set["failureKind"] = json!("passwordRequired");
        a.update(&[set]);
        a.action("archive.inline:a");
        let rest = a.bar(&mut p, bounds, true, &mut |_, _| {});
        assert_eq!((a.rect.x, a.rect.y, a.rect.w), (1117., 97., 180.));
        let mut actions = Vec::new();
        let rest = a.standalone(&mut p, rest, true, &[], "census", &mut |_, id| {
            actions.push(id.to_owned())
        });
        assert_eq!(rest.y, 163.);
        assert_eq!(actions, ["archive.primary:a", "archive.details:a"]);
        a.action("archive.more");
        a.bar(&mut p, bounds, true, &mut |_, _| {});
        let mut close = Vec::new();
        a.draw(&mut p, bounds, true, &mut |r, id| {
            if id == CLOSE {
                close.push(r)
            }
        });
        assert_eq!(close.len(), 2);
        assert_eq!((a.rect.x, a.rect.w, a.rect.h), (559., 482., 30.));
        assert!((a.rect.y - 549.).abs() < 12.);
    }

    #[cfg(windows)]
    #[test]
    fn bar_and_sheet_render_only_masks_and_expose_only_enabled_actions() {
        use mdshared_text::Bitmap;
        use mdshared_ui::gfx::Gfx;
        let mut gfx = Gfx::new();
        let bounds = Rect::new(0., 0., 940., 480.);
        let mut render = |password: &str, dark| {
            let mut bitmap = Bitmap::new(940, 480);
            let mut p = Painter::new(&mut bitmap, &mut gfx, 1.);
            let mut a = Archive::default();
            let mut set = locked();
            set["hasPassword"] = json!(false);
            a.update(&[set]);
            a.action("archive.inline:a");
            a.field.field_mut().set_text(password);
            let mut hits = HashSet::new();
            let rest = a.bar(&mut p, bounds, dark, &mut |_, id| {
                hits.insert(id.to_owned());
            });
            assert_eq!(rest.y, 86.);
            assert!(hits.contains("archive.more") && a.caret().is_some());
            assert_eq!(hits.contains(SUBMIT), !password.is_empty());
            a.action("archive.more");
            hits.clear();
            a.draw(&mut p, bounds, dark, &mut |_, id| {
                hits.insert(id.to_owned());
            });
            assert!(a.visible() && a.caret().is_some());
            assert!(hits.contains(CLOSE) && !hits.contains(FORGET));
            assert_eq!(hits.contains(SUBMIT), !password.is_empty());
            bitmap.pixels
        };
        for dark in [false, true] {
            let first = render("abcd", dark);
            assert!(first == render("wxyz", dark));
            assert!(first != render("", dark));
        }
    }

    #[cfg(windows)]
    #[test]
    fn wrong_password_notice_reopens_empty_and_retries_only_the_standalone_set() {
        use mdshared_text::Bitmap;
        use mdshared_ui::gfx::Gfx;
        let mut gfx = Gfx::new();
        let mut render = |a: &mut Archive| {
            let mut bitmap = Bitmap::new(940, 480);
            let mut p = Painter::new(&mut bitmap, &mut gfx, 1.);
            let bounds = Rect::new(0., 0., 940., 480.);
            let mut hits = HashSet::new();
            a.bar(&mut p, bounds, false, &mut |_, id| {
                hits.insert(id.to_owned());
            });
            if a.visible() {
                hits.clear();
                a.draw(&mut p, bounds, false, &mut |_, id| {
                    hits.insert(id.to_owned());
                });
            }
            hits
        };
        let mut a = Archive::default();
        for (attempts, failure, password) in [
            (1, "passwordRequired", "first"),
            (2, "wrongPassword", "replacement"),
        ] {
            a.update(&[json!({"id":"disk","name":"sample.zip","jobIds":[],
                "state":"failed","failureKind":failure,"attempts":attempts,"needsPassword":true})]);
            assert!(render(&mut a).contains("archive.noticePassword:disk"));
            a.action("archive.noticePassword:disk");
            assert!(a.inline() && !render(&mut a).contains(SUBMIT));
            assert!(render(&mut a).contains("archive.more"));
            a.action("archive.more");
            assert!(!render(&mut a).contains(SUBMIT));
            a.field.field_mut().set_text(password);
            assert!(render(&mut a).contains(SUBMIT));
            assert_eq!(
                a.action(SUBMIT),
                Some((
                    "archive.setPassword".into(),
                    json!({"setId":"disk","password":password})
                ))
            );
            assert!(!render(&mut a).contains(SUBMIT));
            a.reply("archive.actionResult", &json!({"ok":true}));
            a.update(&[json!({"id":"disk","state":"extracting","attempts":attempts+1})]);
            assert!(render(&mut a).is_empty());
        }
    }

    #[test]
    fn inline_more_and_refusal_never_reuse_the_password() {
        let mut a = Archive::default();
        a.update(&[locked()]);
        a.action("archive.inline:a");
        assert!(!a.visible());
        assert!(a.action(SUBMIT).is_none());
        a.field.field_mut().set_text(" 🦀 ş ");
        a.action("archive.more");
        assert!(a.visible());
        assert!(a.field.field().is_secret());
        assert!(!a.field.field().display().contains('ş'));
        let (kind, body) = a.action(SUBMIT).unwrap();
        assert_eq!(kind, "archive.setPassword");
        assert_eq!(body, json!({"setId":"a", "password":" 🦀 ş "}));
        assert!(a.field.is_empty());
        assert!(a.action(FORGET).is_none());
        a.reply(
            "archive.actionResult",
            &json!({"ok":false,"error":"Archive is unavailable."}),
        );
        assert!(a.visible());
        assert_eq!(a.notice, "Archive is unavailable.");
        assert!(a.action(SUBMIT).is_none());
        assert_eq!(
            a.action(FORGET).unwrap().1,
            json!({"setId":"a", "password":""})
        );
        a.reply("archive.setPassword", &json!({"ok":true}));
        assert!(!a.visible());
    }

    #[test]
    fn dismissal_is_per_attempt_and_a_removed_target_cannot_submit() {
        let mut a = Archive::default();
        let mut set = locked();
        a.update(&[set.clone()]);
        a.action("archive.dismiss:a");
        set["updatedAt"] = json!("later");
        a.update(&[set.clone()]);
        assert!(a.asking().is_empty());
        set["attempts"] = json!(3);
        a.update(&[set]);
        assert_eq!(a.asking().len(), 1);
        a.open("a");
        a.field.field_mut().set_text("temporary");
        a.update(&[]);
        assert!(!a.visible() && a.field.is_empty());
        assert!(a.action(SUBMIT).is_none());
    }

    #[test]
    fn repeated_extraction_and_removal_require_live_confirmation() {
        let mut a = Archive::default();
        let mut set = json!({"id":"a","state":"completed"});
        a.update(&[set.clone()]);
        assert!(a.ready().is_empty());
        assert!(a.action("archive.retry:a").is_none() && a.visible());
        set["archivesDeleted"] = json!(true);
        a.update(&[set.clone()]);
        assert!(a.action("archive.confirm").is_none());
        assert!(a.action("archive.remove:a").is_none());
        set["state"] = json!("extracting");
        a.update(&[set]);
        assert!(a.action("archive.confirm").is_none());
        assert_eq!(
            a.action("archive.cancel:a"),
            Some(("archive.cancel".into(), json!({"setId":"a"})))
        );
    }

    #[test]
    fn mixed_extract_results_report_skipped_items_and_do_not_replay() {
        let mut a = Archive::default();
        let (kind, body) = a.action("archive.extract:j1,j2").unwrap();
        assert_eq!(kind, "archive.extract");
        assert_eq!(body, json!({"jobIds":["j1","j2"]}));
        a.reply(
            "archive.extractResult",
            &json!({"ok":true,"sets":[{"id":"a"}],
            "ignored":[{"item":"readme","reason":"Not an archive."}]}),
        );
        assert!(a.notice.contains("1 skipped") && a.notice.contains("readme: Not an archive."));
        a.action("archive.file:C:\\archives\\part1.rar");
        assert_eq!(
            a.action(SUBMIT).unwrap().1,
            json!({"filePath":"C:\\archives\\part1.rar"})
        );
        a.reply("error", &json!({"message":"Host disconnected."}));
        assert!(a.visible() && !a.field.is_empty());
    }

    #[test]
    fn file_sheet_reaches_advance_password_and_rejects_invalid_paths() {
        use mdshared_text::Bitmap;
        use mdshared_ui::gfx::Gfx;
        let mut gfx = Gfx::new();
        let mut bitmap = Bitmap::new(640, 480);
        let mut p = Painter::new(&mut bitmap, &mut gfx, 1.);
        let mut a = Archive::default();
        a.action("archive.file");
        let mut hits = Vec::new();
        a.draw(&mut p, Rect::new(0., 0., 640., 480.), true, &mut |_, id| {
            hits.push(id.to_owned())
        });
        assert!(!hits.contains(&PASSWORD_FILE.to_owned()));
        assert!(!hits.contains(&SUBMIT.to_owned()));

        // Relative, UNC and non-archive paths stay in View::File with feedback.
        for bad in ["secret.zip", r"\\server\share\secret.zip", r"C:\notes.txt"] {
            a.field.field_mut().set_text(bad);
            assert!(a.action(PASSWORD_FILE).is_none());
            assert!(a.view == View::File && !a.notice.is_empty());
        }

        // Valid full archive path transitions to View::Password with secret editor.
        a.field.field_mut().set_text(r"C:\archives\part1.rar");
        hits.clear();
        a.draw(&mut p, Rect::new(0., 0., 640., 480.), true, &mut |_, id| {
            hits.push(id.to_owned())
        });
        assert!(hits.contains(&PASSWORD_FILE.to_owned()));
        assert!(a.action(PASSWORD_FILE).is_none());
        assert!(a.view == View::Password && a.field.is_empty() && a.field.field().is_secret());
        assert!(a.action(FORGET).is_none());
        a.field.field_mut().set_text("advance-pw");
        assert_eq!(
            a.action(SUBMIT),
            Some((
                "archive.setPassword".into(),
                json!({"filePath":r"C:\archives\part1.rar","password":"advance-pw"})
            ))
        );
        assert!(a.field.is_empty());
    }

    #[test]
    fn completion_waits_for_other_volumes_but_not_missing_parts() {
        let mut a = Archive::default();
        let mut first =
            json!({"id":"a","packageId":"p","state":"extracting","destination":"D:\\out"});
        let mut second =
            json!({"id":"b","packageId":"p","state":"waiting","downloadingVolumes":["part2"]});
        a.update(&[first.clone(), second.clone()]);
        first["state"] = json!("completed");
        a.update(&[first.clone(), second.clone()]);
        assert!(a.ready().is_empty());
        second["downloadingVolumes"] = json!([]);
        second["missingVolumes"] = json!(["part2"]);
        a.update(&[first, second]);
        assert_eq!(a.ready().len(), 1);
        a.action("archive.output:a");
        assert_eq!(a.take_folder().as_deref(), Some("D:\\out"));
        assert!(a.ready().is_empty());
    }

    #[test]
    fn fast_completion_after_initial_snapshot_notifies_and_stale_multi_repeat_retires() {
        let mut a = Archive::default();
        // Empty startup snapshot establishes baseline.
        a.update(&[]);
        assert!(a.ready().is_empty());
        // A fast local extraction that completes before the next snapshot still notifies.
        a.update(&[json!({
            "id":"fast", "name":"quick.zip", "state":"completed",
            "destination":"C:\\out", "directory":"c:\\out"
        })]);
        assert_eq!(a.ready().len(), 1);
        assert_eq!(a.ready()[0]["id"], "fast");

        // Multi-set repeat confirmation retires immediately when a queued record changes.
        let mut b = Archive::default();
        let mut s1 = json!({"id":"s1","jobIds":["j1"],"state":"completed","attempts":1});
        let s2 = json!({"id":"s2","jobIds":["j2"],"state":"completed","attempts":1});
        b.update(&[s1.clone(), s2.clone()]);
        assert!(b.action("archive.extract:j1,j2").is_none());
        assert!(b.visible() && b.view == View::Again && b.review.is_none());
        s1["archivesDeleted"] = json!(true);
        b.update(&[s1, s2]);
        assert!(!b.visible() && !b.notice.is_empty());
        assert!(b.action("archive.confirm").is_none());
    }

    #[test]
    fn package_snapshot_updates_an_open_password_sheet_even_without_set_passwords() {
        let mut a = Archive::default();
        let groups = [json!({"id":"pkg","name":"Bundle","jobIds":["j1"]})];
        a.package_passwords(&json!(["pkg"]));
        a.open_package("pkg", &groups, false);
        assert_eq!(a.password_set().unwrap()["hasPassword"], true);
        a.package_passwords(&json!([]));
        a.update(&[]);
        assert_eq!(a.password_set().unwrap()["hasPassword"], false);
        assert!(a.action_with_groups(FORGET, &groups).is_none());
    }

    #[test]
    fn notice_package_preserves_group_saved_password_and_file_submit_rejects_non_full_paths() {
        let mut a = Archive::default();
        let groups = [json!({
            "id":"pkg", "name":"Bundle", "jobIds":["j1","j2"], "hasArchivePassword":true
        })];
        a.update(&[
            json!({"id":"s1","jobIds":["j1"],"packageId":"pkg","name":"a.zip",
                "state":"failed","needsPassword":true,"failureKind":"passwordRequired","attempts":1}),
            json!({"id":"s2","jobIds":["j2"],"packageId":"pkg","name":"b.zip",
                "state":"failed","needsPassword":true,"failureKind":"passwordRequired","attempts":1}),
        ]);
        a.action_with_groups("archive.noticePassword:s1", &groups);
        assert!(a.visible());
        assert_eq!(
            a.action_with_groups(FORGET, &groups),
            Some((
                "archive.setPassword".into(),
                json!({"packageId":"pkg","password":""})
            ))
        );
        a.reply("archive.actionResult", &json!({"ok":true}));

        // Local View::File SUBMIT rejects relative, UNC and directory-only paths.
        a.action("archive.file");
        for bad in ["relative.zip", r"\\server\share\a.zip", r"C:\archives\"] {
            a.field.field_mut().set_text(bad);
            assert!(a.action(SUBMIT).is_none(), "expected rejection for {bad}");
            assert!(a.view == View::File && !a.notice.is_empty());
        }
    }

    #[test]
    fn labels_cover_mixed_multipart_wait_finalizing_and_failure_kinds() {
        assert_eq!(
            label(&json!({
                "state":"waiting",
                "downloadingVolumes":["a.part2.rar","a.part3.rar"],
                "pausedVolumes":["a.part2.rar"],
                "heldVolumes":["a.part3.rar"]
            })),
            "Waiting: 2 paused or held"
        );
        assert_eq!(
            label(&json!({
                "state":"waiting",
                "downloadingVolumes":["a.part2.rar","a.part3.rar"],
                "pausedVolumes":["a.part2.rar"]
            })),
            "Waiting: 2 downloading"
        );
        assert_eq!(
            label(
                &json!({"state":"extracting","phase":"finalizing","filesFinalized":3,"filesTotal":10})
            ),
            "Moving files: 3/10"
        );
        assert_eq!(
            label(&json!({"state":"extracting","phase":"finalizing"})),
            "Moving files"
        );
        assert_eq!(
            label(
                &json!({"state":"failed","failureKind":"missingVolume","missingVolumes":["a.part3.rar"]})
            ),
            "Missing: 1"
        );
        assert_eq!(
            label(&json!({"state":"failed","failureKind":"corrupted"})),
            "Corrupted archive"
        );
        assert_eq!(
            label(&json!({"state":"failed","failureKind":"toolUnavailable"})),
            "7-Zip missing"
        );
        assert_eq!(
            label(&json!({"state":"failed","failureKind":"diskSpace"})),
            "Not enough disk space"
        );
    }
}
