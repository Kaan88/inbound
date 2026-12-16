//! Alternative B dock. The caller owns selection, IPC and command dispatch.
//! Reset Inspector on selection changes; only install replies for that selection.
use mdshared_ui::gfx::{
    Face::{self, Mono, Semibold, Ui},
    Painter, Rect, Rgb, mix,
};
use mdshared_ui::glyph;
use serde_json::Value;
use std::borrow::Cow;
mod edit;
mod live;
mod recovery;
pub use edit::Edit;
pub use live::Live;
use live::choosing;
pub(crate) use live::{control_reason, priority};

const PRIORITY_CHOICES: [(&str, &str); 4] = [
    ("high", "High"),
    ("normal", "Normal"),
    ("low", "Low"),
    ("skip", "Skip"),
];

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PriorityMenu {
    job: String,
    file: u64,
    path: String,
    waiting: bool,
    anchor: Rect,
    scroll: f32,
}

pub(crate) fn parse_priority_item(id: &str) -> Option<(u64, &'static str)> {
    let rest = id.strip_prefix("inspector.priority.")?;
    let (level, index) = rest.split_once(':')?;
    let level = match level {
        "high" => "high",
        "normal" => "normal",
        "low" => "low",
        "skip" => "skip",
        _ => return None,
    };
    Some((index.parse::<u64>().ok()?, level))
}

#[derive(Default)]
pub struct Inspector {
    pub live: Live,
    pub pointer: Option<(f32, f32)>,
    pub child_view: bool,
    pub folder_disabled: bool,
    pub(crate) float_disabled: bool,
    pub(crate) queue_name: Option<String>,
    pub(crate) waiting_note: Option<String>,
    /// Set when the Host offers torrents and settings enable them.
    pub can_start_seeding: bool,
    pub(crate) global_goal: String,
    /// Connection-scoped result of the empty-job torrent.options probe.
    pub torrent_controls: Option<bool>,
    /// Hosted input state. Keep the default when constructing the inspector.
    pub edit: Edit,
    /// SettingsDto.showCompletionDialog, used when the job inherits the setting.
    pub global_completion: Option<bool>,
    /// Zero based, in display order. Reset scroll when changing tabs.
    pub tab: usize,
    /// Raw current result or object keyed by segments, connections, files,
    /// peers, trackers, pieces, options, history, jobs and archiveSets.
    pub detail: Value,
    /// `job.segments` reply payload: SegmentDto[], not an IPC envelope.
    pub segments: Value,
    /// `job.connections` reply payload: ConnectionTelemetryDto[].
    pub connections: Value,
    pub files: Value,
    pub peers: Value,
    pub trackers: Value,
    pub pieces: Value,
    pub options: Value,
    /// `speed.history` reply payload: SpeedHistoryDto for the selected job.
    pub history: Value,
    /// Snapshot jobs for a DownloadGroupDto, or just its member JobDtos.
    pub jobs: Value,
    pub archive_sets: Value,
    pub selected_file: String,
    pub filter: String,
    /// Last 60 one-second (download, upload) rates, oldest first.
    pub samples: Vec<(f64, f64)>,
    pub scroll: f32,
    pub max_scroll: f32,
    pub scroll_view: Rect,
    pub(crate) history_card: Option<(String, Rect)>,
    pub expanded: bool,
    pub(crate) priority_menu: Option<PriorityMenu>,
    pub(crate) priority_anchors: Vec<(u64, String, Rect)>,
    pub(crate) priority_job: String,
    pub(crate) priority_waiting: bool,
    pub(crate) priority_enabled: bool,
}

impl Inspector {
    pub fn priority_menu_open(&self) -> bool {
        self.priority_menu.is_some()
    }

    pub fn dismiss_priority_menu(&mut self) -> bool {
        self.priority_menu.take().is_some()
    }

    pub(crate) fn bind_job(&mut self, job: &Value) {
        self.live.bind(job);
    }

    pub(crate) fn files_job_matches(&self, job_id: &str) -> bool {
        match self.files["jobId"].as_str().filter(|s| !s.is_empty()) {
            Some(id) => id == job_id,
            None => true,
        }
    }

    fn visible_file_path(&self, index: u64) -> Option<String> {
        let filter = self.filter.to_lowercase();
        self.rows("files").iter().find_map(|f| {
            if f["index"].as_u64() != Some(index) {
                return None;
            }
            let path = string(&f["path"]);
            if !filter.is_empty() && !path.to_lowercase().contains(&filter) {
                return None;
            }
            Some(path.to_owned())
        })
    }

    pub(crate) fn toggle_priority_menu(&mut self, job_id: &str, index: u64, waiting: bool) -> bool {
        if self.torrent_controls != Some(true) || self.tab != 1 || !self.files_job_matches(job_id) {
            self.priority_menu = None;
            return false;
        }
        let Some(path) = self.visible_file_path(index) else {
            self.priority_menu = None;
            return false;
        };
        if self.priority_menu.as_ref().is_some_and(|m| {
            m.job == job_id && m.file == index && m.path == path && m.waiting == waiting
        }) {
            self.priority_menu = None;
            return true;
        }
        let anchor = self
            .priority_anchors
            .iter()
            .find(|(id, p, _)| *id == index && *p == path)
            .map_or_else(|| Rect::new(0., 0., 0., 0.), |(_, _, r)| *r);
        self.priority_job.clear();
        self.priority_job.push_str(job_id);
        self.priority_waiting = waiting;
        self.priority_enabled = true;
        self.priority_menu = Some(PriorityMenu {
            job: job_id.to_owned(),
            file: index,
            path,
            waiting,
            anchor,
            scroll: self.scroll,
        });
        true
    }

    pub(crate) fn take_priority_menu(&mut self, job_id: &str, index: u64, waiting: bool) -> bool {
        let Some(menu) = self.priority_menu.take() else {
            return false;
        };
        if self.torrent_controls != Some(true) || self.tab != 1 || !self.files_job_matches(job_id) {
            return false;
        }
        if menu.job != job_id || menu.file != index || menu.waiting != waiting {
            return false;
        }
        self.visible_file_path(index)
            .is_some_and(|path| path == menu.path)
    }

    pub(crate) fn set_waiting_priority(&mut self, index: u64, target: &str) -> bool {
        if self.torrent_controls != Some(true)
            || self.tab != 1
            || !matches!(target, "high" | "normal" | "low" | "skip")
        {
            return false;
        }
        let current = |s: &Self| {
            let filter = s.filter.to_lowercase();
            s.rows("files").iter().find_map(|f| {
                if f["index"].as_u64() != Some(index) {
                    return None;
                }
                if !filter.is_empty() && !string(&f["path"]).to_lowercase().contains(&filter) {
                    return None;
                }
                Some(s.live.choice(f))
            })
        };
        let Some(now) = current(self) else {
            return false;
        };
        if now == target {
            return true;
        }
        if target == "skip" {
            return self.choose(&format!("wanted:{index}")) && current(self) == Some("skip");
        }
        let cmd = format!("priority:{index}");
        for _ in 0..3 {
            if !self.choose(&cmd) {
                return false;
            }
            if current(self) == Some(target) {
                return true;
            }
        }
        false
    }

    pub(crate) fn scrollbar(&self) -> Option<(Rect, Rect)> {
        let view = self.scroll_view;
        mdshared_ui::scroll::scrollbar(view, view.h + self.max_scroll, view.h, self.scroll)
    }

    pub(crate) fn drag_scrollbar(&mut self, top: f32) {
        self.priority_menu = None;
        if let Some((track, thumb)) = self.scrollbar() {
            let view = self.scroll_view.h;
            self.scroll = mdshared_ui::scroll::offset_for_thumb(
                track,
                thumb.h,
                top,
                view + self.max_scroll,
                view,
            );
        }
    }
}

fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}
fn string(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
fn num(v: &Value) -> f64 {
    v.as_f64().unwrap_or_default()
}
pub(crate) fn label(s: &str) -> String {
    match s {
        "" => "—".into(),
        "paused" => "Stopped".into(),
        "retryWaiting" => "Retrying".into(),
        "notContacted" => "Not contacted".into(),
        _ => {
            let mut out = s.to_owned();
            if let Some(first) = out.get_mut(..1) {
                first.make_ascii_uppercase()
            }
            out
        }
    }
}
fn amount(mut n: f64) -> String {
    for unit in ["B", "KB", "MB", "GB", "TB", "PB"] {
        if n < 1024. || unit == "PB" {
            let precision = if unit == "B" || n >= 100. {
                0
            } else if n >= 10. {
                1
            } else {
                2
            };
            let value = format!("{n:.precision$}");
            let value = if precision == 0 {
                &value
            } else {
                value.trim_end_matches('0').trim_end_matches('.')
            };
            return format!("{value} {unit}");
        }
        n /= 1024.;
    }
    unreachable!()
}
fn size(v: &Value) -> String {
    v.as_f64().map_or_else(|| "—".into(), amount)
}
pub(crate) fn speed(v: &Value) -> String {
    v.as_f64().map_or_else(|| "—".into(), rate)
}
fn rate(mut n: f64) -> String {
    if n < 1024. {
        return format!("{:.0} B/s", n.trunc());
    }
    for unit in ["KB", "MB", "GB", "TB", "PB"] {
        n /= 1024.;
        if n < 1024. || unit == "PB" {
            return format!("{n:.1} {unit}/s");
        }
    }
    unreachable!()
}
fn duration(s: u64) -> String {
    match s {
        86400.. => format!("{}d {}h", s / 86400, s / 3600 % 24),
        3600.. => format!("{}h {:02}m", s / 3600, s / 60 % 60),
        60.. => format!("{}m {:02}s", s / 60, s % 60),
        _ => format!("{s}s"),
    }
}
pub(crate) fn eta(v: &Value) -> String {
    // System.Text.Json TimeSpan: [d.]hh:mm:ss[.fffffff]
    let parse = || {
        let mut parts = string(v).split(':');
        let h = parts.next()?;
        let (d, h) = h.split_once('.').unwrap_or(("0", h));
        let m = parts.next()?;
        let s = parts.next()?.split('.').next()?;
        Some(duration(
            d.parse::<u32>().ok()? as u64 * 86400
                + h.parse::<u8>().ok()? as u64 * 3600
                + m.parse::<u8>().ok()? as u64 * 60
                + s.parse::<u8>().ok()? as u64,
        ))
    };
    parse().unwrap_or_else(|| "—".into())
}
pub(crate) fn downloading_percent(f: f64) -> f64 {
    (f.max(0.) * 1000.).round().min(999.) / 10.
}
pub(crate) fn percent(f: f64) -> String {
    let n = if f >= 1. {
        100.
    } else {
        downloading_percent(f)
    };
    format!("{n}%")
}
pub(crate) fn progress(j: &Value) -> Option<f64> {
    if j["state"] == "completed" {
        Some(1.)
    } else {
        j["progress"].as_f64().or_else(|| {
            let total = num(&j["totalBytes"]);
            (total > 0.).then(|| num(&j["receivedBytes"]) / total)
        })
    }
}
fn status_text(j: &Value, status: &str) -> String {
    let t = &j["torrent"];
    if choosing(j) {
        return "Choose files to download".into();
    }
    match status {
        "downloading" if t.is_object() => {
            let n = t["peers"].as_u64().unwrap_or_default();
            let activity = if t["hasMetadata"] == false {
                "Getting file list"
            } else {
                "Downloading"
            };
            format!("{activity} · {n} peer{}", if n == 1 { "" } else { "s" })
        }
        "paused" if recovery::is_disk_full_pause(j, status) => "Stopped · Disk full".into(),
        "downloading" | "checking" | "paused" => {
            let name = label(status);
            if let Some(f) = progress(j).filter(|&f| f > 0. && f < 1.) {
                let separator = if status == "paused" { " · " } else { " " };
                format!("{name}{separator}{}", percent(f))
            } else {
                name
            }
        }
        "seeding" => format!("Seeding · {:.2}×", num(&t["ratio"])),
        "failed" if recovery::has_scheduled_queue_retry(j) => "Queue retry scheduled".into(),
        "failed" if let Some(code) = recovery::http_status(j) => {
            format!("Failed (HTTP {code})")
        }
        "failed" if j["failure"]["kind"] == "expiredUrl" => "Link expired".into(),
        _ => label(status),
    }
}
fn origin(j: &Value) -> &str {
    if j["addressHidden"] != true {
        for key in ["url", "finalUrl", "pageUrl"] {
            if let Some((_, rest)) = string(&j[key]).split_once("://") {
                let host = rest
                    .split(['/', '?', '#'])
                    .next()
                    .unwrap_or_default()
                    .rsplit('@')
                    .next()
                    .unwrap_or_default();
                if !host.is_empty() {
                    return host;
                }
            }
        }
    }
    string(&j["source"])
}

fn origin_line(j: &Value, active: u64) -> String {
    let host = origin(j);
    let requested = j["requestedConnections"].as_u64().unwrap_or_default();
    if active > 0 && requested > 0 && !host.is_empty() {
        format!("{host} · {active} of {requested} connections")
    } else {
        host.into()
    }
}

impl Inspector {
    /// Consume navigation hits locally. Other hits belong to the host window.
    pub fn activate(&mut self, id: &str) -> bool {
        if id == "inspector.priority.dismiss" {
            self.priority_menu = None;
            return true;
        }
        if id == "inspector.priority.menu" {
            return self.priority_menu.is_some();
        }
        if let Some(index) = id
            .strip_prefix("inspector.priority:")
            .and_then(|n| n.parse::<u64>().ok())
        {
            if self.torrent_controls != Some(true) || self.tab != 1 || !self.priority_enabled {
                self.priority_menu = None;
                return false;
            }
            let job = self.priority_job.clone();
            let waiting = self.priority_waiting;
            return self.toggle_priority_menu(&job, index, waiting);
        }
        if let Some((index, level)) = parse_priority_item(id) {
            if self.torrent_controls != Some(true) || self.tab != 1 || !self.priority_enabled {
                self.priority_menu = None;
                return false;
            }
            if !self.priority_waiting {
                return false;
            }
            let job = self.priority_job.clone();
            if !self.take_priority_menu(&job, index, true) {
                return false;
            }
            return self.set_waiting_priority(index, level);
        }
        if let Some(key) = id.strip_prefix("inspector.sort:") {
            self.priority_menu = None;
            if self.tab == 1 && key == "Priority" && self.torrent_controls != Some(true) {
                return false;
            }
            return self.live.sort(self.tab, key);
        }
        if let Some(command) = id.strip_prefix("inspector.choice:") {
            self.priority_menu = None;
            if command.starts_with("priority:") {
                return false;
            }
            return self.choose(command);
        }
        if let Some(index) = id
            .strip_prefix("inspector.tab:")
            .and_then(|n| n.parse::<usize>().ok())
            .filter(|&n| n < 6)
        {
            self.priority_menu = None;
            if self.tab != index {
                self.edit = Edit::default();
            }
            self.tab = index;
            self.scroll = 0.;
            self.max_scroll = 0.;
        } else if let Some(file) = id.strip_prefix("inspector.file:") {
            self.priority_menu = None;
            if self.selected_file != file {
                self.selected_file = file.into();
                self.segments = Value::Array(Vec::new());
            }
        } else {
            return false;
        }
        true
    }

    fn data(&self, key: &str) -> &Value {
        let raw = match key {
            "connections" => &self.connections,
            "segments" => &self.segments,
            "files" => &self.files,
            "peers" => &self.peers,
            "trackers" => &self.trackers,
            "pieces" => &self.pieces,
            "options" => &self.options,
            "jobs" => &self.jobs,
            "archiveSets" => &self.archive_sets,
            "history" => &self.history,
            _ => &Value::Null,
        };
        let v = if raw.is_null() {
            self.detail.get(key).unwrap_or(&self.detail)
        } else {
            raw
        };
        v.get(key).unwrap_or(v)
    }
    fn rows(&self, key: &str) -> &[Value] {
        let v = self.data(key);
        if v.is_array() && self.detail.is_array() && std::ptr::eq(v, &self.detail) {
            let field = match key {
                "segments" => "start",
                "connections" if v[0].get("fileName").is_none() => "receivedBytes",
                "jobs" => "fileName",
                _ => return &[],
            };
            if v[0].get(field).is_none() {
                return &[];
            }
        }
        list(v)
    }

    fn active_connections(&self, j: &Value) -> u64 {
        j["activeConnections"]
            .as_u64()
            .unwrap_or_else(|| self.rows("connections").len() as u64)
    }

    /// The total history returned by a pre-per-job Host must never be presented
    /// as a single download. Keep the Host's upload indices aligned after slicing.
    fn history_window(&self, job: &Value) -> (Cow<'_, [(f64, f64)]>, u32) {
        if !self.samples.is_empty() {
            return (
                Cow::Borrowed(&self.samples[self.samples.len().saturating_sub(60)..]),
                1,
            );
        }
        let history = self.data("history");
        let id = string(&job["id"]);
        if id.is_empty() || !string(&history["jobId"]).eq_ignore_ascii_case(id) {
            return (Cow::Borrowed(&[]), 1);
        }
        let interval = history["intervalSeconds"]
            .as_u64()
            .and_then(|v| u32::try_from(v).ok())
            .unwrap_or(1)
            .max(1);
        let down = list(&history["bytesPerSecond"]);
        let up = list(&history["uploadBytesPerSecond"]);
        let start = down
            .len()
            .saturating_sub(60_u32.div_ceil(interval) as usize);
        let points = down[start..]
            .iter()
            .enumerate()
            .map(|(i, v)| (num(v), up.get(start + i).map_or(0., num)))
            .collect();
        (Cow::Owned(points), interval)
    }
}

struct Dock<'a, 'b> {
    folder_disabled: bool,
    p: &'a mut Painter<'b>,
    hit: &'a mut dyn FnMut(Rect, &str),
    view: Rect,
    dark: bool,
    bg: Rgb,
    card: Rgb,
    line: Rgb,
    ink: Rgb,
    muted: Rgb,
    accent: Rgb,
    ok: Rgb,
    error: Rgb,
    active: Rgb,
    purple: Rgb,
}
impl Dock<'_, '_> {
    fn tone(&self, status: &str) -> Rgb {
        match status {
            "completed" | "seeding" | "working" => self.ok,
            "failed" | "error" => self.error,
            "downloading" | "checking" | "connecting" | "repairing" => self.active,
            "updating" | "queued" | "retryWaiting" => {
                if self.dark {
                    [224, 169, 62]
                } else {
                    [138, 90, 0]
                }
            }
            _ => self.muted,
        }
    }
    fn target(&mut self, r: Rect, id: &str) {
        let top = r.y.max(self.view.y);
        let bottom = r.bottom().min(self.view.bottom());
        if bottom > top && !id.is_empty() {
            (self.hit)(Rect::new(r.x, top, r.w, bottom - top), id)
        }
    }
    fn text(&mut self, r: Rect, face: Face, sz: f32, s: &str, c: Rgb) {
        if r.w > 0. {
            self.p.text(face, sz, r.x, r.cy(), s, c, r.w);
        }
    }
    fn center(&mut self, r: Rect, face: Face, sz: f32, s: &str, c: Rgb) {
        let s = self.p.elide(face, sz, s, r.w.max(0.));
        self.p.text_center(face, sz, r, &s, c);
    }
    fn right(&mut self, r: Rect, face: Face, s: &str, c: Rgb) {
        if r.w > 0. {
            let text = self.p.elide(face, 12., s, r.w);
            self.p.text_right(face, 12., r.right(), r.cy(), &text, c);
        }
    }
    fn button(&mut self, r: Rect, title: &str, id: &str, style: u8) {
        let (bg, fg) = match style {
            1 => (self.accent, if self.dark { [11, 26, 36] } else { [255; 3] }),
            2 => ([196, 43, 28], [255; 3]),
            _ => (self.card, self.ink),
        };
        self.p
            .frame(r, 6., bg, if style == 0 { self.line } else { bg });
        let fg = if id.is_empty() { mix(bg, fg, 0.42) } else { fg };
        if title.is_empty() {
            self.action_icon("inspector.delete", r.cx(), r.cy(), fg);
        } else if matches!(id, "inspector.stop" | "inspector.float") && r.h == 30. {
            let x = r.cx() - self.p.measure(Ui, 12., title) / 2.;
            if id == "inspector.stop" {
                self.action_icon(id, x - 9., r.cy(), fg);
            } else {
                self.p
                    .icon("M2 3H14V13H2ZM8 8H14V13H8Z", 14., x - 9., r.cy(), fg);
            }
            self.text(
                Rect::new(x + 9., r.y, r.right() - x - 9., r.h),
                Ui,
                12.,
                title,
                fg,
            );
        } else if id == "inspector.properties" {
            // The small text-only control has a 1 DIP border and 9 DIP inset.
            self.text(
                Rect::new(r.x + 10., r.y - 2. * self.p.px(), r.w - 14., r.h),
                Ui,
                12.,
                title,
                fg,
            );
        } else {
            self.center(r, if style == 0 { Ui } else { Semibold }, 12., title, fg)
        }
        self.target(r, id);
    }
    fn actions_height(&mut self, width: f32, buttons: &[(&str, &str, u8)]) -> f32 {
        if buttons.is_empty() {
            return 0.;
        }
        let mut x = 0.;
        let mut y = 0.;
        for &(title, _, style) in buttons {
            let w = (self
                .p
                .measure(if style == 0 { Ui } else { Semibold }, 12., title)
                + 20.)
                .max(28.4)
                .min(width);
            if x > 0. && x + w > width {
                x = 0.;
                y += 34.;
            }
            x += w + 8.;
        }
        y + 26.
    }
    fn actions(&mut self, r: Rect, buttons: &[(&str, &str, u8)]) -> f32 {
        let mut x = r.x;
        let mut y = r.y;
        for &(title, id, style) in buttons {
            let w = (self
                .p
                .measure(if style == 0 { Ui } else { Semibold }, 12., title)
                + 20.)
                .max(28.4)
                .min(r.w);
            if x > r.x && x + w > r.right() {
                x = r.x;
                y += 34.;
            }
            self.button(Rect::new(x, y, w, 26.), title, id, style);
            x += w + 8.;
        }
        y + 26.
    }
    fn http_actions(
        &mut self,
        r: Rect,
        j: &Value,
        failed: bool,
        handled: &[&str],
        primary_taken: bool,
    ) -> f32 {
        // The mockup's inline flex row wraps at the control boundary. Keep
        // logical widths stable across DirectWrite and fallback font metrics.
        let mut x = r.x;
        let mut y = r.y;
        let first = if failed {
            ("Retry", "inspector.retry", 66.)
        } else {
            ("Resume", "inspector.resume", 80.36)
        };
        let cancel =
            (j["canCancel"] == true).then_some(("Cancel download", "inspector.cancel", 119.));
        for (title, id, width) in [
            first,
            ("Stop", "inspector.stop", 60.03),
            ("Open Folder", "inspector.folder", 106.52),
            ("Properties…", "inspector.properties", 86.70),
            ("", "inspector.delete", 28.39),
        ]
        .into_iter()
        .chain(cancel)
        {
            if handled.contains(&id) {
                continue;
            }
            if x > r.x && x + width > r.right() {
                x = r.x;
                y += 34.;
            }
            let b = Rect::new(x, y, width, 26.);
            if title.is_empty() {
                self.button(b, title, id, 2);
            } else if matches!(id, "inspector.properties" | "inspector.cancel") {
                self.button(b, title, id, 0);
            } else {
                let primary = id == first.1 && !primary_taken;
                let enabled = match id {
                    "inspector.resume" => j["canResume"] == true,
                    "inspector.retry" => recovery::can_retry(j),
                    "inspector.stop" => j["canPause"] == true,
                    "inspector.folder" => !self.folder_disabled,
                    _ => true,
                };
                let (bg, fg) = if primary {
                    (self.accent, if self.dark { [11, 26, 36] } else { [255; 3] })
                } else {
                    (self.card, self.ink)
                };
                self.p
                    .frame(b, 6., bg, if primary { bg } else { self.line });
                let cx = x + if id == "inspector.stop" { 16. } else { 15. };
                let cy = b.cy();
                self.action_icon(id, cx, cy, fg);
                let offset = match id {
                    "inspector.folder" => 30.5,
                    "inspector.stop" => 26.5,
                    _ => 25.,
                };
                self.text(
                    Rect::new(x + offset, y, width - offset - 2., 26.),
                    if primary { Semibold } else { Ui },
                    12.,
                    title,
                    fg,
                );
                if enabled {
                    self.target(b, id)
                } else {
                    self.p.fill_a(b, self.card, 0.55);
                }
            }
            x += width + 8.;
        }
        y + 26.
    }
    fn action_icon(&mut self, id: &str, cx: f32, cy: f32, fg: Rgb) {
        match id {
            "inspector.stop" | "inspector.stopAll" => {
                for dx in [-2.5, 0.5] {
                    self.p.fill(Rect::new(cx + dx, cy - 4., 2., 8.), fg);
                }
            }
            "inspector.folder" => {
                let tab = Rect::new(cx - 2., cy - 5., 5., 3.);
                self.p.rbox(tab, 1., [241, 166, 55]);
                self.p
                    .rbox(Rect::new(tab.x, cy - 3., 12., 9.), 1., [255, 201, 92]);
                self.p
                    .fill(Rect::new(tab.x, cy - 3., 12., 2.), [255, 226, 148]);
            }
            "inspector.delete" => {
                self.p.rbox(Rect::new(cx - 2., cy - 5., 4., 2.), 1., fg);
                self.p.rbox(Rect::new(cx - 4., cy - 4., 8., 2.), 1., fg);
                self.p.rbox(Rect::new(cx - 3.5, cy - 3., 7., 9.), 1.5, fg);
            }
            _ => self
                .p
                .polygon(&[(cx - 4., cy - 5.), (cx + 5., cy), (cx - 4., cy + 5.)], fg),
        }
    }
    fn tabs(&mut self, r: Rect, titles: &[String], selected: usize) {
        self.p
            .fill(Rect::new(r.x, r.bottom() - 1., r.w, 1.), self.line);
        let mut widths = Vec::new();
        for (i, title) in titles.iter().enumerate() {
            let on = i == selected;
            let width = match title.as_str() {
                "Overview" => {
                    if on {
                        53.375
                    } else {
                        50.016
                    }
                }
                "Limits & Done" => {
                    if on {
                        80.672
                    } else {
                        74.703
                    }
                }
                "Files" => {
                    if on {
                        27.36
                    } else {
                        25.3
                    }
                }
                "Extraction" => {
                    if on {
                        58.7
                    } else {
                        53.36
                    }
                }
                "Pieces" => {
                    if on {
                        38.05
                    } else {
                        36.03
                    }
                }
                "Options" => {
                    if on {
                        45.33
                    } else {
                        41.36
                    }
                }
                t if t.ends_with(')') => {
                    let (name, count) = t.split_once(" (").unwrap_or((t, ""));
                    let (normal, selected) = match name {
                        "Connections" => (84.719, 90.672),
                        "Files" => (43.344, 45.36),
                        "Peers" => (49.36, 50.703),
                        "Trackers" => (64.234, 67.39),
                        _ => (self.p.measure(Ui, 12., t), self.p.measure(Semibold, 12., t)),
                    };
                    (if on { selected } else { normal })
                        + count.len().saturating_sub(2) as f32 * 6.75
                }
                _ => self
                    .p
                    .measure(if on { Semibold } else { Ui }, 12., title)
                    .ceil(),
            };
            widths.push(width);
        }
        let total = widths.iter().sum::<f32>();
        let gaps = (titles.len() - 1) as f32;
        let gap = ((r.w - total) / gaps).clamp(5., 14.);
        let scale = ((r.w - gap * gaps) / total).min(1.);
        let mut x = r.x;
        for (i, title) in titles.iter().enumerate() {
            let cell = Rect::new(x, r.y, widths[i] * scale, r.h);
            let on = i == selected;
            // Center the native face in the reference tab's advance width.
            // Retain the full gap allowance for elision on narrow docks.
            let face = if on { Semibold } else { Ui };
            let size = 12.;
            let inset = ((cell.w - self.p.measure(face, size, title)) * 0.5).max(0.);
            self.text(
                Rect {
                    x: cell.x + inset,
                    y: cell.y - 2.5,
                    w: cell.w + gap.min(6.) - inset,
                    ..cell
                },
                face,
                size,
                title,
                if on { self.ink } else { self.muted },
            );
            if on {
                self.p
                    .fill(Rect::new(x, r.bottom() - 2., cell.w, 1.), self.accent)
            }
            self.target(cell, &format!("inspector.tab:{i}"));
            x = cell.right() + gap;
        }
    }
    fn fact(&mut self, r: Rect, key: &str, value: &str) -> f32 {
        let value = if value.is_empty() { "—" } else { value };
        let row = Rect::new(r.x, r.y + 4., r.w, 16.);
        self.text(row, Ui, 12., key, self.muted);
        let width = (r.w - 56.).max(1.);
        if self.p.measure(Ui, 12., value) <= width {
            self.right(row, Ui, value, self.ink);
            r.y + 24.
        } else {
            r.y + 8.
                + self.p.paragraph_wrapped(
                    Ui,
                    12.,
                    r.x + 56.,
                    row.y,
                    width,
                    value,
                    self.ink,
                    mdshared_ui::gfx::Wrap::Anywhere,
                )
        }
    }
    fn prop(&mut self, r: Rect, key: &str, value: &str, face: Face) -> f32 {
        // Include the fractional pixel of UI leading before snapping both
        // columns. The shorter mono line instead aligns to the upper pixel.
        let row = r.y * self.p.scale;
        let y = (row + self.p.scale.fract()).ceil() * self.p.px();
        self.text(Rect::new(r.x, y, 104., 16.), Ui, 12., key, self.muted);
        let w = (r.w - 114.).max(1.);
        if self.p.measure(face, 12., value) <= w {
            let value_rect = if matches!(face, Mono) {
                Rect::new(r.x + 114., row.floor() * self.p.px(), w, 14.)
            } else {
                Rect::new(r.x + 114., y, w, 16.)
            };
            self.text(value_rect, face, 12., value, self.ink);
            return r.y + 21.;
        }
        let h = self.p.paragraph_wrapped(
            face,
            12.,
            r.x + 114.,
            r.y,
            w,
            value,
            self.ink,
            mdshared_ui::gfx::Wrap::Anywhere,
        );
        r.y + h.max(16.) + 5.
    }
    fn bar(&mut self, r: Rect, f: f64) {
        self.p.rbox(r, 3., self.line);
        let w = r.w * f.clamp(0., 1.) as f32;
        if w > 0. {
            let clip = self.p.clip(Rect::new(r.x, r.y, w, r.h));
            self.p.rbox(r, 3., self.accent);
            self.p.restore(clip);
        }
    }
    fn check(&mut self, r: Rect, checked: Option<bool>, radio: bool, id: &str) {
        let b = Rect::new(r.x, r.cy() - 6.5, 13., 13.);
        let on = checked == Some(true);
        let accent = if self.dark {
            [0, 117, 255]
        } else {
            self.accent
        };
        let paper = [255; 3];
        self.p.frame(
            b,
            if radio { 6.5 } else { 2. },
            if on && !radio { accent } else { paper },
            if on { accent } else { self.muted },
        );
        if on && radio {
            self.p.rbox(b.inset(2.5), 4., accent)
        } else if on {
            self.p.icon(glyph::CHECK, 13., b.cx(), b.cy(), paper)
        } else if checked.is_none() {
            self.p
                .fill(Rect::new(b.x + 3., b.cy() - 1., 8., 2.), self.muted)
        }
        self.target(r, id);
    }
}

pub fn draw(
    p: &mut Painter<'_>,
    bounds: Rect,
    state: &mut Inspector,
    job: &Value,
    dark: bool,
    hit: &mut dyn FnMut(Rect, &str),
) {
    state.history_card = None;
    state.priority_anchors.clear();
    state.priority_enabled = false;
    if bounds.w < 180. || bounds.h <= 0. {
        state.edit = Edit::default();
        state.priority_menu = None;
        return;
    }
    let color = |a: Rgb, b: Rgb| if dark { a } else { b };
    let mut d = Dock {
        folder_disabled: state.folder_disabled,
        p,
        hit,
        view: bounds,
        dark,
        bg: color([32; 3], [246, 247, 249]),
        card: color([41; 3], [255; 3]),
        line: color([56; 3], [220; 3]),
        ink: color([230; 3], [32, 34, 40]),
        muted: color([163; 3], [84, 93, 105]),
        accent: color([79, 169, 250], [17, 109, 195]),
        ok: color([118, 213, 172], [19, 116, 81]),
        error: color([245, 139, 139], [179, 38, 30]),
        active: color([109, 179, 242], [27, 101, 180]),
        purple: color([177, 128, 215], [124, 77, 189]),
    };
    let clip = d.p.clip(bounds);
    d.p.fill(bounds, d.bg);
    d.p.fill(Rect::new(bounds.x, bounds.y, 1., bounds.h), d.line);
    let x = bounds.x + 15.;
    let w = bounds.w - 29.;
    let mut y = bounds.y + 12.;
    let torrent = &job["torrent"];
    let tor = torrent.is_object();
    let package = job["jobIds"].is_array() || job["children"].is_array();
    if state.child_view && !package {
        d.button(
            Rect::new(x, y, 122., 26.),
            "Back to package",
            "inspector.back",
            0,
        );
        y += 34.;
    }
    state.live.bind(job);
    if state.tab
        >= if package {
            2
        } else if tor {
            6
        } else {
            3
        }
    {
        state.tab = 0;
    }
    let job_id = string(&job["id"]);
    let waiting_files = tor && !package && choosing(job);
    let priority_enabled = tor
        && !package
        && state.tab == 1
        && state.torrent_controls == Some(true)
        && !matches!(
            string(&job["state"]),
            "completed" | "cancelled" | "verifying"
        )
        && state.files_job_matches(job_id);
    state.priority_job.clear();
    state.priority_job.push_str(job_id);
    state.priority_waiting = waiting_files;
    state.priority_enabled = priority_enabled;
    if !priority_enabled {
        state.priority_menu = None;
    } else if let Some(menu) = &state.priority_menu
        && (menu.job != job_id
            || menu.waiting != waiting_files
            || (menu.scroll - state.scroll).abs() > 0.5)
    {
        state.priority_menu = None;
    }
    let mut edit = std::mem::take(&mut state.edit);
    edit.prepare(state, job);
    let (kids, count) = if package {
        members(state, job)
    } else {
        (Vec::new(), 0)
    };
    let summary = package.then(|| crate::list::group::summarize(kids.iter().copied(), count));
    let done = summary.as_ref().map_or(0, |s| s.completed);
    let status = if let Some(summary) = &summary {
        if summary.state == "active" {
            "downloading"
        } else {
            summary.state
        }
    } else if torrent["checking"] == true {
        "checking"
    } else if torrent["repairing"] == true {
        "repairing"
    } else if torrent["seeding"] == true {
        "seeding"
    } else {
        string(&job["state"])
    };
    let tone = d.tone(status);
    let package_name;
    let name = if package {
        let name = string(&job["name"]);
        let suffix = format!("({count} file{})", if count == 1 { "" } else { "s" });
        package_name = if name.ends_with(&suffix) {
            name.to_owned()
        } else {
            format!("{name} {suffix}")
        };
        package_name.as_str()
    } else if tor && !string(&torrent["name"]).is_empty() {
        string(&torrent["name"])
    } else {
        string(&job["fileName"])
    };
    let left = if package {
        let cx = x + 9.;
        let cy = y + 10.5;
        d.p.polygon(
            &[
                (cx - 6., cy - 3.),
                (cx, cy - 6.),
                (cx + 6., cy - 3.),
                (cx, cy),
            ],
            [240, 195, 155],
        );
        d.p.polygon(
            &[
                (cx - 6., cy - 3.),
                (cx, cy),
                (cx, cy + 7.),
                (cx - 6., cy + 4.),
            ],
            [222, 160, 114],
        );
        d.p.polygon(
            &[
                (cx, cy),
                (cx + 6., cy - 3.),
                (cx + 6., cy + 4.),
                (cx, cy + 7.),
            ],
            [184, 124, 89],
        );
        d.p.fill(Rect::new(cx - 5., cy, 3., 2.), [255, 236, 218]);
        24.
    } else if tor {
        d.p.icon("M2 5h12l-3-3M14 11H2l3 3", 14., x + 7., y + 9., d.purple);
        18.
    } else {
        if !crate::file_icons::draw(d.p, name, false, x + 8., y + 9.) {
            d.p.icon("M3 1H9L13 5V15H3ZM9 1V5H13", 15., x + 8., y + 9., d.muted);
        }
        23.
    };
    let chip = if package {
        d.p.measure(Semibold, 11., &label(status)) + 16.
    } else {
        0.
    };
    let title_h = if package {
        21.
    } else if tor {
        18.
    } else {
        17.
    };
    let subtitle_y = y + title_h + 2.;
    // Snap the HTTP text block independently of the adjacent window button.
    let text_offset = if !package && !tor {
        ((y * d.p.scale).round() - (y * d.p.scale).floor()) * d.p.px()
    } else {
        0.
    };
    let floating = cfg!(windows)
        && !package
        && !state.float_disabled
        && (tor || state.tab != 0 || status != "downloading");
    crate::shell::heading(
        d.p,
        Rect::new(
            x + left,
            y + text_offset,
            (w - left - chip - if floating { 107. } else { 73. }).max(0.),
            title_h,
        ),
        name,
        d.ink,
    );
    let close = Rect::new(x + w - 29., y, 29., 26.);
    d.p.icon("M3 3L13 13M3 13L13 3", 13., close.cx(), close.cy(), d.ink);
    d.target(close, "inspector.close");
    let pop = Rect::new(close.x - 34., y, 29., 26.);
    d.p.frame(pop, 6., d.card, d.line);
    let expand_icon = if state.expanded {
        "M2 14L7 9M2 9h5v5M14 2L9 7M9 2v5h5"
    } else {
        "M3 13L13 3M3 8v5h5M8 3h5v5"
    };
    d.p.icon(expand_icon, 12., pop.cx(), pop.cy(), d.ink);
    d.target(pop, "inspector.popout");
    if floating {
        let mini = Rect::new(pop.x - 34., y, 29., 26.);
        d.p.frame(mini, 6., d.card, d.line);
        d.p.icon(
            "M2 3H14V13H2ZM8 8H14V13H8Z",
            14.,
            mini.cx(),
            mini.cy(),
            d.ink,
        );
        d.target(mini, "inspector.float");
    }
    if package {
        let r = Rect::new(pop.x - 11. - chip, y, chip, 21.);
        d.p.frame(r, 10., d.bg, tone);
        d.center(r, Semibold, 11., &label(status), tone);
        d.text(
            Rect::new(x, subtitle_y, w, 16.),
            Ui,
            12.,
            &format!("{done} of {count} files complete"),
            d.muted,
        );
    } else if !tor && status == "downloading" && state.tab == 0 {
        d.text(
            Rect::new(x + left, subtitle_y + text_offset, w - left - 73., 16.),
            Ui,
            12.,
            "HTTP download",
            d.muted,
        );
    } else {
        let prefix = format!(
            "{} · {} · ",
            if tor { "Torrent" } else { "HTTP" },
            size(&job["totalBytes"])
        );
        let len = d.p.measure(Ui, 12., &prefix);
        let subtitle_width = (w - if floating { 107. } else { 73. }).max(0.);
        d.text(
            Rect::new(x, subtitle_y + text_offset, subtitle_width, 16.),
            Ui,
            12.,
            &prefix,
            d.muted,
        );
        let title = status_text(job, status);
        d.text(
            Rect::new(
                x + len,
                subtitle_y + text_offset,
                (subtitle_width - len).max(0.),
                16.,
            ),
            Ui,
            12.,
            &title,
            tone,
        );
    }
    let mut top = subtitle_y + 25.;
    d.p.fill(Rect::new(bounds.x, top - 1., bounds.w, 1.), d.line);
    if !package {
        let tabs = if tor {
            let trackers = state
                .data("trackers")
                .as_array()
                .map_or_else(|| "Trackers".into(), |a| format!("Trackers ({})", a.len()));
            vec![
                "Overview".into(),
                format!("Files ({})", torrent["fileCount"]),
                format!("Peers ({})", torrent["peers"]),
                trackers,
                "Pieces".into(),
                "Options".into(),
            ]
        } else {
            let n = state.active_connections(job);
            vec![
                "Overview".into(),
                format!("Connections ({n})"),
                "Limits & Done".into(),
            ]
        };
        d.tabs(Rect::new(x, top, w, 29.), &tabs, state.tab);
        top += 29.;
    }
    d.view = Rect::new(bounds.x, top, bounds.w, (bounds.bottom() - top).max(0.));
    let body = d.p.clip(d.view);
    let r = Rect::new(x, top + 12. - state.scroll.max(0.), w, d.view.h - 24.);
    let mut priority_current = None;
    let end = if let Some(summary) = summary {
        package_body(
            &mut d,
            r,
            state,
            PackageView {
                group: job,
                kids: &kids,
                summary,
                count,
            },
            &mut edit,
        )
    } else if state.tab == 0 {
        overview(&mut d, r, state, job, status, tone)
    } else if tor && state.tab == 5 {
        limits(
            &mut d,
            r,
            &mut edit,
            true,
            state.torrent_controls,
            &state.global_goal,
        )
    } else if tor {
        let mut live = std::mem::take(&mut state.live);
        let mut anchors = Vec::new();
        let end = torrent_body(&mut d, r, state, job, &mut live, &mut edit, &mut anchors);
        state.live = live;
        state.priority_anchors = anchors
            .iter()
            .map(|(index, path, rect, _)| (*index, path.clone(), *rect))
            .collect();
        if let Some(menu) = &mut state.priority_menu {
            if let Some((_, _, anchor, current)) = anchors
                .iter()
                .find(|(index, path, _, _)| *index == menu.file && path == &menu.path)
            {
                menu.anchor = *anchor;
                priority_current = Some(*current);
            } else {
                state.priority_menu = None;
            }
        }
        end
    } else if state.tab == 1 {
        connections(&mut d, r, state, job)
    } else {
        limits(&mut d, r, &mut edit, false, None, "")
    };
    state.max_scroll = (end - r.y - r.h).max(0.);
    state.scroll = state.scroll.clamp(0., state.max_scroll);
    state.scroll_view = d.view;
    if let Some((_, thumb)) = state.scrollbar() {
        d.p.rbox(
            Rect::new(bounds.right() - 6., thumb.y, 3., thumb.h),
            1.5,
            d.muted,
        );
    }
    d.p.restore(body);
    edit.finish(&mut d, bounds);
    state.edit = edit;
    if let Some(menu) = &mut state.priority_menu {
        menu.scroll = state.scroll;
        if let Some(current) = priority_current {
            draw_priority_menu(&mut d, bounds, menu, current, state.pointer);
        } else {
            state.priority_menu = None;
        }
    }
    d.p.restore(clip);
}

type Tile<'a> = (&'a str, String, String);
fn metrics(
    d: &mut Dock<'_, '_>,
    r: Rect,
    fraction: Option<f64>,
    caption: &str,
    color: Rgb,
    tiles: [Tile<'_>; 4],
) {
    let ring = Rect::new(r.x, r.y + 15., 88., 88.);
    if let Some(f) = fraction {
        crate::charts::captioned_ring(d.p, ring, f, color, caption, d.dark);
    } else {
        d.p.ring(ring.cx(), ring.cy(), 36.35, 6.7, d.line, 1.);
        d.center(
            Rect::new(r.x, ring.cy() - 16., 88., 20.),
            Semibold,
            14.,
            "—",
            d.ink,
        );
        d.center(
            Rect::new(r.x + 9., ring.cy() + 4., 70., 13.),
            Ui,
            9.5,
            caption,
            d.muted,
        );
    }
    let w = (r.w - 108.) / 2.;
    for (i, (key, value, suffix)) in tiles.iter().enumerate() {
        let b = Rect::new(
            r.x + 100. + (i % 2) as f32 * (w + 8.),
            r.y + (i / 2) as f32 * 63.,
            w,
            55.,
        );
        d.p.frame(b, 7., d.card, d.line);
        d.text(
            Rect::new(b.x + 11., b.y + 9., w - 22., 15.),
            Ui,
            11.,
            key,
            d.muted,
        );
        let available = w - 22.;
        let mut sz = 15.;
        let mut sub = 11.5;
        while sz > 11.
            && d.p.measure(Semibold, sz, value) + d.p.measure(Ui, sub, suffix) > available
        {
            sz -= 0.5;
            sub = (sub - 0.25).max(9.);
        }
        let len = d.p.measure(Semibold, sz, value);
        d.text(
            Rect::new(b.x + 11., b.y + 26., available, 20.),
            Semibold,
            sz,
            value,
            d.ink,
        );
        d.text(
            Rect::new(b.x + 11. + len, b.y + 27., available - len, 20.),
            Ui,
            sub,
            suffix,
            d.muted,
        );
    }
}

fn graph(d: &mut Dock<'_, '_>, r: Rect, s: &Inspector, job: &Value, package: bool) -> f32 {
    let tor = !package && job["torrent"].is_object();
    let live_http = !package && !tor && job["state"] == "downloading";
    let h = if package {
        81.
    } else if live_http {
        116.
    } else {
        85.
    };
    // This card has no hit targets. A list or footer repaint still needs
    // its layout height but not its sample conversion or stroke geometry.
    let card = Rect::new(r.x, r.y, r.w, h);
    let clip = d.p.clip(card);
    d.p.restore(clip);
    if clip.3 < (card.y * d.p.scale).floor() as i32 + d.p.origin().1
        || clip.1 > (card.bottom() * d.p.scale).ceil() as i32 + d.p.origin().1
    {
        return r.y + h + 11.;
    }
    if live_http {
        d.p.fill(Rect::new(r.x, r.y + 95., r.w, 1.), d.line);
    } else {
        d.p.frame(card, 8., d.card, d.line);
        let caption = r.y + 9.;
        let caption = if !tor && !package {
            (caption * d.p.scale + d.p.scale.fract()).ceil() * d.p.px()
        } else {
            caption
        };
        d.text(
            Rect::new(r.x + 9., caption, r.w - 18., 16.),
            Ui,
            12.,
            if package {
                "Speed"
            } else if tor {
                "60s Swarm Speed"
            } else {
                "Transfer speed · 60 s"
            },
            d.muted,
        );
        if tor {
            d.text(
                Rect::new(r.right() - 114., r.y + 9., 61., 16.),
                Ui,
                12.,
                "↓ Down",
                d.active,
            );
            d.text(
                Rect::new(r.right() - 46., r.y + 9., 38., 16.),
                Ui,
                12.,
                "↑ Up",
                if d.dark { [240, 163, 94] } else { [179, 92, 0] },
            );
        }
    }
    let (samples, interval) = s.history_window(job);
    let chart = if live_http {
        Rect::new(r.x, r.y + 4., r.w, 91.)
    } else {
        Rect::new(r.x + 9., r.y + 29., r.w - 18., h - 41.)
    };
    if samples.is_empty() {
        d.center(chart, Ui, 12., "No speed history", d.muted)
    } else {
        // Leave headroom for peaks rather than pressing the trace against
        // the upper edge of the compact plot. The full graph has a scale.
        let max = samples.iter().fold(1_f64, |prev, (a, b)| {
            prev.max(*a).max(if tor { *b } else { 0. })
        }) * if tor {
            1.
        } else if package {
            1.2
        } else {
            // HTTP: leave eight DIP above the peak inside the inset trace.
            36. / 28.
        };
        // The package sparkline sits inside the 40 DIP plot with space
        // below its baseline as well as above the peak.
        let chart = if package {
            Rect {
                y: chart.y + 2.,
                h: chart.h - 9.,
                ..chart
            }
        } else if !tor && !live_http {
            Rect {
                h: chart.h - 4.,
                ..chart
            }
        } else {
            chart
        };
        let hover = s
            .pointer
            .filter(|&(x, y)| !package && d.view.contains(x, y) && chart.contains(x, y))
            .map(|(x, _)| x);
        if !package && !tor {
            let y = card.bottom() - 9.;
            if samples.len() > 1 {
                let age = (samples.len() - 1) as u64 * u64::from(interval);
                d.p.text(Ui, 10., chart.x, y, &format!("{age} s ago"), d.muted, 90.);
            }
            d.p.text(Ui, 10., chart.right() - 24., y, "Now", d.muted, 24.);
        }
        crate::charts::speed_history(d.p, chart, &samples, interval, max, hover, !tor, d.dark)
    }
    r.y + h + 11.
}

fn checkpoint_ranges(segments: &[Value]) -> Vec<crate::charts::SegmentRange> {
    segments
        .iter()
        .filter_map(|v| {
            Some(crate::charts::SegmentRange {
                start: v["start"].as_u64()?,
                end: v["end"].as_u64()?,
                completed: v["completed"].as_u64()?,
            })
        })
        .filter(|range| range.start <= range.end)
        .collect()
}

fn segment_bar(d: &mut Dock<'_, '_>, r: Rect, segments: &[Value], job: &Value) {
    let ranges = checkpoint_ranges(segments);
    let total = job["totalBytes"].as_u64().unwrap_or_else(|| {
        ranges
            .iter()
            .map(|v| v.end.saturating_add(1))
            .max()
            .unwrap_or_default()
    });
    crate::charts::segments(d.p, r, total, &ranges, d.dark);
}

// Includes the ring, speed, received bytes and ETA. The desktop uses the
// same extent to invalidate progress without repainting the history plot.
pub(crate) const HTTP_PROGRESS_HEIGHT: f32 = 100.;

fn transfer_size(j: &Value) -> String {
    let received = &j["receivedBytes"];
    let total = &j["totalBytes"];
    match (received.is_number(), num(total) > 0.) {
        (true, true) => format!("{} of {}", size(received), size(total)),
        (true, false) => format!("{} received", size(received)),
        (false, true) => format!("{} total", size(total)),
        _ => "—".into(),
    }
}

fn connection_hint(count: usize, j: &Value) -> String {
    let resume = match j["resumeSupported"].as_bool() {
        Some(true) => "resume supported",
        Some(false) => "resume not supported",
        None => "resume unknown",
    };
    match count {
        0 => label(resume),
        1 => format!("1 segment · {resume}"),
        _ => format!("{count} segments · {resume}"),
    }
}

fn overview(
    d: &mut Dock<'_, '_>,
    mut r: Rect,
    s: &mut Inspector,
    j: &Value,
    status: &str,
    tone: Rgb,
) -> f32 {
    let t = &j["torrent"];
    let tor = t.is_object();
    let failed = status == "failed";
    if status == "queued"
        && let Some(note) = &s.waiting_note
    {
        let w = (r.w - 120.).max(1.);
        let h = (d.p.paragraph_height(Ui, 12., w, note) + 20.).max(46.);
        d.p.rbox(Rect::new(r.x, r.y, r.w, h), 6., d.card);
        d.p.paragraph(Ui, 12., r.x + 10., r.y + 10., w, note, d.ink);
        d.button(
            Rect::new(r.right() - 100., r.y + h / 2. - 13., 90., 26.),
            "View queue",
            "inspector.queue",
            0,
        );
        r.y += h + 11.;
    }
    let card = recovery::plan(j, status, d.folder_disabled);
    let handled = card
        .as_ref()
        .map_or_else(Vec::new, recovery::Card::action_ids);
    let primary_taken = card.as_ref().is_some_and(recovery::Card::has_primary);
    if let Some(card) = &card {
        r.y = recovery::draw_card(d, r, card);
    }
    let time = ("Time left", eta(&j["estimatedRemaining"]), String::new());
    let rate = speed(&j["bytesPerSecond"]);
    if tor {
        let goal = if t["seedGoal"] == "ratio" {
            format!(" / {:.2}", num(&t["seedGoalValue"]))
        } else {
            String::new()
        };
        let color = if status == "completed" || status == "seeding" {
            d.ok
        } else {
            d.purple
        };
        metrics(
            d,
            r,
            progress(j),
            if status == "seeding" {
                "seeding"
            } else {
                "torrent"
            },
            color,
            [
                ("Down / Up", rate, format!(" / {}", speed(&t["uploadRate"]))),
                (
                    "Peers",
                    t["peers"].to_string(),
                    format!(" ({} seeds)", t["seeds"]),
                ),
                ("Ratio", format!("{:.2}", num(&t["ratio"])), goal),
                time,
            ],
        );
    } else if status == "downloading" {
        let ring = Rect::new(r.x, r.y, 80., 80.);
        d.p.ring(ring.cx(), ring.cy(), 35., 6., d.line, 1.);
        if let Some(fraction) = progress(j) {
            d.p.arc(
                ring.cx(),
                ring.cy(),
                35.,
                6.,
                0.,
                fraction.clamp(0., 1.) as f32,
                tone,
                1.,
            );
            d.center(
                ring,
                Semibold,
                18.,
                &format!("{}%", downloading_percent(fraction)),
                d.ink,
            );
        } else {
            d.center(ring, Semibold, 18., "—", d.muted);
        }
        let line = |offset, h| Rect::new(r.x + 95., r.y + offset, r.w - 95., h);
        d.text(line(9., 16.), Ui, 12., "Downloading", tone);
        d.text(line(28., 24.), Semibold, 18., &rate, d.ink);
        d.text(line(55., 16.), Ui, 12., &transfer_size(j), d.muted);
        // ETA changes with progress. Keep this heading above the history damage boundary.
        let heading = Rect::new(r.x, r.y + 82., r.w, 16.);
        d.text(heading, Semibold, 13., "Transfer speed", d.ink);
        if time.1 != "—" {
            d.right(
                Rect::new(r.x + 100., heading.y, r.w - 100., heading.h),
                Ui,
                &format!("{} left", time.1),
                d.muted,
            );
        }
    } else {
        let n = s.active_connections(j) as f64;
        metrics(
            d,
            r,
            progress(j),
            "http",
            tone,
            [
                ("Speed", rate, String::new()),
                time,
                ("Size", size(&j["totalBytes"]), String::new()),
                (
                    "Connections",
                    if n > 0. { n.to_string() } else { "—".into() },
                    if n > 0. {
                        " busy".into()
                    } else {
                        String::new()
                    },
                ),
            ],
        );
    }
    let live_http = !tor && status == "downloading";
    r.y += if live_http {
        HTTP_PROGRESS_HEIGHT
    } else {
        129.
    };
    let graph_y = r.y;
    r.y = graph(d, r, s, j, false);
    let top = graph_y.max(d.view.y);
    let bottom = (r.y - 11.).min(d.view.bottom());
    if bottom > top
        && let Some(id) = j["id"].as_str()
    {
        s.history_card = Some((id.to_owned(), Rect::new(r.x, top, r.w, bottom - top)));
    }
    if tor {
        let hash = string(&t["infoHash"]);
        let short = if hash.len() > 20 && hash.is_ascii() {
            format!("{}…{}", &hash[..12], &hash[hash.len() - 5..])
        } else {
            hash.to_owned()
        };
        d.button(
            Rect::new(r.right() - 51., r.y - 4., 51., 24.),
            "Copy",
            "inspector.copyHash",
            0,
        );
        r.y = d.prop(Rect { w: r.w - 56., ..r }, "Info hash", &short, Mono);
        r.y = d.prop(r, "Pieces", &piece_summary(s, true), Ui);
        let goal = match string(&t["seedGoal"]) {
            "ratio" => format!("Ratio ≥ {:.2}", num(&t["seedGoalValue"])),
            "hours" => format!("{} hours", num(&t["seedGoalValue"])),
            "never" => "Don't seed".into(),
            _ => "Use global goal".into(),
        };
        r.y = d.prop(r, "Seeding goal", &goal, Ui);
        if let Some(added) = live::added(j, &s.detail) {
            r.y = d.prop(r, "Added", &added, Ui);
        }
        r.y = d.prop(r, "Save to", string(&j["destinationDirectory"]), Mono) + 6.;
        let reason = control_reason(j, "recheck", s.torrent_controls);
        let mut actions = vec![
            (
                "Force recheck",
                if reason.is_none() {
                    "inspector.recheck"
                } else {
                    ""
                },
                0,
            ),
            ("Copy magnet link", "inspector.magnet", 0),
        ];
        if let Some(action) = live::torrent_action(j, s.can_start_seeding)
            && !handled.contains(&action.1)
            && !(failed && handled.contains(&"inspector.retry") && action.1 == "inspector.resume")
        {
            actions.push(action);
        }
        actions.push(("", "inspector.delete", 2));
        if j["canCancel"] == true {
            actions.push(("Cancel download", "inspector.cancel", 0));
        }
        r.y = d.actions(r, &actions);
        control_note(d, r, reason)
    } else {
        let seg = s.rows("segments");
        if live_http {
            let heading = Rect::new(r.x, r.y, r.w, 16.);
            d.text(heading, Semibold, 12.5, "Connections", d.ink);
            if j["activeConnections"].is_u64() || !s.rows("connections").is_empty() {
                d.right(
                    heading,
                    Ui,
                    &format!("{} open", s.active_connections(j)),
                    d.muted,
                );
            }
            segment_bar(d, Rect::new(r.x, r.y + 23., r.w, 9.), seg, j);
            d.text(
                Rect::new(r.x, r.y + 40., r.w, 16.),
                Ui,
                12.,
                &connection_hint(seg.len(), j),
                d.muted,
            );
            r.y += 70.;
            d.p.fill(Rect::new(r.x, r.y, r.w, 1.), d.line);
            r.y += 10.;
            for (key, value) in [
                ("Queue", s.queue_name.as_deref().unwrap_or("—")),
                ("Source", origin(j)),
                ("Save to", string(&j["destinationDirectory"])),
            ] {
                r.y = d.fact(r, key, value);
            }
            r.y += 9.;
            d.p.fill(Rect::new(r.x, r.y, r.w, 1.), d.line);
            r.y += 15.;
            let width = (r.w - 6.) / 2.;
            let float = cfg!(windows) && !s.float_disabled;
            let pause = j["canPause"] == true;
            if pause {
                d.button(
                    Rect::new(r.x, r.y, if float { width } else { r.w }, 30.),
                    "Pause",
                    "inspector.stop",
                    0,
                );
            }
            if float {
                let w = if pause { width } else { r.w };
                d.button(
                    Rect::new(r.right() - w, r.y, w, 30.),
                    "Pop out",
                    "inspector.float",
                    0,
                );
            }
            if float || pause {
                r.y += 38.;
            }
            return d.http_actions(r, j, false, &["inspector.stop", "inspector.resume"], false);
        }
        let label_y = (r.y * d.p.scale + d.p.scale.fract()).ceil() * d.p.px();
        d.text(
            Rect::new(r.x, label_y, r.w, 16.),
            Ui,
            12.,
            "Segments",
            d.muted,
        );
        segment_bar(d, Rect::new(r.x, r.y + 27., r.w, 10.), seg, j);
        r.y += 48.;
        if let Some(name) = s.queue_name.as_deref() {
            r.y = d.prop(r, "Queue", name, Ui);
        }
        r.y = d.prop(r, "Origin", &origin_line(j, s.active_connections(j)), Ui);
        r.y = d.prop(r, "Saved to", string(&j["destinationDirectory"]), Mono);
        r.y = d.prop(
            r,
            "Resume",
            match j["resumeSupported"].as_bool() {
                Some(true) => "Supported",
                Some(false) => "Not supported",
                None => "Unknown",
            },
            Ui,
        ) + 6.;

        d.http_actions(r, j, failed, &handled, primary_taken)
    }
}

// Use the same measured columns for the header and every visible data row.
fn table(
    d: &mut Dock<'_, '_>,
    r: Rect,
    headers: &[(&str, f32)],
    sort: Option<&live::Order>,
    n: usize,
    empty: &str,
    mut row: impl FnMut(&mut Dock<'_, '_>, usize, Rect, &[Rect]),
) -> f32 {
    let height = 30.5 + 31. * n.max(1) as f32;
    let outer = Rect { h: height, ..r };
    d.p.frame(outer, 8., d.card, d.line);
    let r = outer.inset(1.);
    let header_clip = d.p.clip(Rect { h: 28., ..r });
    d.p.rbox(r, 7., d.bg);
    d.p.restore(header_clip);
    let mut x = r.x;
    let mut cells = Vec::new();
    for &(name, weight) in headers {
        let w = r.w * weight;
        let header = Rect::new(x + 8., r.y, (w - 16.).max(0.), 28.);
        if let Some(order) = sort.filter(|_| !name.is_empty()) {
            let cell = Rect::new(x, r.y, w, 28.);
            d.target(cell, &format!("inspector.sort:{name}"));
            if let Some(ascending) = order.direction(name) {
                let x = cell.cx();
                let (tip, base) = if ascending {
                    (cell.y + 1., cell.y + 5.)
                } else {
                    (cell.bottom() - 1., cell.bottom() - 5.)
                };
                d.p.polygon(&[(x - 4., base), (x, tip), (x + 4., base)], d.accent);
            }
        }
        if matches!(
            name,
            "Speed" | "Size" | "Has" | "Down" | "Seeds" | "Downloaded" | "Progress" | "Done"
        ) {
            d.right(header, Semibold, name, d.muted);
        } else {
            d.text(header, Semibold, 12., name, d.muted);
        }
        cells.push(Rect { h: 31., ..header });
        x += w;
    }
    d.p.fill(Rect::new(r.x, r.y + 28., r.w, 1.), d.line);
    let first = ((d.view.y - r.y - 29.) / 31.).floor().max(0.) as usize;
    let last = ((d.view.bottom() - r.y - 29.) / 31.).ceil().max(0.) as usize;
    for i in first..n.max(1).min(last) {
        let band = Rect::new(r.x, r.y + 28.5 + 31. * i as f32, r.w, 31.);
        if i > 0 {
            d.p.fill_a(Rect::new(r.x, band.y, r.w, 1.), [128; 3], 0.07);
        }
        for cell in &mut cells {
            cell.y = band.y;
        }
        if n == 0 {
            d.center(band, Ui, 12., empty, d.muted)
        } else {
            row(d, i, band, &cells)
        }
    }
    outer.bottom() + 11.
}

// Telemetry counts bytes on this request, not the entire checkpoint.
// The inclusive end can be omitted for a resumed, open-ended HTTP range.
fn connection_progress(v: &Value, j: &Value) -> Option<f64> {
    let start = v["rangeStart"].as_u64().unwrap_or_default();
    let end = match v["rangeEnd"].as_u64() {
        Some(last) => last.checked_add(1)?,
        None => j["totalBytes"].as_u64()?,
    };
    let length = end.checked_sub(start)?;
    let received = v["receivedBytes"].as_u64()?;
    (length > 0).then(|| received.min(length) as f64 / length as f64)
}

fn connection_range(v: &Value, j: &Value) -> String {
    if v["rangeStart"].is_null() && v["rangeEnd"].is_null() {
        return "Full file".into();
    }
    let start = num(&v["rangeStart"]);
    let end = v["rangeEnd"]
        .as_u64()
        .and_then(|n| n.checked_add(1))
        .or_else(|| j["totalBytes"].as_u64());
    let Some(end) = end else {
        return format!("{}–", amount(start));
    };
    let (factor, unit) = display_unit(end as f64);
    let (a, b) = (start / factor, end as f64 / factor);
    if factor == 1. {
        format!("{a:.0}–{b:.0} B")
    } else if (a * 10.).round() == (b * 10.).round() {
        format!("{a:.3}–{b:.3} {unit}")
    } else {
        format!("{a:.1}–{b:.1} {unit}")
    }
}
fn display_unit(bytes: f64) -> (f64, &'static str) {
    let mut factor = 1.;
    for unit in ["B", "KB", "MB", "GB", "TB", "PB"] {
        if bytes < factor * 1024. || unit == "PB" {
            return (factor, unit);
        }
        factor *= 1024.;
    }
    unreachable!()
}
fn connection_tip(v: &Value, j: &Value) -> (String, String) {
    let received = v["receivedBytes"]
        .as_u64()
        .map_or_else(|| "—".into(), |n| format!("{n} B"));
    let state = label(string(&v["state"]));
    let start = v["rangeStart"].as_u64().unwrap_or(0);
    let end = v["rangeEnd"]
        .as_u64()
        .or_else(|| j["totalBytes"].as_u64()?.checked_sub(1));
    let range = match end {
        Some(last) if last >= start => format!("Bytes {start}–{last} (inclusive)"),
        _ if v["rangeStart"].is_u64() => format!("From byte {start}"),
        _ => "Full file".into(),
    };
    (format!("Downloaded: {received}     State: {state}"), range)
}

fn connections(d: &mut Dock<'_, '_>, r: Rect, s: &Inspector, j: &Value) -> f32 {
    let rows = s.rows("connections");
    let first = 28. / (r.w - 2.);
    let compact = r.w < 560.;
    let column = (1. - first) / if compact { 3. } else { 5. };
    let headers = [
        ("N", first),
        ("Range", column),
        ("Progress", column),
        ("Speed", column),
        ("Downloaded", column),
        ("State", column),
    ];
    // Show exact offsets even when both ends round to the same display unit.
    let mut detail = None;
    let end = table(
        d,
        r,
        &headers[..if compact { 4 } else { 6 }],
        None,
        rows.len(),
        "No connections",
        |d, i, band, c| {
            let v = &rows[i];
            // Passive list hits invalidate hover without issuing a command.
            d.target(band, &format!("list:connection:{i}"));
            if s.pointer
                .is_some_and(|(x, y)| d.view.contains(x, y) && band.contains(x, y))
            {
                d.p.fill_a(band, d.accent, 0.09);
                detail = Some((band, v));
            }
            d.text(c[0], Ui, 12., &(i + 1).to_string(), d.ink);
            d.text(c[1], Mono, 12., &connection_range(v, j), d.ink);
            if let Some(frac) = connection_progress(v, j) {
                d.bar(Rect::new(c[2].x, c[2].cy() - 3., c[2].w, 5.), frac);
            } else {
                d.text(c[2], Ui, 12., "—", d.muted)
            }
            d.right(c[3], Ui, &speed(&v["bytesPerSecond"]), d.ink);
            if !compact {
                d.right(c[4], Ui, &size(&v["receivedBytes"]), d.ink);
                d.text(c[5], Ui, 12., &label(string(&v["state"])), d.ink);
            }
        },
    );
    if let Some((band, v)) = detail {
        let (text, range) = connection_tip(v, j);
        let y = if band.bottom() + 48. <= d.view.bottom() {
            band.bottom() + 2.
        } else {
            band.y - 48.
        };
        let tip = Rect::new(band.x, y, band.w, 46.);
        d.p.frame(tip, 5., d.bg, d.line);
        let line = Rect::new(tip.x + 4., y + 3., tip.w - 8., 20.);
        d.center(line, Ui, 12., &text, d.ink);
        d.center(Rect { y: y + 23., ..line }, Ui, 12., &range, d.muted);
    }
    end
}

pub(crate) fn global_goal(settings: &Value) -> String {
    match settings["torrentSeedAfterDownload"].as_bool() {
        None => return "Global goal (Options › Torrents)".into(),
        Some(false) => return "Global goal (don't seed)".into(),
        Some(true) => {}
    }
    let ratio = num(&settings["torrentSeedRatio"]);
    let hours = num(&settings["torrentSeedHours"]);
    let mut parts = vec![];
    if ratio > 0. {
        parts.push(format!("ratio {ratio:.2}"));
    }
    if hours > 0. {
        parts.push(format!(
            "{} h",
            format!("{hours:.1}").trim_end_matches(".0")
        ));
    }
    if parts.is_empty() {
        "Global goal".into()
    } else {
        format!("Global goal ({})", parts.join(" or "))
    }
}

#[test]
fn global_goal_follows_host_settings() {
    assert_eq!(
        global_goal(
            &serde_json::json!({"torrentSeedAfterDownload":true,"torrentSeedRatio":1,"torrentSeedHours":48})
        ),
        "Global goal (ratio 1.00 or 48 h)"
    );
    assert_eq!(
        global_goal(&serde_json::json!({"torrentSeedAfterDownload":false,"torrentSeedRatio":1})),
        "Global goal (don't seed)"
    );
}

fn limits(
    d: &mut Dock<'_, '_>,
    r: Rect,
    edit: &mut Edit,
    tor: bool,
    controls: Option<bool>,
    global: &str,
) -> f32 {
    let controls_reason = tor
        .then(|| edit::torrent_controls_reason(controls))
        .flatten();
    let enabled = !tor || controls_reason.is_none();
    let label_ink = if enabled { d.ink } else { d.muted };
    let h = if tor { 306. } else { 136. };
    d.p.frame(Rect::new(r.x, r.y, r.w, h), 8., d.card, d.line);
    let mut a = Rect::new(r.x + 12., r.y + 12., r.w - 24., 17.);
    d.text(
        a,
        Semibold,
        13.,
        if tor {
            "Speed limits for this torrent"
        } else {
            "Speed limit for this download (KB/s)"
        },
        d.ink,
    );
    a.y += 25.;
    a.h = 26.;
    if tor {
        let left = Rect {
            w: 90.,
            h: 16.,
            ..a
        };
        let input = Rect {
            x: a.x + 98.,
            w: (a.w - 98.).max(1.),
            ..a
        };
        d.text(left, Ui, 12., "Download", d.ink);
        d.text(
            Rect {
                y: left.y + 16.,
                ..left
            },
            Ui,
            12.,
            "(KB/s):",
            d.ink,
        );
        edit.field(
            d,
            Rect {
                y: a.y + 3.,
                ..input
            },
            "Unlimited",
            "inspector.limit",
        );
        a.y += 40.;
        d.text(Rect { w: 90., ..a }, Ui, 12., "Upload (KB/s):", d.ink);
        edit.field(
            d,
            Rect { y: a.y, ..input },
            "Unlimited",
            "inspector.uploadLimit",
        );
        a.y += 34.;
        d.text(Rect { h: 17., ..a }, Semibold, 13., "Seeding goal", d.ink);
        a.y += 25.;
        let goal = edit.goal();
        let mut radio = |row: Rect, key: &str, title: &str| {
            let target = if enabled {
                format!("inspector.goal:{key}")
            } else {
                String::new()
            };
            d.check(
                Rect {
                    x: row.x + 5.,
                    y: row.y + 1.,
                    w: row.w - 5.,
                    ..row
                },
                Some(goal == key),
                true,
                &target,
            );
            d.text(
                Rect {
                    x: row.x + 28.,
                    w: row.w - 28.,
                    ..row
                },
                Ui,
                12.,
                title,
                label_ink,
            );
        };
        radio(
            Rect { h: 16., ..a },
            "global",
            if global.is_empty() {
                "Use the global goal"
            } else {
                global
            },
        );
        a.y += 24.;
        // The Host also allows an hours goal. Share the numeric row instead of
        // hiding the option or filling in a sample ratio when the goal is global.
        radio(Rect { w: 68., ..a }, "ratio", "Ratio");
        let hours_x = if goal == "hours" { 76. } else { 138. };
        radio(
            Rect {
                x: a.x + hours_x,
                w: 72.,
                ..a
            },
            "hours",
            "Time",
        );
        let field = Rect {
            x: a.x + if goal == "hours" { 152. } else { 70. },
            w: 60.,
            ..a
        };
        a.y += 34.;
        radio(Rect { h: 16., ..a }, "never", "Don't seed");
        edit.field(d, field, "", "inspector.goalValue");
        if edit.goal() == "hours" {
            d.text(
                Rect {
                    x: field.right() + 6.,
                    w: (a.right() - field.right() - 6.).max(0.),
                    ..field
                },
                Ui,
                12.,
                "hours",
                d.muted,
            );
        }
        a.y += 24.;
        d.text(Rect { h: 17., ..a }, Semibold, 13., "Download order", d.ink);
        a.y += 23.;
        d.check(
            Rect {
                x: a.x + 4.,
                w: a.w - 4.,
                h: 19.,
                ..a
            },
            edit.sequential(),
            false,
            if enabled { "inspector.sequential" } else { "" },
        );
        d.text(
            Rect {
                x: a.x + 27.,
                w: a.w - 27.,
                h: 19.,
                ..a
            },
            Ui,
            12.,
            "Download in order (first piece first)",
            label_ink,
        );
        a.y += 27.;
    } else {
        edit.field(d, a, "Unlimited", "inspector.limit");
        a.y += 34.;
    }
    d.button(
        Rect { w: 53.34, ..a },
        "Apply",
        if edit.can_apply() {
            "inspector.apply"
        } else {
            ""
        },
        1,
    );
    if !tor {
        a.y += 34.;
        a.h = 19.;
        a.x += 4.;
        a.w -= 4.;
        d.check(a, edit.completion(), false, "inspector.completion");
        d.text(
            Rect {
                x: a.x + 23.,
                w: a.w - 23.,
                ..a
            },
            Ui,
            12.,
            "Show the download-complete window for this download",
            d.ink,
        );
    }
    if let Some(reason) = controls_reason {
        control_note(d, Rect { y: r.y + h, ..r }, Some(reason))
    } else {
        edit.message(d, Rect { y: r.y + h, ..r })
    }
}

fn held(s: &Inspector, view: Rect, r: Rect, n: usize) -> bool {
    s.pointer.is_some_and(|(x, y)| {
        view.contains(x, y)
            && Rect {
                h: 30.5 + 31. * n as f32,
                ..r
            }
            .contains(x, y)
    })
}

fn control_note(d: &mut Dock<'_, '_>, r: Rect, reason: Option<&str>) -> f32 {
    let Some(reason) = reason else { return r.y };
    let y = r.y + 6.;
    y + d.p.paragraph(Ui, 12., r.x, y, r.w, reason, d.muted)
}

fn draw_priority_menu(
    d: &mut Dock<'_, '_>,
    bounds: Rect,
    menu: &PriorityMenu,
    current: &str,
    pointer: Option<(f32, f32)>,
) {
    let row_h = 26.;
    let pad = 4.;
    let menu_w = 112.;
    let menu_h = pad * 2. + row_h * PRIORITY_CHOICES.len() as f32;
    let max_x = (bounds.right() - menu_w - 8.).max(bounds.x + 8.);
    let x = (menu.anchor.right() - menu_w).clamp(bounds.x + 8., max_x);
    let below = menu.anchor.bottom() + 2.;
    let above = menu.anchor.y - menu_h - 2.;
    let y = if below + menu_h <= bounds.bottom() - 8. {
        below
    } else if above >= bounds.y + 8. {
        above
    } else {
        below.clamp(
            bounds.y + 8.,
            (bounds.bottom() - menu_h - 8.).max(bounds.y + 8.),
        )
    };
    let card = Rect::new(x, y, menu_w, menu_h);

    // Block click-through to every control in the inspector behind the menu.
    (d.hit)(bounds, "inspector.priority.dismiss");
    (d.hit)(card, "inspector.priority.menu");

    let popup_bg = if d.dark {
        [44, 44, 44]
    } else {
        [255, 255, 255]
    };
    let popup_line = if d.dark {
        [74, 74, 74]
    } else {
        [204, 208, 214]
    };
    let hover_bg = if d.dark {
        [62, 62, 62]
    } else {
        [238, 241, 246]
    };

    crate::overlay::modal_shadow(d.p, card, d.dark);
    d.p.frame(card, 7., popup_bg, popup_line);

    for (i, &(value, title)) in PRIORITY_CHOICES.iter().enumerate() {
        let item = Rect::new(
            card.x + pad,
            card.y + pad + i as f32 * row_h,
            card.w - pad * 2.,
            row_h,
        );
        let selected = current == value;
        let hovered = pointer.is_some_and(|(px, py)| item.contains(px, py));
        if hovered {
            d.p.rbox(item, 4., hover_bg);
        }
        if selected {
            d.p.icon(glyph::CHECK, 12., item.x + 12., item.cy(), d.accent);
        }
        d.text(
            Rect::new(item.x + 24., item.y, item.w - 30., item.h),
            if selected { Semibold } else { Ui },
            12.,
            title,
            d.ink,
        );
        (d.hit)(item, &format!("inspector.priority.{value}:{}", menu.file));
    }
}

fn torrent_body(
    d: &mut Dock<'_, '_>,
    mut r: Rect,
    s: &Inspector,
    j: &Value,
    live: &mut Live,
    edit: &mut edit::Edit,
    priority_anchors: &mut Vec<(u64, String, Rect, &'static str)>,
) -> f32 {
    match s.tab {
        1 => {
            let filter = s.filter.to_lowercase();
            let files = s.rows("files");
            let waiting = choosing(j);
            let enabled = !matches!(string(&j["state"]), "completed" | "cancelled" | "verifying");
            let action = |name: &str| {
                if !enabled {
                    String::new()
                } else if waiting {
                    format!("inspector.choice:{name}")
                } else {
                    format!("inspector.{name}")
                }
            };
            if waiting {
                let count = files.iter().filter(|f| live.choice(f) != "skip").count();
                d.text(
                    Rect {
                        w: r.w - 76.,
                        h: 26.,
                        ..r
                    },
                    Ui,
                    12.,
                    &format!("{count} of {} files selected", files.len()),
                    d.ink,
                );
                d.button(
                    Rect::new(r.right() - 68., r.y, 68., 26.),
                    "Start",
                    if enabled && count > 0 {
                        "inspector.startFiles"
                    } else {
                        ""
                    },
                    1,
                );
                r.y += 37.;
            }
            let shown: Vec<_> = files
                .iter()
                .filter(|f| {
                    filter.is_empty() || string(&f["path"]).to_lowercase().contains(&filter)
                })
                .collect();
            edit.field(
                d,
                Rect {
                    w: (r.w - 168.1).max(1.),
                    h: 26.,
                    ..r
                },
                &format!("Filter {} torrent files…", files.len()),
                "inspector.filter",
            );
            d.button(
                Rect::new(r.right() - 160.1, r.y, 68.7, 26.),
                "Select all",
                &action("selectAll"),
                0,
            );
            d.button(
                Rect::new(r.right() - 83.4, r.y, 83.4, 26.),
                "Select none",
                &action("selectNone"),
                0,
            );
            r.y += 37.;
            let show_priority = s.torrent_controls == Some(true);
            let unit = 1. / (r.w - 2.).max(325.);
            let order = live.files(
                &shown,
                s.priority_menu.is_some() || held(s, d.view, r, shown.len()),
            );
            let mut path_tip = None;
            let cols: &[(&str, f32)] = if show_priority {
                &[
                    ("", 26. * unit),
                    ("Name", 1. - 300. * unit),
                    ("Size", 64. * unit),
                    ("Progress", 70. * unit),
                    ("Done", 64. * unit),
                    ("Priority", 76. * unit),
                ]
            } else {
                &[
                    ("", 26. * unit),
                    ("Name", 1. - 224. * unit),
                    ("Size", 64. * unit),
                    ("Progress", 70. * unit),
                    ("Done", 64. * unit),
                ]
            };
            r.y = table(
                d,
                r,
                cols,
                Some(&live.file_order),
                shown.len(),
                if files.is_empty() {
                    "No file details"
                } else {
                    "No matching files"
                },
                |d, i, band, c| {
                    let file = shown[order[i]];
                    let id = &file["index"];
                    let priority = if waiting {
                        live.choice(file)
                    } else {
                        priority(file)
                    };
                    let wanted = priority != "skip";
                    d.check(
                        Rect {
                            x: c[0].x + 4.,
                            w: 18.,
                            ..c[0]
                        },
                        Some(wanted),
                        false,
                        &action(&format!("wanted:{id}")),
                    );
                    let path = string(&file["path"]);
                    let mut label_cell = c[1];
                    if label_cell.w >= 115. {
                        if !crate::file_icons::draw(
                            d.p,
                            path,
                            false,
                            label_cell.x + 8.,
                            label_cell.cy(),
                        ) {
                            d.p.icon(
                                "M3 1H9L13 5V15H3ZM9 1V5H13",
                                14.,
                                label_cell.x + 8.,
                                label_cell.cy(),
                                d.muted,
                            );
                        }
                        label_cell.x += 20.;
                        label_cell.w -= 20.;
                    }
                    let name = if d.p.measure(Ui, 12., path) > label_cell.w {
                        d.target(c[1], &format!("list:filePath:{id}"));
                        if s.priority_menu.is_none()
                            && s.pointer
                                .is_some_and(|(x, y)| d.view.contains(x, y) && c[1].contains(x, y))
                        {
                            path_tip = Some((band, path));
                        }
                        path.rsplit(['/', '\\']).next().unwrap_or(path)
                    } else {
                        path
                    };
                    d.text(label_cell, Ui, 12., name, d.ink);
                    d.right(c[2], Ui, &size(&file["size"]), d.muted);
                    let progress = match (file["done"].as_u64(), file["size"].as_u64()) {
                        _ if !wanted => "Skipped".into(),
                        (Some(done), Some(size)) if done >= size => "Done".into(),
                        (Some(done), Some(size)) => {
                            format!("{}%", u128::from(done) * 100 / u128::from(size))
                        }
                        _ => "—".into(),
                    };
                    d.right(c[3], Ui, &progress, d.muted);
                    d.right(c[4], Ui, &size(&file["done"]), d.muted);
                    if show_priority {
                        let id_num = id.as_u64();
                        let trigger = Rect {
                            y: c[5].cy() - 11.,
                            w: c[5].w + 8.,
                            h: 22.,
                            ..c[5]
                        };
                        let is_open = s
                            .priority_menu
                            .as_ref()
                            .is_some_and(|m| id_num == Some(m.file) && m.path == path);
                        if is_open {
                            let pill = Rect {
                                x: c[5].x + 2.,
                                w: (c[5].w + 6.).max(0.),
                                ..trigger
                            };
                            d.p.frame(pill, 4., d.card, d.accent);
                        }
                        d.text(
                            Rect {
                                x: c[5].x + 8.,
                                w: c[5].w - 8.,
                                ..c[5]
                            },
                            Ui,
                            12.,
                            &label(priority),
                            if enabled { d.ink } else { d.muted },
                        );
                        if enabled {
                            d.p.icon(
                                if is_open { glyph::UP } else { glyph::DOWN },
                                14.,
                                c[5].right(),
                                c[5].cy(),
                                d.ink,
                            );
                        }
                        if enabled && let Some(index) = id_num {
                            let visible_top = trigger.y.max(d.view.y);
                            let visible_bottom = trigger.bottom().min(d.view.bottom());
                            if visible_bottom > visible_top {
                                priority_anchors.push((index, path.to_owned(), trigger, priority));
                            }
                            d.target(trigger, &format!("inspector.priority:{index}"));
                        }
                    }
                },
            );
            let end = r.y
                + d.p.paragraph(
                    Ui,
                    12.,
                    r.x,
                    r.y,
                    r.w,
                    "Skipped files may still receive boundary bytes from shared pieces.",
                    d.muted,
                );
            if let Some((band, path)) = path_tip {
                let y = if band.bottom() + 30. <= d.view.bottom() {
                    band.bottom() + 2.
                } else {
                    band.y - 30.
                };
                let tip = Rect::new(band.x, y, band.w, 28.);
                d.p.frame(tip, 5., d.bg, d.line);
                d.center(tip.inset(4.), Ui, 12., path, d.ink);
            }
            end
        }
        2 => {
            let peers = s.rows("peers");
            let order = live.peers(peers, held(s, d.view, r, peers.len()));
            r.y = table(
                d,
                r,
                &[
                    ("Peer", 0.2),
                    ("Client", 0.2),
                    ("Flags", 0.2),
                    ("Has", 0.2),
                    ("Down", 0.2),
                ],
                Some(&live.peer_order),
                peers.len(),
                "No connected peers",
                |d, i, _, c| {
                    let (index, number) = order[i];
                    let peer = &peers[index];
                    let addr = string(&peer["address"]);
                    let protocol = match addr.parse::<std::net::IpAddr>() {
                        Ok(std::net::IpAddr::V6(_)) => " · IPv6",
                        Ok(std::net::IpAddr::V4(_)) => " · IPv4",
                        _ => "",
                    };
                    d.text(c[0], Ui, 11., &format!("Peer {number}{protocol}"), d.ink);
                    d.text(c[1], Ui, 12., string(&peer["client"]), d.muted);
                    d.text(c[2], Ui, 11., live::flags(peer), d.muted);
                    d.right(
                        c[3],
                        Ui,
                        &peer["progress"]
                            .as_f64()
                            .map_or_else(|| "—".into(), percent),
                        d.ink,
                    );
                    let rate = peer["downloadRate"]
                        .as_f64()
                        .filter(|n| *n < 1048576.)
                        .map(|n| format!("{}/s", amount(n)))
                        .unwrap_or_else(|| speed(&peer["downloadRate"]));
                    d.right(c[4], Ui, &rate, d.ink);
                },
            );
            r.y + d.p.paragraph(
                Ui,
                12.,
                r.x,
                r.y,
                r.w,
                "This PC’s public address is visible to the other peers in the swarm.",
                d.muted,
            )
        }
        3 => {
            let trackers = s.rows("trackers");
            let count = |state: &str| trackers.iter().filter(|v| v["status"] == state).count();
            let summary = format!(
                "{} working · {} updating · {} error",
                count("working"),
                count("updating"),
                count("error")
            );
            d.text(
                Rect {
                    w: r.w - 112.,
                    h: 26.,
                    ..r
                },
                Ui,
                12.,
                &summary,
                d.muted,
            );
            let reason = control_reason(j, "announce", s.torrent_controls);
            d.button(
                Rect::new(r.right() - 106., r.y, 106., 26.),
                "Announce now",
                if reason.is_none() {
                    "inspector.announce"
                } else {
                    ""
                },
                1,
            );
            r.y += 26.;
            r.y = control_note(d, r, reason) + 11.;
            let unit = 1. / (r.w - 2.);
            let order = live.trackers(trackers, held(s, d.view, r, trackers.len()));
            table(
                d,
                r,
                &[
                    ("Tracker", 1. - 120. * unit),
                    ("Status", 70. * unit),
                    ("Seeds", 50. * unit),
                ],
                Some(&live.tracker_order),
                trackers.len(),
                "No trackers",
                |d, i, _, c| {
                    let tracker = &trackers[order[i]];
                    let status = string(&tracker["status"]);
                    d.text(
                        c[0],
                        Ui,
                        12.,
                        &live::tracker_shown(string(&tracker["url"])),
                        d.ink,
                    );
                    d.text(c[1], Ui, 12., &label(status), d.tone(status));
                    d.right(
                        c[2],
                        Ui,
                        &tracker["seeds"]
                            .as_u64()
                            .map_or_else(|| "—".into(), |n| n.to_string()),
                        d.muted,
                    );
                },
            )
        }
        4 => piece_map(d, r, s, j),
        _ => r.y,
    }
}

fn piece_summary(s: &Inspector, include_length: bool) -> String {
    let p = s.data("pieces");
    let count = p["count"]
        .as_u64()
        .or_else(|| s.detail["pieceCount"].as_u64());
    let length = if p["pieceLength"].is_number() {
        &p["pieceLength"]
    } else {
        &s.detail["pieceLength"]
    };
    let have = p["have"]
        .as_u64()
        .map_or_else(|| "—".into(), |v| v.to_string());
    count.map_or_else(
        || "—".into(),
        |n| {
            if include_length && length.is_number() {
                format!("{have} / {n} · {}", size(length))
            } else {
                format!("{have} / {n}")
            }
        },
    )
}

// Piece zero is the high bit of byte zero. A base64 character therefore
// describes six consecutive pieces, without allocating a decoded bitmap.
fn piece_map(d: &mut Dock<'_, '_>, mut r: Rect, s: &Inspector, j: &Value) -> f32 {
    let p = s.data("pieces");
    d.text(Rect { h: 17., ..r }, Semibold, 13., "Piece map", d.ink);
    d.p.text_right(
        Ui,
        12.,
        r.right(),
        r.y + 8.5,
        &piece_summary(s, false),
        d.muted,
    );
    r.y += 28.;
    let count = p["count"].as_u64().unwrap_or(0) as usize;
    let cols = count.min(60);
    let mut have = [0usize; 60];
    if count > 0 {
        if let Some(data) = p["bitmap"].as_str() {
            for (i, ch) in data.bytes().enumerate().take(count.div_ceil(6)) {
                let bits = match ch {
                    b'A'..=b'Z' => ch - b'A',
                    b'a'..=b'z' => ch - b'a' + 26,
                    b'0'..=b'9' => ch - b'0' + 52,
                    b'+' => 62,
                    b'/' => 63,
                    _ => break,
                };
                for bit in 0..6 {
                    let idx = i * 6 + bit;
                    if idx < count && bits & (32 >> bit) != 0 {
                        have[idx * cols / count] += 1
                    }
                }
            }
        } else {
            for run in list(&p["ranges"]) {
                let start = run[0].as_u64().unwrap_or(0) as usize;
                let end = run[1].as_u64().unwrap_or(0) as usize;
                if start >= count || end < start {
                    continue;
                }
                let first = start * cols / count;
                let last = end.min(count - 1) * cols / count;
                for (offset, cell) in have[first..=last].iter_mut().enumerate() {
                    let i = first + offset;
                    let lo = (i * count).div_ceil(cols).max(start);
                    let hi = ((i + 1) * count).div_ceil(cols).min(end.saturating_add(1));
                    *cell += hi.saturating_sub(lo);
                }
            }
        }
    }
    d.p.rbox(Rect { h: 22., ..r }, 4., d.line);
    for (i, &owned) in have[..cols].iter().enumerate() {
        let width = r.w / cols as f32;
        let total = ((i + 1) * count).div_ceil(cols) - (i * count).div_ceil(cols);
        if owned > 0 {
            let clip = d.p.clip(Rect::new(r.x + i as f32 * width, r.y, width, 22.));
            let opacity = if i % 2 == 0 { 0.95 } else { 0.6 };
            d.p.rbox_a(
                Rect { h: 22., ..r },
                4.,
                d.accent,
                opacity * owned as f32 / total as f32,
            );
            d.p.restore(clip);
        }
    }
    r.y += 33.;
    if count == 0 || (p["bitmap"].is_null() && p["ranges"].is_null()) {
        d.text(
            Rect { h: 16., ..r },
            Ui,
            12.,
            "Piece map unavailable",
            d.muted,
        );
    } else {
        d.text(Rect { h: 16., ..r }, Ui, 12., "■ Have", d.accent);
        d.text(
            Rect {
                x: r.x + 45.,
                h: 16.,
                ..r
            },
            Ui,
            12.,
            "■ Missing",
            d.muted,
        );
    }
    r.y += 27.;
    if j["torrent"]["checking"] == true || j["torrent"]["recheckPending"] == true {
        d.text(
            Rect { h: 20., ..r },
            Ui,
            12.,
            if j["torrent"]["checking"] == true {
                "Rechecking pieces on disk…"
            } else {
                "Recheck queued"
            },
            d.active,
        );
        r.y += 31.;
    }
    let check = control_reason(j, "recheck", s.torrent_controls);
    let announce = control_reason(j, "announce", s.torrent_controls);
    r.y = d.actions(
        r,
        &[
            (
                "Force recheck",
                if check.is_none() {
                    "inspector.recheck"
                } else {
                    ""
                },
                1,
            ),
            (
                "Announce now",
                if announce.is_none() {
                    "inspector.announce"
                } else {
                    ""
                },
                0,
            ),
        ],
    );
    r.y = control_note(d, r, check);
    control_note(d, r, announce.filter(|_| announce != check))
}

fn members<'a>(s: &'a Inspector, group: &'a Value) -> (Vec<&'a Value>, usize) {
    let inline = group["children"].as_array();
    let rows = inline.map_or_else(|| s.rows("jobs"), Vec::as_slice);
    if inline.is_some() && crate::list::member_ids(group).next().is_none() {
        return (rows.iter().collect(), rows.len());
    }
    let jobs: std::collections::HashMap<_, _> =
        rows.iter().map(|j| (string(&j["id"]), j)).collect();
    let mut seen = std::collections::HashSet::new();
    let kids = crate::list::member_ids(group)
        .filter(|id| seen.insert(*id))
        .filter_map(|id| jobs.get(id).copied())
        .collect();
    (kids, seen.len())
}

fn package_size(j: &Value, partial: bool) -> String {
    let Some(total) = j["totalBytes"].as_f64() else {
        return "—".into();
    };
    let (factor, unit) = display_unit(total);
    let total = size(&j["totalBytes"]);
    if partial && let Some(received) = j["receivedBytes"].as_f64() {
        if unit == "B" {
            format!("{received:.0} / {total}")
        } else {
            format!("{:.2} / {total}", received / factor)
        }
    } else {
        total
    }
}

fn package_actions(d: &mut Dock<'_, '_>, r: Rect, stop: bool, resume: bool, cancel: bool) -> f32 {
    let mut x = r.x;
    let mut y = r.y;
    for (name, id, offset, width, enabled) in [
        ("Delete", "inspector.delete", 24., 67.75, true),
        (
            "Open folder",
            "inspector.folder",
            30.,
            102.53,
            !d.folder_disabled,
        ),
        ("Stop all", "inspector.stopAll", 25., 75.36, stop),
        ("Resume all", "inspector.resumeAll", 25., 93.7, resume),
        (
            "Cancel package",
            "inspector.cancelPackage",
            10.,
            106.06,
            cancel,
        ),
    ] {
        if x > r.x && x + width > r.right() {
            x = r.x;
            y += 34.;
        }
        let b = Rect::new(x, y, width, 26.);
        let danger = id == "inspector.delete";
        let bg = if danger { [196, 43, 28] } else { d.card };
        let ink = if danger {
            [255; 3]
        } else if enabled {
            d.ink
        } else {
            mix(bg, d.ink, 0.42)
        };
        d.p.frame(b, 6., bg, if danger { bg } else { d.line });
        if id != "inspector.cancelPackage" {
            d.action_icon(id, x + 15., b.cy(), ink);
        }
        d.text(
            Rect::new(x + offset, y, width - offset - 2., 26.),
            if danger { Semibold } else { Ui },
            12.,
            name,
            ink,
        );
        if enabled {
            d.target(b, id)
        }
        x += width + 8.;
    }
    y + 26.
}

// The package summary shows overall progress; the child inspector
// (and hover here) shows the actual, potentially discontiguous checkpoints.
fn volume_progress(d: &mut Dock<'_, '_>, r: Rect, file: &Value, segments: &[Value], hover: bool) {
    let fraction = progress(file);
    if (hover || fraction.is_none()) && !segments.is_empty() {
        segment_bar(d, r, segments, file);
        return;
    }
    let count = if segments.is_empty() {
        file["requestedConnections"].as_u64().unwrap_or(1) as usize
    } else {
        segments.len()
    };
    let cells = count.clamp(1, (r.w / 3.).max(1.) as usize);
    let fraction = fraction.unwrap_or_default().clamp(0., 1.);
    // Dividers must not round a nearly empty two-connection file up to 50%.
    d.bar(r, fraction);
    for i in 1..=cells {
        let x = r.x + r.w * i as f32 / cells as f32;
        d.p.fill(Rect::new(x - 1., r.y, 1., r.h), d.bg);
    }
}

struct PackageView<'a> {
    group: &'a Value,
    kids: &'a [&'a Value],
    summary: crate::list::group::Summary,
    count: usize,
}

