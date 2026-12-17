//! Local desktop Host updater. Only open/action produce requests. Progress is
//! advisory: only a correlated download result can enable installation.
const INSTALL_HINT: &str = if cfg!(target_os = "linux") {
    "Use your package manager or download the latest AppImage from the release page."
} else if cfg!(target_os = "macos") {
    "Download the latest Inbound app for your Mac from the release page."
} else {
    "To get updates, install Inbound with Setup."
};

use mdshared_ui::gfx::{
    Face::{self, Semibold, Ui},
    Painter, Rect, Rgb,
};
use serde_json::{Value, json};
use std::{collections::HashSet, time::Instant};

type Request = (String, Value);
pub mod server;

#[derive(Default, Debug, PartialEq, Eq, Clone, Copy)]
enum Step {
    #[default]
    Idle,
    Checking,
    Current,
    Unavailable,
    CheckFailed,
    Available,
    Downloading,
    DownloadFailed,
    Ready,
    Installing,
    InstallFailed,
    Restarting,
}

/// Latest Host observation, independent of our request/reply state.
#[derive(Default)]
struct Progress {
    stage: String,
    version: String,
    received: u64,
    total: u64,
    error: String,
}

impl Progress {
    fn from_host(v: &Value) -> Self {
        Self {
            stage: text(v, "stage").to_ascii_lowercase(),
            version: display(text(v, "version")),
            received: v["receivedBytes"].as_u64().unwrap_or_default(),
            total: v["totalBytes"].as_u64().unwrap_or_default(),
            error: text(v, "error").into(),
        }
    }

    fn apply_event(&mut self, v: &Value) {
        let next = Self::from_host(v);
        let version = if !next.version.is_empty()
            || matches!(next.stage.as_str(), "" | "checking" | "uptodate")
        {
            next.version
        } else {
            std::mem::take(&mut self.version)
        };
        *self = Self { version, ..next };
    }

    fn message(&self) -> (&'static str, String, &str) {
        let name = if self.version.is_empty() {
            "Inbound".into()
        } else {
            format!("Inbound {}", self.version)
        };
        match self.stage.as_str() {
            "checking" => (
                "Checking for updates",
                "Contacting the update service…".into(),
                "",
            ),
            "downloading" => ("Downloading the update", format!("Downloading {name}…"), ""),
            "verifying" => (
                "Verifying the update",
                format!("Checking the signature and file hash for {name}…"),
                "",
            ),
            "staging" => (
                "Preparing the update",
                format!("Extracting the update package for {name}…"),
                "",
            ),
            "installing" => (
                "Installing the update",
                format!("Installing {name}…"),
                "Inbound will restart to finish installation.",
            ),
            "restarting" => (
                "Installing the update",
                "Restarting to finish installing the update…".into(),
                "The update helper is replacing the application files.",
            ),
            "failed" => (
                "Update failed",
                format!("{name} couldn't be updated."),
                if self.error.is_empty() {
                    "The current application remains available."
                } else {
                    &self.error
                },
            ),
            "postponed" => (
                "Update postponed",
                format!("The update for {name} can be tried again later."),
                &self.error,
            ),
            "uptodate" => ("You're up to date", "No update is available.".into(), ""),
            _ => ("Update progress", "Waiting for update status…".into(), ""),
        }
    }
}

#[derive(Default)]
pub struct Updates {
    shown: bool,
    observing: bool,
    host_progress: Progress,
    step: Step,
    installed: String,
    latest: String,
    badge: String,
    version: String,
    hash: String,
    size: u64,
    notes: Vec<Value>,
    providers: HashSet<String>,
    torrents: bool,
    received: u64,
    total: u64,
    verifying: bool,
    active: HashSet<String>,
    active_count: usize,
    busy: bool,
    stay_paused: bool,
    error: String,
    notes_error: String,
    detail: String,
    retry: bool,
    scroll: f32,
    animation: Option<Instant>,
    pub(crate) motion: Option<Rect>,
}

const MAX_NOTE_LINES: usize = 40;
const MAX_NOTE_TEXT_LEN: usize = 400;
const MAX_NOTE_TAGS: usize = 12;

fn sanitize_note_text(raw: &str) -> Option<String> {
    let mut out = String::with_capacity(raw.len());
    for c in raw.chars() {
        if matches!(
            c,
            '\u{00AD}'
                | '\u{061C}'
                | '\u{200B}'..='\u{200F}'
                | '\u{202A}'..='\u{202E}'
                | '\u{2060}'..='\u{2069}'
                | '\u{FEFF}'
        ) {
            continue;
        }
        if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') {
            out.push(' ');
        } else {
            out.push(c);
        }
    }
    let trimmed = out.trim();
    if trimmed.is_empty() || trimmed.chars().count() > MAX_NOTE_TEXT_LEN {
        None
    } else {
        Some(trimmed.to_owned())
    }
}

fn sanitize_notes(raw: &Value) -> Vec<Value> {
    let Some(items) = raw.as_array() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in items {
        if out.len() == MAX_NOTE_LINES {
            break;
        }
        let Some(raw_text) = entry["text"].as_str() else {
            continue;
        };
        let Some(clean) = sanitize_note_text(raw_text) else {
            continue;
        };
        let mut tags = Vec::new();
        if let Some(raw_tags) = entry["tags"].as_array() {
            if raw_tags.len() > MAX_NOTE_TAGS {
                continue;
            }
            let mut valid = true;
            for tag in raw_tags {
                if let Some(name) = tag.as_str() {
                    tags.push(Value::String(name.to_owned()));
                } else {
                    valid = false;
                    break;
                }
            }
            if !valid {
                continue;
            }
        }
        out.push(json!({"text": clean, "tags": tags}));
    }
    out
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or_default().trim()
}

fn version(s: &str) -> Option<[u32; 4]> {
    let mut n = [0; 4];
    let mut count = 0;
    for part in s.trim().trim_start_matches(['v', 'V']).split('.') {
        if !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        *n.get_mut(count)? = part.parse().ok()?;
        count += 1;
    }
    (count >= 2).then_some(n)
}

fn display(s: &str) -> String {
    match version(s) {
        Some([a, b, c, 0]) => format!("{a}.{b}.{c}"),
        Some([a, b, c, d]) => format!("{a}.{b}.{c}.{d}"),
        None => String::new(),
    }
}

fn bytes(n: u64) -> String {
    if n < 1024 {
        return format!("{n} B");
    }
    let mut v = n as f64;
    for unit in ["KB", "MB", "GB", "TB", "PB", "EB"] {
        v /= 1024.;
        if v < 1024. {
            return format!("{v:.1} {unit}");
        }
    }
    format!("{n} B")
}

fn running(job: &Value) -> bool {
    matches!(
        text(job, "state"),
        "connecting" | "downloading" | "verifying" | "retryWaiting"
    )
}

fn animation_phase(start: Option<Instant>, reduced: bool) -> f32 {
    if reduced {
        // Fixed arc and centered indeterminate segment.
        0.25
    } else {
        start.map_or(0., |start| start.elapsed().as_secs_f32().fract())
    }
}

impl Updates {
    pub(crate) fn disconnect(&mut self) {
        let restarting = self.shown
            && if self.observing {
                matches!(
                    self.host_progress.stage.as_str(),
                    "installing" | "restarting"
                )
            } else {
                self.step == Step::Restarting
            };
        *self = Self::default();
        if restarting {
            self.shown = true;
            self.observing = true;
            self.animation = Some(Instant::now());
            self.host_progress.stage = "restarting".into();
        }
    }

