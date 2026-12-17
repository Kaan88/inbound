//! Alternative B downloads grid. Row hits and selections use Host IDs, never viewport indices.
use mdshared_ui::gfx::{Face, Painter, Rect, rgb};
use mdshared_ui::richtext::block::{BlockStyle, BlockText, RichLayouts, RunStyle, Span, draw_text};
use serde_json::Value;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) mod group;
mod layout;
mod marquee;
mod provider_layout;
pub(crate) mod quick;
mod scroll;
mod torrent;
pub use provider_layout::ProviderLayout;
pub(crate) use quick::quick_action;

pub const HEADER: f32 = 28.;
pub const ROW: f32 = 36.;
const ROW_TEXT_FACE: Face = Face::Ui;
const ROW_TEXT_SIZE: f32 = 12.;
const TRACK: f32 = 14.;
pub(crate) const GRIP_HALF_WIDTH: f32 = 5.;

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
    col("name", "File name", 192., false),
    col("size", "Size", 78., true),
    col("status", "Status", 206., false),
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
    col("rate", "Speed", 90., true),
    col("q", "Queue", 106., false),
    col("lastTry", "Last Try Date", 116., false),
    col("desc", "Description", 210., false),
];

const COMPACT: &[&str] = &["icon", "name", "size", "status", "eta", "rate", "q"];
// COMPACT (780) + Description (210) + 1 DIP edge + vertical scrollbar track (14):
// shows Description by default at wide desktop widths (e.g. 1600 DIP with Inspector)
// without overflowing when a vertical scrollbar appears, while keeping narrower layouts compact.
const WIDE_DESC_WIDTH: f32 = 991. + TRACK;
const WAITING: &[&str] = &["icon", "name", "size", "status", "eta", "rate", "desc"];
const TORRENT: &[&str] = &[
    "icon", "name", "size", "status", "seeds", "peers", "up", "ratio", "eta", "rate",
];

