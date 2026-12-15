//! Alternative B downloads grid. Row hits and selections use Host IDs, never viewport indices.
use mdshared_ui::gfx::{Face, Painter, Rect, rgb};
use mdshared_ui::richtext::block::{BlockStyle, BlockText, RichLayouts, RunStyle, Span, draw_text};
use serde_json::Value;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

pub const HEADER: f32 = 28.;
pub const ROW: f32 = 31.;
const TRACK: f32 = 10.;

fn thumb_length(length: f32, max: f32) -> f32 {
    (length * length / (length + max)).max(24.).min(length)
}

pub struct Column {
    pub key: &'static str,
    pub label: &'static str,
    header: &'static str,
    width: f32,
    right: bool,
}

const fn col(key: &'static str, header: &'static str, width: f32, right: bool) -> Column {
    Column {
        key,
        label: header,
        header,
        width,
        right,
    }
}

pub const COLUMNS: [Column; 17] = [
    Column {
        label: "File type icon (no header)",
        ..col("icon", "", 30., false)
    },
    col("name", "File Name", 230., false),
    Column {
        label: "Queue",
        ..col("q", "Q", 30., false)
    },
    col("size", "Size", 78., true),
    col("status", "Status", 230., false),
    col("ext", "Extraction", 140., false),
    col("seeds", "Seeds", 56., true),
    col("peers", "Peers", 56., true),
    Column {
        label: "Upload rate",
        ..col("up", "Up", 78., true)
    },
    col("ratio", "Ratio", 56., true),
    col("uploaded", "Uploaded", 80., true),
    col("seedTime", "Seeding time", 96., true),
    col("seedGoal", "Seeding goal", 120., false),
    col("eta", "Time left", 78., true),
    col("rate", "Transfer rate", 90., true),
    col("lastTry", "Last Try Date", 116., false),
    col("desc", "Description", 210., false),
];

const COMPACT: &[&str] = &["icon", "name", "size", "status", "eta", "rate", "desc"];
const TORRENT: &[&str] = &[
    "icon", "name", "size", "status", "seeds", "peers", "up", "ratio", "eta", "rate",
];

#[derive(Default)]
pub struct List {
    pub selected: HashSet<String>,
    pub focus: Option<String>,
    pub hover: Option<String>,
    pub scroll_x: f32,
    pub scroll_y: f32,
    pub sort: Option<&'static str>,
    pub descending: bool,
    pub torrents: bool,
    /// Joined from the archive-set snapshot, keyed by job ID.
    pub extraction: HashMap<String, String>,
    /// Current view's remote.listResult.jobs, in provider order, separate from jobs.snapshot.
    /// Filter these on view/search changes. The list excludes removed and localStarted.
    pub provider: Vec<Value>,
    /// SettingsDto.torrentSeedRatio and torrentSeedHours.
    pub seed_ratio: f64,
    pub seed_hours: f64,
    anchor: Option<String>,
    toggles: [HashSet<&'static str>; 2],
    viewport: Rect,
    max_x: f32,
    max_y: f32,
}

impl List {
    pub fn visible(&self, key: &str) -> bool {
        let defaults = if self.torrents { TORRENT } else { COMPACT };
        defaults.contains(&key) ^ self.toggles[self.torrents as usize].contains(key)
    }

    pub fn toggle_column(&mut self, key: &str) {
        if let Some(c) = COLUMNS.iter().skip(2).find(|c| c.key == key) {
            let toggles = &mut self.toggles[self.torrents as usize];
            if !toggles.remove(key) {
                toggles.insert(c.key);
            }
        }
    }

    pub fn reset_columns(&mut self) {
        self.toggles = Default::default();
        self.scroll_x = 0.;
    }

    /// Deltas in logical pixels; positive moves towards later rows / columns.
    pub fn scroll(&mut self, dx: f32, dy: f32) {
        self.scroll_x = (self.scroll_x + dx).clamp(0., self.max_x);
        self.scroll_y = (self.scroll_y + dy).clamp(0., self.max_y);
    }

    /// Pass the captured thumb hit and incremental pointer movement in logical pixels.
    pub fn drag_thumb(&mut self, action: &str, dx: f32, dy: f32) -> bool {
        let scale = |len, max| {
            let travel = len - thumb_length(len, max);
            if travel > 0. { max / travel } else { 0. }
        };
        match action {
            "list:thumb-x" => self.scroll(dx * scale(self.viewport.w, self.max_x), 0.),
            "list:thumb-y" => self.scroll(0., dy * scale(self.viewport.h, self.max_y)),
            _ => return false,
        }
        true
    }

    pub fn select_all(&mut self, jobs: &[Value]) {
        self.selected = jobs
            .iter()
            .filter_map(|j| j["id"].as_str().map(str::to_owned))
            .collect();
    }

    pub fn clear(&mut self) {
        self.focus = None;
        self.anchor = None;
        self.selected.clear();
    }

    /// Call on filter changes / new snapshots to retire IDs absent from the current view.
    pub fn reconcile(&mut self, jobs: &[Value]) {
        let ids: HashSet<_> = jobs.iter().filter_map(|j| j["id"].as_str()).collect();
        self.selected.retain(|id| ids.contains(id.as_str()));
        for id in [&mut self.anchor, &mut self.focus, &mut self.hover] {
            if id.as_deref().is_some_and(|s| !ids.contains(s)) {
                *id = None;
            }
        }
    }