    pub fn visible(&self) -> bool {
        self.shown
    }
    pub fn badge(&self) -> &str {
        &self.badge
    }
    pub(crate) fn has_newer(&self) -> bool {
        !self.installed.is_empty() && version(&self.latest) > version(&self.installed)
    }

    fn refresh_badge(&mut self) {
        self.badge = self.installed.clone();
        if self.has_newer() {
            self.badge
                .push_str(&format!(" → {}", display(&self.latest)));
        } else if !self.installed.is_empty() && version(&self.latest).is_some() {
            self.badge.push_str(" (latest)");
        }
    }

    fn enter(&mut self, step: Step) {
        self.step = step;
        self.scroll = 0.;
        self.error.clear();
        self.notes_error.clear();
        self.detail.clear();
        self.retry = false;
        if matches!(step, Step::Idle | Step::Restarting) {
            self.busy = false;
        }
        self.animation = Some(Instant::now());
    }

    fn fail(&mut self, step: Step, error: &str, fallback: &str, detail: &str, retry: bool) {
        self.enter(step);
        self.error = if error.is_empty() { fallback } else { error }.into();
        self.detail = detail.into();
        self.retry = retry;
    }

    fn check(&mut self) -> Request {
        self.enter(Step::Checking);
        self.version.clear();
        self.notes.clear();
        self.busy = false;
        ("update.check".into(), json!({}))
    }

    fn show(&mut self, hello: &Value) -> bool {
        let was_shown = self.shown;
        let was_observing = self.observing;
        self.shown = true;
        self.observing = false;
        if !was_shown || was_observing {
            self.scroll = 0.;
        }
        if !crate::local_desktop(hello)
            || !hello["capabilities"]
                .as_array()
                .is_some_and(|caps| caps.iter().any(|cap| cap == "updater"))
        {
            self.enter(Step::Unavailable);
            self.detail = "This installation does not support in-app updates.".into();
            return false;
        }
        self.installed = display(text(hello, "hostVersion"));
        self.refresh_badge();
        true
    }

    /// `--page update-progress` attaches even before the first progress push.
    /// Keep any in-flight manual operation separate, including its reply guards.
    pub fn open_progress(&mut self, hello: &Value) {
        // A tray activation must not replace a committed install or an already
        // open manual update workflow with a dismissible observer.
        if self.step == Step::Installing
            || (self.shown
                && !self.observing
                && matches!(
                    self.step,
                    Step::Checking
                        | Step::Available
                        | Step::Downloading
                        | Step::DownloadFailed
                        | Step::Ready
                        | Step::InstallFailed
                        | Step::Restarting
                ))
        {
            return;
        }
        if self.show(hello) {
            self.observing = true;
            self.scroll = 0.;
            self.animation = Some(Instant::now());
        }
    }

    pub fn open(&mut self, hello: &Value) -> Option<Request> {
        if !self.show(hello) {
            return None;
        }
        if matches!(
            self.step,
            Step::Checking
                | Step::Downloading
                | Step::DownloadFailed
                | Step::Ready
                | Step::Installing
                | Step::Restarting
        ) {
            return None;
        }
        Some(self.check())
    }

    /// Teardown without IPC. Route user Escape and the title close through action.
    pub fn close(&mut self) {
        if self.observing {
            self.observing = false;
            self.shown = false;
            if self.host_progress.stage == "restarting" {
                self.host_progress = Progress::default();
            }
        } else if self.step != Step::Installing {
            self.shown = false;
            if !matches!(self.step, Step::Downloading | Step::Checking) {
                self.enter(Step::Idle);
            }
        }
    }

    fn warning(&self) -> bool {
        self.active_count > 0 || self.busy
    }

    fn installable(&self) -> bool {
        !self.observing
            && (self.step == Step::Ready || self.step == Step::InstallFailed && self.retry)
    }

    pub fn action(&mut self, id: &str) -> Option<Request> {
        if !self.shown || !self.observing && self.step == Step::Installing {
            return None;
        }
        match id {
            "update.close" | "update.cancel" | "update.later" => {
                let defer = !self.observing && matches!(self.step, Step::Available | Step::Ready);
                self.close();
                return defer.then(|| ("update.defer".into(), json!({"version":self.version})));
            }
            "update.up" => self.scroll = (self.scroll - 64.).max(0.),
            "update.down" => self.scroll += 64.,
            _ if self.observing => return None,
            "update.check" if self.step == Step::CheckFailed && self.retry => {
                return Some(self.check());
            }
            "update.download" if matches!(self.step, Step::Available | Step::DownloadFailed) => {
                self.enter(Step::Downloading);
                self.received = 0;
                self.total = self.size;
                self.verifying = false;
                return Some(("update.download".into(), json!({})));
            }
            "update.install" | "update.installAnyway" if self.installable() => {
                // Distinct IDs prevent a stale Install now click accepting a new warning.
                let force = id == "update.installAnyway";
                if force != self.warning() {
                    return None;
                }
                if version(&self.latest) != version(&self.version) {
                    self.changed();
                    return None;
                }
                self.enter(Step::Installing);
                return Some(("update.install".into(), json!({"force":force})));
            }
            "update.notes" if self.has_notes_link() => {
                self.open_notes(mdshared_ui::platform::open_url);
            }
            _ => {}
        }
        None
    }

    fn settings(&mut self, v: &Value) {
        self.stay_paused = v["autoResumeUnfinishedOnStartup"] == false;
        self.torrents = v["torrentsEnabled"] == true;
    }