#[derive(Default)]
pub struct List {
    pub dense: bool,
    pub quick_enabled: bool,
    pub quick_folder: bool,
    pub archive_actions: bool,
    pub quick_queue_jobs: HashSet<String>,
    pub quick_float: bool,
    pub(crate) queue_names: HashMap<i64, String>,
    pub(crate) stale_remote: bool,
    pub selected: HashSet<String>,
    /// DownloadGroupDto snapshots. Group IDs never enter `selected` or `focus`.
    pub groups: Vec<Value>,
    pub package: Option<String>,
    expanded: HashSet<String>,
    selected_groups: HashSet<String>,
    group_focus: Option<String>,
    filtered_summaries: HashMap<String, Value>,
    pub focus: Option<String>,
    pub hover: Option<String>,
    pub scroll_x: f32,
    file_drag_columns: Vec<(f32, f32)>,
    highlighted_files: HashSet<String>,
    pub scroll_y: f32,
    pub sort: Option<&'static str>,
    pub descending: bool,
    pub torrents: bool,
    pub provider_view: bool,
    sort_view: usize,
    sorts: [(Option<&'static str>, bool); 3],
    inline: torrent::Inline,
    /// Joined from the archive-set snapshot, keyed by job ID.
    pub extraction: HashMap<String, String>,
    pub show_extraction: bool,
    /// Current view's remote.listResult.jobs, in provider order, separate from jobs.snapshot.
    /// Filter these on view/search changes. The list excludes removed and localStarted.
    pub provider: Vec<Value>,
    pub provider_selected: HashSet<String>,
    pub contrast: Option<mdshared_ui::tokens::SystemColors>,
    /// SettingsDto.torrentSeedRatio and torrentSeedHours.
    pub seed_ratio: f64,
    pub seed_hours: f64,
    anchor: Option<String>,
    toggles: [HashSet<&'static str>; 3],
    desc_override: Option<bool>,
    widths: [HashMap<&'static str, f32>; 3],
    marquee: Option<marquee::Marquee>,
    scrollbar_widths: scroll::Widths,
    bounds_width: f32,
    viewport: Rect,
    max_x: f32,
    max_y: f32,
}

impl List {
    pub(crate) fn file_drag_origin(&self, x: f32) -> bool {
        self.file_drag_columns.iter().any(|&(a, b)| x >= a && x < b)
    }
    pub fn row_height(&self) -> f32 {
        if self.dense { 31. } else { ROW }
    }

    fn provider_height(&self, count: usize, has_jobs: bool) -> f32 {
        count as f32 * self.row_height() + if count > 0 && has_jobs { 4. } else { 0. }
    }

    fn visible_rows(&self, offset: f32, height: f32, count: usize) -> std::ops::Range<usize> {
        let row = self.row_height();
        ((offset / row).floor() as usize).min(count)
            ..(((offset + height) / row).ceil() as usize).min(count)
    }

    fn view(&self) -> usize {
        if self.torrents {
            1
        } else if self.provider_view {
            2
        } else {
            0
        }
    }

    pub(super) fn auto_desc(&self) -> bool {
        self.view() == 0 && self.desc_override.is_none()
    }

    fn wide_desc_default(&self) -> bool {
        let width = if self.bounds_width > 0. {
            self.bounds_width
        } else {
            self.viewport.w
        };
        width >= WIDE_DESC_WIDTH
    }

    pub fn visible(&self, key: &str) -> bool {
        if key == "ext" && self.show_extraction {
            return true;
        }
        if key == "desc" && self.view() == 0 {
            return self
                .desc_override
                .unwrap_or_else(|| self.wide_desc_default());
        }
        let defaults = if self.torrents {
            TORRENT
        } else if self.provider_view {
            WAITING
        } else {
            COMPACT
        };
        defaults.contains(&key) ^ self.toggles[self.view()].contains(key)
    }

    pub fn toggle_column(&mut self, key: &str) {
        if let Some(c) = COLUMNS.iter().skip(2).find(|c| c.key == key) {
            let view = self.view();
            if view == 0 && c.key == "desc" {
                let show = !self.visible("desc");
                self.toggles[0].remove("desc");
                self.desc_override = Some(show);
            } else {
                let toggles = &mut self.toggles[view];
                if !toggles.remove(key) {
                    toggles.insert(c.key);
                }
            }
            self.check_sort();
        }
    }

    pub fn reset_columns(&mut self) {
        let view = self.view();
        self.toggles[view].clear();
        self.widths[view].clear();
        if view == 0 {
            self.desc_override = None;
        }
        self.check_sort();
        self.scroll_x = 0.;
    }

    /// Deltas in logical pixels; positive moves towards later rows / columns.
    pub fn scroll(&mut self, dx: f32, dy: f32) {
        self.scroll_x = (self.scroll_x + dx).clamp(0., self.max_x);
        self.scroll_y = (self.scroll_y + dy).clamp(0., self.max_y);
    }

    pub fn select_all(&mut self, jobs: &[Value]) {
        self.highlighted_files.clear();
        self.inline.projected = false;
        self.inline.focus = None;
        self.selected_groups = self
            .order(jobs, now())
            .packages
            .iter()
            .map(|p| p.id().to_owned())
            .collect();
        self.selected = jobs
            .iter()
            .filter_map(|j| j["id"].as_str().map(str::to_owned))
            .collect();
        self.update_package();
    }

    pub fn clear(&mut self) {
        self.highlighted_files.clear();
        self.inline.projected = false;
        self.inline.focus = None;
        self.end_marquee();
        self.focus = None;
        self.group_focus = None;
        self.anchor = None;
        self.package = None;
        self.selected_groups.clear();
        self.selected.clear();
    }

    pub(crate) fn expand_group(&mut self, id: &str) {
        self.expanded.insert(id.to_owned());
    }
    pub fn toggle_package(&mut self, id: &str) {
        let Some(group) = self.groups.iter().find(|g| g["id"] == id) else {
            return;
        };
        if !self.expanded.remove(id) {
            self.expanded.insert(id.to_owned());
            return;
        }
        // A collapsed child cannot remain an invisible command target.
        for child in member_ids(group) {
            if !self.selected_groups.contains(id) {
                self.selected.remove(child);
            }
            if self.focus.as_deref() == Some(child) {
                self.focus = None;
                self.group_focus = Some(id.to_owned());
            }
            if self.anchor.as_deref() == Some(child) {
                self.anchor = Some(format!("package:{id}"));
            }
        }
        self.update_package();
    }

    pub(crate) fn has_package_selection(&self) -> bool {
        self.package.is_some() || !self.selected_groups.is_empty()
    }

    pub(crate) fn selected_row_count(&self) -> usize {
        if self.selected_groups.is_empty() {
            return self.selected.len();
        }
        let mut remaining = self.selected.clone();
        let mut headers = 0;
        for group in &self.groups {
            if self.selected_groups.contains(text(group, "id")) {
                let before = remaining.len();
                for id in member_ids(group) {
                    remaining.remove(id);
                }
                headers += usize::from(remaining.len() < before);
            }
        }
        headers + remaining.len()
    }

    pub(crate) fn toolbar_queue<'a>(
        &self,
        jobs: &'a [Value],
        default: &'a Value,
    ) -> Option<&'a Value> {
        if self.selected.is_empty() || self.inline.projected {
            return Some(default);
        }
        let primary = self.focus.as_ref().filter(|id| self.selected.contains(*id));
        let group = self
            .group_focus
            .as_ref()
            .filter(|id| self.selected_groups.contains(*id))
            .or(self.package.as_ref());
        let first = || jobs.iter().find(|j| self.selected.contains(text(j, "id")));
        let fallback = if primary.is_none() && group.is_none() {
            first()
        } else {
            None
        };
        let package = group
            .and_then(|id| self.groups.iter().find(|g| g["id"] == id.as_str()))
            .or_else(|| {
                fallback.and_then(|j| {
                    self.groups.iter().find(|g| {
                        self.selected_groups.contains(text(g, "id"))
                            && member_ids(g).any(|id| j["id"] == id)
                    })
                })
            });
        if let Some(g) = package {
            // A filter may hide children with another queue. Inspect the full package.
            let ids: HashSet<_> = member_ids(g).collect();
            let mut children = jobs.iter().filter(|j| ids.contains(text(j, "id")));
            let Some(head) = children.next() else {
                return Some(default);
            };
            return Some(
                if head["isQueued"] == true
                    && children.all(|j| j["isQueued"] == true && j["queueId"] == head["queueId"])
                {
                    &head["queueId"]
                } else {
                    default
                },
            );
        }
        if group.is_some() {
            return None;
        }
        let job = primary
            .and_then(|id| jobs.iter().find(|j| j["id"] == id.as_str()))
            .or(fallback)?;
        // Detachment records the default at that moment; a later change of
        // default must not route Stop to a queue the job no longer belongs to.
        Some(if job["isQueued"] == false {
            default
        } else {
            &job["queueId"]
        })
    }

    fn update_package(&mut self) {
        self.package = self
            .selected_groups
            .iter()
            .next()
            .filter(|id| {
                self.selected_groups.len() == 1
                    && !self.selected.is_empty()
                    && self
                        .groups
                        .iter()
                        .find(|g| g["id"] == id.as_str())
                        .is_some_and(|g| {
                            member_ids(g)
                                .filter(|s| self.selected.contains(*s))
                                .collect::<HashSet<_>>()
                                .len()
                                == self.selected.len()
                        })
            })
            .cloned();
    }

    /// Use in a filtered view so even a single matching file can reveal its
    /// package. Keep full totals, but never add filtered-out IDs to selection.
    pub fn reconcile_filtered(&mut self, all: &[Value], jobs: &[Value]) {
        self.inline.retain(all);
        self.filtered_summaries.clear();
        if !self.groups.is_empty() {
            self.filtered_summaries = self
                .packages(all)
                .into_iter()
                .map(|p| (p.id().to_owned(), p.summary))
                .collect();
        }
        self.reconcile_rows(jobs);
    }

    /// Call on filter changes / new snapshots to retire IDs absent from the current view.
    pub fn reconcile(&mut self, jobs: &[Value]) {
        self.inline.retain(jobs);
        self.filtered_summaries.clear();
        self.reconcile_rows(jobs);
    }

    fn reconcile_rows(&mut self, jobs: &[Value]) {
        self.check_sort();
        let packages = self.packages(jobs);
        let live: HashSet<_> = packages.iter().map(Package::id).collect();
        self.selected_groups.retain(|id| live.contains(id.as_str()));
        if self
            .group_focus
            .as_deref()
            .is_some_and(|id| !live.contains(id))
        {
            self.group_focus = None;
        }
        // A jobs snapshot can arrive before the first group snapshot on startup.
        if !self.groups.is_empty() {
            self.expanded
                .retain(|id| self.groups.iter().any(|g| g["id"] == id.as_str()));
        }
        let ids: HashSet<_> = jobs.iter().filter_map(|j| j["id"].as_str()).collect();
        self.selected.retain(|id| ids.contains(id.as_str()));
        let mut hidden = HashSet::new();
        for p in &packages {
            for &i in &p.members {
                let id = text(&jobs[i], "id");
                if !self.expanded.contains(p.id()) {
                    hidden.insert(id);
                    self.selected.remove(id);
                }
                if self.selected_groups.contains(p.id()) {
                    self.selected.insert(id.to_owned());
                }
            }
        }
        for id in [&mut self.anchor, &mut self.focus] {
            if id.as_deref().is_some_and(|s| {
                s.strip_prefix("package:")
                    .map_or(!ids.contains(s) || hidden.contains(s), |g| {
                        !live.contains(g)
                    })
            }) {
                *id = None;
            }
        }
        if self.hover.as_deref().is_some_and(|s| {
            if let Some(g) = s.strip_prefix("package:") {
                !live.contains(g)
            } else {
                let job = quick::hit_job_id(s)
                    .or_else(|| s.strip_prefix("row:"))
                    .unwrap_or(s);
                !ids.contains(job) || hidden.contains(job)
            }
        }) {
            self.hover = None;
        }
        self.update_package();
        self.reconcile_marquee(jobs);
        if self.inline.focus.is_some() {
            let order = self.order(jobs, now());
            if self
                .inline
                .focus
                .as_deref()
                .is_some_and(|key| order.find(jobs, key).is_none())
            {
                self.inline.focus = None;
            }
        }
    }

    pub fn activate(&mut self, action: &str, jobs: &[Value], ctrl: bool, shift: bool) -> bool {
        self.check_sort();
        if let Some(key) = action.strip_prefix("sort:") {
            let Some(c) = COLUMNS.iter().skip(1).find(|c| c.key == key) else {
                return false;
            };
            let first_descending = !matches!(
                key,
                "name" | "q" | "status" | "ext" | "eta" | "desc" | "seedGoal"
            );
            (self.sort, self.descending) = match (self.sort == Some(c.key), self.descending) {
                (false, _) => (Some(c.key), first_descending),
                (true, direction) if direction == first_descending => {
                    (Some(c.key), !first_descending)
                }
                _ => (None, false),
            };
            self.scroll_y = 0.;
        } else if let Some(id) = action.strip_prefix("torrent-expand:") {
            return self.toggle_torrent(jobs, id);
        } else if let Some(id) = action.strip_prefix("expand:") {
            if !self.packages(jobs).iter().any(|p| p.id() == id) {
                return false;
            }
            self.toggle_package(id);
        } else if action.starts_with("row:")
            || action.starts_with("package:")
            || action.starts_with("torrent-file:")
        {
            let order = self.order(jobs, now());
            let key = action.strip_prefix("row:").unwrap_or(action);
            let Some(index) = order.find(jobs, key) else {
                return false;
            };
            self.select(index, jobs, &order, ctrl, shift);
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

    fn select(&mut self, end: usize, jobs: &[Value], order: &Order, ctrl: bool, shift: bool) {
        if ctrl
            && !shift
            && order.file(end, jobs).is_some()
            && !self.inline.projected
            && !self.selected.is_empty()
        {
            return;
        }
        self.highlighted_files.clear();
        let target = order.owner(end, jobs);
        self.inline.focus = order.file(end, jobs).map(|f| f.key.clone());
        self.group_focus = order.package(target, jobs).map(|p| p.id().to_owned());
        self.focus = jobs.get(target).map(|j| text(j, "id").to_owned());
        let start = self
            .anchor
            .as_deref()
            .filter(|_| shift)
            .and_then(|a| order.find(jobs, a))
            .unwrap_or_else(|| {
                self.anchor = self.inline.focus.clone().or_else(|| {
                    self.group_focus
                        .as_ref()
                        .map(|id| format!("package:{id}"))
                        .or_else(|| self.focus.clone())
                });
                end
            });
        if !ctrl {
            self.selected.clear();
            self.selected_groups.clear();
        }
        self.select_range(start, end, jobs, order, ctrl && !shift);
        if self.inline.focus.is_some()
            && self
                .focus
                .as_ref()
                .is_some_and(|id| !self.selected.contains(id))
        {
            self.focus = None;
            self.inline.focus = None;
        }
    }

    fn select_range(
        &mut self,
        start: usize,
        end: usize,
        jobs: &[Value],
        order: &Order,
        toggle: bool,
    ) {
        let range = start.min(end)..=start.max(end);
        let files_only = range.clone().all(|i| order.file(i, jobs).is_some());
        if files_only && !self.inline.projected && !self.selected.is_empty() {
            self.update_package();
            return;
        }
        if !files_only && self.inline.projected {
            self.selected.clear();
        }
        self.inline.projected = files_only;
        for i in range {
            if !files_only && order.file(i, jobs).is_some() {
                continue;
            }
            let index = order.owner(i, jobs);
            if let Some(p) = order.package(index, jobs) {
                let remove = toggle && self.selected_groups.remove(p.id());
                if !remove {
                    self.selected_groups.insert(p.id().to_owned());
                }
                for &m in &p.members {
                    let id = text(&jobs[m], "id");
                    if remove {
                        self.selected.remove(id);
                    } else {
                        self.selected.insert(id.to_owned());
                    }
                }
            } else {
                let id = text(&jobs[index], "id");
                if toggle && self.selected.remove(id) {
                    if let Some(p) = order.parent(index) {
                        self.selected_groups.remove(p.id());
                    }
                } else {
                    self.selected.insert(id.to_owned());
                }
            }
        }
        self.update_package();
    }

    pub fn move_focus(&mut self, jobs: &[Value], rows: isize, extend: bool) {
        self.move_focus_by(jobs, extend, |current, count| {
            current.map_or(0, |i| i.saturating_add_signed(rows).min(count - 1))
        });
    }

    /// Choose a row in the displayed order, including packages and inline files.
    pub(crate) fn move_focus_by(
        &mut self,
        jobs: &[Value],
        extend: bool,
        choose: impl FnOnce(Option<usize>, usize) -> usize,
    ) {
        if jobs.is_empty() {
            return;
        }
        let order = self.order(jobs, now());
        let group = self.group_focus.as_ref().map(|id| format!("package:{id}"));
        let current = self
            .inline
            .focus
            .as_deref()
            .or(group.as_deref().or(self.focus.as_deref()))
            .and_then(|id| order.find(jobs, id));
        let index = choose(current, order.len(jobs));
        self.select(index, jobs, &order, false, extend);
        let row = self.row_height();
        let top = self.provider_height(self.provider_rows().count(), true) + index as f32 * row;
        self.scroll_y = self
            .scroll_y
            .min(top)
            .max(top + row - self.viewport.h)
            .min(top);
    }

    fn provider_rows(&self) -> impl Iterator<Item = &Value> {
        self.provider.iter().filter(|j| {
            !matches!(text(j, "state"), "removed" | "localStarted")
                && !text(j, "id").is_empty()
                && !text(j, "provider").is_empty()
        })
    }

    fn packages(&self, jobs: &[Value]) -> Vec<Package> {
        if self.groups.is_empty() || jobs.is_empty() {
            return vec![];
        }
        let mut available: HashMap<_, _> = jobs
            .iter()
            .enumerate()
            .map(|(i, j)| (text(j, "id"), i))
            .collect();
        let mut packages = vec![];
        for g in &self.groups {
            let id = text(g, "id");
            if id.is_empty() {
                continue;
            }
            let mut seen = HashSet::new();
            let members: Vec<_> = member_ids(g)
                .filter(|s| seen.insert(*s))
                .filter_map(|s| available.get(s).copied())
                .collect();
            let full = self.filtered_summaries.get(id);
            if members.is_empty() || (members.len() < 2 && full.is_none()) {
                continue;
            }
            for &i in &members {
                available.remove(text(&jobs[i], "id"));
            }
            let mut summary = full
                .cloned()
                .unwrap_or_else(|| self.summary(g, jobs, &members, seen.len()));
            let n = summary["memberCount"].as_u64().unwrap_or_default() as usize;
            if n > members.len() {
                summary["description"] = format!("{} of {n} files shown", members.len()).into();
            }
            packages.push(Package { summary, members });
        }
        packages
    }

    // DownloadGroupDto carries membership only. Mirror DownloadGroupSummary.Create,
    // including retry waits, state precedence, and unknown totals suppressing ETA.
    fn summary(&self, group: &Value, jobs: &[Value], members: &[usize], n: usize) -> Value {
        let summary = group::summarize(members.iter().map(|&i| &jobs[i]), n);
        let mut latest = None;
        let mut archive = String::new();
        let mut local = false;
        let queue = |j: &Value| (j["isQueued"] == true).then(|| num(j, "queueId"));
        let q = queue(&jobs[members[0]]);
        let mut mixed = false;
        for &i in members {
            let j = &jobs[i];
            let row = Job {
                j,
                list: self,
                time: 0.,
            };
            local |= j["isRemote"] == true || text(j, "url").starts_with("remote://");
            mixed |= queue(j) != q;
            if let Some(t) = timestamp(row.last_try())
                && latest.as_ref().is_none_or(|(v, _)| t > *v)
            {
                latest = Some((t, row.last_try().to_owned()));
            }
            let label = row.archive_label();
            if !label.is_empty() && (archive.is_empty() || label == "Password needed") {
                archive = label.to_owned();
            }
        }
        let state = if summary.state == "active" {
            "downloading"
        } else {
            summary.state
        };
        let description =
            multipart_description(jobs, members, &archive).unwrap_or_else(|| format!("{n} files"));
        serde_json::json!({
            "id":group["id"], "fileName":format!("{} ({n} files)",text(group,"name")),
            "memberCount":n,"completedCount":summary.completed,"description":description,
            "receivedBytes":summary.received,"totalBytes":summary.total,"bytesPerSecond":summary.rate,
            "packageEta":summary.eta,"progress":summary.progress,
            "updatedAt":latest.map(|(_,s)|s),"state":state,"isRemote":local,
            "isQueued":q.is_some() && !mixed,"queueId":q,"mixedQueue":mixed,"archiveText":archive
        })
    }

    fn order(&self, jobs: &[Value], time: f64) -> Order {
        let packages = self.packages(jobs);
        let mut order = Order {
            indices: None,
            packages,
            parents: HashMap::new(),
            files: vec![],
        };
        // The Host sends newest jobs first; the desktop prepends new jobs and
        // updates existing jobs in place. Clearing the sort restores that order.
        if order.packages.is_empty() && self.sort.is_none() && self.inline.open.is_empty() {
            return order;
        }
        for (i, p) in order.packages.iter_mut().enumerate() {
            for &m in &p.members {
                order.parents.insert(m, i);
            }
            if self.expanded.contains(p.id()) {
                self.sort_rows(&mut p.members, jobs, &[], self.sort.unwrap_or("name"), time);
            }
        }
        let mut top: Vec<_> = (0..jobs.len())
            .filter(|i| !order.parents.contains_key(i))
            .collect();
        top.extend(jobs.len()..jobs.len() + order.packages.len());
        if let Some(key) = self.sort {
            self.sort_rows(&mut top, jobs, &order.packages, key, time);
        } else if !order.packages.is_empty() {
            top.sort_by_key(|&i| {
                order
                    .package(i, jobs)
                    .map_or(i, |p| *p.members.iter().min().unwrap())
            });
        }
        let mut rows = Vec::with_capacity(top.len());
        for i in top {
            rows.push(i);
            if let Some(p) = order.package(i, jobs)
                && self.expanded.contains(p.id())
            {
                rows.extend_from_slice(&p.members);
            }
        }
        if !self.inline.open.is_empty() {
            rows = self.inline.insert_files(rows, jobs, &mut order);
        }
        order.indices = Some(rows);
        order
    }

    fn sort_rows(
        &self,
        indices: &mut [usize],
        jobs: &[Value],
        packages: &[Package],
        key: &str,
        time: f64,
    ) {
        let mut rows: Vec<_> = indices
            .iter()
            .map(|&i| {
                let j = jobs
                    .get(i)
                    .unwrap_or_else(|| &packages[i - jobs.len()].summary);
                let row = Job {
                    j,
                    list: self,
                    time,
                };
                let value = match key {
                    "name" | "q" | "desc" | "status" | "ext" | "seedGoal" => {
                        let s = row.cell(key);
                        let s = s.trim();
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
        for (slot, (index, _)) in indices.iter_mut().zip(rows) {
            *slot = index;
        }
    }
}

pub(crate) fn member_ids(group: &Value) -> impl Iterator<Item = &str> {
    group["jobIds"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|id| !id.is_empty())
}

struct Package {
    summary: Value,
    members: Vec<usize>,
}
impl Package {
    fn id(&self) -> &str {
        text(&self.summary, "id")
    }
}

// Host order needs no index allocation, including on a scroll through a very large snapshot.
struct Order {
    // Indices after the last job refer to package summaries.
    indices: Option<Vec<usize>>,
    packages: Vec<Package>,
    parents: HashMap<usize, usize>,
    files: Vec<torrent::Child>,
}
impl Order {
    fn len(&self, jobs: &[Value]) -> usize {
        self.indices.as_ref().map_or(jobs.len(), Vec::len)
    }
    fn package(&self, index: usize, jobs: &[Value]) -> Option<&Package> {
        self.packages.get(index.checked_sub(jobs.len())?)
    }
    fn parent(&self, index: usize) -> Option<&Package> {
        self.parents.get(&index).map(|&i| &self.packages[i])
    }
    fn at(&self, index: usize) -> usize {
        self.indices.as_ref().map_or(index, |v| v[index])
    }
    fn find(&self, jobs: &[Value], id: &str) -> Option<usize> {
        (0..self.len(jobs)).find(|&i| {
            if let Some(file) = self.file(i, jobs) {
                return file.key == id;
            }
            let index = self.at(i);
            match self.package(index, jobs) {
                Some(p) => id.strip_prefix("package:") == Some(p.id()),
                None => jobs[index]["id"] == id,
            }
        })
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

pub(crate) fn natural(mut a: &str, mut b: &str) -> Ordering {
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
fn multipart_description(jobs: &[Value], members: &[usize], status: &str) -> Option<String> {
    let first = &jobs[*members.first()?];
    let set = &first["archive"];
    let id = set["id"].as_str().filter(|id| !id.is_empty())?;
    if set["volumes"].as_array()?.len() < 2
        || !text(set, "firstVolume")
            .to_ascii_lowercase()
            .ends_with(".rar")
        || members.iter().any(|&i| jobs[i]["archive"]["id"] != id)
    {
        return None;
    }
    let host = |job: &Value| {
        if job["addressHidden"] == true {
            return None;
        }
        let (scheme, rest) = text(job, "url").split_once("://")?;
        let site = rest.split(['/', '?', '#']).next()?;
        (matches!(scheme, "http" | "https")
            && !site.is_empty()
            && site
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b".-:[]".contains(&c)))
        .then(|| site.to_ascii_lowercase())
    };
    let mut description = String::from("Multi-part RAR");
    if let Some(site) = host(first)
        && members
            .iter()
            .all(|&i| host(&jobs[i]).as_ref() == Some(&site))
    {
        description.push_str(&format!(" · {site}"));
    }
    if !status.is_empty() {
        description.push_str(&format!(" · {status}"));
    }
    Some(description)
}

pub(crate) fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

fn bytes(value: f64) -> String {
    format_bytes(value, false)
}

pub(crate) fn format_bytes(mut value: f64, rate: bool) -> String {
    value = value.trunc();
    if value < 1024. {
        return format!("{value} B");
    }
    for unit in ["KB", "MB", "GB", "TB", "PB"] {
        value /= 1024.;
        if value < 1024. || unit == "PB" {
            if rate {
                return format!("{value:.1} {unit}");
            }
            let precision = if value >= 100. {
                0
            } else if value < 10. {
                2
            } else {
                1
            };
            let size = format!("{value:.precision$}");
            let size = if precision > 0 {
                size.trim_end_matches('0').trim_end_matches('.')
            } else {
                &size
            };
            return format!("{size} {unit}");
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
        format!("{}m {:02}s", s / 60, s % 60)
    } else {
        format!("{}s", s.max(1))
    }
}

// DateTimeOffset from System.Text.Json. Use the transmitted offset for display,
// and UTC for comparisons and elapsed seeding time.
pub(crate) fn timestamp(s: &str) -> Option<f64> {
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
        if crate::filters::needs_refresh_url(j) {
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
        if let Some(eta) = self.j["packageEta"].as_f64() {
            return Some(eta);
        }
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
            "q" if self.j["mixedQueue"] == true => return "Mixed".into(),
            "q" if self.j["isQueued"] == true => {
                let Some(id) = self.j["queueId"]
                    .as_f64()
                    .filter(|n| n.fract() == 0. && (0.0..=i32::MAX as f64).contains(n))
                else {
                    return String::new();
                };
                return self
                    .list
                    .queue_names
                    .get(&(id as i64))
                    .cloned()
                    .unwrap_or_else(|| format!("#{id}"));
            }
            "status" if self.j["memberCount"].is_number() => {
                let status = self.status();
                if self.state() == "downloading" && self.progress() > 0. {
                    return format!(
                        "{status} {:.1}%",
                        crate::inspector::downloading_percent(self.progress())
                    );
                }
                return format!(
                    "{status} · {}/{}",
                    self.j["completedCount"], self.j["memberCount"]
                );
            }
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
            "rate" if self.seeding() => format!("{}/s up", format_bytes(n, true)),
            "up" | "rate" => format!("{}/s", format_bytes(n, true)),
            "ratio" => format!("{n:.2}"),
            "eta" | "seedTime" => duration(n),
            _ => n.to_string(),
        }
    }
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
                    parts.push(format!(
                        "{}/s",
                        format_bytes(num(j, "speedBytesPerSecond"), true)
                    ));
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

// The grid aligns text by baseline. Painter centres a line box instead, rounding
// its top and ascent separately. Snap the baseline once, including at fractional DPI.
fn line_center(p: &mut Painter<'_>, face: Face, size: f32, baseline: f32) -> f32 {
    let (height, ascent) = p.text_metrics(face, size);
    ((baseline * p.scale).round() - (ascent * p.scale).round()) / p.scale + height / 2.
}

// Collapsed table borders cover fractional device pixels at e.g. 150% DPI.
// Snapping both edges independently makes adjacent rules alternate in weight.
fn grid_rule(p: &mut Painter<'_>, r: Rect, color: mdshared_ui::gfx::Rgb) {
    let scale = p.scale;
    let start = r.y * scale;
    let end = r.bottom() * scale;
    if start.fract() == 0. && end.fract() == 0. {
        p.fill(r, color);
        return;
    }
    for pixel in start.floor() as i32..end.ceil() as i32 {
        let y = pixel as f32;
        let coverage = end.min(y + 1.) - start.max(y);
        p.fill_a(Rect::new(r.x, y / scale, r.w, 1. / scale), color, coverage);
    }
}

// Painter snaps rounded rectangles to whole pixels. Keep the solid centre
// inside the track and blend the fractional scanlines along its flat edges.
fn progress_layer(p: &mut Painter<'_>, bar: Rect, color: mdshared_ui::gfx::Rgb, fill: bool) {
    let scale = p.scale;
    let top = bar.y * scale;
    let bottom = bar.bottom() * scale;
    let solid = Rect {
        y: top.ceil() / scale,
        h: (bottom.floor() - top.ceil()) / scale,
        ..bar
    };
    p.rbox(solid, 2.5, color);
    for (y, coverage) in [
        (top.floor(), top.ceil() - top),
        (bottom.floor(), bottom - bottom.floor()),
    ] {
        if coverage > 0. && bar.w > 5. {
            // The coloured child is also clipped by its rounded parent.
            let alpha = if fill { coverage * coverage } else { coverage };
            p.fill_a(
                Rect::new(bar.x + 2.5, y / scale, bar.w - 5., 1. / scale),
                color,
                alpha,
            );
        }
    }
}

fn button_hit(view: Rect, button: Rect, hit: &mut dyn FnMut(Rect, &str), target: &str) {
    let x = button.x.max(view.x);
    let y = button.y.max(view.y);
    let w = button.right().min(view.right()) - x;
    let h = button.bottom().min(view.bottom()) - y;
    if w > 0. && h > 0. {
        hit(Rect::new(x, y, w, h), target);
    }
}

fn resize_hit(header: Rect, edge: f32, key: &str, hit: &mut dyn FnMut(Rect, &str)) {
    if edge + GRIP_HALF_WIDTH > header.x && edge - GRIP_HALF_WIDTH < header.right() {
        button_hit(
            header,
            Rect::new(
                edge - GRIP_HALF_WIDTH,
                header.y,
                2. * GRIP_HALF_WIDTH,
                header.h,
            ),
            hit,
            &format!("list:resize:{key}"),
        );
    }
}

pub fn draw(
    p: &mut Painter<'_>,
    bounds: Rect,
    list: &mut List,
    jobs: &[Value],
    dark: bool,
    hit: &mut dyn FnMut(Rect, &str),
) {
    let contrast = list.contrast;
    let color = |d, l| match contrast {
        None => rgb(if dark { d } else { l }),
        Some(c) => match d {
            0x181818 | 0x262626 | 0x292929 => c.window,
            0x2b3d51 => c.highlight,
            _ => c.window_text,
        },
    };
    let muted = color(0xa3a3a3, 0x545d69);
    let ink = color(0xe6e6e6, 0x202228);
    let line = color(0x383838, 0xdcdcdc);
    let accent = color(0x4fa9fa, 0x116dc3);
    let purple = color(0xba9bf8, 0x7446b7);
    let done = color(0x76d5ac, 0x137451);
    if bounds.w <= 0. || bounds.h <= 0. {
        return;
    }
    let clip = p.clip(bounds);
    p.fill(bounds, color(0x181818, 0xffffff));
    list.bounds_width = bounds.w;
    let columns: Vec<_> = COLUMNS.iter().filter(|c| list.visible(c.key)).collect();
    let min_width = columns.iter().map(|c| list.base_width(c)).sum::<f32>();
    let count = list.provider_rows().count();
    let row_height = list.row_height();
    let prefix = list.provider_height(count, !jobs.is_empty());
    let time = now();
    let order = list.order(jobs, time);
    let height = prefix + order.len(jobs) as f32 * row_height;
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
        color(0x262626, 0xf7f8fa),
    );
    let hclip = p.clip(header);
    let header_cy = line_center(p, Face::Semibold, 12., bounds.y + HEADER / 2. + 5.);
    list.file_drag_columns.clear();
    let mut visible = vec![];
    let fill = list.filling_key();
    let fill_width = list.name_fill(min_width);
    let mut previous_grip = 0.;
    for col in columns {
        let w = list.base_width(col)
            + if Some(col.key) == fill {
                fill_width
            } else {
                0.
            };
        let r = Rect::new(x, bounds.y, w, HEADER);
        x += w;
        let sort_left = r.x + previous_grip;
        previous_grip = if col.key == "icon" {
            0.
        } else {
            GRIP_HALF_WIDTH
        };
        if r.right() <= view.x || r.x >= view.right() {
            // The cell can be offscreen while part of its boundary grip is visible.
            if col.key != "icon" {
                resize_hit(header, r.right(), col.key, hit);
            }
            continue;
        }
        visible.push((col, r));
        if matches!(col.key, "name" | "icon") {
            list.file_drag_columns.push((r.x, r.right()));
        }
        if col.key == "icon" {
            continue;
        }
        button_hit(
            header,
            Rect::new(
                sort_left,
                r.y,
                r.right() - GRIP_HALF_WIDTH - sort_left,
                header.h,
            ),
            hit,
            &format!("sort:{}", col.key),
        );
        resize_hit(header, r.right(), col.key, hit);
        p.fill(
            Rect::new(r.right() - 0.5, header.y + 5., 1., (header.h - 10.).max(0.)),
            line,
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
            header_cy,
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
            p.icon(path, 10., r.right() - 12., r.cy(), accent);
        }
    }
    p.restore(hclip);
    if view.h > 0. && view.w > 0. {
        let body = p.clip(view);
        // The incoming damage is in bitmap pixels. Leave a row of bleed
        // for rules, glyphs and icons at fractional DPI.
        let origin = p.origin().1 as f32;
        let paint_top = (body.1 as f32 - origin) / p.scale - row_height;
        let paint_bottom = (body.3 as f32 - origin) / p.scale + row_height;
        // Registered first: subsequent row, expander and inline control hits win.
        hit(view, "list:blank");
        let mut layouts = RichLayouts::new();
        let range = list.visible_rows(list.scroll_y, view.h, count);
        let side = list
            .provider_rows()
            .enumerate()
            .skip(range.start)
            .take(range.len())
            .map(|(i, j)| (j, i as f32 * row_height, true, false, None, None));
        let local = list
            .visible_rows(list.scroll_y - prefix, view.h, order.len(jobs))
            .map(|i| {
                let index = order.owner(i, jobs);
                let j = jobs
                    .get(index)
                    .unwrap_or_else(|| &order.packages[index - jobs.len()].summary);
                (
                    j,
                    prefix + i as f32 * row_height,
                    false,
                    index >= jobs.len(),
                    order.parent(index),
                    order.file(i, jobs),
                )
            });
        if count > 0 && !jobs.is_empty() {
            p.fill_a(
                Rect::new(view.x, view.y + prefix - 4. - list.scroll_y, view.w, 4.),
                line,
                0.6,
            );
        }
        for (j, offset, is_side, is_package, parent, file) in side.chain(local) {
            let id = text(j, "id");
            let row = Job { j, list, time };
            let tor = file.is_none() && j["torrent"].is_object();
            let expandable = tor && torrent::shows_files(j);
            let y = view.y + offset - list.scroll_y;
            let r = Rect::new(view.x, y, view.w, row_height);
            let top = y.max(view.y);
            let kind = if is_side {
                "provider"
            } else if is_package {
                "package"
            } else {
                "row"
            };
            let action_id = file.map_or_else(|| format!("{kind}:{id}"), |f| f.key.clone());
            hit(
                Rect::new(
                    view.x,
                    top,
                    (view.w - 6.).max(0.),
                    r.bottom().min(view.bottom()) - top,
                ),
                &action_id,
            );
            // Rebuild hits even outside the paint clip. Disclosures,
            // extraction details and inline actions add their own below.
            let is_local_job = !is_side && !is_package && file.is_none();
            let action = if is_local_job { row.action() } else { None }
                .filter(|(id, _)| !matches!(*id, "password" | "extract") || list.archive_actions);
            let selected = if is_side {
                list.provider_selected.contains(id)
            } else if file.is_some() {
                (list.inline.focus.as_ref() == Some(&action_id)
                    || (list.inline.projected && list.highlighted_files.contains(&action_id)))
                    && list.selected.contains(id)
            } else if is_package {
                list.selected_groups.contains(id)
            } else {
                !is_side
                    && list.selected.contains(id)
                    && !parent.is_some_and(|p| list.selected_groups.contains(p.id()))
            };
            let hovered = if is_local_job {
                quick::row_hovered(list.hover.as_deref(), &action_id, id)
            } else {
                list.hover
                    .as_deref()
                    .is_some_and(|s| s == action_id || file.is_none() && s == id)
            };
            let clickable_queued = is_local_job
                && list.quick_enabled
                && !list.stale_remote
                && !id.is_empty()
                && action.is_none()
                && quick::can_queue(list, j);
            let (quick_verbs, quick_verb_count) = if is_local_job
                && list.quick_enabled
                && !list.stale_remote
                && !id.is_empty()
                && (selected || hovered)
            {
                quick::verbs(list, j, action.map(|(verb, _)| verb))
            } else {
                ([""; 2], 0)
            };
            let quick_candidates = &quick_verbs[..quick_verb_count];
            if (r.bottom() < paint_top || y > paint_bottom)
                && !is_package
                && !expandable
                && !list.show_extraction
                && action.is_none()
                && !clickable_queued
                && quick_candidates.is_empty()
            {
                continue;
            }
            let background = Rect {
                y: y + 1.,
                h: row_height - 1.,
                ..r
            };
            if selected {
                p.fill(background, color(0x2b3d51, 0xdfedfc));
                if contrast.is_none() {
                    p.rbox(Rect::new(r.x, r.y + 5., 3., row_height - 10.), 1.5, accent);
                }
            } else if hovered {
                p.fill_a(background, color(0xffffff, 0), 0.04);
            }
            let quick_style = quick::PaintStyle {
                view,
                hover: list.hover.as_deref(),
                selected,
                dark,
                contrast,
            };
            let quick_buttons = if quick_candidates.is_empty() {
                quick::Buttons::empty()
            } else {
                let protected_right = quick::protected_right(
                    p,
                    &quick::RowControls {
                        view,
                        visible: &visible,
                        row: &row,
                        has_parent: parent.is_some(),
                        expandable,
                        action,
                        clickable_queued,
                    },
                );
                quick::layout(view, r, quick_candidates, protected_right)
            };
            let tray_left = quick_buttons.left();
            let rule = Rect::new(view.x, r.bottom(), view.w, 1.);
            if contrast.is_some() {
                p.fill_a(rule, rgb(0x808080), 0.07);
            } else {
                grid_rule(p, rule, color(0x252629, 0xf6f6f6));
            }
            let face = ROW_TEXT_FACE;
            let size = ROW_TEXT_SIZE;
            // The first local row abuts the provider divider without a top rule.
            let after_divider = count > 0 && offset == prefix;
            let baseline = r.cy() + if after_divider { 4.5 } else { 5.5 };
            let text_cy = line_center(p, face, size, baseline);
            let button_ink = if list.stale_remote { muted } else { ink };
            for (col, cell) in &visible {
                let mut cy = text_cy;
                let mut button_cy = r.cy();
                let mut left = cell.x + 8.;
                let mut width = cell.w - 16.;
                let key = col.key;
                if list.stale_remote && matches!(key, "rate" | "eta" | "up") {
                    continue;
                }
                if key == "icon" {
                    let cy = r.cy();
                    if !is_side && !is_package && !tor {
                        let child_name;
                        let name = if let Some(f) = file {
                            child_name = list.inline.cell(f, &row, "name");
                            &child_name
                        } else {
                            text(j, "fileName")
                        };
                        if crate::file_icons::draw(p, name, false, cell.cx(), cy) {
                            continue;
                        }
                    }
                    if contrast.is_none() {
                        // Emoji fallback has different bearings from UI symbols.
                        let (glyph, tint, dx, dy) = if is_side {
                            ("☁", accent, 0., 0.)
                        } else if is_package {
                            ("📦", ink, 1., 1.)
                        } else if tor {
                            ("⇄", purple, 0., 0.)
                        } else {
                            ("📄", ink, 1., 1.)
                        };
                        let icon = Rect::new(cell.x + dx, y + dy, cell.w, row_height);
                        p.text_center(face, size, icon, glyph, tint);
                    } else if is_side {
                        p.rbox(Rect::new(cell.cx() - 5.5, cy - 1.5, 11., 5.), 2.5, accent);
                        p.rbox(Rect::new(cell.cx() - 3.5, cy - 4., 7., 7.), 3.5, accent);
                    } else if is_package {
                        p.icon(
                            "M2 4L8 1L14 4V12L8 15L2 12ZM2 4L8 7L14 4M8 7V15M5 2.5L11 5.5V8",
                            15.,
                            cell.cx(),
                            cy,
                            color(0xd9aa72, 0x97602e),
                        );
                    } else if tor {
                        p.icon("M2 5H14L11 2M14 11H2L5 14", 12., cell.cx(), cy, purple);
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
                let mut label = if let Some(f) = file {
                    list.inline.cell(f, &row, key)
                } else if is_side {
                    provider_cell(j, key)
                } else {
                    row.cell(key)
                };
                if key == "name" && parent.is_some() {
                    left += 16.;
                    width -= 16.;
                }
                if key == "name" && (is_package || expandable || file.is_some()) {
                    if is_package || expandable {
                        let opened = if is_package {
                            list.expanded.contains(id)
                        } else {
                            list.inline.open.contains(id)
                        };
                        let gutter = expandable
                            && visible.iter().any(|(c, b)| {
                                c.key == "icon" && (b.right() - cell.x).abs() < 1. && b.w >= 28.
                            });
                        let center = if gutter { cell.x - 3. } else { left + 8. };
                        let disclosure = Rect::new(center - 8., r.cy() - 7.5, 16., 16.);
                        p.text_center(
                            Face::Ui,
                            10.,
                            disclosure,
                            if opened { "⌄" } else { "›" },
                            muted,
                        );
                        if is_package {
                            cy = line_center(p, face, size, baseline - 1.);
                        }
                        let x = (center - 12.).max(view.x);
                        let w = (center + 9.).min(view.right()) - x;
                        if w > 0. {
                            let prefix = if is_package {
                                "expand"
                            } else {
                                "torrent-expand"
                            };
                            hit(
                                Rect::new(x, top, w, r.bottom().min(view.bottom()) - top),
                                &format!("{prefix}:{id}"),
                            );
                        }
                        if !gutter {
                            left += 19.;
                            width -= 19.;
                        }
                    } else {
                        left += 19.;
                        width -= 19.;
                    }
                }
                if is_side && key == "name" {
                    let name = p.elide(face, size, &label, width);
                    let spans = [Span::new(0..name.len(), RunStyle::default().italic())];
                    let block =
                        BlockText::new(&name, BlockStyle::new(size, ink, accent)).spans(&spans);
                    let layout = layouts.layout(
                        &mut *p.gfx,
                        offset as u64,
                        0,
                        f32::INFINITY,
                        p.scale,
                        &block,
                    );
                    let clip = p.clip(Rect::new(left, y, width, row_height));
                    draw_text(p, &layout, left, cy - layout.height() / 2.);
                    p.restore(clip);
                    continue;
                }
                let has_ext_details = key == "ext"
                    && list.show_extraction
                    && is_local_job
                    && j["archive"]["id"].as_str().is_some_and(|s| !s.is_empty());
                let has_ext_password = key == "ext" && action.is_some_and(|(a, _)| a == "password");
                let cell_has_control = (key == "status" && (action.is_some() || clickable_queued))
                    || has_ext_details
                    || has_ext_password;
                if !cell_has_control && let Some(tx) = tray_left {
                    width = width.min((tx - quick::TEXT_GAP - left).max(0.));
                }
                let mut has_bar = false;
                let c = match key {
                    "status" if file.is_some() => {
                        if label == "Done" {
                            done
                        } else {
                            muted
                        }
                    }
                    "name" | "size" | "rate" | "up" => ink,
                    "status" if is_side && row.state() != "failed" => color(0xe0a93e, 0x8a5a00),
                    "status" => {
                        let f = if is_side
                            || is_package && !matches!(row.state(), "downloading" | "paused")
                        {
                            0.
                        } else {
                            row.progress()
                        };
                        if f > 0. && (f < 1. || row.seeding()) {
                            let bar_width = tray_left.map_or(width, |tx| {
                                width.min((tx - quick::TEXT_GAP - left).max(0.))
                            });
                            if bar_width >= quick::MIN_TEXT_W {
                                let bar = Rect::new(
                                    left.round(),
                                    r.cy() + if action.is_some() { 6. } else { 4. },
                                    bar_width,
                                    5.,
                                );
                                progress_layer(p, bar, line, false);
                                let fill = if row.seeding() {
                                    done
                                } else if tor {
                                    purple
                                } else {
                                    accent
                                };
                                // Clip the fill horizontally without losing a half-covered edge at fractional DPI.
                                let top = (bar.y * p.scale).floor();
                                let progress = p.clip(Rect {
                                    y: top / p.scale,
                                    h: ((bar.bottom() * p.scale).ceil() - top) / p.scale,
                                    w: (bar_width * f as f32).max(1. / p.scale),
                                    ..bar
                                });
                                progress_layer(p, bar, fill, true);
                                p.restore(progress);
                                has_bar = true;
                            }
                            button_cy -= 3.5;
                            cy = line_center(p, face, size, button_cy + 5.);
                            if label == "Downloading" {
                                label = format!(
                                    "Downloading {:.1}%",
                                    crate::inspector::downloading_percent(f)
                                );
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
                if key == "status"
                    && clickable_queued
                    && quick::draw_queued_status(
                        p,
                        &quick_style,
                        &quick::QueuedCell {
                            left,
                            width,
                            cy,
                            button_cy,
                            has_bar,
                            label: &label,
                            color: c,
                            ink,
                            job_id: id,
                        },
                        hit,
                    )
                {
                    continue;
                }
                // Details belongs to the set, even when the source job can no
                // longer be extracted. Keep the password shortcut job-scoped.
                if has_ext_details
                    && let Some(set) = j["archive"]["id"].as_str().filter(|s| !s.is_empty())
                {
                    let title = if width >= p.measure(face, size, &label) + 78. {
                        "Details…"
                    } else {
                        "…"
                    };
                    let w = p.measure(Face::Ui, 11., title) + 16.;
                    let button = Rect::new(left + width - w, button_cy - 10., w, 20.);
                    p.frame(button, 4., color(0x292929, 0xffffff), line);
                    p.text_center(Face::Ui, 11., button, title, button_ink);
                    if !list.stale_remote {
                        button_hit(view, button, hit, &format!("archive.details:{set}"));
                    }
                    width = (width - w - 6.).max(0.);
                }
                if let Some((action, title)) = action
                    && (key == "status" || key == "ext" && action == "password" && width >= 33.)
                {
                    let (x, w, next_width, icon_only) = quick::inline_action_geometry(
                        p,
                        key == "ext",
                        action,
                        title,
                        &label,
                        left,
                        width,
                    );
                    width = next_width;
                    let baseline = if button_cy < r.cy() { 4. } else { 4.5 };
                    cy = line_center(p, face, size, button_cy + baseline);
                    let button = Rect::new(x, button_cy - 10., w, 20.);
                    p.frame(button, 4., color(0x292929, 0xffffff), line);
                    if icon_only {
                        p.icon(
                            match action {
                                "refreshUrl" => "M13 7A5 5 0 1 0 13 10M13 3V7H9",
                                "extract" => "M8 2V10M4 6L8 10L12 6M2 10V14H14V10",
                                _ => "M3 7H13V14H3ZM5 7V5A3 3 0 0 1 11 5V7M8 10V11",
                            },
                            13.,
                            button.cx(),
                            button_cy,
                            button_ink,
                        );
                    } else {
                        p.text_center(Face::Ui, 11., button, title, button_ink);
                    }
                    if !list.stale_remote {
                        button_hit(view, button, hit, &format!("{action}:{id}"));
                    }
                }
                if label.is_empty()
                    || (!cell_has_control && tray_left.is_some() && width < quick::MIN_TEXT_W)
                {
                    continue;
                }
                if col.right {
                    let gap = (width - p.measure(face, size, &label)).max(0.);
                    left += gap;
                }
                let c = if selected && let Some(theme) = contrast {
                    theme.highlight_text
                } else {
                    c
                };
                p.text(face, size, left, cy, &label, c, width);
            }
            if !quick_buttons.is_empty() {
                quick::draw_buttons(p, &quick_style, &quick_buttons, id, hit);
            }
        }
        if let Some(rect) = list.marquee_rect() {
            p.fill_a(rect, accent, 0.16);
            p.fill(Rect::new(rect.x, rect.y, rect.w, 1.), accent);
            p.fill(Rect::new(rect.x, rect.bottom() - 1., rect.w, 1.), accent);
            p.fill(Rect::new(rect.x, rect.y, 1., rect.h), accent);
            p.fill(Rect::new(rect.right() - 1., rect.y, 1., rect.h), accent);
        }
        p.restore(body);
        grid_rule(p, Rect::new(bounds.x, view.y, bounds.w, 1.), line);
        list.draw_scrollbars(p, muted, hit);
    }
    p.restore(clip);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn grouped() -> (List, Vec<Value>) {
        let list = List {
            groups: vec![json!({"id":"g","name":"Parts","jobIds":["a","b","a"]})],
            ..Default::default()
        };
        let jobs = vec![
            json!({"id":"a","fileName":"part10","state":"completed","receivedBytes":20,"totalBytes":20,"bytesPerSecond":99}),
            json!({"id":"x","fileName":"Other","totalBytes":90}),
            json!({"id":"b","fileName":"part2","state":"retryWaiting","receivedBytes":30,"totalBytes":80,"bytesPerSecond":5}),
        ];
        (list, jobs)
    }

    #[test]
    fn multipart_description_requires_one_set_and_only_discloses_a_shared_visible_host() {
        let (list, mut jobs) = grouped();
        for i in [0, 2] {
            jobs[i]["archive"] = json!({"id":"set","firstVolume":"x.part1.rar","volumes":["x.part1.rar","x.part2.rar"]});
            jobs[i]["url"] = json!("https://cdn.example.org/x?private");
        }
        let desc = |jobs: &[Value]| list.packages(jobs).remove(0).summary["description"].clone();
        assert_eq!(desc(&jobs), "Multi-part RAR · cdn.example.org");
        jobs[0]["addressHidden"] = json!(true);
        assert_eq!(desc(&jobs), "Multi-part RAR");
        jobs[0]["archive"]["id"] = json!("other");
        assert_eq!(desc(&jobs), "2 files");
    }

    #[test]
    fn package_order_keyboard_range_and_collapse() {
        let (mut list, jobs) = grouped();
        list.viewport.h = ROW;
        assert_eq!(list.order(&jobs, 0.).indices.unwrap(), [3, 1]);
        assert!(!list.activate("row:a", &jobs, false, false));
        list.move_focus(&jobs, 1, false);
        assert_eq!(list.package.as_deref(), Some("g"));
        assert_eq!(list.selected_row_count(), 1);
        assert!(list.focus.is_none());
        assert_eq!(list.selected, HashSet::from(["a".into(), "b".into()]));
        assert!(list.activate("expand:g", &jobs, false, false));
        assert_eq!(list.order(&jobs, 0.).indices.unwrap(), [3, 2, 0, 1]);
        list.move_focus(&jobs, 1, false);
        assert_eq!(list.focus.as_deref(), Some("b"));
        assert_eq!(list.scroll_y, ROW);
        assert!(list.package.is_none());
        list.toggle_package("g");
        assert!(list.focus.is_none() && list.selected.is_empty());
        list.activate("sort:size", &jobs, false, false);
        list.toggle_package("g");
        assert_eq!(list.order(&jobs, 0.).indices.unwrap(), [3, 2, 0, 1]);
        list.activate("row:x", &jobs, false, false);
        list.activate("package:g", &jobs, false, true);
        assert_eq!(list.selected.len(), 3);
        assert_eq!(list.selected_row_count(), 2);
        assert!(list.package.is_none());
        list.activate("row:x", &jobs, true, false);
        assert_eq!(list.package.as_deref(), Some("g"));
        list.activate("row:a", &jobs, true, false);
        assert_eq!(list.selected, HashSet::from(["b".into()]));
        assert!(list.package.is_none());
    }

    #[test]
    fn missing_package_member_does_not_report_false_completion() {
        let list = List {
            groups: vec![json!({"id":"p","jobIds":["a","b","gone","a",""]})],
            ..Default::default()
        };
        let jobs = ["a", "b"]
            .map(|id| json!({"id":id,"state":"completed","receivedBytes":1,"totalBytes":1}));
        let row = &list.packages(&jobs)[0].summary;
        assert_eq!(row["memberCount"], 3);
        assert_eq!(row["completedCount"], 2);
        assert_eq!(row["state"], "queued");
        assert!(row["progress"].is_null() && row["totalBytes"].is_null());
    }

    #[test]
    fn filtered_package_shows_full_totals_but_targets_matching_jobs_only() {
        let (mut list, mut jobs) = grouped();
        list.reconcile_filtered(&jobs, &jobs[..2]);
        list.toggle_package("g");
        let order = list.order(&jobs[..2], 0.);
        assert_eq!(order.indices.unwrap(), [2, 0, 1]);
        let row = Job {
            j: &order.packages[0].summary,
            list: &list,
            time: 0.,
        };
        assert_eq!(row.cell("status"), "Downloading 50.0%");
        assert_eq!(row.cell("size"), "100 B");
        assert_eq!(row.cell("eta"), "10s");
        assert_eq!(row.cell("desc"), "1 of 2 files shown");
        list.activate("package:g", &jobs[..2], false, false);
        assert_eq!(list.selected, HashSet::from(["a".into()]));
        assert!(!list.activate("row:b", &jobs[..2], false, false));
        jobs[2]["totalBytes"] = Value::Null;
        list.reconcile(&jobs);
        let p = list.packages(&jobs).remove(0);
        assert!(p.summary["totalBytes"].is_null() && p.summary["packageEta"].is_null());
        assert_eq!(list.selected.len(), 2);
        list.reconcile(&jobs[..2]);
        assert!(list.package.is_none());
        assert!(list.packages(&jobs[..2]).is_empty());
        assert_eq!(list.selected, HashSet::from(["a".into()]));
    }

    #[test]
    fn partial_rows_and_large_scroll() {
        let list = List::default();
        assert_eq!(
            list.visible_rows(ROW * 1_000_000., 2. * ROW, 2_000_000)
                .start,
            1_000_000
        );
        assert_eq!(list.visible_rows(ROW - 1., 2. * ROW, 20), 0..3);
        assert_eq!(list.visible_rows(ROW, 2. * ROW, 2), 1..2);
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
        assert_eq!(list.order(&jobs, 0.).indices.unwrap(), [0, 1]);
        let rows: Vec<_> = list.provider_rows().collect();
        assert_eq!(
            rows.iter().map(|j| text(j, "id")).collect::<Vec<_>>(),
            ["r1", "r3"]
        );
        assert_eq!(provider_cell(rows[0], "status"), "Waiting for TorBox");
        assert_eq!(provider_cell(rows[0], "desc"), "In queue");
        assert_eq!(provider_cell(rows[0], "rate"), "");
        let prefix = 2. * ROW + 4.;
        assert_eq!(list.provider_height(rows.len(), true), prefix);
        assert_eq!(list.provider_height(rows.len(), false), 2. * ROW);
        assert_eq!(list.visible_rows(-prefix, prefix - 1., 2), 0..0);
        assert_eq!(list.visible_rows(-prefix, prefix + 1., 2), 0..1);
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
        for blocked in [
            json!({"state":"failed","remoteSource":"torbox","failure":{"kind":"expiredUrl","httpStatus":410}}),
            json!({"state":"failed","url":"REMOTE://torbox/file/1","failure":{"kind":"expiredUrl","httpStatus":410}}),
            json!({"state":"failed","failure":{"kind":"forbidden","message":"Local network destinations are blocked."}}),
            json!({"state":"failed","failure":{"kind":"drmProtected","httpStatus":403}}),
        ] {
            assert_eq!(
                (Job {
                    j: &blocked,
                    list: &list,
                    time: 0.
                })
                .action(),
                None,
                "{blocked}"
            );
        }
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
    fn natural_words_keep_ties_stable_and_whitespace_last_in_both_directions() {
        let jobs = [
            json!({"fileName":" \t "}),
            json!({"fileName":"Part002a10"}),
            json!({"fileName":"part2A10"}),
            json!({"fileName":"part2a3"}),
            json!({"fileName":"part10000000000000000000000000000000"}),
            json!({}),
        ];
        let mut list = List::default();
        list.activate("sort:name", &jobs, false, false);
        assert_eq!(list.order(&jobs, 0.).indices.unwrap(), [3, 1, 2, 4, 0, 5]);
        list.activate("sort:name", &jobs, false, false);
        assert_eq!(list.order(&jobs, 0.).indices.unwrap(), [4, 1, 2, 3, 0, 5]);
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
        assert_eq!(list.order(&jobs, 0.).indices.unwrap(), [2, 0, 1]);
        list.activate("sort:size", &jobs, false, false);
        assert_eq!(list.order(&jobs, 0.).indices.unwrap(), [0, 2, 1]);
        list.reconcile(&jobs[..2]);
        assert_eq!(list.selected, HashSet::from(["b".into()]));
        assert!(list.focus.is_none());
    }

    #[test]
    fn third_click_restores_newest_first_and_persists_default() {
        // The Host orders by creation time even when an older job was updated last.
        let jobs = [
            json!({"id":"new","fileName":"middle","createdAt":"2026-12-17T12:00:00Z","totalBytes":20}),
            json!({"id":"older","fileName":"z-last","createdAt":"2026-12-17T11:00:00Z","totalBytes":5}),
            json!({"id":"oldest","fileName":"a-first","createdAt":"2026-12-17T10:00:00Z","updatedAt":"2026-12-17T13:00:00Z","totalBytes":50}),
        ];
        let mut list = List::default();
        for (key, first, second) in [
            ("sort:name", [2, 0, 1], [1, 0, 2]),
            ("sort:size", [2, 0, 1], [1, 0, 2]),
        ] {
            assert!(list.activate(key, &jobs, false, false));
            assert_eq!(list.order(&jobs, 0.).indices.unwrap(), first);
            assert!(list.activate(key, &jobs, false, false));
            assert_eq!(list.order(&jobs, 0.).indices.unwrap(), second);
            assert!(list.activate(key, &jobs, false, false));
            assert_eq!((list.sort, list.descending), (None, false));
            let order = list.order(&jobs, 0.);
            assert_eq!([order.at(0), order.at(1), order.at(2)], [0, 1, 2]);
        }
        let mut reopened = List::default();
        assert!(reopened.restore_layout(&list.layout()));
        assert_eq!((reopened.sort, reopened.descending), (None, false));
        assert!(reopened.activate("sort:name", &jobs, false, false));
        assert_eq!(reopened.order(&jobs, 0.).indices.unwrap(), [2, 0, 1]);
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

    #[cfg(windows)]
    #[test]
    fn selection_and_hover_keep_identical_row_text_metrics_and_face() {
        use mdshared_text::Bitmap;
        use mdshared_ui::gfx::Gfx;
        use mdshared_ui::tokens::SystemColors;

        let jobs = vec![
            json!({"id":"j1","fileName":"archive-2026.tar.zst","state":"completed","totalBytes":4096,"receivedBytes":4096}),
            json!({"id":"m1","fileName":"part01.rar","state":"completed","totalBytes":1024,"receivedBytes":1024}),
            json!({"id":"m2","fileName":"part02.rar","state":"completed","totalBytes":1024,"receivedBytes":1024}),
            json!({"id":"t1","fileName":"linux-distro.iso","state":"paused","totalBytes":8192,"receivedBytes":0,"torrent":{"hasMetadata":true,"fileCount":2}}),
        ];
        let base_list = |contrast| {
            let mut list = List {
                groups: vec![json!({"id":"g1","name":"Bundle","jobIds":["m1","m2"]})],
                provider: vec![
                    json!({"id":"p1","provider":"torbox","state":"waiting","name":"remote-pack.mkv"}),
                ],
                contrast,
                ..Default::default()
            };
            list.expand_group("g1");
            assert!(list.activate("torrent-expand:t1", &jobs, false, false));
            assert_eq!(list.torrent_reads(&jobs), ["t1"]);
            list.track_torrent_read("t1", Some("req-t1".into()));
            assert!(list.torrent_reply(
                "req-t1",
                &json!({"ok":true,"files":[
                    {"index":0,"path":"docs/readme.txt","size":512,"done":512,"wanted":true},
                    {"index":1,"path":"checksums.sha256","size":256,"done":0,"wanted":true},
                ]}),
            ));
            list
        };
        let bounds = Rect::new(0., 0., 960., 300.);
        let mut gfx = Gfx::new();
        let render = |gfx: &mut Gfx, list: &mut List, scale: f32| {
            let mut bitmap = Bitmap::new((bounds.w * scale) as u32, (bounds.h * scale) as u32);
            draw(
                &mut Painter::new(&mut bitmap, gfx, scale),
                bounds,
                list,
                &jobs,
                true,
                &mut |_, _| {},
            );
            bitmap
        };

        // With identical window/highlight colors, selecting any row kind must keep
        // every column's text metrics, face and layout bit-for-bit identical.
        let flat = SystemColors {
            window: rgb(0x181818),
            window_text: rgb(0xe6e6e6),
            highlight: rgb(0x181818),
            highlight_text: rgb(0xe6e6e6),
            hot_light: rgb(0xe6e6e6),
            gray_text: rgb(0xe6e6e6),
            button_face: rgb(0x181818),
            button_text: rgb(0xe6e6e6),
        };
        let targets: [(&str, Option<&str>); 6] = [
            ("provider:p1", None),
            ("row:j1", Some("row:j1")),
            ("package:g1", Some("package:g1")),
            ("row:m1", Some("row:m1")),
            ("row:t1", Some("row:t1")),
            ("torrent-file:t1:0", Some("torrent-file:t1:0")),
        ];
        for scale in [1., 1.5] {
            let mut list = base_list(Some(flat));
            let unselected = render(&mut gfx, &mut list, scale);
            for (label, action) in targets {
                list.clear();
                list.provider_selected.clear();
                if let Some(action) = action {
                    assert!(list.activate(action, &jobs, false, false), "{label}");
                } else {
                    list.provider_selected.insert("p1".into());
                }
                let selected = render(&mut gfx, &mut list, scale);
                assert_eq!(
                    selected.pixels, unselected.pixels,
                    "selecting {label} at {scale}x changed row text metrics or face"
                );
            }
        }

        // In default dark mode, keep existing selection and hover highlights while
        // drawing every row's filename (and regular file icon) identically at Face::Ui 12px.
        let bgra = |hex: u32| {
            let [r, g, b] = rgb(hex);
            [b, g, r, 255]
        };
        let pixel_at = |bmp: &Bitmap, x: usize, y: usize| -> [u8; 4] {
            let i = (y * bmp.width as usize + x) * 4;
            bmp.pixels[i..i + 4].try_into().unwrap()
        };
        let slice_box = |bmp: &Bitmap, x0: usize, x1: usize, y0: usize, y1: usize| -> Vec<u8> {
            let stride = bmp.width as usize * 4;
            (y0..y1)
                .flat_map(|y| {
                    bmp.pixels[y * stride + x0 * 4..y * stride + x1 * 4]
                        .iter()
                        .copied()
                })
                .collect()
        };

        // Displayed row geometry at 1x for bounds 960x300 (no scrollbars):
        // icon=[0.5, 30.5], name starts at 30.5 and absorbs spare width.
        // (action_id, activate_action, row_y, extra_indent, baseline_delta, is_side, filename)
        type RowSpec<'a> = (&'a str, Option<&'a str>, f32, f32, f32, bool, &'a str);
        let rows: [RowSpec<'_>; 6] = [
            ("provider:p1", None, 28., 0., 5.5, true, "remote-pack.mkv"),
            (
                "row:j1",
                Some("row:j1"),
                HEADER + ROW + 4.,
                0.,
                4.5,
                false,
                "archive-2026.tar.zst",
            ),
            (
                "package:g1",
                Some("package:g1"),
                HEADER + 2. * ROW + 4.,
                19.,
                4.5,
                false,
                "Bundle (2 files)",
            ),
            (
                "row:m1",
                Some("row:m1"),
                HEADER + 3. * ROW + 4.,
                16.,
                5.5,
                false,
                "part01.rar",
            ),
            (
                "row:t1",
                Some("row:t1"),
                HEADER + 5. * ROW + 4.,
                0.,
                5.5,
                false,
                "linux-distro.iso",
            ),
            (
                "torrent-file:t1:0",
                Some("torrent-file:t1:0"),
                HEADER + 6. * ROW + 4.,
                19.,
                5.5,
                false,
                "readme.txt",
            ),
        ];

        let mut list = base_list(None);
        let unselected = render(&mut gfx, &mut list, 1.);
        for (action_id, action, row_y, indent, baseline_delta, is_side, name) in rows {
            list.clear();
            list.provider_selected.clear();
            list.hover = Some(action_id.into());
            let hovered = render(&mut gfx, &mut list, 1.);

            list.hover = None;
            if let Some(action) = action {
                assert!(list.activate(action, &jobs, false, false), "{action_id}");
            } else {
                list.provider_selected.insert("p1".into());
            }
            let selected = render(&mut gfx, &mut list, 1.);

            // Sample an empty cell (rate column at x=700) to verify highlights stay intact.
            let sample_y = row_y as usize + 4;
            let bg_unselected = pixel_at(&unselected, 700, sample_y);
            let bg_hovered = pixel_at(&hovered, 700, sample_y);
            let bg_selected = pixel_at(&selected, 700, sample_y);
            assert_eq!(bg_unselected, bgra(0x181818), "{action_id} unselected bg");
            assert_eq!(bg_selected, bgra(0x2b3d51), "{action_id} selected bg");
            assert_ne!(
                bg_hovered, bg_unselected,
                "{action_id} hover highlight missing"
            );
            assert_ne!(
                bg_hovered, bg_selected,
                "{action_id} hover should differ from selection"
            );

            let left = 38.5 + indent;
            let width = bounds.w - 1. - 30. - 78. - 206. - 78. - 90. - 106. - 16. - indent;
            let x0 = left.floor() as usize;
            let x1 = (left + width).floor() as usize;
            let y0 = row_y as usize + 1;
            let y1 = row_y as usize + ROW as usize;

            for (state_name, actual, mode) in [
                ("unselected", &unselected, 0u8),
                ("hovered", &hovered, 1u8),
                ("selected", &selected, 2u8),
            ] {
                let mut reference = Bitmap::new(bounds.w as u32, bounds.h as u32);
                {
                    let mut p = Painter::new(&mut reference, &mut gfx, 1.);
                    p.fill(bounds, rgb(0x181818));
                    let bg_rect = Rect::new(0., row_y + 1., bounds.w, ROW - 1.);
                    match mode {
                        1 => p.fill_a(bg_rect, rgb(0xffffff), 0.04),
                        2 => p.fill(bg_rect, rgb(0x2b3d51)),
                        _ => {}
                    }
                    let cy = line_center(
                        &mut p,
                        ROW_TEXT_FACE,
                        ROW_TEXT_SIZE,
                        row_y + ROW / 2. + baseline_delta,
                    );
                    if is_side {
                        let mut layouts = RichLayouts::new();
                        let shown = p.elide(ROW_TEXT_FACE, ROW_TEXT_SIZE, name, width);
                        let spans = [Span::new(0..shown.len(), RunStyle::default().italic())];
                        let block = BlockText::new(
                            &shown,
                            BlockStyle::new(ROW_TEXT_SIZE, rgb(0xe6e6e6), rgb(0x4fa9fa)),
                        )
                        .spans(&spans);
                        let layout =
                            layouts.layout(&mut *p.gfx, 0, 0, f32::INFINITY, p.scale, &block);
                        let clip = p.clip(Rect::new(left, row_y, width, ROW));
                        draw_text(&mut p, &layout, left, cy - layout.height() / 2.);
                        p.restore(clip);
                    } else {
                        p.text(
                            ROW_TEXT_FACE,
                            ROW_TEXT_SIZE,
                            left,
                            cy,
                            name,
                            rgb(0xe6e6e6),
                            width,
                        );
                    }
                    if action_id == "row:j1" {
                        let icon = Rect::new(1.5, row_y + 1., 30., ROW);
                        p.text_center(ROW_TEXT_FACE, ROW_TEXT_SIZE, icon, "📄", rgb(0xe6e6e6));
                    }
                }
                assert_eq!(
                    slice_box(actual, x0, x1, y0, y1),
                    slice_box(&reference, x0, x1, y0, y1),
                    "{action_id} ({state_name}) filename diverged from Face::Ui 12px"
                );
                if action_id == "row:j1" {
                    assert_eq!(
                        slice_box(actual, 3, 30, y0, y1),
                        slice_box(&reference, 3, 30, y0, y1),
                        "row:j1 ({state_name}) file icon shifted or resized"
                    );
                }
            }
        }
    }
}