    pub fn activate(&mut self, action: &str, jobs: &[Value], ctrl: bool, shift: bool) -> bool {
        if let Some(key) = action.strip_prefix("sort:") {
            let Some(c) = COLUMNS.iter().skip(1).find(|c| c.key == key) else {
                return false;
            };
            self.descending = self.sort == Some(c.key) && !self.descending;
            self.sort = Some(c.key);
            self.scroll_y = 0.;
        } else if let Some(id) = action.strip_prefix("row:") {
            if !jobs.iter().any(|j| j["id"] == id) {
                return false;
            }
            if shift {
                let order = self.order(jobs, now());
                self.range(id, jobs, &order, ctrl);
            } else {
                if !ctrl {
                    self.selected.clear();
                }
                if !self.selected.remove(id) {
                    self.selected.insert(id.to_owned());
                }
                self.anchor = Some(id.to_owned());
            }
            self.focus = Some(id.to_owned());
        } else {
            match action {
                "list:left" => self.scroll(-self.viewport.w, 0.),
                "list:right" => self.scroll(self.viewport.w, 0.),
                "list:up" => self.scroll(0., -self.viewport.h),
                "list:down" => self.scroll(0., self.viewport.h),
                _ => return false,
            }
        }
        true
    }

    fn range(&mut self, id: &str, jobs: &[Value], order: &Order, add: bool) {
        let Some(end) = order.find(jobs, id) else {
            return;
        };
        let start = self
            .anchor
            .as_deref()
            .and_then(|a| order.find(jobs, a))
            .unwrap_or_else(|| {
                self.anchor = Some(id.to_owned());
                end
            });
        if !add {
            self.selected.clear();
        }
        for i in start.min(end)..=start.max(end) {
            self.selected
                .insert(text(&jobs[order.at(i)], "id").to_owned());
        }
    }

    pub fn move_focus(&mut self, jobs: &[Value], rows: isize, extend: bool) {
        if jobs.is_empty() {
            return;
        }
        let order = self.order(jobs, now());
        let index = self
            .focus
            .as_deref()
            .and_then(|id| order.find(jobs, id))
            .map_or(0, |i| i.saturating_add_signed(rows).min(jobs.len() - 1));
        let id = text(&jobs[order.at(index)], "id");
        if extend {
            self.range(id, jobs, &order, false);
        } else {
            self.selected.clear();
            self.selected.insert(id.to_owned());
            self.anchor = Some(id.to_owned());
        }
        self.focus = Some(id.to_owned());
        let top = provider_height(self.provider_rows().count(), true) + index as f32 * ROW;
        self.scroll_y = self
            .scroll_y
            .min(top)
            .max(top + ROW - self.viewport.h)
            .min(top);
    }

    fn provider_rows(&self) -> impl Iterator<Item = &Value> {
        self.provider.iter().filter(|j| {
            !matches!(text(j, "state"), "removed" | "localStarted")
                && !text(j, "id").is_empty()
                && !text(j, "provider").is_empty()
        })
    }

    fn order(&self, jobs: &[Value], time: f64) -> Order {
        let Some(key) = self.sort else {
            return Order(None);
        };
        let mut rows: Vec<_> = jobs
            .iter()
            .enumerate()
            .map(|(i, j)| {
                let row = Job {
                    j,
                    list: self,
                    time,
                };
                let value = match key {
                    "name" | "desc" | "status" | "ext" | "seedGoal" => {
                        let s = row.cell(key);
                        (!s.is_empty()).then(|| SortKey::Words(s.to_lowercase()))
                    }
                    _ => row.number(key).map(SortKey::Number),
                };
                (i, value)
            })
            .collect();
        rows.sort_by(|(_, a), (_, b)| match (a, b) {
            (Some(a), Some(b)) => {
                if self.descending {
                    b.compare(a)
                } else {
                    a.compare(b)
                }
            }
            _ => b.is_some().cmp(&a.is_some()),
        });
        Order(Some(rows.into_iter().map(|(i, _)| i).collect()))
    }
}

// Host order needs no index allocation, including on a scroll through a very large snapshot.
struct Order(Option<Vec<usize>>);
impl Order {
    fn at(&self, index: usize) -> usize {
        self.0.as_ref().map_or(index, |v| v[index])
    }
    fn find(&self, jobs: &[Value], id: &str) -> Option<usize> {
        (0..jobs.len()).find(|&i| jobs[self.at(i)]["id"] == id)
    }
}

enum SortKey {
    Number(f64),
    Words(String),
}
impl SortKey {
    fn compare(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Self::Number(a), Self::Number(b)) => a.total_cmp(b),
            (Self::Words(a), Self::Words(b)) => natural(a, b),
            _ => unreachable!("one sort column"),
        }
    }
}

fn natural(mut a: &str, mut b: &str) -> Ordering {
    while !a.is_empty() && !b.is_empty() {
        let digit = |c: char| c.is_ascii_digit();
        let run = |s: &str| s.find(|c| !digit(c)).unwrap_or(s.len());
        let (x, y) = (run(a), run(b));
        let cmp = if x > 0 && y > 0 {
            let (m, n) = (
                a[..x].trim_start_matches('0'),
                b[..y].trim_start_matches('0'),
            );
            (a, b) = (&a[x..], &b[y..]);
            m.len().cmp(&n.len()).then_with(|| m.cmp(n))
        } else {
            let (mut m, mut n) = (a.chars(), b.chars());
            let cmp = m.next().cmp(&n.next());
            (a, b) = (m.as_str(), n.as_str());
            cmp
        };
        if cmp != Ordering::Equal {
            return cmp;
        }
    }
    a.len().cmp(&b.len())
}

fn text<'a>(j: &'a Value, key: &str) -> &'a str {
    j[key].as_str().unwrap_or_default()
}
fn num(j: &Value, key: &str) -> f64 {
    j[key].as_f64().unwrap_or_default().max(0.)
}
fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

fn bytes(mut value: f64) -> String {
    value = value.trunc();
    if value < 1024. {
        return format!("{value} B");
    }
    for unit in ["KB", "MB", "GB", "TB", "PB"] {
        value /= 1024.;
        if value < 1024. || unit == "PB" {
            return format!("{value:.1} {unit}");
        }
    }
    unreachable!()
}