    /// Feed the initial jobs.snapshot before moving its jobs/settings out,
    /// then local pushes and request-correlated replies (including while hidden).
    pub fn reply(&mut self, kind: &str, body: &Value) {
        let had_warning = self.warning();
        match kind {
            "jobs.snapshot" => {
                let status = &body["status"];
                if let Some(v) = status["hostVersion"].as_str() {
                    self.installed = display(v);
                }
                if status.get("latestVersion").is_some() || status.get("hostVersion").is_some() {
                    self.latest = text(status, "latestVersion").into();
                }
                self.refresh_badge();
                if body["settings"].is_object() {
                    self.settings(&body["settings"]);
                }
                self.active.clear();
                if let Some(jobs) = body["jobs"].as_array() {
                    for job in jobs.iter().filter(|j| running(j)) {
                        if let Some(id) = job["id"].as_str() {
                            self.active.insert(id.into());
                        }
                    }
                }
                self.active_count = self
                    .active
                    .len()
                    .max(status["activeDownloads"].as_u64().unwrap_or(0) as usize);
                self.busy = false;
                self.progress(&body["updateProgress"], true);
            }
            "job.event" => {
                let job = &body["job"];
                let Some(id) = job["id"].as_str() else { return };
                if body["eventType"] != "removed" && running(job) {
                    if self.active.insert(id.into()) {
                        self.active_count += 1;
                    }
                } else if self.active.remove(id) {
                    self.active_count = self.active_count.saturating_sub(1);
                }
                // An unrelated inactive job cannot clear the Host's busy veto.
                // Hand back to live counts once we see the activity or a snapshot.
                if self.active_count > 0 {
                    self.busy = false;
                }
            }
            "settings.changed" => self.settings(body),
            "remote.account.result" | "accounts.snapshot" => {
                if let Some(accounts) = body["accounts"].as_array() {
                    if kind == "accounts.snapshot" {
                        self.providers.clear();
                    }
                    for a in accounts {
                        let id = text(a, "provider").to_ascii_lowercase();
                        if id.is_empty() {
                            continue;
                        }
                        if a["hasKey"] == true && a["keyUnreadable"] != true {
                            self.providers.insert(id);
                        } else {
                            self.providers.remove(&id);
                        }
                    }
                }
            }
            "update.latest" => {
                self.latest = text(body, "latestVersion").into();
                self.refresh_badge();
                if matches!(
                    self.step,
                    Step::Available | Step::Ready | Step::InstallFailed | Step::DownloadFailed
                ) && version(&self.latest) != version(&self.version)
                {
                    self.changed();
                }
            }
            "update.progress" => self.progress(body, false),
            "update.checkResult" | "update.check" if self.step == Step::Checking => {
                self.checked(body, kind == "update.check")
            }
            "update.downloadResult" | "update.download" if self.step == Step::Downloading => {
                if body["ok"] != true {
                    let fallback = if kind == "update.download" {
                        "Inbound didn't answer."
                    } else {
                        "The download failed."
                    };
                    self.fail(
                        Step::DownloadFailed,
                        text(body, "error"),
                        fallback,
                        "Nothing was changed. Try again now, or later from Help > Check for Updates.",
                        true,
                    );
                } else if body["size"].as_u64() != Some(self.size)
                    || !text(body, "sha256").eq_ignore_ascii_case(&self.hash)
                    || version(&self.latest) != version(&self.version)
                {
                    self.changed();
                } else {
                    self.enter(Step::Ready);
                }
            }
            "update.installResult" | "update.install" if self.step == Step::Installing => {
                let status = text(body, "status");
                let error = text(body, "error");
                if body["ok"] == true {
                    if version(text(body, "version")).is_some() {
                        self.version = text(body, "version").into();
                    }
                    self.enter(Step::Restarting);
                } else if status == "busy" && error.starts_with("Downloads") {
                    self.enter(Step::Ready);
                    self.busy = true;
                } else {
                    let fallback = if kind == "update.install" {
                        "Inbound didn't answer."
                    } else {
                        "The update could not be installed."
                    };
                    self.fail(
                        Step::InstallFailed,
                        error,
                        fallback,
                        "Inbound wasn't changed. You can try again from Help > Check for Updates.",
                        !matches!(status, "busy" | "notInstalled")
                            && version(&self.latest) == version(&self.version),
                    );
                }
            }
            "disconnected" => {
                self.badge.clear();
                self.providers.clear();
                self.active.clear();
                self.active_count = 0;
                self.busy = false;
                if self.shown && !self.observing && self.step == Step::Restarting {
                    self.host_progress = Progress::default();
                } else if self.shown && self.observing && self.host_progress.stage == "installing" {
                    let version = std::mem::take(&mut self.host_progress.version);
                    self.host_progress = Progress {
                        stage: "restarting".into(),
                        version,
                        ..Progress::default()
                    };
                } else {
                    self.host_progress = Progress::default();
                    self.observing = false;
                    if self.shown {
                        self.fail(
                            Step::CheckFailed,
                            "Connection lost.",
                            "Connection lost.",
                            "Reconnect and check the installed version before trying again.",
                            false,
                        );
                    } else {
                        self.enter(Step::Idle);
                    }
                }
            }
            _ => {}
        }
        if self.shown && !had_warning && self.warning() && self.installable() {
            self.scroll = 0.;
        }
    }

    fn changed(&mut self) {
        self.fail(
            Step::CheckFailed,
            "The update changed.",
            "The update changed.",
            "Check again before installing.",
            true,
        );
    }

    fn checked(&mut self, v: &Value, no_answer: bool) {
        if version(text(v, "installedVersion")).is_some() {
            self.installed = display(text(v, "installedVersion"));
        }
        if no_answer {
            self.fail(
                Step::CheckFailed,
                text(v, "error"),
                "Inbound didn't answer.",
                "Inbound's background part didn't answer. Try again in a moment.",
                true,
            );
            self.refresh_badge();
            return;
        }
        let status = text(v, "status");
        let available = text(v, "availableVersion");
        match status {
            "notInstalled" => self.enter(Step::Unavailable),
            "upToDate" if v["ok"] == true => {
                self.enter(Step::Current);
                self.latest = if available.is_empty() {
                    self.installed.clone()
                } else {
                    available.into()
                };
            }
            "updateAvailable" if v["ok"] == true => {
                self.size = v["size"].as_u64().unwrap_or(0);
                self.hash = text(v, "sha256").into();
                if version(available) <= version(&self.installed)
                    || self.size == 0
                    || self.hash.len() != 64
                    || !self.hash.bytes().all(|b| b.is_ascii_hexdigit())
                {
                    self.changed();
                } else {
                    self.version = available.into();
                    self.latest = self.version.clone();
                    self.notes = sanitize_notes(&v["notes"]);
                    self.enter(Step::Available);
                }
            }
            "notConfigured" => {
                self.latest.clear();
                self.fail(
                    Step::CheckFailed,
                    "This copy of Inbound has no place set to get updates from.",
                    "This copy of Inbound has no place set to get updates from.",
                    INSTALL_HINT,
                    false,
                );
            }
            _ => {
                let error = text(v, "error");
                let lower = error.to_ascii_lowercase();
                let (fallback, hint) = if error.starts_with("Update manifest returned HTTP") {
                    (
                        "The update server answered with an error.",
                        "The update server had a problem. Try again later.",
                    )
                } else if lower.contains("signature")
                    || lower.contains("too large")
                    || error.contains("HTTPS")
                {
                    (
                        "The update information couldn't be verified.",
                        "Inbound couldn't verify the update information, so nothing was changed. Try again later; if this keeps happening, install the latest version of Inbound from the official release page.",
                    )
                } else {
                    (
                        "The update check failed.",
                        "Check your internet connection, then try again.",
                    )
                };
                self.fail(Step::CheckFailed, error, fallback, hint, true);
            }
        }
        self.refresh_badge();
    }

    fn progress(&mut self, v: &Value, snapshot: bool) {
        // A snapshot with no progress also supersedes any earlier observation.
        if snapshot {
            self.host_progress = Progress::from_host(v);
        } else {
            self.host_progress.apply_event(v);
        }
        let v_str = text(v, "version");
        if self.step != Step::Downloading
            || (!v_str.is_empty() && version(v_str) != version(&self.version))
        {
            return;
        }
        match text(v, "stage").to_ascii_lowercase().as_str() {
            "verifying" => self.verifying = true,
            "downloading" => {
                self.verifying = false;
                self.received = v["receivedBytes"].as_u64().unwrap_or(0);
                if let Some(n) = v["totalBytes"].as_u64().filter(|n| *n > 0) {
                    self.total = n;
                }
            }
            _ => {}
        }
    }

    fn has_notes_link(&self) -> bool {
        version(&self.version).is_some()
            && matches!(
                self.step,
                Step::Available
                    | Step::Downloading
                    | Step::DownloadFailed
                    | Step::Ready
                    | Step::InstallFailed
            )
    }

    fn open_notes(&mut self, launch: impl FnOnce(&str) -> bool) {
        if let Some(url) = self.release_notes_url() {
            self.notes_error.clear();
            if !launch(&url) {
                self.notes_error = "Couldn't open the release notes.".into();
            }
        }
    }

    fn release_notes_url(&self) -> Option<String> {
        let tag = display(&self.version);
        if tag.is_empty() || version(&self.version).is_none() {
            return None;
        }
        Some(format!(
            "https://github.com/Kaan88/inbound/releases/tag/v{tag}"
        ))
    }