fn package_body(
    d: &mut Dock<'_, '_>,
    mut r: Rect,
    s: &Inspector,
    pkg: PackageView<'_>,
    edit: &mut Edit,
) -> f32 {
    let PackageView {
        group,
        kids,
        summary,
        count,
    } = pkg;
    let bottom = r.y + r.h;
    let done = summary.completed;
    let received = summary.received as f64;
    let download_rate = summary.rate;
    let fraction = summary.progress;
    let mut unfinished = kids.iter().copied().filter(|j| j["state"] != "completed");
    let single = unfinished
        .next()
        .filter(|_| unfinished.next().is_none() && kids.len() == count);
    let eta = summary
        .eta
        .map_or_else(|| "-".into(), |seconds| duration(seconds.ceil() as u64));
    let split = |title, value: String| {
        let (n, unit) = value.split_once(' ').unwrap_or((&value, ""));
        (title, n.to_string(), format!(" {unit}"))
    };
    let (factor, unit) = display_unit(received);
    let downloaded = if kids.is_empty() {
        "—".into()
    } else if factor == 1. {
        amount(received)
    } else {
        format!("{:.1} {unit}", received / factor)
    };
    let accent = d.accent;
    metrics(
        d,
        r,
        fraction,
        &format!("{done} of {count} files"),
        accent,
        [
            split("Downloaded", downloaded),
            split(
                "Speed",
                if kids.is_empty() {
                    "—".into()
                } else {
                    rate(download_rate)
                },
            ),
            ("Time left", eta, String::new()),
            ("Files", done.to_string(), format!(" of {count} done")),
        ],
    );
    r.y += 129.;
    // Only a sole active member's history represents the package's transfer.
    // For concurrent transfers the caller can supply aggregate `samples`.
    let history_job = single
        .filter(|j| {
            j["state"] == "downloading"
                && string(&s.data("history")["jobId"]).eq_ignore_ascii_case(string(&j["id"]))
        })
        .unwrap_or(group);
    r.y = graph(d, r, s, history_job, true);
    d.tabs(
        Rect { h: 29., ..r },
        &["Files".into(), "Extraction".into()],
        s.tab.min(1),
    );
    r.y += 40.;
    if s.tab == 0 {
        crate::shell::heading(
            d.p,
            Rect { h: 17., ..r },
            &format!("Files ({count})"),
            d.ink,
        );
        r.y += 28.;
        let selected = kids
            .iter()
            .copied()
            .find(|j| string(&j["id"]) == s.selected_file)
            .or_else(|| kids.iter().copied().find(|j| j["state"] == "downloading"))
            .or_else(|| kids.first().copied());
        let unit = 1. / (r.w - 2.).max(260.);
        r.y = table(
            d,
            r,
            &[
                ("File", 1. - 194. * unit),
                ("Status", 84. * unit),
                ("Size", 110. * unit),
            ],
            None,
            kids.len(),
            "No package files",
            |d, i, band, c| {
                let j = kids[i];
                if selected.is_some_and(|sel| sel["id"] == j["id"]) {
                    d.p.fill(
                        band,
                        if d.dark {
                            [51, 58, 72]
                        } else {
                            [220, 231, 246]
                        },
                    )
                }
                let id = string(&j["id"]);
                d.target(band, &format!("inspector.file:{id}"));
                let status = string(&j["state"]);
                let f = progress(j).unwrap_or_default();
                let partial = f > 0. && f < 1.;
                let name_y = if partial { band.y - 4. } else { band.y };
                let page = Rect::new(c[0].x + 4., name_y + 9.5, 9., 12.);
                let paper = if d.dark {
                    [225, 219, 235]
                } else {
                    [89, 98, 117]
                };
                let fold = if d.dark {
                    [182, 175, 191]
                } else {
                    [186, 194, 207]
                };
                if !crate::file_icons::draw(
                    d.p,
                    string(&j["fileName"]),
                    false,
                    page.cx(),
                    page.cy(),
                ) {
                    d.p.rbox(page, 1., paper);
                    d.p.fill(Rect::new(page.right() - 3., page.y, 3., 3.), fold);
                    for offset in [5., 7., 9.] {
                        d.p.fill(Rect::new(page.x + 2., page.y + offset, 5., 1.), fold);
                    }
                }
                d.text(
                    Rect {
                        x: c[0].x + 20.,
                        y: name_y,
                        w: c[0].w - 20.,
                        ..c[0]
                    },
                    Ui,
                    12.,
                    string(&j["fileName"]),
                    d.ink,
                );
                if partial {
                    d.bar(
                        Rect::new(c[0].x + 1., band.bottom() - 9.5, c[0].w - 1.5, 5.),
                        f,
                    )
                }
                let status_text = if partial { percent(f) } else { label(status) };
                d.text(c[1], Ui, 12., &status_text, d.tone(status));
                d.right(c[2], Ui, &package_size(j, partial), d.muted);
            },
        );
        if let Some(file) = selected {
            let segments = if string(&file["id"]) == s.selected_file {
                s.rows("segments")
            } else {
                &[]
            };
            let bar = file["state"] == "downloading"
                && (!segments.is_empty() || progress(file).is_some());
            let card = Rect {
                h: if bar { 142. } else { 126. },
                ..r
            };
            let hover = s
                .pointer
                .is_some_and(|(x, y)| d.view.contains(x, y) && card.contains(x, y));
            d.p.frame(card, 8., d.card, d.line);
            let mut row = Rect::new(r.x + 12., r.y + 12., r.w - 24., 16.);
            d.text(
                Rect {
                    w: row.w - 90.,
                    ..row
                },
                Ui,
                12.,
                "Selected file",
                d.muted,
            );
            if let Some(id) = file["id"].as_str() {
                d.target(card, &format!("inspector.child:{id}"));
                if hover {
                    let button = Rect::new(row.right() - 82., row.y - 5., 82., 26.);
                    d.p.frame(button, 6., d.card, d.line);
                    d.center(button, Ui, 12., "Details…", d.ink);
                }
            }
            row.y += 22.;
            d.text(row, Semibold, 12., string(&file["fileName"]), d.ink);
            row.y += 22.;
            let status = if file["state"] == "downloading"
                && let Some(f) = progress(file)
            {
                format!("Downloading {:.1}%", downloading_percent(f))
            } else {
                status_text(file, string(&file["state"]))
            };
            row.y = d.prop(row, "Status", &status, Ui);
            let rate = if file["state"] == "completed" {
                "—".into()
            } else {
                speed(&file["bytesPerSecond"])
            };
            row.y = d.prop(row, "Speed", &rate, Ui);
            let connections = match (
                file["activeConnections"].as_u64(),
                file["requestedConnections"].as_u64(),
            ) {
                (Some(active), Some(total)) if active > 0 && total > 0 => {
                    format!("{active} of {total}")
                }
                (Some(active), _) if active > 0 => active.to_string(),
                _ => "—".into(),
            };
            row.y = d.prop(row, "Connections", &connections, Ui) + 1.;
            if bar {
                volume_progress(d, Rect { h: 10., ..row }, file, segments, hover)
            }
            r.y = card.bottom() + 11.;
        }
    } else {
        d.text(Rect { h: 16., ..r }, Ui, 12., "Archive password", d.ink);
        r.y += 20.;
        edit.field(d, Rect { h: 30., ..r }, "", "inspector.password");
        r.y += 41.;
        r.y = d.actions(
            r,
            &[
                ("Save password", "inspector.savePassword", 1),
                ("Clear password", "inspector.clearPassword", 0),
            ],
        ) + 11.;
        r.y = edit.message(d, r);
        let explanation = "For extracting this package’s archives. It isn’t for the download or the site it came from. You can set it now, before the files have downloaded.";
        for line in d.p.paragraph_lines(Ui, 12., r.w, explanation, d.muted) {
            d.text(
                Rect { h: 16., ..r },
                Ui,
                12.,
                explanation[line.range].trim(),
                d.muted,
            );
            r.y += 16.;
        }
        r.y += 11.;
        for set in s.rows("archiveSets") {
            if set["packageId"] != group["id"]
                && !list(&set["jobIds"])
                    .iter()
                    .any(|id| list(&group["jobIds"]).contains(id))
            {
                continue;
            }
            d.p.frame(Rect { h: 60., ..r }, 8., d.card, d.line);
            let row = Rect::new(r.x + 12., r.y + 12., r.w - 24., 16.);
            d.text(
                row,
                Ui,
                12.,
                &format!("{}: {}", string(&set["name"]), string(&set["stateText"])),
                d.ink,
            );
            let note = if matches!(string(&set["state"]), "waiting" | "downloading")
                && !list(&set["downloadingVolumes"]).is_empty()
                && string(&set["note"]).is_empty()
            {
                "Extraction starts after the last part has downloaded."
            } else {
                string(&set["note"])
            };
            d.text(
                Rect {
                    y: row.y + 20.,
                    ..row
                },
                Ui,
                12.,
                note,
                d.muted,
            );
            r.y += 71.;
        }
    }
    r.y = r.y.max(bottom - 60.);
    let undo = !kids.is_empty()
        && kids
            .iter()
            .all(|j| j["state"] == "cancelled" && j["cancelledByPackageId"] == group["id"]);
    let can_resume = kids
        .iter()
        .any(|j| j["canResume"] == true && (undo || j["state"] != "cancelled"));
    let can_stop = kids.iter().any(|j| j["canPause"] == true);
    let can_cancel = kids
        .iter()
        .any(|j| j["isTerminal"] != true && j["state"] != "cancelled");
    package_actions(d, r, can_stop, can_resume, can_cancel)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn ranges_and_partial_sizes_keep_the_same_display_unit() {
        let gib = 1_u64 << 30;
        let job = json!({"totalBytes":14*gib, "receivedBytes":gib/4});
        assert_eq!(package_size(&job, true), "0.25 / 14 GB");
        assert_eq!(
            connection_range(&json!({"rangeStart":0,"rangeEnd":gib-1}), &job),
            "0.0–1.0 GB"
        );
        assert_eq!(
            connection_range(&json!({"rangeStart":13*gib}), &job),
            "13.0–14.0 GB"
        );
    }

    #[test]
    fn package_snapshot_counts_only_distinct_nonempty_declared_members() {
        let state = Inspector {
            jobs: json!([{"id":"a","state":"completed","totalBytes":5},
                         {"id":"b","state":"completed","totalBytes":5}]),
            ..Default::default()
        };
        let group = json!({"jobIds":["b","a","gone","a",""]});
        let (kids, count) = members(&state, &group);
        assert_eq!(count, 3);
        assert_eq!(kids.len(), 2);
        assert_eq!(kids[0]["id"], "b");
        let summary = crate::list::group::summarize(kids.into_iter(), count);
        assert_eq!(summary.state, "queued");
        assert_eq!(summary.completed, 2);
        assert!(summary.progress.is_none());
    }

    #[cfg(windows)]
    #[test]
    fn torrent_and_package_tabs_have_distinct_targets_at_reference_positions() {
        use mdshared_text::Bitmap;
        use mdshared_ui::gfx::Gfx;
        use std::collections::HashMap;
        let mut bitmap = Bitmap::new(420, 1000);
        let mut gfx = Gfx::new();
        let mut render = |state: &mut Inspector, job: &Value| {
            let mut hits = HashMap::new();
            draw(
                &mut Painter::new(&mut bitmap, &mut gfx, 1.),
                Rect::new(0., 46., 420., 926.),
                state,
                job,
                true,
                &mut |r, id| {
                    hits.insert(id.to_owned(), r);
                },
            );
            hits
        };
        let mut state = Inspector {
            tab: 1,
            torrent_controls: Some(true),
            files: json!({"files":[{"index":42,"wanted":true,"path":"movie.mkv","size":1024}]}),
            ..Default::default()
        };
        let job =
            json!({"torrent":{"fileCount":1,"peers":0,"seedGoal":"hours","seedGoalValue":12}});
        let files = render(&mut state, &job);
        assert_eq!(files["inspector.filter"].y, 144.);
        assert!(files["inspector.wanted:42"].contains(34., 225.));
        assert!(files["inspector.priority:42"].contains(367., 225.));
        for key in ["Name", "Size", "Progress", "Done", "Priority"] {
            assert!(files.contains_key(&format!("inspector.sort:{key}")));
        }
        assert!(!files.contains_key("inspector.sort:"));
        let waiting =
            json!({"id":"t","state":"paused","torrent":{"awaitingFileChoice":true,"fileCount":1}});
        let choice = render(&mut state, &waiting);
        assert!(choice.contains_key("inspector.startFiles"));
        assert!(!choice.contains_key("inspector.wanted:42"));
        assert!(choice.contains_key("inspector.choice:wanted:42"));
        state.files["files"]
            .as_array_mut()
            .unwrap()
            .push(json!({"index":7,"path":"second","wanted":true,"size":9,"done":8}));
        state.activate("inspector.sort:Progress");
        let sorted = render(&mut state, &waiting);
        assert!(sorted["inspector.choice:wanted:7"].y < sorted["inspector.choice:wanted:42"].y);
        assert!(sorted.contains_key("inspector.priority:7"));
        assert!(!sorted.contains_key("inspector.choice:priority:7"));
        assert!(!state.activate("inspector.choice:priority:7"));
        assert!(state.activate("inspector.priority:7"));
        assert!(state.priority_menu_open());
        assert_eq!(
            state.start_files(&waiting).unwrap()["priorities"],
            json!([{"index":42,"priority":"normal"},{"index":7,"priority":"normal"}])
        );
        let menu = render(&mut state, &waiting);
        assert!(menu.contains_key("inspector.priority.high:7"));
        assert!(menu.contains_key("inspector.priority.normal:7"));
        assert!(menu.contains_key("inspector.priority.low:7"));
        assert!(menu.contains_key("inspector.priority.skip:7"));
        assert!(menu.contains_key("inspector.priority.dismiss"));
        assert!(state.activate("inspector.priority.high:7"));
        assert!(!state.priority_menu_open());
        state.activate("inspector.choice:wanted:42");
        assert_eq!(
            state.start_files(&waiting).unwrap()["priorities"],
            json!([{"index":7,"priority":"high"}])
        );
        state.activate("inspector.choice:wanted:7");
        assert!(!render(&mut state, &waiting).contains_key("inspector.startFiles"));
        state.activate("inspector.tab:2");
        assert!(render(&mut state, &job).contains_key("inspector.sort:Down"));
        state.activate("inspector.tab:3");
        assert!(render(&mut state, &job).contains_key("inspector.sort:Seeds"));
        let active =
            json!({"state":"downloading","receivedBytes":5,"torrent":{"hasMetadata":true}});
        state.torrent_controls = None;
        assert!(!render(&mut state, &active).contains_key("inspector.announce"));
        state.torrent_controls = Some(true);
        assert!(render(&mut state, &active).contains_key("inspector.announce"));
        state.activate("inspector.tab:4");
        let pieces = render(&mut state, &active);
        assert!(pieces.contains_key("inspector.announce"));
        assert!(pieces.contains_key("inspector.recheck"));
        let paused = render(&mut state, &waiting);
        assert!(!paused.contains_key("inspector.announce"));
        assert!(!paused.contains_key("inspector.recheck"));
        state.activate("inspector.tab:5");
        let options = render(&mut state, &job);
        // The Download order heading adds 23 DIP before the sequential row.
        assert_eq!(options["inspector.apply"].y, 412.);
        assert!(options["inspector.sequential"].bottom() <= options["inspector.apply"].y);
        assert!(options["inspector.goal:hours"].right() <= options["inspector.goalValue"].x);
        let mut package = Inspector {
            jobs: json!([{"id":"b","state":"downloading","canPause":true},{"id":"a","state":"completed"}]),
            ..Default::default()
        };
        let group = json!({"jobIds":["a","b"],"name":"Archive"});
        let hits = render(&mut package, &group);
        assert_eq!(hits["inspector.tab:0"].y, 339.);
        assert!(hits["inspector.file:a"].contains(80., 452.));
        assert!(hits["inspector.file:b"].contains(80., 483.));
        assert!(hits.contains_key("inspector.child:b"));
        package.activate("inspector.file:a");
        assert!(render(&mut package, &group).contains_key("inspector.child:a"));
        let mut child = Inspector {
            child_view: true,
            ..Default::default()
        };
        let child_hits = render(
            &mut child,
            &json!({"id":"a","canCancel":true,"canPause":true}),
        );
        assert!(child_hits.contains_key("inspector.back"));
        assert!(child_hits.contains_key("inspector.cancel"));
        assert_ne!(
            child_hits["inspector.cancel"],
            child_hits["inspector.delete"]
        );
        assert_ne!(child_hits["inspector.cancel"], child_hits["inspector.stop"]);
        assert!(
            !render(&mut child, &json!({"id":"a","canCancel":false}))
                .contains_key("inspector.cancel")
        );
        assert_eq!(hits["inspector.stopAll"].y, 900.);
        assert_eq!(hits["inspector.cancelPackage"].y, 934.);
        package.activate("inspector.tab:1");
        let extraction = render(&mut package, &group);
        assert_eq!(extraction["inspector.password"].y, 399.);
        assert!(!extraction.contains_key("inspector.file:b"));
    }

    #[test]
    fn live_rate_and_eta_stay_above_history() {
        for scale in [1., 1.5] {
            let render = |rate, eta| {
                let mut state = Inspector::default();
                let mut bmp =
                    mdshared_text::Bitmap::new((316. * scale) as u32, (670. * scale) as u32);
                let mut boundary = 0.;
                draw(
                    &mut Painter::new(&mut bmp, &mut mdshared_ui::gfx::Gfx::new(), scale),
                    Rect::new(0., 0., 316., 670.),
                    &mut state,
                    &json!({"id":"one","state":"downloading","bytesPerSecond":rate,"estimatedRemaining":eta}),
                    true,
                    &mut |r, id| {
                        if id == "inspector.tab:0" {
                            boundary = r.bottom() + 12. + HTTP_PROGRESS_HEIGHT;
                        }
                    },
                );
                assert_eq!(state.history_card.unwrap().1.y, boundary);
                (bmp, boundary)
            };
            let (before, boundary) = render(123, "00:01:00");
            let (after, _) = render(345, "00:02:00");
            let start = (boundary * scale).ceil() as usize * before.width as usize * 4;
            assert!(before.pixels[..start] != after.pixels[..start]);
            assert!(before.pixels[start..] == after.pixels[start..]);
        }
    }

    #[test]
    fn inspector_history_pointer_updates_only_the_speed_card() {
        for scale in [1., 1.5] {
            let mut state = Inspector {
                samples: vec![(123., 0.), (567., 0.), (234., 0.)],
                ..Default::default()
            };
            let mut render = |pointer| {
                state.pointer = pointer;
                let mut bmp =
                    mdshared_text::Bitmap::new((420. * scale) as u32, (670. * scale) as u32);
                draw(
                    &mut Painter::new(&mut bmp, &mut mdshared_ui::gfx::Gfx::new(), scale),
                    Rect::new(0., 0., 420., 670.),
                    &mut state,
                    &json!({"id":"one","state":"downloading"}),
                    true,
                    &mut |_, _| {},
                );
                (bmp, state.history_card.as_ref().unwrap().1)
            };
            let (before, r) = render(None);
            let (hover, _) = render(Some((r.cx(), r.cy())));
            assert!(before.pixels != hover.pixels);
            let (after, _) = render(Some((r.cx(), r.bottom() + 1.)));
            assert!(before.pixels == after.pixels);
            for (i, (a, b)) in before.pixels.iter().zip(&hover.pixels).enumerate() {
                if a != b {
                    assert!(r.contains(
                        (i / 4 % before.width as usize) as f32 / scale,
                        (i / 4 / before.width as usize) as f32 / scale
                    ));
                }
            }
        }
    }

    #[test]
    fn speed_window_excludes_global_and_late_replies_and_keeps_bucket_alignment() {
        let job = json!({"id":"a"});
        let mut state = Inspector {
            history: json!({"jobId":null,"bytesPerSecond":[123]}),
            ..Default::default()
        };
        assert!(state.history_window(&job).0.is_empty());
        state.history["jobId"] = json!("b");
        assert!(state.history_window(&job).0.is_empty());
        state.history = json!({"jobId":"a","intervalSeconds":20,
            "bytesPerSecond":[1,2,3,4,5],"uploadBytesPerSecond":[6,7,8,9,10]});
        let (window, interval) = state.history_window(&job);
        assert_eq!(interval, 20);
        assert_eq!(&*window, &[(3., 8.), (4., 9.), (5., 10.)]);
        state.history = json!({"jobId":"a","bytesPerSecond":(0..61).collect::<Vec<_>>()});
        let (window, interval) = state.history_window(&job);
        assert_eq!(
            (interval, window.len(), window[0], window[59]),
            (1, 60, (1., 0.), (60., 0.))
        );
    }

    #[test]
    fn checkpoint_and_live_request_have_independent_offsets_and_progress() {
        let mut state = Inspector {
            segments: json!([{"start":100,"end":199,"completed":75,"fraction":0.75}]),
            connections: json!([{"rangeStart":175,"rangeEnd":199,"receivedBytes":5,"bytesPerSecond":1024}]),
            ..Default::default()
        };
        let job = json!({"totalBytes":200});
        let ranges = checkpoint_ranges(state.rows("segments"));
        assert_eq!(
            (ranges[0].start, ranges[0].end, ranges[0].completed),
            (100, 199, 75)
        );
        assert_eq!(
            connection_progress(&state.rows("connections")[0], &job),
            Some(0.2)
        );
        state.connections[0]["rangeEnd"] = Value::Null;
        assert_eq!(connection_progress(&state.connections[0], &job), Some(0.2));
        assert_eq!(
            connection_progress(&state.connections[0], &Value::Null),
            None
        );
        state.connections = json!([]);
        assert!(state.rows("connections").is_empty());
        assert_eq!(state.rows("segments").len(), 1);
    }

    #[test]
    fn live_metadata_uses_checkpoint_count_and_handles_unknown_totals() {
        let j = json!({"receivedBytes": 25, "requestedConnections": 8, "resumeSupported": false});
        assert_eq!(transfer_size(&j), "25 B received");
        assert_eq!(transfer_size(&Value::Null), "—");
        assert_eq!(connection_hint(1, &j), "1 segment · resume not supported");
        assert_eq!(
            connection_hint(3, &json!({"resumeSupported": true})),
            "3 segments · resume supported"
        );
        assert!(!connection_hint(0, &j).contains("segment"));
    }

    #[test]
    fn http_header_preserves_precision_and_uses_only_the_authority() {
        let job = json!({"url":"https://user:pw@example.org/a?token=x","requestedConnections":8,
            "receivedBytes":25,"totalBytes":1000,"bytesPerSecond":113.6*1048576.});
        assert_eq!(origin_line(&job, 8), "example.org · 8 of 8 connections");
        assert_eq!(status_text(&job, "downloading"), "Downloading 2.5%");
        assert_eq!(speed(&job["bytesPerSecond"]), "113.6 MB/s");
        assert_eq!(
            status_text(&json!({"progress":0.99999}), "downloading"),
            "Downloading 99.9%"
        );
        assert!(
            status_text(
                &json!({"state":"paused","failure":{"kind":"diskFull"}}),
                "paused"
            ) == "Stopped · Disk full"
        );
        assert_eq!(
            status_text(
                &json!({"state":"failed","queueRetryAt":"2026-12-15T14:32:10+03:00","failure":{"httpStatus":503}}),
                "failed"
            ),
            "Queue retry scheduled"
        );
        assert_eq!(
            status_text(
                &json!({"state":"failed","failure":{"kind":"expiredUrl"}}),
                "failed"
            ),
            "Link expired"
        );
        assert_eq!(
            status_text(
                &json!({"state":"failed","failure":{"httpStatus":403}}),
                "failed"
            ),
            "Failed (HTTP 403)"
        );
        assert_eq!(
            origin(&json!({"addressHidden":true,"url":"https://example.org","source":"browser"})),
            "browser"
        );
    }

    #[cfg(windows)]
    #[test]
    fn eight_http_requests_fit_the_reference_table_without_scrolling() {
        use mdshared_text::Bitmap;
        use mdshared_ui::gfx::Gfx;
        let mut bitmap = Bitmap::new(420, 446);
        let mut gfx = Gfx::new();
        let mut state = Inspector {
            tab: 1,
            connections: Value::Array(vec![json!({"receivedBytes": 25, "state":"downloading"}); 8]),
            ..Default::default()
        };
        let mut last = None;
        draw(
            &mut Painter::new(&mut bitmap, &mut gfx, 1.),
            Rect::new(0., 46., 420., 400.),
            &mut state,
            &json!({"state":"downloading", "totalBytes":100}),
            true,
            &mut |r, id| {
                if id == "list:connection:7" {
                    last = Some(r);
                }
            },
        );
        assert_eq!(state.max_scroll, 0.);
        assert!(last.unwrap().contains(80., 405.));
    }

    #[cfg(windows)]
    #[test]
    fn main_http_actions_follow_reference_flow_and_clip_to_viewport() {
        use mdshared_text::Bitmap;
        use mdshared_ui::gfx::Gfx;
        use std::collections::HashMap;
        let mut bitmap = Bitmap::new(440, 600);
        let mut gfx = Gfx::new();
        let mut state = Inspector::default();
        let j = json!({"state":"downloading","canPause":true,"canResume":false,"progress":0.025,
            "url":"https://example.org/file","destinationDirectory":"C:\\Downloads"});
        let mut render = |width, height, dark| {
            let mut hits = HashMap::new();
            draw(
                &mut Painter::new(&mut bitmap, &mut gfx, 1.),
                Rect::new(0., 46., width, height),
                &mut state,
                &j,
                dark,
                &mut |r, id| {
                    hits.insert(id.to_owned(), r);
                },
            );
            hits
        };
        // The live overview puts Pause and Pop out together above file actions.
        let hits = render(420., 550., true);
        assert_eq!(hits["inspector.popout"], Rect::new(343., 58., 29., 26.));
        assert_eq!(hits["inspector.close"], Rect::new(377., 58., 29., 26.));
        assert_eq!(hits["inspector.tab:0"].y, 102.);
        assert!(!hits.contains_key("inspector.resume"));
        let pause = hits["inspector.stop"];
        let float = hits["inspector.float"];
        assert_eq!(pause.y, float.y);
        assert!(pause.right() < float.x);
        assert_eq!(pause.w, float.w);
        let delete = hits["inspector.delete"];
        assert!(delete.y > pause.bottom());
        let wide = render(440., 550., false);
        assert!(wide["inspector.delete"].y > wide["inspector.stop"].bottom());
        let clipped = render(420., pause.cy() - 46., true);
        assert_eq!(clipped["inspector.stop"].bottom(), pause.cy());
        assert!(!clipped.contains_key("inspector.delete"));
        let (track, thumb) = state.scrollbar().expect("clipped actions need a scrollbar");
        state.drag_scrollbar(track.bottom() - thumb.h);
        assert!((state.scroll - state.max_scroll).abs() < 0.01);
        let mut revealed = false;
        draw(
            &mut Painter::new(&mut bitmap, &mut gfx, 1.),
            Rect::new(0., 46., 420., pause.cy() - 46.),
            &mut state,
            &j,
            true,
            &mut |r, id| {
                if id == "inspector.delete" {
                    revealed = r.h >= 25.;
                }
            },
        );
        assert!(
            revealed,
            "scrolling to the end must expose the whole action"
        );
    }

    #[cfg(windows)]
    #[test]
    fn recovery_cards_emit_unique_guarded_hits_and_keep_queue_guidance_intact() {
        use mdshared_text::Bitmap;
        use mdshared_ui::gfx::Gfx;
        use std::collections::HashSet;
        let mut bitmap = Bitmap::new(420, 760);
        let mut gfx = Gfx::new();
        let mut render = |state: &mut Inspector, job: &Value, dark: bool| {
            let mut hits = Vec::new();
            draw(
                &mut Painter::new(&mut bitmap, &mut gfx, 1.),
                Rect::new(0., 46., 320., 700.),
                state,
                job,
                dark,
                &mut |r, id| hits.push((id.to_owned(), r)),
            );
            let mut seen = HashSet::new();
            for (id, _) in &hits {
                assert!(
                    seen.insert(id.clone()),
                    "duplicate inspector hit id {id} in {hits:?}"
                );
            }
            hits
        };
        let has = |hits: &[(String, Rect)], id: &str| hits.iter().any(|(k, _)| k == id);
        let rect =
            |hits: &[(String, Rect)], id: &str| hits.iter().find(|(k, _)| k == id).unwrap().1;

        let expired = json!({
            "state": "failed",
            "url": "https://cdn.example/video.zip?sig=secret",
            "receivedBytes": 1_073_741_824_u64,
            "totalBytes": 2_147_483_648_u64,
            "canResume": true,
            "canCancel": true,
            "failure": {"kind": "expiredUrl", "httpStatus": 403, "message": "Signed link expired"}
        });
        let mut state = Inspector::default();
        let hits = render(&mut state, &expired, true);
        assert!(has(&hits, "inspector.refreshUrl"));
        assert!(has(&hits, "inspector.retry"));
        assert!(
            rect(&hits, "inspector.refreshUrl").y < rect(&hits, "inspector.retry").y,
            "recovery card action must render above the bottom action row"
        );

        let provider_failed = json!({
            "state": "failed",
            "isRemote": true,
            "remoteProvider": "TorBox",
            "url": "remote://torbox/web/1/2",
            "canResume": true,
            "failure": {"kind": "expiredUrl", "httpStatus": 410, "message": "Expired"}
        });
        let hits = render(&mut state, &provider_failed, false);
        assert!(!has(&hits, "inspector.refreshUrl"));
        assert!(has(&hits, "inspector.retry"));

        let scheduled_retry = json!({
            "state": "failed",
            "url": "https://mirror.example/file.iso",
            "canResume": true,
            "canPause": true,
            "queueRetryCount": 1,
            "queueRetryAt": "2026-12-15T14:32:10+03:00",
            "failure": {"kind": "timeout", "message": "Timed out", "isRetryable": true}
        });
        let hits = render(&mut state, &scheduled_retry, true);
        assert!(has(&hits, "inspector.retry"));
        assert!(has(&hits, "inspector.stop"));
        assert!(!has(&hits, "inspector.queue"));

        let retry_waiting = json!({
            "state": "retryWaiting",
            "waitingForHost": "mirror.example",
            "canPause": true
        });
        let hits = render(&mut state, &retry_waiting, true);
        assert!(has(&hits, "inspector.stop"));

        let unsupported = json!({
            "state": "failed",
            "isTerminal": true,
            "canResume": false,
            "failure": {"kind": "unsupported", "message": "FTP addresses aren't supported."}
        });
        let hits = render(&mut state, &unsupported, true);
        assert!(!has(&hits, "inspector.retry"));
        assert!(!has(&hits, "inspector.refreshUrl"));

        let disk_full_torrent = json!({
            "state": "paused",
            "canResume": true,
            "torrent": {"fileCount": 4, "peers": 0, "seeds": 0},
            "failure": {"kind": "diskFull", "message": "Disk full"}
        });
        state.folder_disabled = false;
        let hits = render(&mut state, &disk_full_torrent, true);
        assert!(has(&hits, "inspector.resume"));
        assert!(has(&hits, "inspector.folder"));
        assert!(!has(&hits, "inspector.refreshUrl"));

        let queued = json!({"state": "queued", "isQueued": true});
        state.waiting_note = Some("Main · Queue stopped.".into());
        let hits = render(&mut state, &queued, true);
        assert!(has(&hits, "inspector.queue"));
        assert!(!has(&hits, "inspector.refreshUrl"));
    }
}