fn span(s: &str) -> Option<f64> {
    let (h, rest) = s.split_once(':')?;
    let (m, sec) = rest.split_once(':')?;
    let (d, h) = h.split_once('.').unwrap_or(("0", h));
    Some(
        d.parse::<u32>().ok()? as f64 * 86400.
            + h.parse::<u8>().ok()? as f64 * 3600.
            + m.parse::<u8>().ok()? as f64 * 60.
            + sec.parse::<f64>().ok()?,
    )
}

fn duration(seconds: f64) -> String {
    let s = seconds as u64;
    if seconds <= 0. {
        String::new()
    } else if s >= 3600 {
        format!("{}h {}m", s / 3600, s / 60 % 60)
    } else if s >= 60 {
        format!("{}m {}s", s / 60, s % 60)
    } else {
        format!("{}s", s.max(1))
    }
}

// DateTimeOffset from System.Text.Json. Use the transmitted offset for display,
// and UTC for comparisons and elapsed seeding time.
fn timestamp(s: &str) -> Option<f64> {
    let part = |a, b| s.get(a..b)?.parse::<i64>().ok();
    let y = part(0, 4)?;
    let month = part(5, 7)?;
    let before = |year: i64| {
        let n = year - 1;
        n * 365 + n / 4 - n / 100 + n / 400
    };
    let mut days = before(y) - before(1970) + part(8, 10)? - 1;
    days += [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334]
        .get(usize::try_from(month - 1).ok()?)?;
    if month > 2 && before(y + 1) - before(y) == 366 {
        days += 1;
    }
    let rest = s.get(17..)?;
    let end = rest.find(['Z', '+', '-']).unwrap_or(rest.len());
    let offset = match rest.as_bytes().get(end) {
        Some(sign @ (b'+' | b'-')) => {
            let minutes = part(18 + end, 20 + end)? * 60 + part(21 + end, 23 + end)?;
            if *sign == b'-' { -minutes } else { minutes }
        }
        _ => 0,
    };
    Some(
        ((days * 1440 + part(11, 13)? * 60 + part(14, 16)? - offset) * 60) as f64
            + rest[..end].parse::<f64>().ok()?,
    )
}

fn moment(s: &str) -> Option<String> {
    let months = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let month = months.get(s.get(5..7)?.parse::<usize>().ok()?.checked_sub(1)?)?;
    Some(format!(
        "{month} {} {} {}",
        s.get(8..10)?,
        s.get(11..19)?,
        s.get(..4)?
    ))
}