    fn notes(&self) -> (Vec<&str>, String) {
        let mut here = vec![];
        let mut places = vec![];
        let mut count = 0;
        'item: for item in &self.notes {
            let mut local = false;
            let mut elsewhere = None;
            let mut other_os = false;
            for tag in item["tags"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                match tag {
                    "all" | "desktop" => local = true,
                    t if t == std::env::consts::OS => local = true,
                    "windows" | "linux" | "macos" => other_os = true,
                    "extension" => {
                        elsewhere.get_or_insert("the browser extension");
                    }
                    "webui" => {
                        elsewhere.get_or_insert("the web UI");
                    }
                    "server" | "docker" => {
                        elsewhere.get_or_insert("the server");
                    }
                    "torrents" if self.torrents => {}
                    provider if self.providers.contains(provider) => {}
                    _ => continue 'item,
                }
            }
            let line = text(item, "text");
            if line.is_empty() {
                continue;
            }
            if local || elsewhere.is_none() && !other_os {
                here.push(line);
            } else if let Some(place) = elsewhere {
                count += 1;
                if !places.contains(&place) {
                    places.push(place);
                }
            }
        }
        let also = match places.pop() {
            None => String::new(),
            Some(last) => {
                let prefix = if places.is_empty() {
                    String::new()
                } else {
                    format!("{} and ", places.join(", "))
                };
                format!(
                    "Also {count} change{} in {prefix}{last}.",
                    if count == 1 { "" } else { "s" }
                )
            }
        };
        (here, also)
    }
}

// Positions are relative to the scrollable inner body, excluding chrome.
struct Line {
    x: f32,
    y: f32,
    face: Face,
    size: f32,
    ink: Rgb,
    label: String,
}

pub(crate) fn wrap(p: &mut Painter<'_>, label: &str, size: f32, width: f32) -> Vec<String> {
    let mut rows = Vec::new();
    let mut row = String::new();
    for word in label.split_whitespace() {
        let next = if row.is_empty() {
            word.to_owned()
        } else {
            format!("{row} {word}")
        };
        if !row.is_empty() && p.measure(Ui, size, &next) > width {
            rows.push(row);
            row = word.to_owned();
        } else {
            row = next;
        }
    }
    if !row.is_empty() {
        rows.push(row);
    }
    rows
}

impl Updates {
    fn message(&self) -> (&'static str, String, &str) {
        if self.observing {
            return self.host_progress.message();
        }
        let name = format!("Inbound {}", display(&self.version));
        match self.step {
            Step::Checking => (
                "Check for updates",
                "Checking for a newer version…".into(),
                "",
            ),
            Step::Current => (
                "You're up to date",
                if self.installed.is_empty() {
                    "You have the latest version of Inbound.".into()
                } else {
                    format!("Inbound {} is the latest version.", self.installed)
                },
                "",
            ),
            Step::Unavailable if !self.detail.is_empty() => {
                ("Updates aren't available here", self.detail.clone(), "")
            }
            Step::Unavailable if cfg!(unix) => (
                "Updates aren't available here",
                "This installation does not support in-app updates.".into(),
                INSTALL_HINT,
            ),
            Step::Unavailable => (
                "Updates aren't available here",
                "This copy of Inbound wasn't installed with Setup, so it can't update itself."
                    .into(),
                INSTALL_HINT,
            ),
            Step::Available => {
                let mut msg = format!("{name} is available ({}).", bytes(self.size));
                if !self.installed.is_empty() {
                    msg.push_str(&format!(" You have {}.", self.installed));
                }
                ("Update available", msg, "")
            }
            Step::Downloading if self.verifying => (
                "Downloading the update",
                format!("Checking {name}…"),
                "Making sure the download is complete and signed.",
            ),
            Step::Downloading => (
                "Downloading the update",
                format!("Downloading {name}…"),
                "If you cancel, the download still finishes in the background, so the next try is quick, and the update stays on offer.",
            ),
            Step::Ready => (
                "Ready to install",
                format!("{name} is downloaded and checked."),
                "Inbound closes for a moment, installs it and starts again.",
            ),
            Step::Installing => (
                "Installing the update",
                format!("Starting the install of {name}…"),
                "This can take a minute or two.",
            ),
            Step::Restarting => (
                "Installing the update",
                format!("{name} is being installed."),
                "Inbound closes now and starts again by itself when it's done.",
            ),
            Step::DownloadFailed => (
                "Couldn't download the update",
                self.error.clone(),
                &self.detail,
            ),
            Step::InstallFailed => (
                "Couldn't install the update",
                self.error.clone(),
                &self.detail,
            ),
            _ => (
                "Couldn't check for updates",
                self.error.clone(),
                &self.detail,
            ),
        }
    }

    fn warning_text(&self) -> (&'static str, String) {
        let lead = match self.active_count {
            0 => "Downloads are running.".into(),
            1 => "1 download is running.".into(),
            n => format!("{n} downloads are running."),
        };
        let after = match (self.active_count == 1, self.stay_paused) {
            (true, false) => "Installing stops it, and it goes on when Inbound starts again.",
            (true, true) => "Installing stops it, and it stays stopped until you resume it.",
            (false, false) => "Installing stops them, and they go on when Inbound starts again.",
            (false, true) => "Installing stops them, and they stay stopped until you resume them.",
        };
        (after, lead)
    }

    pub fn draw(
        &mut self,
        p: &mut Painter<'_>,
        bounds: Rect,
        dark: bool,
        hit: &mut dyn FnMut(Rect, &str),
    ) {
        if !self.shown {
            return;
        }
        let color = |d: u32, l: u32| {
            let [_, r, g, b] = if dark { d } else { l }.to_be_bytes();
            [r, g, b]
        };
        let popup = color(0x2c2c2c, 0xfcfcfc);
        let edge = color(0x444444, 0xd5d5d5);
        let line = color(0x383838, 0xdcdcdc);
        let ink = color(0xe6e6e6, 0x1b1b1b);
        let muted = color(0xa3a3a3, 0x5c5c5c);
        let accent = color(0x4aa3f0, 0x1f6fc5);
        let card = color(0x292929, 0xffffff);
        let bar = color(0x262626, 0xf5f5f5);
        let w = (bounds.w * 0.94).min(540.);
        let inner = (w - 38.).max(1.);
        let mut rows = vec![];
        let mut boxes = vec![];
        let mut y = 16.;
        let (title, msg, hint) = self.message();
        let stage = self.host_progress.stage.as_str();
        let locked = !self.observing && self.step == Step::Installing;
        let spin = !self.observing && matches!(self.step, Step::Checking | Step::Installing);
        let failed = if self.observing {
            stage == "failed"
        } else {
            matches!(
                self.step,
                Step::CheckFailed | Step::DownloadFailed | Step::InstallFailed
            )
        };
        let result = failed
            || if self.observing {
                stage == "uptodate"
            } else {
                self.step == Step::Current
            };
        let x = if spin {
            40.
        } else if result {
            12.
        } else {
            0.
        };
        let lines = wrap(p, &msg, 13., inner - x * 2.);
        let height = (lines.len() as f32 * 17. + if result { 16. } else { 0. }).max(if spin {
            28.
        } else {
            17.
        });
        if result {
            boxes.push((
                y,
                height,
                if failed {
                    color(0x34201e, 0xfdf1f0)
                } else {
                    color(0x1d2b1d, 0xeffaef)
                },
                false,
            ));
        }
        let top = y + (height - lines.len() as f32 * 17.) / 2.;
        for (i, label) in lines.into_iter().enumerate() {
            rows.push(Line {
                x,
                y: top + 8.5 + i as f32 * 17.,
                face: Ui,
                size: 13.,
                ink,
                label,
            });
        }
        y += height + 12.;
        let (show_bar, download, received, total) = if self.observing {
            (
                !matches!(stage, "failed" | "postponed" | "uptodate"),
                stage == "downloading",
                self.host_progress.received,
                self.host_progress.total,
            )
        } else {
            (
                matches!(self.step, Step::Downloading | Step::Restarting),
                self.step == Step::Downloading && !self.verifying,
                self.received,
                self.total,
            )
        };
        let progress = show_bar.then_some(y + 2.);
        if progress.is_some() {
            y += 22.;
            if download {
                let label = if total > 0 {
                    Some(format!(
                        "{} of {}",
                        bytes(received.min(total)),
                        bytes(total)
                    ))
                } else if received > 0 || self.observing {
                    Some(format!("{} downloaded", bytes(received)))
                } else {
                    None
                };
                if let Some(label) = label {
                    if self.observing && total > 0 {
                        let pct =
                            (received.min(total) as f64 * 100. / total as f64).clamp(0., 100.);
                        let formatted = format!("{pct:.1}");
                        let pct_label =
                            format!("{}%", formatted.strip_suffix(".0").unwrap_or(&formatted));
                        let pw = p.measure(Ui, 12., &pct_label);
                        if p.measure(Ui, 12., &label) + 12. + pw <= inner {
                            rows.push(Line {
                                x: (inner - pw).max(0.),
                                y: y + 8.,
                                face: Ui,
                                size: 12.,
                                ink: muted,
                                label: pct_label,
                            });
                        }
                    }
                    rows.push(Line {
                        x: 0.,
                        y: y + 8.,
                        face: Ui,
                        size: 12.,
                        ink: muted,
                        label,
                    });
                    y += 28.;
                }
            }
        }
        if !hint.is_empty() {
            for label in wrap(p, hint, 12., inner) {
                rows.push(Line {
                    x: 0.,
                    y: y + 8.,
                    face: Ui,
                    size: 12.,
                    ink: muted,
                    label,
                });
                y += 16.;
            }
            y += 12.;
        }
        let warn = self.installable() && self.warning();
        if warn {
            let (after, lead) = self.warning_text();
            let start = y;
            y += 8.;
            rows.push(Line {
                x: 12.,
                y: y + 8.5,
                face: Semibold,
                size: 12.5,
                ink,
                label: lead.clone(),
            });
            let first = p.measure(Semibold, 12.5, &lead) + 4.;
            let mut offset = first;
            for word in after.split_whitespace() {
                let width = p.measure(Ui, 12.5, word);
                if offset + width > inner - 24. {
                    y += 17.;
                    offset = 0.;
                }
                rows.push(Line {
                    x: 12. + offset,
                    y: y + 8.5,
                    face: Ui,
                    size: 12.5,
                    ink,
                    label: word.into(),
                });
                offset += width + p.measure(Ui, 12.5, " ");
            }
            y += 25.;
            boxes.push((start, y - start, color(0x3a3020, 0xfff4ce), false));
            y += 12.;
        }
        let mut link = None;
        if !self.observing && self.has_notes_link() {
            let (here, also) = self.notes();
            if !here.is_empty() {
                let start = y;
                y += 10.;
                rows.push(Line {
                    x: 13.,
                    y: y + 8.5,
                    face: Semibold,
                    size: 13.,
                    ink,
                    label: format!(
                        "What Inbound {} changes in this app",
                        display(&self.version)
                    ),
                });
                y += 22.;
                for note in here {
                    for label in wrap(p, &format!("• {note}"), 12., inner - 26.) {
                        rows.push(Line {
                            x: 13.,
                            y: y + 8.,
                            face: Ui,
                            size: 12.,
                            ink,
                            label,
                        });
                        y += 16.;
                    }
                    y += 5.;
                }
                if !also.is_empty() {
                    for label in wrap(p, &also, 12., inner - 26.) {
                        rows.push(Line {
                            x: 13.,
                            y: y + 8.,
                            face: Ui,
                            size: 12.,
                            ink: muted,
                            label,
                        });
                        y += 16.;
                    }
                    y += 5.;
                }
                y += 5.;
                boxes.push((start, y - start, card, true));
                y += 12.;
            }
            link = Some(y);
            rows.push(Line {
                x: 0.,
                y: y + 8.,
                face: Ui,
                size: 12.,
                ink: accent,
                label: "Full release notes".into(),
            });
            y += 28.;
            if !self.notes_error.is_empty() {
                rows.push(Line {
                    x: 0.,
                    y: y + 8.,
                    face: Ui,
                    size: 12.,
                    ink: muted,
                    label: self.notes_error.clone(),
                });
                y += 28.;
            }
        }
        let body_height = y + 4.;
        let footer_height = if locked { 0. } else { 56. };
        let h = (56. + body_height + footer_height).min(bounds.h * 0.92);
        let r = Rect::new(
            bounds.x + (bounds.w - w) / 2.,
            bounds.y + (bounds.h - h) / 2.,
            w,
            h,
        );
        let left = r.x + 19.;
        let right = r.right() - 19.;
        let view = Rect::new(left, r.y + 56., inner, (h - 56. - footer_height).max(0.));
        let max_scroll = (body_height - view.h).max(0.);
        self.scroll = self.scroll.min(max_scroll);
        let origin = view.y - self.scroll;
        p.fill_a(bounds, [0; 3], if dark { 0.54 } else { 0.28 });
        p.shadow(r, 10., dark);
        p.frame(r, 10., popup, edge);
        p.text(Semibold, 16., left, r.y + 28., title, ink, inner - 36.);
        p.fill(Rect::new(r.x + 1., r.y + 55., w - 2., 1.), line);
        if !locked {
            let close = Rect::new(right - 30., r.y + 15., 30., 26.);
            p.text_center(Ui, 14., close, "×", ink);
            hit(close, "update.close");
        }
        let clip = p.clip(view);
        for (top, height, bg, border) in boxes {
            let area = Rect::new(left, origin + top, inner, height);
            if border {
                p.frame(area, 8., bg, line);
            } else {
                p.rbox(area, 6., bg);
            }
        }
        let reduced = mdshared_ui::platform::motion_reduced();
        let phase = animation_phase(self.animation, reduced);
        self.motion = None;
        if spin {
            if !reduced && origin + 44. > view.y && origin + 16. < view.bottom() {
                self.motion = Some(Rect::new(left - 2., origin + 14., 32., 32.));
            }
            let angle = (phase - 0.375) * std::f32::consts::TAU;
            p.ring(left + 14., origin + 30., 12.5, 3., line, 1.);
            p.arc(
                left + 14.,
                origin + 30.,
                12.5,
                3.,
                angle,
                angle + std::f32::consts::FRAC_PI_2,
                accent,
                1.,
            );
        }
        if let Some(top) = progress {
            let track = Rect::new(left, origin + top, inner, 8.);
            p.rbox(track, 3., line);
            let (offset, fraction) = if !download || total == 0 {
                if !reduced && track.bottom() > view.y && track.y < view.bottom() {
                    self.motion = Some(track.inset(-2.));
                }
                (0.7 * (1. - (phase * 2. - 1.).abs()), 0.3)
            } else {
                (0., (received as f32 / total as f32).min(1.))
            };
            p.rbox(
                Rect::new(left + inner * offset, track.y, inner * fraction, 8.),
                3.,
                accent,
            );
        }
        for row in rows {
            let cy = origin + row.y;
            if cy + 10. >= view.y && cy - 10. <= view.bottom() {
                p.text(
                    row.face,
                    row.size,
                    left + row.x,
                    cy,
                    &row.label,
                    row.ink,
                    inner - row.x,
                );
            }
        }
        p.restore(clip);
        if let Some(top) = link {
            let start = (origin + top).max(view.y);
            let end = (origin + top + 16.).min(view.bottom());
            if end > start {
                hit(
                    Rect::new(
                        left,
                        start,
                        p.measure(Ui, 12., "Full release notes"),
                        end - start,
                    ),
                    "update.notes",
                );
            }
        }
        if max_scroll > 0. {
            for (y, label, id, enabled) in [
                (view.y, "▲", "update.up", self.scroll > 0.),
                (
                    view.bottom() - 24.,
                    "▼",
                    "update.down",
                    self.scroll < max_scroll,
                ),
            ] {
                let button = Rect::new(right + 1., y, 17., 24.);
                p.text_center(Ui, 10., button, label, if enabled { ink } else { muted });
                if enabled {
                    hit(button, id);
                }
            }
        }
        if locked {
            return;
        }
        let footer = Rect::new(r.x + 1., view.bottom(), w - 2., 55.);
        p.rbox(footer, 9., bar);
        p.fill(Rect::new(footer.x, footer.y, footer.w, 12.), bar);
        p.fill(Rect::new(footer.x, footer.y, footer.w, 1.), line);
        let mut end = right;
        let mut button = |label: &str, id: &str, primary: bool, focus: bool| {
            let face = if primary { Semibold } else { Ui };
            let width = p.measure(face, 12.5, label) + 26.;
            let area = Rect::new(end - width, footer.y + 13., width, 30.);
            end -= width + 8.;
            if focus && crate::feedback::keyboard() {
                p.rbox(area.inset(-4.), 10., color(0x60cdff, 0x005fb8));
                p.rbox(area.inset(-2.), 8., bar);
            }
            if primary {
                p.rbox(area, 6., accent);
            } else {
                p.frame(area, 6., card, line);
            }
            p.text_center(
                face,
                12.5,
                area,
                label,
                if primary {
                    color(0x0b1a24, 0xffffff)
                } else {
                    ink
                },
            );
            hit(area, id);
        };
        if self.observing {
            button("Close", "update.close", false, true);
            return;
        }
        match self.step {
            Step::Checking | Step::Downloading => button("Cancel", "update.cancel", false, true),
            Step::Available => {
                button("Later", "update.later", false, true);
                button("Download", "update.download", true, false);
            }
            Step::Ready | Step::InstallFailed if self.installable() => {
                let later = self.step == Step::Ready;
                let safe = warn || !later;
                button(
                    if later { "Later" } else { "Close" },
                    if later {
                        "update.later"
                    } else {
                        "update.close"
                    },
                    safe,
                    true,
                );
                if warn {
                    button("Install anyway", "update.installAnyway", false, false);
                } else {
                    button(
                        if later { "Install now" } else { "Try again" },
                        "update.install",
                        later,
                        false,
                    );
                }
            }
            _ => {
                button("Close", "update.close", false, true);
                if self.retry {
                    button(
                        "Try again",
                        if self.step == Step::DownloadFailed {
                            "update.download"
                        } else {
                            "update.check"
                        },
                        true,
                        false,
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod acceptance;

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn hello() -> Value {
        json!({"hostKind":"windows","hostVersion":"0.9.3","capabilities":["updater"]})
    }

    #[test]
    fn notes_launch_only_numeric_github_tags_and_clear_failure_on_retry() {
        let mut u = offer();
        u.open_notes(|url| {
            assert_eq!(url, "https://github.com/Kaan88/inbound/releases/tag/v0.9.4");
            false
        });
        assert!(!u.notes_error.is_empty());
        u.open_notes(|_| true);
        assert!(u.notes_error.is_empty());
        for invalid in ["0.9.4/other", "0.9.4?x", "https://example.org", ""] {
            u.version = invalid.into();
            assert!(!u.has_notes_link());
            u.open_notes(|_| panic!("invalid release reached the launcher"));
        }
    }

    pub(super) fn offer() -> Updates {
        let mut u = Updates::default();
        assert_eq!(u.open(&hello()), Some(("update.check".into(), json!({}))));
        u.reply(
            "update.checkResult",
            &json!({
                "ok":true,"status":"updateAvailable","installedVersion":"0.9.3.0",
                "availableVersion":"v0.9.4","size":1048576,"sha256":"ab".repeat(32),
                "notes":[{"text":"Fix","tags":["windows"]},{"text":"Browser","tags":["extension"]},
                    {"text":"Private","tags":["torbox"]},{"text":"Other","tags":["linux"]}]
            }),
        );
        assert_eq!(u.step, Step::Available);
        u
    }

    pub(super) fn ready() -> Updates {
        let mut u = offer();
        assert_eq!(
            u.action("update.download"),
            Some(("update.download".into(), json!({})))
        );
        u.reply(
            "update.downloadResult",
            &json!({"ok":true,"size":1048576,"sha256":"AB".repeat(32)}),
        );
        assert_eq!(u.step, Step::Ready);
        u
    }

    #[test]
    fn reduced_motion_freezes_both_indicators_regardless_of_start_time() {
        let now = Instant::now();
        let earlier = now - std::time::Duration::from_millis(500);
        assert_eq!(animation_phase(Some(now), true), 0.25);
        assert_eq!(animation_phase(Some(earlier), true), 0.25);
    }

    #[test]
    fn progress_attaches_to_snapshot_and_follows_host_without_requests() {
        let mut u = Updates::default();
        u.reply(
            "jobs.snapshot",
            &json!({"updateProgress":{
                "stage":"downloading","version":"v0.9.4","receivedBytes":512,"totalBytes":1024
            }}),
        );
        assert!(!u.visible());
        u.open_progress(&hello());
        assert!(u.visible());
        assert_eq!(u.message().1, "Downloading Inbound 0.9.4…");
        assert_eq!(
            (u.host_progress.received, u.host_progress.total),
            (512, 1024)
        );
        for (stage, title) in [
            ("checking", "Checking for updates"),
            ("verifying", "Verifying the update"),
            ("staging", "Preparing the update"),
            ("installing", "Installing the update"),
            ("postponed", "Update postponed"),
            ("failed", "Update failed"),
            ("upToDate", "You're up to date"),
        ] {
            u.reply(
                "update.progress",
                &json!({"stage":stage,"error":"Host detail"}),
            );
            assert_eq!(u.message().0, title);
            if matches!(stage, "failed" | "postponed") {
                assert_eq!(u.message().2, "Host detail");
            }
            assert_eq!(u.step, Step::Idle);
            for action in [
                "update.check",
                "update.download",
                "update.install",
                "update.installAnyway",
            ] {
                assert!(u.action(action).is_none());
            }
        }
        assert!(u.action("update.close").is_none());
        assert!(!u.visible());
    }

    #[test]
    fn hidden_progress_is_replaced_by_snapshot_and_cleared_on_disconnect() {
        let mut u = Updates::default();
        u.reply("update.progress", &json!({"stage":"installing"}));
        assert!(!u.visible());
        u.open_progress(&hello());
        assert_eq!(u.message().0, "Installing the update");
        u.reply("jobs.snapshot", &json!({}));
        assert_eq!(u.message().1, "Waiting for update status…");
        u.reply("update.progress", &json!({"stage":"staging"}));
        u.reply("disconnected", &Value::Null);
        u.open_progress(&hello());
        assert_eq!(u.message().1, "Waiting for update status…");
        u.close();
        assert_eq!(u.open(&hello()).unwrap().0, "update.check");
    }

    #[test]
    fn observer_cannot_use_manual_download_authority_or_defer() {
        let mut u = offer();
        u.action("update.download");
        u.close();
        u.open_progress(&hello());
        u.reply(
            "update.progress",
            &json!({"stage":"installing","version":"0.9.4"}),
        );
        assert_eq!(u.step, Step::Downloading);
        u.reply(
            "update.downloadResult",
            &json!({"ok":true,"size":1048576,"sha256":"ab".repeat(32)}),
        );
        assert_eq!(u.step, Step::Ready);
        assert!(!u.installable());
        assert_eq!(u.message().0, "Installing the update");
        assert!(u.action("update.install").is_none());
        assert!(u.action("update.later").is_none());
        assert!(!u.visible());
        assert!(u.action("update.install").is_none());
    }

    #[test]
    fn unix_updater_requires_local_supported_installation() {
        for (managed, enabled) in [(true, false), (false, cfg!(unix))] {
            let mut u = Updates::default();
            let host = json!({"hostKind":"linux","managed":managed,"capabilities":["updater"]});
            assert_eq!(u.open(&host).is_some(), enabled);
            assert!(u.action("update.install").is_none());
        }
        if cfg!(unix) {
            assert!(!INSTALL_HINT.contains("Setup"));
        }
    }
    #[test]
    fn local_capability_and_installer_only() {
        let mut u = Updates::default();
        for h in [
            json!({"hostKind":"server","capabilities":["updater"]}),
            json!({"hostKind":"windows"}),
        ] {
            assert!(u.open(&h).is_none());
            assert!(u.action("update.install").is_none());
        }
        u.open(&hello());
        u.reply(
            "update.checkResult",
            &json!({"ok":false,"status":"notInstalled"}),
        );
        assert_eq!(u.step, Step::Unavailable);
        assert!(u.action("update.download").is_none());
        assert!(u.action("update.installAnyway").is_none());
    }

    #[test]
    fn status_and_filtered_signed_notes() {
        let mut u = offer();
        assert_eq!(u.badge(), "0.9.3 → 0.9.4");
        assert_eq!(
            u.notes(),
            (
                vec!["Fix"],
                "Also 1 change in the browser extension.".into()
            )
        );
        assert_eq!(
            u.action("update.later"),
            Some(("update.defer".into(), json!({"version":"v0.9.4"})))
        );
        assert!(!u.visible());
        assert!(u.action("update.download").is_none());
        u.reply("update.latest", &json!({"latestVersion":"0.9.3"}));
        assert_eq!(u.badge(), "0.9.3 (latest)");
    }

    #[test]
    fn cancel_does_not_restart_download_or_install_from_progress() {
        let mut u = offer();
        u.action("update.download");
        assert!(u.action("update.cancel").is_none());
        u.reply(
            "update.progress",
            &json!({"stage":"downloading","version":"0.9.5","receivedBytes":888}),
        );
        assert_eq!(u.received, 0);
        u.reply(
            "update.progress",
            &json!({"stage":"downloading","version":"0.9.4.0","receivedBytes":512}),
        );
        assert_eq!(u.received, 512);
        assert!(u.open(&hello()).is_none());
        u.reply("update.progress", &json!({"stage":"verifying"}));
        u.reply("update.progress", &json!({"stage":"installing"}));
        assert!(u.verifying);
        assert!(u.action("update.install").is_none());
        u.reply(
            "update.downloadResult",
            &json!({"ok":true,"size":1048576,"sha256":"cd".repeat(32)}),
        );
        assert!(u.action("update.install").is_none());
        assert_eq!(u.action("update.check").unwrap().0, "update.check");
    }

    #[test]
    fn busy_needs_a_new_explicit_decision() {
        let mut u = ready();
        assert!(u.action("update.installAnyway").is_none());
        assert_eq!(
            u.action("update.install"),
            Some(("update.install".into(), json!({"force":false})))
        );
        u.close();
        assert!(u.visible());
        assert!(u.action("update.install").is_none());
        u.reply("update.installResult",&json!({"ok":false,"status":"busy","error":"Downloads became active while the update was downloading."}));
        assert!(u.action("update.install").is_none());
        assert_eq!(
            u.action("update.installAnyway"),
            Some(("update.install".into(), json!({"force":true})))
        );
        u.reply(
            "update.installResult",
            &json!({"ok":false,"status":"busy","error":"An update is already being installed."}),
        );
        assert!(u.action("update.installAnyway").is_none());
        assert!(u.action("update.install").is_none());
    }

    #[test]
    fn changed_warning_and_release_invalidate_stale_clicks() {
        let mut u = ready();
        u.reply(
            "jobs.snapshot",
            &json!({"settings":{"autoResumeUnfinishedOnStartup":false},
            "jobs":[{"id":"1","state":"retryWaiting"}]}),
        );
        assert!(u.warning_text().0.contains("stays stopped"));
        assert!(u.action("update.install").is_none());
        u.reply(
            "job.event",
            &json!({"eventType":"removed","job":{"id":"1"}}),
        );
        assert!(u.action("update.installAnyway").is_none());
        u.reply("update.latest", &json!({"latestVersion":"0.9.5"}));
        assert!(u.action("update.install").is_none());
        assert_eq!(u.step, Step::CheckFailed);
    }

    #[test]
    fn check_failure_classification_and_up_to_date_badge() {
        let cases = [
            (
                "update.checkResult",
                json!({"ok":false,"status":"invalid","error":"The update manifest signature is invalid."}),
                "The update manifest signature is invalid.",
                "Inbound couldn't verify",
                true,
            ),
            (
                "update.checkResult",
                json!({"ok":false,"status":"invalid","error":"Update manifest is too large."}),
                "Update manifest is too large.",
                "Inbound couldn't verify",
                true,
            ),
            (
                "update.checkResult",
                json!({"ok":false,"status":"invalid","error":"The update manifest redirected to a non-HTTPS host."}),
                "The update manifest redirected to a non-HTTPS host.",
                "Inbound couldn't verify",
                true,
            ),
            (
                "update.checkResult",
                json!({"ok":false,"status":"invalid","error":"The update manifest must use HTTPS (loopback is allowed for testing)."}),
                "The update manifest must use HTTPS (loopback is allowed for testing).",
                "Inbound couldn't verify",
                true,
            ),
            (
                "update.checkResult",
                json!({"ok":false,"status":"invalid","error":"Update manifest returned HTTP 404."}),
                "Update manifest returned HTTP 404.",
                "The update server had a problem.",
                true,
            ),
            (
                "update.checkResult",
                json!({"ok":false,"status":"invalid","error":"No such host is known."}),
                "No such host is known.",
                "Check your internet connection",
                true,
            ),
            (
                "update.checkResult",
                json!({"ok":false,"status":"invalid"}),
                "The update check failed.",
                "Check your internet connection",
                true,
            ),
            (
                "update.check",
                json!({"ok":false,"error":"Command not sent. Check the Host connection."}),
                "Command not sent. Check the Host connection.",
                "Inbound's background part didn't answer.",
                true,
            ),
            (
                "update.check",
                json!({"ok":false}),
                "Inbound didn't answer.",
                "Inbound's background part didn't answer.",
                true,
            ),
            (
                "update.checkResult",
                json!({"ok":false,"status":"notConfigured","error":"Update manifest URL/public key are not configured."}),
                "This copy of Inbound has no place set to get updates from.",
                INSTALL_HINT,
                false,
            ),
        ];

        for (kind, payload, expected_msg, expected_hint, retryable) in cases {
            let mut u = Updates::default();
            u.reply("update.latest", &json!({"latestVersion":"0.9.4"}));
            assert_eq!(u.open(&hello()).unwrap().0, "update.check");
            u.reply(kind, &payload);
            assert_eq!(u.step, Step::CheckFailed, "{kind} {payload}");
            let (title, msg, hint) = u.message();
            assert_eq!(title, "Couldn't check for updates");
            assert_eq!(msg, expected_msg, "{kind} {payload}");
            assert!(hint.contains(expected_hint), "got hint: {hint}");
            assert_eq!(u.action("update.check").is_some(), retryable);
            if payload["status"] == "notConfigured" {
                assert_eq!(u.badge(), "0.9.3");
            }
        }

        // upToDate without availableVersion still marks the installed version latest.
        let mut u = Updates::default();
        assert_eq!(u.open(&hello()).unwrap().0, "update.check");
        u.reply(
            "update.checkResult",
            &json!({"ok":true,"status":"upToDate","installedVersion":"0.9.3.0"}),
        );
        assert_eq!(u.step, Step::Current);
        assert_eq!(u.badge(), "0.9.3 (latest)");
        assert_eq!(u.message().1, "Inbound 0.9.3 is the latest version.");
    }

    #[test]
    fn download_and_install_failure_wording_and_fallbacks() {
        let mut u = offer();
        assert_eq!(u.action("update.download").unwrap().0, "update.download");
        // Empty string version on progress must not drop verifying updates.
        u.reply(
            "update.progress",
            &json!({"stage":"verifying","version":""}),
        );
        assert!(u.verifying);
        u.reply("update.downloadResult", &json!({"ok":false}));
        assert_eq!(u.step, Step::DownloadFailed);
        assert_eq!(u.message().1, "The download failed.");
        assert!(u.message().2.starts_with("Nothing was changed."));

        assert_eq!(u.action("update.download").unwrap().0, "update.download");
        u.reply("update.download", &json!({"ok":false}));
        assert_eq!(u.step, Step::DownloadFailed);
        assert_eq!(u.message().1, "Inbound didn't answer.");

        let mut u = ready();
        assert_eq!(u.action("update.install").unwrap().0, "update.install");
        assert_eq!(u.message().1, "Starting the install of Inbound 0.9.4…");
        u.reply(
            "update.installResult",
            &json!({"ok":false,"status":"failed"}),
        );
        assert_eq!(u.step, Step::InstallFailed);
        assert_eq!(u.message().1, "The update could not be installed.");
        assert_eq!(
            u.message().2,
            "Inbound wasn't changed. You can try again from Help > Check for Updates."
        );
        assert!(u.installable());

        // notInstalled on installResult cannot retry.
        assert_eq!(u.action("update.install").unwrap().0, "update.install");
        u.reply(
            "update.installResult",
            &json!({"ok":false,"status":"notInstalled","error":"Portable build."}),
        );
        assert_eq!(u.step, Step::InstallFailed);
        assert!(!u.installable());
        assert!(u.action("update.install").is_none());
    }

    #[test]
    fn notes_sanitization_provider_deltas_and_normalized_release_url() {
        let mut u = Updates::default();
        assert_eq!(u.open(&hello()).unwrap().0, "update.check");
        let mut notes = vec![
            json!({"text":"  Line\u{202E}\twith\ncontrol\u{200B}  ","tags":["windows"]}),
            json!({"text":"Torrent fix","tags":["desktop","torrents"]}),
            json!({"text":"TorBox fix","tags":["windows","torbox"]}),
            json!({"text":"Other provider","tags":["windows","alldebrid"]}),
            json!({"text":"Too long ".repeat(60),"tags":["windows"]}),
            json!({"text":"Bad tag type","tags":[123]}),
            json!({"text":"Unknown tag","tags":["windows","future-tag"]}),
            json!({"text":"Too many tags","tags":["a","b","c","d","e","f","g","h","i","j","k","l","m"]}),
        ];
        for i in 0..45 {
            notes.push(json!({"text":format!("Extra {i}"),"tags":["all"]}));
        }
        u.reply(
            "update.checkResult",
            &json!({
                "ok":true,"status":"updateAvailable","installedVersion":"0.9.3",
                "availableVersion":"v0.9.4.0","size":1024,"sha256":"ab".repeat(32),
                "notes":notes
            }),
        );
        assert_eq!(
            u.release_notes_url().as_deref(),
            Some("https://github.com/Kaan88/inbound/releases/tag/v0.9.4")
        );
        let (here, _) = u.notes();
        assert_eq!(here[0], "Line with control");
        assert!(!here.contains(&"Torrent fix"));
        assert!(!here.contains(&"TorBox fix"));
        assert!(!here.contains(&"Bad tag type"));
        assert!(!here.contains(&"Unknown tag"));
        assert!(!here.contains(&"Too many tags"));
        assert!(here.len() <= MAX_NOTE_LINES);

        // Full snapshot sets providers; single-account delta preserves unrelated providers.
        u.reply(
            "accounts.snapshot",
            &json!({"accounts":[{"provider":"TorBox","hasKey":true},{"provider":"AllDebrid","hasKey":true}]}),
        );
        assert!(u.notes().0.contains(&"TorBox fix"));
        assert!(u.notes().0.contains(&"Other provider"));
        u.reply(
            "remote.account.result",
            &json!({"accounts":[{"provider":"TorBox","hasKey":true,"keyUnreadable":true}]}),
        );
        assert!(!u.notes().0.contains(&"TorBox fix"));
        assert!(u.notes().0.contains(&"Other provider"));
        u.reply("settings.changed", &json!({"torrentsEnabled":true}));
        assert!(u.notes().0.contains(&"Torrent fix"));
    }

    #[test]
    fn observer_preserves_version_handles_restarting_disconnect_and_does_not_hijack_manual() {
        let mut u = offer();
        // open_progress while an active manual dialog is visible must not hijack it.
        u.open_progress(&hello());
        assert!(!u.observing);
        assert_eq!(u.step, Step::Available);

        u.action("update.download");
        u.open_progress(&hello());
        assert!(!u.observing);
        assert_eq!(u.step, Step::Downloading);

        // Close manual download, then open observer and verify version carries across stages.
        u.action("update.cancel");
        u.open_progress(&hello());
        assert!(u.observing);
        u.reply(
            "update.progress",
            &json!({"stage":"downloading","version":"0.9.4","receivedBytes":512}),
        );
        assert_eq!(u.message().1, "Downloading Inbound 0.9.4…");
        u.reply("update.progress", &json!({"stage":"verifying"}));
        assert_eq!(
            u.message().1,
            "Checking the signature and file hash for Inbound 0.9.4…"
        );
        u.reply("update.progress", &json!({"stage":"failed"}));
        assert_eq!(u.message().2, "The current application remains available.");

        // Disconnecting while observing installing transitions to restarting progress.
        u.reply(
            "update.progress",
            &json!({"stage":"installing","version":"0.9.4"}),
        );
        u.reply("disconnected", &Value::Null);
        assert!(u.visible() && u.observing);
        assert_eq!(u.message().0, "Installing the update");
        assert_eq!(u.message().1, "Restarting to finish installing the update…");
        u.disconnect();
        assert!(u.animation.is_some());
        assert_eq!(
            u.message().2,
            "The update helper is replacing the application files."
        );
        assert!(u.action("update.close").is_none());
        assert!(!u.visible());

        // Disconnecting during manual Step::Restarting keeps Step::Restarting instead of failing.
        let mut u = ready();
        u.reply(
            "job.event",
            &json!({"job":{"id":"a","state":"downloading"}}),
        );
        assert_eq!(
            u.action("update.installAnyway").unwrap().1,
            json!({"force":true})
        );
        u.reply(
            "update.installResult",
            &json!({"ok":true,"version":"0.9.4"}),
        );
        assert_eq!(u.step, Step::Restarting);
        u.reply("disconnected", &Value::Null);
        assert!(u.visible());
        assert_eq!(u.step, Step::Restarting);
        assert_eq!(u.active_count, 0);
        assert!(u.active.is_empty());
        assert!(u.action("update.close").is_none());
        assert!(!u.visible());
    }
}