fn redact(s: &str) -> String {
    s.split_whitespace()
        .map(|word| {
            if word.contains("://") || word.to_ascii_lowercase().contains("magnet:") {
                "[link]"
            } else {
                word
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn has_metadata(t: &Value) -> bool {
    t["hasMetadata"]
        .as_bool()
        .unwrap_or_else(|| num(t, "fileCount") > 0.)
}

struct Job<'a> {
    j: &'a Value,
    list: &'a List,
    time: f64,
}
impl Job<'_> {
    fn state(&self) -> &str {
        text(self.j, "state")
    }
    fn active(&self) -> bool {
        matches!(self.state(), "connecting" | "downloading" | "verifying")
    }
    fn seeding(&self) -> bool {
        self.state() == "completed" && self.j["torrent"]["seeding"] == true
    }
    fn waiting(&self) -> bool {
        matches!(self.state(), "connecting" | "downloading" | "retryWaiting")
            && !text(self.j, "waitingForHost").trim().is_empty()
    }
    fn http_code(&self) -> Option<u64> {
        let f = &self.j["failure"];
        f["httpStatus"].as_u64().filter(|c| (100..600).contains(c))
    }
    fn archive_label(&self) -> &str {
        let j = self.j;
        let a = &j["archive"];
        if j["needsPassword"] == true
            || a["needsPassword"] == true
            || matches!(text(a, "failureKind"), "passwordRequired" | "wrongPassword")
        {
            return "Password needed";
        }
        if let Some(s) = self.list.extraction.get(text(j, "id")) {
            return s;
        }
        if !text(j, "archiveText").is_empty() {
            return text(j, "archiveText");
        }
        match text(a, "state") {
            "downloaded" => "Not extracted",
            "completed" => "Extracted",
            "waiting" if text(a, "stateText").is_empty() => "Queued",
            "extracting" if text(a, "stateText").is_empty() => "Extracting",
            _ => text(a, "stateText"),
        }
    }

    fn action(&self) -> Option<(&'static str, &'static str)> {
        let j = self.j;
        if self.state() == "failed"
            && !j["torrent"].is_object()
            && j["isRemote"] != true
            && !text(j, "url").starts_with("remote://")
            && (matches!(self.http_code(), Some(401 | 403 | 404 | 410))
                || matches!(
                    text(&j["failure"], "kind"),
                    "expiredUrl" | "forbidden" | "notFound" | "unauthorized"
                ))
        {
            return Some(("refreshUrl", "Refresh URL"));
        }
        if self.state() != "completed" || j["fileRemovedAfterExtraction"] == true {
            return None;
        }
        match self.archive_label() {
            "Password needed" | "Password required" | "Wrong password" => {
                Some(("password", "Enter password"))
            }
            "Not extracted" | "Not extracted yet"
                if !["missingVolumes", "downloadingVolumes", "failedVolumes"]
                    .iter()
                    .any(|key| j["archive"][*key].as_array().is_some_and(|v| !v.is_empty())) =>
            {
                Some(("extract", "Extract"))
            }
            _ => None,
        }
    }

    fn status(&self) -> String {
        let j = self.j;
        let t = &j["torrent"];
        if t.is_object() {
            if t["awaitingFileChoice"] == true {
                return "Choose files to download".into();
            }
            if self.state() == "paused" && j["failure"]["kind"] == "diskFull" {
                return "Stopped · The disk is full".into();
            }
            if self.seeding() {
                return format!("Seeding · {:.2}x", num(t, "ratio"));
            }
            if self.state() == "completed" && t["repairing"] == true {
                return "Repairing".into();
            }
            let pct = self.progress() * 100.;
            if self.active() && (t["checking"] == true || self.state() == "verifying") {
                return if pct > 0. {
                    format!("Checking · {pct:.0}%")
                } else {
                    "Checking".into()
                };
            }
            if self.state() == "paused" && pct > 0. {
                return format!("Stopped · {pct:.0}%");
            }
            if self.active() {
                let what = if has_metadata(t) {
                    "Downloading"
                } else {
                    "Getting file list"
                };
                let n = num(t, "peers");
                return format!("{what} · {n} peer{}", if n == 1. { "" } else { "s" });
            }
        }
        if !j["queueRetryAt"].is_null() {
            return "Queue retry scheduled".into();
        }
        if self.waiting() {
            return format!("Waiting for a connection to {}", text(j, "waitingForHost"));
        }
        if self.state() == "failed"
            && let Some(code) = self.http_code()
        {
            return format!("Failed (HTTP {code})");
        }
        match self.state() {
            "queued" if text(j, "startMode").eq_ignore_ascii_case("later") => "Not started",
            "queued" => "Queued",
            "connecting" => "Connecting",
            "downloading" if j["isRemote"] == true || text(j, "url").starts_with("remote://") => {
                "Downloading locally"
            }
            "downloading" => "Downloading",
            "retryWaiting" => "Retrying",
            "verifying" => "Verifying",
            "paused" => "Stopped",
            "completed" => "Completed",
            "failed" => "Failed",
            "cancelled" => "Cancelled",
            other => other,
        }
        .into()
    }

    fn description(&self) -> String {
        let j = self.j;
        let t = &j["torrent"];
        let mut note = if self.waiting() {
            String::new()
        } else {
            redact(text(j, "statusNote"))
        };
        let reason = text(&j["failure"], "message").trim();
        if self.state() == "failed"
            && !reason.is_empty()
            && !self
                .http_code()
                .is_some_and(|code| reason == format!("HTTP {code}"))
        {
            note = format!("Failed: {} {note}", redact(reason))
                .trim_end()
                .to_owned();
        }
        if note.is_empty() && j["fileRemovedAfterExtraction"] == true {
            note = "Archive removed after extraction".into();
        }
        let mut own = text(j, "description").to_owned();
        if own.trim().is_empty() && t.is_object() {
            let total = num(t, "fileCount");
            let wanted = t["wantedCount"].as_f64().unwrap_or(total);
            own = if !has_metadata(t) {
                "File list not known yet".into()
            } else {
                let prefix = if wanted < total {
                    format!("{wanted} of ")
                } else {
                    String::new()
                };
                format!("{prefix}{total} file{}", if total == 1. { "" } else { "s" })
            };
        } else if j["description"].is_null() {
            // Only the page's site belongs in the compact list. Never expose credentials or query tokens.
            if let Some((_, url)) = text(j, "pageUrl").split_once("://") {
                own = url
                    .split(['/', '?', '#', '\\'])
                    .next()
                    .unwrap_or_default()
                    .rsplit('@')
                    .next()
                    .unwrap_or_default()
                    .to_owned();
            }
        }
        if note.is_empty() {
            own
        } else if own.is_empty() {
            note
        } else {
            format!("{note} · {own}")
        }
    }

    fn goal(&self) -> (f64, f64) {
        let t = &self.j["torrent"];
        let v = num(t, "seedGoalValue");
        match text(t, "seedGoal") {
            "ratio" => (v, 0.),
            "hours" => (0., v),
            "never" => (0., 0.),
            _ => (self.list.seed_ratio, self.list.seed_hours),
        }
    }

    fn elapsed(&self) -> Option<f64> {
        Some((self.time - timestamp(text(&self.j["torrent"], "seedingSince"))?).max(0.))
    }

    fn eta(&self) -> Option<f64> {
        if !self.seeding() {
            return span(text(self.j, "estimatedRemaining"));
        }
        let t = &self.j["torrent"];
        let (ratio, hours) = self.goal();
        let mut left = f64::INFINITY;
        if hours > 0.
            && let Some(s) = self.elapsed()
        {
            left = hours * 3600. - s;
        }
        if ratio > 0. && num(t, "wantedBytes") > 0. {
            let missing = ratio * num(t, "wantedBytes") - num(t, "uploaded");
            if missing <= 0. {
                left = 0.;
            } else if num(t, "uploadRate") >= 1. {
                left = left.min((missing / num(t, "uploadRate")).ceil());
            }
        }
        left.is_finite().then_some(left)
    }

    fn progress(&self) -> f64 {
        let j = self.j;
        if self.seeding() {
            let (ratio, hours) = self.goal();
            let mut fraction: f64 = 0.;
            if ratio > 0. {
                fraction = num(&j["torrent"], "ratio") / ratio;
            }
            if hours > 0. {
                fraction = fraction.max(self.elapsed().unwrap_or_default() / (hours * 3600.));
            }
            return fraction.min(1.);
        }
        let total = num(j, "totalBytes");
        j["progress"]
            .as_f64()
            .unwrap_or_else(|| {
                if total > 0. {
                    num(j, "receivedBytes") / total
                } else {
                    0.
                }
            })
            .clamp(0., 1.)
    }

    fn last_try(&self) -> &str {
        self.j["completedAt"]
            .as_str()
            .unwrap_or_else(|| text(self.j, "updatedAt"))
    }

    fn number(&self, key: &str) -> Option<f64> {
        let j = self.j;
        let t = &j["torrent"];
        let value = match key {
            "q" if j["isQueued"] == true => num(j, "queueId") + 1.,
            "size" if num(j, "totalBytes") > 0. => num(j, "totalBytes"),
            "size" => num(j, "receivedBytes"),
            "rate" if self.seeding() => num(t, "uploadRate"),
            "rate" if self.state() == "completed" && t["repairing"] == true => {
                num(t, "repairDownloadRate")
            }
            "rate" => num(j, "bytesPerSecond"),
            "eta" => self.eta()?,
            "lastTry" => return timestamp(self.last_try()),
            _ if !t.is_object() => return None,
            "seeds" | "peers" if !self.active() && !self.seeding() => return None,
            "seeds" | "ratio" | "uploaded" => return Some(num(t, key)),
            "peers" => return Some((num(t, "peers") - num(t, "seeds")).max(0.)),
            "up" => num(t, "uploadRate"),
            "seedTime" if self.seeding() => self.elapsed()?,
            _ => return None,
        };
        (value > 0. && (!matches!(key, "up" | "rate") || value >= 1.)).then_some(value)
    }

    fn cell(&self, key: &str) -> String {
        match key {
            "name" => return text(self.j, "fileName").into(),
            "desc" => return self.description(),
            "status" => return self.status(),
            "ext" => return self.archive_label().to_owned(),
            "lastTry" => return moment(self.last_try()).unwrap_or_default(),
            "seedGoal" if self.j["torrent"].is_object() => {
                if self.j["torrent"]["seedGoal"] == "never" {
                    return "Don't seed".into();
                }
                let (r, h) = self.goal();
                let mut goals = vec![];
                if r > 0. {
                    goals.push(format!("Ratio {r:.2}"));
                }
                if h > 0. {
                    goals.push(format!("{h} hour{}", if h == 1. { "" } else { "s" }));
                }
                return goals.join(" or ");
            }
            _ => {}
        }
        let Some(n) = self.number(key) else {
            return String::new();
        };
        match key {
            "size" | "uploaded" => bytes(n),
            "rate" if self.seeding() => format!("{}/s up", bytes(n)),
            "up" | "rate" => format!("{}/s", bytes(n)),
            "ratio" => format!("{n:.2}"),
            "eta" | "seedTime" => duration(n),
            _ => n.to_string(),
        }
    }
}

fn provider_height(count: usize, has_jobs: bool) -> f32 {
    count as f32 * ROW + if count > 0 && has_jobs { 4. } else { 0. }
}

/// RemoteJobDto has no local speed or total. A caller may join `size` from
/// remote.item.result.items by (provider, kind, itemId).
fn provider_cell(j: &Value, key: &str) -> String {
    let provider = match text(j, "providerName") {
        "" if text(j, "provider").eq_ignore_ascii_case("torbox") => "TorBox",
        "" => text(j, "provider"),
        s => s,
    };
    match key {
        "name" => ["name", "displayHost"]
            .iter()
            .map(|key| text(j, key))
            .find(|s| !s.trim().is_empty())
            .map(redact)
            .unwrap_or_else(|| {
                format!(
                    "{} on {provider}",
                    match text(j, "kind") {
                        "torrents" => "Torrent",
                        "usenet" => "Usenet item",
                        _ => "Link",
                    }
                )
            }),
        "size" if num(j, "size") > 0. => bytes(num(j, "size")),
        "lastTry" => moment(text(j, "updatedAt")).unwrap_or_default(),
        "status" => match text(j, "state") {
            "failed" if j["failureKind"] == "linkPasswordRequired" => {
                "Needs the link's password".into()
            }
            "failed" => format!("Failed on {provider}"),
            "blocked" => format!("{provider} account busy"),
            "awaitingSelection" => "Choose files".into(),
            "intended" if j["heldForApproval"] == true => "Copied link".into(),
            "intended" if j["approvalNeeded"] == true => "Not started".into(),
            "intended" if j["cached"] == true => format!("Cached on {provider}"),
            "intended" | "submissionUnknown" => format!("Checking {provider}."),
            "submitting" => format!("Adding to {provider}."),
            "waiting" => match text(j, "stage") {
                "processing" => format!("Processing on {provider}"),
                "stalled" => format!("Stalled on {provider}"),
                "ready" => "Ready to download".into(),
                _ => format!("Waiting for {provider}"),
            },
            _ => redact(text(j, "status")),
        },
        "desc" => {
            let msg = text(j, "failureMessage");
            if !msg.is_empty() {
                return redact(msg);
            }
            let detail = text(j, "status");
            if !detail.is_empty() && detail != provider_cell(j, "status") {
                return redact(detail);
            }
            if let Some(note) = j["notes"]
                .as_array()
                .and_then(|a| a.iter().find_map(Value::as_str))
            {
                return redact(note);
            }
            if j["state"] == "waiting" {
                let mut parts = vec![];
                let f = num(j, "progress");
                if f > 0. && f < 1. {
                    parts.push(format!("{:.0}%", f * 100.));
                }
                if num(j, "speedBytesPerSecond") > 0. {
                    parts.push(format!("{}/s", bytes(num(j, "speedBytesPerSecond"))));
                }
                if num(j, "etaSeconds") > 0. {
                    parts.push(format!("about {} left", duration(num(j, "etaSeconds"))));
                }
                if !parts.is_empty() {
                    return format!("{provider} reports {}", parts.join(", "));
                }
            }
            String::new()
        }
        _ => String::new(),
    }
}

fn visible_rows(offset: f32, height: f32, count: usize) -> std::ops::Range<usize> {
    ((offset / ROW).floor() as usize).min(count)
        ..(((offset + height) / ROW).ceil() as usize).min(count)
}

pub fn draw(
    p: &mut Painter<'_>,
    bounds: Rect,
    list: &mut List,
    jobs: &[Value],
    dark: bool,
    hit: &mut dyn FnMut(Rect, &str),
) {
    let color = |d, l| rgb(if dark { d } else { l });
    let muted = color(0xa3a3a3, 0x5c5c5c);
    let ink = color(0xe6e6e6, 0x1b1b1b);
    let line = color(0x383838, 0xdcdcdc);
    let accent = color(0x4aa3f0, 0x1f6fc5);
    let purple = color(0xb180d7, 0x7c4dbd);
    let done = color(0x5dc879, 0x1b7130);
    if bounds.w <= 0. || bounds.h <= 0. {
        return;
    }
    let clip = p.clip(bounds);
    p.fill(bounds, color(0x181818, 0xffffff));
    let columns: Vec<_> = COLUMNS.iter().filter(|c| list.visible(c.key)).collect();
    let min_width = columns.iter().map(|c| c.width).sum::<f32>();
    let count = list.provider_rows().count();
    let prefix = provider_height(count, !jobs.is_empty());
    let height = prefix + jobs.len() as f32 * ROW;
    let mut view = Rect::new(
        bounds.x,
        bounds.y + HEADER,
        bounds.w,
        (bounds.h - HEADER).max(0.),
    );
    if height > view.h || (min_width > view.w && height > view.h - TRACK) {
        view.w = (view.w - TRACK).max(0.);
    }
    if min_width > view.w {
        view.h = (view.h - TRACK).max(0.);
    }
    list.viewport = view;
    list.max_x = (min_width - view.w).max(0.);
    list.max_y = (height - view.h).max(0.);
    list.scroll(0., 0.);
    let mut x = view.x + 0.5 - list.scroll_x;
    let header = Rect::new(bounds.x, bounds.y, view.w, HEADER.min(bounds.h));
    p.fill(
        Rect {
            w: bounds.w,
            ..header
        },
        color(0x202020, 0xf3f3f3),
    );
    let hclip = p.clip(header);
    let mut visible = vec![];
    for col in columns {
        let w = col.width
            + if col.key == "name" {
                (view.w - min_width - 1.).max(0.)
            } else {
                0.
            };
        let r = Rect::new(x, bounds.y, w, HEADER);
        x += w;
        if r.right() <= view.x || r.x >= view.right() {
            continue;
        }
        visible.push((col, r));
        if col.key == "icon" {
            continue;
        }
        let left = r.x.max(view.x);
        hit(
            Rect::new(left, r.y, r.right().min(view.right()) - left, header.h),
            &format!("sort:{}", col.key),
        );
        let sorted = list.sort == Some(col.key);
        let width = w - 16. - if sorted && w > 40. { 12. } else { 0. };
        let dx = if col.right {
            (width - p.measure(Face::Semibold, 12., col.header)).max(0.)
        } else {
            0.
        };
        p.text(
            Face::Semibold,
            12.,
            r.x + 8. + dx,
            r.cy(),
            col.header,
            if sorted { accent } else { muted },
            width,
        );
        if sorted {
            let path = if list.descending {
                "M3 6L8 11L13 6"
            } else {
                "M3 10L8 5L13 10"
            };
            p.icon(path, 10., r.right() - 9., r.cy(), accent);
        }
    }
    p.restore(hclip);
    if view.h > 0. && view.w > 0. {
        let body = p.clip(view);
        let time = now();
        let order = list.order(jobs, time);
        let mut layouts = RichLayouts::new();
        let range = visible_rows(list.scroll_y, view.h, count);
        let side = list
            .provider_rows()
            .enumerate()
            .skip(range.start)
            .take(range.len())
            .map(|(i, j)| (j, i as f32 * ROW, true));
        let local = visible_rows(list.scroll_y - prefix, view.h, jobs.len())
            .map(|i| (&jobs[order.at(i)], prefix + i as f32 * ROW, false));
        if count > 0 && !jobs.is_empty() {
            p.fill_a(
                Rect::new(view.x, view.y + prefix - 4. - list.scroll_y, view.w, 4.),
                line,
                0.6,
            );
        }
        for (j, offset, is_side) in side.chain(local) {
            let id = text(j, "id");
            let row = Job { j, list, time };
            let tor = j["torrent"].is_object();
            let y = view.y + offset - list.scroll_y;
            let r = Rect::new(view.x, y, view.w, ROW);
            let top = y.max(view.y);
            let kind = if is_side { "provider" } else { "row" };
            hit(
                Rect::new(view.x, top, view.w, r.bottom().min(view.bottom()) - top),
                &format!("{kind}:{id}"),
            );
            let background = Rect {
                y: y + 1.,
                h: ROW - 1.,
                ..r
            };
            if !is_side && list.selected.contains(id) {
                p.fill(background, color(0x333a48, 0xdce7f6));
            } else if list.hover.as_deref() == Some(id) {
                p.fill_a(background, color(0xffffff, 0), 0.04);
            }
            p.fill_a(
                Rect::new(view.x, r.bottom(), view.w, 1.),
                rgb(0x808080),
                0.07,
            );
            let action = if is_side { None } else { row.action() };
            for (col, cell) in &visible {
                let mut cy = r.cy();
                let mut left = cell.x + 8.;
                let mut width = cell.w - 16.;
                let key = col.key;
                if key == "icon" {
                    if is_side {
                        p.icon(
                            "M4 12H12A3 3 0 0 0 12 6A4.5 4.5 0 0 0 3.5 7A2.5 2.5 0 0 0 4 12Z",
                            15.,
                            cell.cx(),
                            cy,
                            accent,
                        );
                    } else if tor {
                        p.icon("M2 5H14L11 2M14 11H2L5 14", 15., cell.cx(), cy, purple);
                    } else {
                        p.icon(
                            "M3 1.5H9L13 5.5V14.5H3ZM9 1.5V5.5H13M5.5 8H10.5M5.5 11H9",
                            15.,
                            cell.cx(),
                            cy,
                            muted,
                        );
                    }
                    continue;
                }
                let mut label = if is_side {
                    provider_cell(j, key)
                } else {
                    row.cell(key)
                };
                if is_side && key == "name" {
                    let name = p.elide(Face::Ui, 12., &label, width);
                    let spans = [Span::new(0..name.len(), RunStyle::default().italic())];
                    let block =
                        BlockText::new(&name, BlockStyle::new(12., ink, accent)).spans(&spans);
                    let layout = layouts.layout(
                        &mut *p.gfx,
                        offset as u64,
                        0,
                        f32::INFINITY,
                        p.scale,
                        &block,
                    );
                    let clip = p.clip(Rect::new(left, y, width, ROW));
                    draw_text(p, &layout, left, cy - layout.height() / 2.);
                    p.restore(clip);
                    continue;
                }
                let c = match key {
                    "name" | "size" | "rate" | "up" => ink,
                    "status" if is_side && row.state() != "failed" => color(0xe0a93e, 0x8a5a00),
                    "status" => {
                        let f = if is_side { 0. } else { row.progress() };
                        if f > 0. && (f < 1. || row.seeding()) {
                            let bar = Rect::new(
                                left,
                                y + if action.is_some() { 24. } else { 22. },
                                width,
                                5.,
                            );
                            p.rbox(bar, 2.5, line);
                            let fill = if row.seeding() {
                                done
                            } else if tor {
                                purple
                            } else {
                                accent
                            };
                            p.rbox(
                                Rect {
                                    w: (width * f as f32).max(1.),
                                    ..bar
                                },
                                2.5,
                                fill,
                            );
                            cy -= 3.5;
                            if label == "Downloading" {
                                label = format!("Downloading {:.1}%", f * 100.);
                            }
                        }
                        match row.state() {
                            "connecting" | "downloading" | "verifying" | "assembling" => {
                                color(0x6db3f2, 0x1b65b4)
                            }
                            "completed" => done,
                            "failed" => color(0xf58b8b, 0xb3261e),
                            _ => muted,
                        }
                    }
                    "ext" if label == "Password needed" => color(0xe0a93e, 0x8a5a00),
                    _ => muted,
                };
                if let Some((action, title)) = action
                    && (key == "status" || key == "ext" && action == "password")
                {
                    let lock = key == "ext";
                    let w = if lock {
                        27.
                    } else {
                        p.measure(Face::Ui, 11., title) + 16.
                    };
                    width = (width - w - 6.).max(0.);
                    let x = left + p.measure(Face::Ui, 12., &label).min(width) + 6.;
                    let button = Rect::new(x, cy - 10., w, 20.);
                    p.frame(button, 4., color(0x292929, 0xffffff), line);
                    if lock {
                        p.icon(
                            "M3 7H13V14H3ZM5 7V5A3 3 0 0 1 11 5V7M8 10V11",
                            13.,
                            button.cx(),
                            cy,
                            ink,
                        );
                    } else {
                        p.text_center(Face::Ui, 11., button, title, ink);
                    }
                    let x = x.max(view.x);
                    let y = button.y.max(view.y);
                    let w = button.right().min(view.right()) - x;
                    let h = button.bottom().min(view.bottom()) - y;
                    if w > 0. && h > 0. {
                        hit(Rect::new(x, y, w, h), &format!("{action}:{id}"));
                    }
                }
                if label.is_empty() {
                    continue;
                }
                if col.right || key == "q" {
                    let gap = (width - p.measure(Face::Ui, 12., &label)).max(0.);
                    left += if col.right { gap } else { gap / 2. };
                }
                p.text(Face::Ui, 12., left, cy, &label, c, width);
            }
        }
        p.restore(body);
        p.fill(Rect::new(bounds.x, view.y, bounds.w, 1.), line);
        for horizontal in [false, true] {
            let (length, max, pos, before, after) = if horizontal {
                (view.w, list.max_x, list.scroll_x, "list:left", "list:right")
            } else {
                (view.h, list.max_y, list.scroll_y, "list:up", "list:down")
            };
            if max <= 0. {
                continue;
            }
            let rect = |start, len| {
                if horizontal {
                    Rect::new(view.x + start, view.bottom(), len, TRACK)
                } else {
                    Rect::new(view.right(), view.y + start, TRACK, len)
                }
            };
            let thumb = thumb_length(length, max);
            let start = (length - thumb) * pos / max;
            if start > 0. {
                hit(rect(0., start), before);
            }
            if start + thumb < length {
                hit(rect(start + thumb, length - start - thumb), after);
            }
            hit(
                rect(start, thumb),
                if horizontal {
                    "list:thumb-x"
                } else {
                    "list:thumb-y"
                },
            );
            p.rbox_a(rect(start, thumb).inset(3.), 2., muted, 0.75);
        }
    }
    p.restore(clip);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn partial_rows_and_large_scroll() {
        assert_eq!(visible_rows(31_000_001., 62., 2_000_000).start, 1_000_000);
        assert_eq!(visible_rows(30., 62., 20), 0..3);
        assert_eq!(visible_rows(31., 62., 2), 1..2);
    }

    #[test]
    fn pinned_rows_do_not_enter_local_sort_or_selection() {
        let mut list = List {
            provider: vec![
                json!({"id":"r1","provider":"torbox","state":"waiting","stage":"queued","status":"In queue","speedBytesPerSecond":999}),
                json!({"id":"r2","provider":"torbox","state":"localStarted"}),
                json!({"id":"r3","provider":"torbox","state":"waiting"}),
                json!({"id":"r4","provider":"torbox","state":"removed"}),
            ],
            ..Default::default()
        };
        let jobs = [
            json!({"id":"a","totalBytes":300}),
            json!({"id":"b","totalBytes":100}),
        ];
        list.activate("sort:size", &jobs, false, false);
        list.select_all(&jobs);
        assert_eq!(list.selected.len(), 2);
        assert_eq!(list.order(&jobs, 0.).0.unwrap(), [1, 0]);
        let rows: Vec<_> = list.provider_rows().collect();
        assert_eq!(
            rows.iter().map(|j| text(j, "id")).collect::<Vec<_>>(),
            ["r1", "r3"]
        );
        assert_eq!(provider_cell(rows[0], "status"), "Waiting for TorBox");
        assert_eq!(provider_cell(rows[0], "desc"), "In queue");
        assert_eq!(provider_cell(rows[0], "rate"), "");
        assert_eq!(provider_height(rows.len(), true), 66.);
        assert_eq!(provider_height(rows.len(), false), 62.);
        assert_eq!(visible_rows(-66., 60., 2), 0..0);
        assert_eq!(visible_rows(-66., 67., 2), 0..1);
    }

    #[test]
    fn actions_follow_failure_and_archive_metadata() {
        let list = List::default();
        let mut j = json!({"state":"failed","failure":{"kind":"http","httpStatus":403,"message":"HTTP 403"},"description":"Signed URL expired"});
        let row = Job {
            j: &j,
            list: &list,
            time: 0.,
        };
        assert_eq!(row.status(), "Failed (HTTP 403)");
        assert_eq!(row.description(), "Signed URL expired");
        assert_eq!(row.action().unwrap().0, "refreshUrl");
        j["isRemote"] = json!(true);
        assert_eq!(
            (Job {
                j: &j,
                list: &list,
                time: 0.
            })
            .action(),
            None
        );
        let mut j = json!({"state":"completed","archive":{"state":"failed","needsPassword":true}});
        assert_eq!(
            (Job {
                j: &j,
                list: &list,
                time: 0.
            })
            .action()
            .unwrap()
            .0,
            "password"
        );
        j["archive"] = json!({"state":"downloaded"});
        assert_eq!(
            (Job {
                j: &j,
                list: &list,
                time: 0.
            })
            .action()
            .unwrap()
            .0,
            "extract"
        );
        j["archive"]["missingVolumes"] = json!(["part2.rar"]);
        assert_eq!(
            (Job {
                j: &j,
                list: &list,
                time: 0.
            })
            .action(),
            None
        );
    }

    #[test]
    fn torrent_check_and_metadata_are_distinct() {
        let list = List::default();
        let mut j = json!({"state":"verifying","progress":0.38,"torrent":{"checking":true}});
        assert_eq!(
            (Job {
                j: &j,
                list: &list,
                time: 0.
            })
            .status(),
            "Checking · 38%"
        );
        j["state"] = json!("downloading");
        j["torrent"] = json!({"fileCount":9,"peers":7});
        assert_eq!(
            (Job {
                j: &j,
                list: &list,
                time: 0.
            })
            .status(),
            "Downloading · 7 peers"
        );
        j["torrent"]["hasMetadata"] = json!(false);
        assert_eq!(
            (Job {
                j: &j,
                list: &list,
                time: 0.
            })
            .status(),
            "Getting file list · 7 peers"
        );
    }

    #[test]
    fn sorted_range_uses_ids_and_blanks_stay_last() {
        let jobs = [
            json!({"id":"a","fileName":"part10","totalBytes":20}),
            json!({"id":"b","fileName":"part1"}),
            json!({"id":"c","fileName":"part2","totalBytes":100}),
        ];
        let mut list = List::default();
        list.activate("sort:name", &jobs, false, false);
        list.activate("row:b", &jobs, false, false);
        list.activate("row:c", &jobs, false, true);
        assert_eq!(list.selected, HashSet::from(["b".into(), "c".into()]));
        list.activate("sort:size", &jobs, false, false);
        assert_eq!(list.order(&jobs, 0.).0.unwrap(), [0, 2, 1]);
        list.activate("sort:size", &jobs, false, false);
        assert_eq!(list.order(&jobs, 0.).0.unwrap(), [2, 0, 1]);
        list.reconcile(&jobs[..2]);
        assert_eq!(list.selected, HashSet::from(["b".into()]));
        assert!(list.focus.is_none());
    }

    #[test]
    fn snapshot_status_and_nullable_sizes() {
        let list = List::default();
        let j =
            json!({"state":"queued","startMode":"later","receivedBytes":1536,"totalBytes":null});
        let row = Job {
            j: &j,
            list: &list,
            time: 0.,
        };
        assert_eq!(row.status(), "Not started");
        assert_eq!(row.cell("size"), "1.5 KB");
        assert_eq!(row.progress(), 0.);
        let j = json!({"state":"downloading","waitingForHost":"example.org","receivedBytes":1,"totalBytes":4,"estimatedRemaining":"1.02:03:04.5000000"});
        let row = Job {
            j: &j,
            list: &list,
            time: 0.,
        };
        assert_eq!(row.status(), "Waiting for a connection to example.org");
        assert_eq!(row.progress(), 0.25);
        assert_eq!(row.cell("eta"), "26h 3m");
    }

    #[test]
    fn seeding_uses_first_goal_and_excludes_seeds_from_peer_count() {
        let list = List {
            seed_ratio: 2.,
            seed_hours: 2.,
            ..Default::default()
        };
        let j = json!({"state":"completed","torrent":{"seeding":true,"ratio":1.5,"uploaded":1500,"wantedBytes":1000,
            "uploadRate":10,"peers":8,"seeds":3,"seedingSince":"2024-03-01T01:00:00.0000000+01:00"}});
        let row = Job {
            j: &j,
            list: &list,
            time: timestamp("2024-03-01T01:00:00Z").unwrap(),
        };
        assert_eq!(row.cell("peers"), "5");
        assert_eq!(row.cell("rate"), "10 B/s up");
        assert_eq!(row.cell("seedTime"), "1h 0m");
        assert_eq!(row.cell("eta"), "50s");
        assert_eq!(row.progress(), 0.75);
    }
}
