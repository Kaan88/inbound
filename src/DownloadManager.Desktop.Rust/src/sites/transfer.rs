use super::*;
use mdshared_ui::{
    host::Button,
    splitter::{Axis::Vertical, GRIP, Hold, Splitter},
};

const FILE_PAGE: usize = 500;
pub(super) const COMPACT_WIDTH: f32 = 720.;

impl Sites {
    pub(super) fn layout_transfers(&mut self, bounds: Rect, gap: f32) -> f32 {
        if !self.expanded {
            self.transfer_split = None;
            return 28.;
        }
        // Centre the toolkit grip inside the existing five-pixel top strip.
        let offset = GRIP / 2.;
        let area = Rect::new(
            bounds.x,
            bounds.y + offset,
            bounds.w,
            (bounds.h - gap).max(0.),
        );
        // Compact drawers stack bulk controls above the first 67 px batch.
        let min_drawer = if bounds.w < COMPACT_WIDTH && !self.bulk_actions().is_empty() {
            165.
        } else {
            135.
        };
        let default = (bounds.h * 0.42).clamp(min_drawer, 300.);
        let wanted = self.transfer_height.filter(|h| h.is_finite() && *h > 0.);
        let mut split = Splitter::new(Hold::B(wanted.unwrap_or(default)))
            .min((area.h - default).clamp(0., 160.), min_drawer);
        if let Some((_, previous)) = self.transfer_split
            && previous.dragging()
            && !self.modal()
        {
            split = previous;
        }
        self.transfer_split = Some((area, split));
        split.rects(area, Vertical).2.h
    }

    pub(crate) fn transfer_event(&mut self, event: &Event) -> bool {
        use Button::Left;
        if !self.visible || !self.expanded || self.modal() {
            self.transfer_split = None;
            return false;
        }
        let Some((area, split)) = &mut self.transfer_split else {
            return false;
        };
        match *event {
            Event::Press {
                button: Left, x, y, ..
            } if self.pending.is_none() => split.press(*area, Vertical, x, y),
            Event::PointerMove { x, y } if split.dragging() => {
                self.pointer = (x, y);
                if split.drag(*area, Vertical, x, y) {
                    self.transfer_height = Some(split.rects(*area, Vertical).2.h);
                }
                true
            }
            Event::Release { button: Left, .. } => split.release(),
            Event::Focus(false) | Event::Scale(_) | Event::PressLost { button: Left } => {
                split.release();
                false
            }
            _ => false,
        }
    }

    // sites.transfer.get returns the complete batch. Keep original file indices
    // for per-file commands, but expose only the pages the user requested.
    pub(super) fn shown_files(&self) -> &[Value] {
        &self.files[..self.file_limit.max(FILE_PAGE).min(self.files.len())]
    }

    pub(super) fn shown_file(&self, index: &str) -> Option<&Value> {
        self.shown_files().get(index.parse::<usize>().ok()?)
    }

    pub(super) fn transfer_grip_hot(&self) -> bool {
        self.transfer_split
            .is_some_and(|(area, split)| split.hit(area, Vertical, self.pointer.0, self.pointer.1))
    }
}

pub(super) struct Conflict {
    pub request: Value,
    pub pairs: Vec<(Value, Value)>,
    pub index: usize,
    pub choice: &'static str,
    pub all: bool,
    pub destination: String,
    pub incomplete: bool,
    choices: std::collections::HashMap<String, &'static str>,
}

impl Conflict {
    // With no visible match the dialog already sets a single batch policy.
    pub(super) fn unlisted(&self) -> usize {
        if self.incomplete && !self.pairs.is_empty() {
            rows(&self.request, "names")
                .len()
                .saturating_sub(self.pairs.len())
        } else {
            0
        }
    }

    pub(super) fn remaining(&self) -> usize {
        self.pairs.len().saturating_sub(self.index + 1) + self.unlisted()
    }
}

// Match the first destination spelling, but keep choices keyed by the exact
// source name. Ordinal comparison does not expand one character into several.
fn conflict_key(name: &str) -> String {
    name.chars()
        .map(|ch| {
            let mut upper = ch.to_uppercase();
            let first = upper.next().unwrap_or(ch);
            if upper.next().is_some() || ch == 'ı' {
                ch
            } else {
                first
            }
        })
        .collect()
}

pub(super) fn actions(t: &Value) -> Vec<(&'static str, &'static str)> {
    let mut a = vec![];
    match text(t, "state") {
        "running" => {
            a.push(("pause", "Pause"));
            a.push(("cancel", "Cancel"))
        }
        "paused" => {
            a.push(("resume", "Resume"));
            a.push(("cancel", "Cancel"))
        }
        "failed" => {
            let waiting = num(t, "files")
                - [
                    "filesDone",
                    "filesSkipped",
                    "filesFailed",
                    "filesStopped",
                    "filesRunning",
                ]
                .iter()
                .map(|k| num(t, k))
                .sum::<i64>();
            if waiting > 0 || !text(t, "problem").is_empty() {
                a.push(("resume", "Resume"));
                a.push(("cancel", "Cancel"))
            }
            if num(t, "filesFailed") > 0 {
                a.push(("retry", "Retry"))
            }
            a.push(("clear", "Remove"))
        }
        "done" | "canceled" => a.push(("clear", "Remove")),
        _ => {}
    }
    if matches!(text(t, "state"), "running" | "paused") {
        a.push((
            "schedule",
            if t["waitsForSchedule"] == true {
                "Unlink"
            } else {
                "Schedule"
            },
        ))
    }
    a
}
pub(super) fn file_action(t: &Value, f: &Value) -> Option<(&'static str, &'static str)> {
    if folder(f) || t["state"] == "canceled" {
        return None;
    }
    match text(f, "state") {
        "running" | "waiting" if matches!(text(t, "state"), "running" | "paused" | "failed") => {
            Some(("stopFile", "Stop"))
        }
        "failed" | "stopped" => Some(("startFile", "Start")),
        _ => None,
    }
}
// This PC only: explicit local navigation or a validated linked-folder match.
fn enumerate(path: String) -> Result<Pane, String> {
    let mut pane = Pane {
        path,
        ready: true,
        ..Pane::default()
    };
    let dir = std::fs::read_dir(&pane.path).map_err(|_| "Cannot read that folder.")?;
    #[cfg(windows)]
    {
        use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
        let wide: Vec<_> = pane.path.encode_utf16().chain([0]).collect();
        let (mut free, mut total) = (0, 0);
        // The local enumeration worker measures the selected volume once.
        if unsafe {
            GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, &mut total, std::ptr::null_mut())
        } != 0
            && total > 0
        {
            pane.space = Some((free, total));
        }
    }
    for entry in dir {
        let entry = entry.map_err(|_| "Cannot read the whole folder.")?;
        let Ok(n) = entry.file_name().into_string() else {
            continue;
        };
        let path = entry.path();
        #[cfg(windows)]
        let (local_id, meta) = match recycle::listing(&path) {
            Some(row) => row,
            None => {
                let Ok(meta) = entry.metadata() else { continue };
                (Value::Null, meta)
            }
        };
        #[cfg(unix)]
        let Ok(meta) = entry.metadata() else { continue };
        #[cfg(windows)]
        if std::os::windows::fs::MetadataExt::file_attributes(&meta) & 0x400 != 0 {
            continue;
        }
        if !meta.is_file() && !meta.is_dir() {
            continue;
        }
        let modified = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|t| utc(t.as_secs() as i64));
        // Unix lacks a Host reservation spanning inspection and the final move.
        // Keep rows ineligible even if a stale command bypasses the toolbar.
        #[cfg(unix)]
        let local_id = Value::Null;
        pane.items.push(json!({
            "name":n, "isFolder":meta.is_dir(), "path":path, "size":meta.len(),
            "modified":modified, "localId":local_id
        }));
        if pane.items.len() >= 20000 {
            pane.total = 20001;
            break;
        }
    }
    pane.total = pane.total.max(pane.items.len());
    pane.sort();
    Ok(pane)
}
// Civil date from a Unix day number (Gregorian 400-year eras).
fn utc(seconds: i64) -> String {
    let days = seconds / 86400 + 719468;
    let era = days / 146097;
    let d = days % 146097;
    let y = (d - d / 1460 + d / 36524 - d / 146096) / 365;
    let doy = d - (365 * y + y / 4 - y / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        seconds / 3600 % 24,
        seconds / 60 % 60,
        seconds % 60
    )
}
impl Sites {
    // Only Managed::bind supplies a trusted display name. Never infer "this PC"
    // from a managed Host advertising Windows or desktop capabilities.
    pub(super) fn managed(&self) -> bool {
        self.hello["managed"] == true
    }
    pub(super) fn machine(&self) -> String {
        if self.managed() {
            let name = text(&self.hello, "serverName").trim();
            if name.is_empty() {
                "Managed Host".into()
            } else {
                format!("Host: {name}")
            }
        } else if crate::local_desktop(&self.hello) {
            "This PC".into()
        } else {
            "Host".into()
        }
    }

    // “localFolder” in the protocol is local to the selected Host. A between-
    // remotes job has two remote endpoints and no Host folder at all.
    pub(super) fn batch_route(&self, t: &Value, paths: bool) -> String {
        let side = |label: &str, key: &str| {
            if paths && !text(t, key).is_empty() {
                format!("{label} · {}", text(t, key))
            } else {
                label.to_owned()
            }
        };
        let remote = side(text(t, "siteName"), "remoteFolder");
        let host = side(&self.machine(), "localFolder");
        match text(t, "direction") {
            "download" => format!("{remote} → {host}"),
            "upload" => format!("{host} → {remote}"),
            "between" => format!(
                "{remote} → {}",
                side(text(t, "targetSiteName"), "targetFolder")
            ),
            _ => remote,
        }
    }
    pub(super) fn review_route(&self, request: &Value, destination: &str) -> Vec<String> {
        let from = if request["direction"] == "upload" {
            format!("{} · {}", self.machine(), text(request, "localFolder"))
        } else {
            format!(
                "{} · {}",
                endpoint(
                    if self.has_second() && request["siteId"] == self.second.site["id"] {
                        &self.second.site
                    } else {
                        &self.site
                    }
                ),
                text(request, "remoteFolder")
            )
        };
        let to = if request["direction"] == "download" {
            format!("{} · {destination}", self.machine())
        } else {
            destination.to_owned()
        };
        if self.managed() {
            let mut lines = vec![];
            if request["direction"] == "between" {
                lines.push(format!("Copy via {}", self.machine()))
            }
            lines.extend([format!("From: {from}"), format!("To: {to}")]);
            lines
        } else {
            vec![format!("{from}  →  {to}")]
        }
    }
    pub(super) fn read_local(&mut self, path: &str) {
        if self.has_second() || !self.local_allowed() || !Path::new(path).is_absolute() {
            return;
        }
        self.cancel_local_follow();
        let path = path.to_owned();
        let (tx, rx) = mpsc::channel();
        self.recycle.list_focus = false;
        self.local = Pane::default();
        self.local_rx = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(enumerate(path));
        });
    }
    pub(crate) fn poll_local(&mut self) -> bool {
        if self.poll_recycle() {
            return true;
        }
        if self.has_second() || !self.local_allowed() {
            self.cancel_local_follow();
            self.local_rx = None;
            return false;
        }
        let followed = self.poll_local_follow();
        let Some(rx) = &self.local_rx else {
            return followed;
        };
        match rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return followed,
            Ok(Ok(pane)) => self.local = pane,
            Ok(Err(msg)) => self.notice = msg,
            Err(_) => self.notice = "Folder listing interrupted.".into(),
        }
        self.local_rx = None;
        true
    }
    pub(super) fn host_browse(&mut self, path: &str) {
        if has(&self.hello, "folders") {
            self.push("folders.browse", json!({"path":path,"files":"all"}))
        }
    }
    pub(super) fn host_folder(&mut self, b: &Value) {
        self.local = Pane {
            space: b["freeBytes"]
                .as_u64()
                .zip(b["totalBytes"].as_u64())
                .filter(|(_, total)| *total > 0),
            path: text(b, "path").into(),
            listing: text(b, "parent").into(),
            ready: true,
            ..Pane::default()
        };
        for f in rows(b, "folders") {
            let mut v = f.clone();
            v["isFolder"] = json!(true);
            self.local.items.push(v)
        }
        self.local.items.extend_from_slice(rows(b, "files"));
        self.local.total = self.local.items.len() + usize::from(b["truncated"] == true);
    }
    pub(super) fn prepare_transfer(&mut self, id: &str) {
        if id == "copy" {
            if !has(&self.hello, "sitesRemoteCopy") || self.remote.selection().is_empty() {
                return;
            }
            self.single(
                Dialog::Copy,
                "targetFolder",
                "Copy to folder on another remote",
                "/",
            );
            return;
        }
        if self.has_second() {
            return;
        }
        if self.managed() && !has(&self.hello, "folders") {
            self.notice = format!("{} does not support folder browsing.", self.machine());
            return;
        }
        if !self.local.ready || self.local.path.is_empty() {
            self.notice = format!(
                "Choose a folder on {} in the left pane first.",
                self.machine()
            );
            self.two = true;
            self.follow_local();
            return;
        }
        if id == "sync" {
            self.reset_dialog();
            self.dialog = Dialog::Sync;
            return;
        }
        let upload = id == "upload";
        let (source, target) = if upload {
            (&self.local, &self.remote)
        } else {
            (&self.remote, &self.local)
        };
        let names = source.selection();
        if names.is_empty() {
            return;
        }
        let request = json!({"siteId":self.id(),"remoteFolder":self.remote.path,"localFolder":self.local.path,"direction":id,"names":names});
        let destination = if upload {
            format!("{} · {}", endpoint(&self.site), target.path)
        } else {
            target.path.clone()
        };
        self.review_listed(request, destination, upload);
    }
    pub(super) fn prepare_between(&mut self, from_left: bool) {
        if !self.can_between(from_left) {
            return;
        }
        let (source, src, target, dst) = if from_left {
            (&self.second.site, &self.local, &self.site, &self.remote)
        } else {
            (&self.site, &self.remote, &self.second.site, &self.local)
        };
        let names = src.selection();
        if names.is_empty() || !src.path.starts_with('/') || !dst.path.starts_with('/') {
            return;
        }
        if source["id"] == target["id"]
            && src.path.trim_end_matches('/') == dst.path.trim_end_matches('/')
        {
            self.notice = "Both panes show the same folder. Open another folder first.".into();
            return;
        }
        let request = json!({"siteId":source["id"],"remoteFolder":src.path,"direction":"between","names":names,"targetSiteId":target["id"],"targetFolder":dst.path});
        let destination = format!("{} · {}", endpoint(target), dst.path);
        self.review_listed(request, destination, from_left);
    }
    fn review_listed(&mut self, request: Value, destination: String, from_left: bool) {
        let (source, target) = if from_left {
            (&self.local, &self.remote)
        } else {
            (&self.remote, &self.local)
        };
        let mut targets = std::collections::HashMap::new();
        for item in &target.items {
            targets.entry(conflict_key(name(item))).or_insert(item);
        }
        let mut pairs = vec![];
        for i in &source.picked {
            let Some(v) = source.items.get(*i) else {
                continue;
            };
            if leaf(name(v))
                && let Some(&t) = targets.get(&conflict_key(name(v)))
            {
                pairs.push((v.clone(), t.clone()))
            }
        }
        self.conflict = Some(Conflict {
            request,
            pairs,
            index: 0,
            choice: "skip",
            all: false,
            destination,
            incomplete: target.total > target.items.len(),
            choices: Default::default(),
        });
        self.dialog = Dialog::Conflict;
        self.last_page = usize::MAX;
    }
    pub(super) fn transfer_action(&mut self, id: &str) {
        if self.dialog == Dialog::Sync {
            if matches!(id, "upload" | "download") {
                self.reset_dialog();
                self.push("sites.sync.plan",json!({"siteId":self.id(),"remoteFolder":self.remote.path,"localFolder":self.local.path,"direction":id,"expectedAuthorizationRevision":text(&self.site,"authorizationRevision")}))
            }
            return;
        }
        if self.dialog == Dialog::Copy {
            let Some(target) = id
                .strip_prefix("to:")
                .and_then(|s| self.sites.iter().find(|v| v["id"] == s && !s.is_empty()))
            else {
                return;
            };
            if target["readOnly"] == true
                || self.hello["readOnly"] == true
                || !has(&self.hello, "sitesRemoteCopy")
            {
                return;
            }
            let path = self.value("targetFolder").trim();
            if !path.starts_with('/') {
                self.notice = "Enter an absolute remote path.".into();
                return;
            }
            let request = json!({"siteId":self.id(),"remoteFolder":self.remote.path,"direction":"between","names":self.remote.selection(),"targetSiteId":target["id"],"targetFolder":path});
            let destination = format!("{} · {path}", endpoint(target));
            self.reset_dialog();
            self.dialog = Dialog::Conflict;
            self.last_page = usize::MAX;
            self.conflict = Some(Conflict {
                request,
                pairs: vec![],
                index: 0,
                choice: "skip",
                all: false,
                destination,
                incomplete: true,
                choices: Default::default(),
            });
            return;
        }
        let Some(c) = &mut self.conflict else { return };
        match id {
            "wait" => self.wait = !self.wait,
            "skip" => c.choice = "skip",
            "replace" => c.choice = "replace",
            "keepBoth" => c.choice = "keepBoth",
            "all" if c.remaining() > 0 => c.all = !c.all,
            "continue" if self.page == self.last_page => {
                if !c.pairs.is_empty() {
                    let end = if c.all { c.pairs.len() } else { c.index + 1 };
                    for (v, _) in &c.pairs[c.index..end] {
                        c.choices.insert(name(v).into(), c.choice);
                    }
                    c.index = end;
                    if end < c.pairs.len() {
                        c.choice = "skip";
                        self.page = 0;
                        self.last_page = usize::MAX;
                        return;
                    }
                }
                let default = if c.pairs.is_empty() || (c.unlisted() > 0 && c.all) {
                    c.choice
                } else {
                    "skip"
                };
                let mut batches = vec![];
                for policy in ["skip", "replace", "keepBoth"] {
                    let names: Vec<_> = rows(&c.request, "names")
                        .iter()
                        .filter(|v| {
                            let selected = c.choices.get(name(v)).copied();
                            selected.unwrap_or(default) == policy
                                && !(selected == Some("skip") && !folder(v))
                        })
                        .collect();
                    if names.is_empty() {
                        continue;
                    }
                    let mut b = c.request.clone();
                    let revision = |id: &Value| {
                        self.sites
                            .iter()
                            .find(|s| s["id"] == *id)
                            .and_then(|s| s["authorizationRevision"].as_str())
                            .unwrap_or_default()
                    };
                    b["expectedAuthorizationRevision"] = json!(revision(&b["siteId"]));
                    if b["direction"] == "between" {
                        b["expectedTargetAuthorizationRevision"] =
                            json!(revision(&b["targetSiteId"]));
                    }
                    b["names"] = json!(names);
                    b["conflict"] = json!(policy);
                    b["waitForSchedule"] = json!(self.wait);
                    let safe = policy == "skip"
                        && b["direction"] == "download"
                        && names.len() == 1
                        && !folder(names[0])
                        && has(&self.hello, "sitesSafeSingleDownload");
                    batches.push((
                        if safe {
                            "sites.transfer.safeDownload"
                        } else {
                            "sites.transfer.start"
                        }
                        .into(),
                        b,
                    ));
                }
                self.reset_dialog();
                if batches.is_empty() {
                    self.notice = "Skipped all selected files.".into()
                }
                self.queue.extend(batches);
            }
            _ => {}
        }
    }
    pub(super) fn review_sync(&mut self, b: Value, plan: &Value) {
        if num(plan, "count") == 0 {
            self.notice = "Nothing to copy. The folders match.".into();
            return;
        }
        let (destination, side) = match text(&b, "direction") {
            "download" => (text(&b, "localFolder").to_owned(), self.machine()),
            "upload" => (
                format!("{} · {}", endpoint(&self.site), text(&b, "remoteFolder")),
                format!("remote {}", name(&self.site)),
            ),
            _ => {
                self.notice = "Unknown sync direction. Review the folders again.".into();
                return;
            }
        };
        let mut lines = self.review_route(&b, &destination);
        lines.push(format!(
            "{} files · {} · {} newer at destination",
            num(plan, "count"),
            size(num(plan, "bytes")),
            num(plan, "newerThere")
        ));
        lines.push(format!(
            "Changed files on {side} will be replaced. Nothing is deleted."
        ));
        lines.push("The Host recalculates the plan at start.".into());
        self.ask(
            &format!("Run one-way sync to {side}?"),
            lines,
            "Run sync",
            "sites.sync.run",
            b,
        )
    }
    pub(super) fn update_transfers(&mut self, b: &Value) {
        let finished = |t: &Value| {
            t["state"] == "done"
                && t["siteId"] == self.id()
                && !text(t, "id").is_empty()
                && !self
                    .transfers
                    .iter()
                    .any(|old| old["id"] == t["id"] && old["state"] == "done")
        };
        let ready = self.visible && self.enabled() && !self.id().is_empty() && !self.modal();
        // A history snapshot alone must not initiate a remote connection.
        let recheck_remote = ready
            && self.remote.ready
            && self.remote.picked.is_empty()
            && !self.address_bar_busy()
            && self.queue.is_empty()
            && self.pending.is_none()
            && rows(b, "transfers").iter().any(|t| {
                t["direction"] == "upload"
                    && t["remoteFolder"] == self.remote.path
                    && finished(t)
                    && self.transfers.iter().any(|old| old["id"] == t["id"])
            });
        // Enumerate only the pane the user already opened, never a path
        // supplied by a transfer notification. Leave active selections alone.
        // Managed folders use explicit Refresh, not a queued background command.
        if ready
            && self.two
            && self.local_allowed()
            && !self.has_second()
            && self.local.ready
            && self.local.picked.is_empty()
            && !self.local_pending()
            && rows(b, "transfers").iter().any(|t| {
                t["direction"] == "download"
                    && local_navigation::same(text(t, "localFolder"), &self.local.path)
                    && finished(t)
            })
        {
            self.read_local(&self.local.path.clone());
        }
        self.transfers = rows(b, "transfers").to_vec();
        if recheck_remote {
            self.refresh();
        }
        if !self.transfers.iter().any(|t| t["id"] == self.detail) {
            self.detail.clear();
            self.files.clear()
        }
    }
    pub(super) fn batch_action(&mut self, id: &str) {
        let mut parts = id.splitn(3, ':');
        let kind = parts.next();
        let Some(op) = parts.next() else { return };
        let Some(arg) = parts.next() else { return };
        if kind == Some("file") {
            let Some(t) = self
                .transfers
                .iter()
                .find(|t| !self.detail.is_empty() && t["id"] == self.detail)
            else {
                return;
            };
            let Some(f) = self.shown_file(arg) else {
                return;
            };
            if file_action(t, f).is_some_and(|(k, _)| k == op) {
                self.push(
                    &format!("sites.transfer.{op}"),
                    json!({"id":self.detail,"path":f["path"]}),
                )
            }
            return;
        }
        let Some(t) = self
            .transfers
            .iter()
            .find(|t| !arg.is_empty() && t["id"] == arg)
        else {
            return;
        };
        if op == "more" {
            if self.expanded && self.detail == arg && self.shown_files().len() < self.files.len() {
                self.file_limit = self.shown_files().len().saturating_add(FILE_PAGE);
            }
        } else if op == "get" {
            if self.detail == arg {
                self.detail.clear();
                self.files.clear()
            } else {
                self.push("sites.transfer.get", json!({"id":arg}))
            }
        } else if actions(t).iter().any(|(k, _)| *k == op) {
            let k = format!("sites.transfer.{op}");
            let mut b = json!({"id":arg});
            if op == "schedule" {
                b["wait"] = json!(t["waitsForSchedule"] != true)
            }
            if matches!(op, "cancel" | "clear") {
                self.ask(
                    if op == "cancel" {
                        "Cancel transfer?"
                    } else {
                        "Remove from history?"
                    },
                    vec![
                        self.batch_route(t, true),
                        format!("Batch {arg}"),
                        "Completed files will stay in place.".into(),
                    ],
                    if op == "cancel" {
                        "Stop batch"
                    } else {
                        "Remove"
                    },
                    &k,
                    b,
                )
            } else {
                self.push(&k, b)
            }
        }
    }
    pub(super) fn transfer_reply(&mut self, k: &str, req: &Value, body: &Value) {
        if k == "sites.transfer.list" {
            self.update_transfers(body);
            return;
        }
        if body["ok"] != true {
            return;
        }
        if k == "sites.transfer.get" {
            if body["transfer"]["id"] == req["id"] {
                if req["id"] != self.detail {
                    self.file_limit = FILE_PAGE;
                }
                self.detail = text(req, "id").into();
                self.files = rows(body, "items").to_vec()
            }
            return;
        }
        // Pausing from the toolbar does not open a collapsed drawer.
        if k != "sites.transfer.pause" {
            self.expanded = true;
        }
        if matches!(
            k,
            "sites.transfer.start"
                | "sites.transfer.safeDownload"
                | "sites.sync.run"
                | "sites.transfer.retry"
                | "sites.transfer.resume"
        ) {
            self.filter_action("tab:running");
        }
        self.notice = text(body, "message").into();
        if self.queue.is_empty() {
            self.push("sites.transfer.list", json!({}))
        }
        if !self.detail.is_empty() && req["id"] == self.detail && k != "sites.transfer.clear" {
            self.push("sites.transfer.get", json!({"id":self.detail}))
        }
    }
}

#[cfg(test)]
mod managed_tests {
    use super::*;

    #[test]
    fn transfer_height_tracks_drag_but_not_window_clamping() {
        let mut s = Sites {
            visible: true,
            expanded: true,
            ..Sites::default()
        };
        let bounds = Rect::new(10., 50., 900., 800.);
        assert_eq!(s.layout_transfers(bounds, 26.), 300.);
        assert!(s.transfer_event(&Event::Press {
            button: Button::Left,
            x: 100.,
            y: 526.,
            clicks: 1,
        }));
        assert!(s.transfer_event(&Event::PointerMove { x: 100., y: 426. }));
        assert_eq!(s.layout_transfers(bounds, 26.), 400.);
        s.transfer_event(&Event::Focus(false));
        assert!(!s.transfer_event(&Event::PointerMove { x: 100., y: 200. }));
        let small = Rect::new(0., 0., 900., 400.);
        assert_eq!(s.layout_transfers(small, 0.), 240.);
        assert_eq!(s.transfer_height, Some(400.));
        s.expanded = false;
        assert_eq!(s.layout_transfers(bounds, 0.), 28.);
        s.expanded = true;
        assert_eq!(s.layout_transfers(bounds, 0.), 400.);
        s.transfer_height = None;
        assert_eq!(s.layout_transfers(small, 0.), 168.);

        s.transfers = vec![json!({"id":"a","state":"running"})];
        s.transfer_height = Some(135.);
        assert_eq!(s.layout_transfers(Rect::new(0., 0., 500., 400.), 0.), 165.);
        assert_eq!(s.layout_transfers(small, 0.), 135.);
        assert_eq!(s.transfer_height, Some(135.));
    }

    #[test]
    fn transfer_pages_keep_indices_across_refresh_and_reset_on_reopen() {
        let mut s = Sites {
            transfers: vec![json!({"id":"a"}), json!({"id":"b"})],
            expanded: true,
            ..Sites::default()
        };
        let req = json!({"id":"a"});
        let items: Vec<_> = (0..1001).map(|i| json!({"path":i})).collect();
        let body = json!({"ok":true,"transfer":req,"items":items});
        s.transfer_reply("sites.transfer.get", &req, &body);
        s.batch_action("batch:more:b");
        assert_eq!(s.shown_files().len(), 500);
        assert!(s.shown_file("500").is_none());
        s.batch_action("batch:more:a");
        s.transfer_reply("sites.transfer.get", &req, &body);
        assert_eq!(s.shown_files().len(), 1000);
        assert_eq!(s.shown_file("999").unwrap()["path"], 999);
        s.batch_action("batch:more:a");
        assert_eq!(s.shown_files().len(), 1001);
        assert!(s.queue.is_empty());
        s.batch_action("batch:get:a");
        s.transfer_reply("sites.transfer.get", &req, &body);
        assert_eq!(s.shown_files().len(), 500);
    }

    fn upload(incomplete: bool) -> Sites {
        let mut s = managed();
        s.local.ready = true;
        s.local.path = "/work".into();
        s.local.items = vec![
            json!({"name":"Ä.txt"}),
            json!({"name":"Docs","isFolder":true}),
            json!({"name":"unknown"}),
        ];
        s.local.picked.extend([0, 1, 2]);
        s.remote.ready = true;
        s.remote.path = "/backup".into();
        s.remote.items = vec![
            json!({"name":"ä.TXT"}),
            json!({"name":"docs","isFolder":true}),
        ];
        s.remote.total = s.remote.items.len() + usize::from(incomplete);
        s
    }

    #[test]
    fn upload_apply_to_rest_only_extends_to_unknowns_for_partial_listings() {
        for incomplete in [true, false] {
            let mut s = upload(incomplete);
            s.prepare_transfer("upload");
            let c = s.conflict.as_ref().unwrap();
            assert_eq!(c.pairs.len(), 2);
            assert_eq!(name(&c.pairs[0].1), "ä.TXT");
            s.last_page = 0;
            s.transfer_action("replace");
            s.transfer_action("all");
            s.transfer_action("continue");
            if !incomplete {
                let (_, skip) = s.queue.pop_front().unwrap();
                assert_eq!(skip["conflict"], "skip");
                assert_eq!(skip["names"][0]["name"], "unknown");
            }
            let (_, batch) = s.queue.pop_front().unwrap();
            assert_eq!(batch["conflict"], "replace");
            assert_eq!(batch["names"][0]["name"], "Ä.txt");
            assert_eq!(rows(&batch, "names").len(), if incomplete { 3 } else { 2 });
            assert!(s.queue.is_empty());
        }
    }

    #[test]
    fn single_visible_download_requires_consent_for_unlisted_items() {
        for toggles in 0..=2 {
            let mut s = upload(true);
            s.remote.items.truncate(1);
            std::mem::swap(&mut s.local, &mut s.remote);
            s.prepare_transfer("download");
            let c = s.conflict.as_ref().unwrap();
            assert_eq!((c.pairs.len(), c.remaining(), c.unlisted()), (1, 2, 2));
            assert_eq!(c.choice, "skip");
            assert!(!c.all);
            s.last_page = 0;
            s.transfer_action("replace");
            for _ in 0..toggles {
                s.transfer_action("all");
            }
            s.transfer_action("continue");
            if toggles != 1 {
                let (_, skip) = s.queue.pop_front().unwrap();
                assert_eq!(skip["conflict"], "skip");
                assert_eq!(skip["names"], json!(&s.remote.selection()[1..]));
            }
            let (_, batch) = s.queue.pop_front().unwrap();
            assert_eq!(batch["conflict"], "replace");
            let count = if toggles == 1 { 3 } else { 1 };
            assert_eq!(batch["names"], json!(&s.remote.selection()[..count]));
            assert!(s.queue.is_empty());
        }
    }

    #[test]
    fn last_visible_upload_preserves_prior_choices_and_excludes_known_nonmatches() {
        for incomplete in [false, true] {
            let mut s = upload(incomplete);
            s.prepare_transfer("upload");
            s.last_page = 0;
            s.transfer_action("keepBoth");
            s.transfer_action("continue");
            assert_eq!(
                s.conflict.as_ref().unwrap().remaining(),
                usize::from(incomplete)
            );
            s.last_page = 0;
            s.transfer_action("replace");
            s.transfer_action("all");
            assert_eq!(s.conflict.as_ref().unwrap().all, incomplete);
            s.transfer_action("continue");
            if !incomplete {
                let (_, skip) = s.queue.pop_front().unwrap();
                assert_eq!(skip["conflict"], "skip");
                assert_eq!(skip["names"][0]["name"], "unknown");
            }
            let (_, replace) = s.queue.pop_front().unwrap();
            assert_eq!(replace["conflict"], "replace");
            let end = if incomplete { 3 } else { 2 };
            assert_eq!(replace["names"], json!(&s.local.selection()[1..end]));
            let (_, keep) = s.queue.pop_front().unwrap();
            assert_eq!(keep["conflict"], "keepBoth");
            assert_eq!(keep["names"], json!(&s.local.selection()[..1]));
            assert!(s.queue.is_empty());
        }
    }

    #[test]
    fn individual_skip_omits_files_but_keeps_folders_and_unlisted_names() {
        let mut s = upload(true);
        s.prepare_transfer("upload");
        for _ in 0..2 {
            s.last_page = 0;
            s.transfer_action("continue");
        }
        let (_, batch) = s.queue.pop_front().unwrap();
        assert_eq!(batch["conflict"], "skip");
        assert_eq!(
            batch["names"],
            json!([
                {"name":"Docs","isFolder":true}, {"name":"unknown","isFolder":false}
            ])
        );
        assert!(s.queue.is_empty());
    }

    #[test]
    fn incomplete_upload_without_matches_uses_one_batch_and_cancel_sends_nothing() {
        let mut s = upload(true);
        s.remote.items.clear();
        for cancel in [true, false] {
            s.prepare_transfer("upload");
            assert!(s.conflict.as_ref().unwrap().pairs.is_empty());
            s.last_page = 0;
            s.transfer_action("keepBoth");
            if cancel {
                s.cancel_dialog();
                assert!(s.conflict.is_none() && s.queue.is_empty());
            } else {
                s.transfer_action("continue");
                let (_, batch) = s.queue.pop_front().unwrap();
                assert_eq!(batch["conflict"], "keepBoth");
                assert_eq!(batch["names"], json!(s.local.selection()));
                assert!(s.queue.is_empty());
            }
        }
    }

    fn managed() -> Sites {
        Sites {
            hello: json!({"managed":true,"hostKind":"windows","serverName":"Studio","capabilities":["sites","folders"]}),
            site: json!({"id":"backup","name":"Archive","kind":"sftp","host":"storage.example","port":22}),
            ..Sites::default()
        }
    }

    #[test]
    fn managed_windows_cannot_enumerate_local_paths_even_with_picker_capability() {
        let mut s = managed();
        s.hello["capabilities"] = json!(["sites", "folderPicker", "folders"]);
        s.read_local(r"C:\workspace\fixture");
        assert!(!s.local_pending());
        let (tx, rx) = mpsc::channel();
        tx.send(Ok(Pane {
            path: "stale desktop path".into(),
            ..Pane::default()
        }))
        .unwrap();
        s.local_rx = Some(rx);
        assert!(!s.poll_local());
        assert!(s.local.path.is_empty());
        s.hello["serverName"] = Value::Null;
        assert_eq!(s.machine(), "Managed Host");
        s.hello["managed"] = json!(false);
        s.hello["serverName"] = json!("untrusted");
        assert_eq!(s.machine(), "This PC");
    }

    #[test]
    fn sync_and_conflict_reviews_distinguish_managed_host_and_storage() {
        let mut s = managed();
        let plan = json!({"count":1,"bytes":2,"newerThere":1});
        for (direction, from, to) in [
            ("upload", "Host: Studio", "Archive"),
            ("download", "Archive", "Host: Studio"),
        ] {
            let req = json!({"direction":direction,"siteId":"backup","siteName":"Archive","localFolder":"/work","remoteFolder":"/archive"});
            assert_eq!(s.batch_route(&req, false), format!("{from} → {to}"));
            s.review_sync(req.clone(), &plan);
            let c = s.confirm.as_ref().unwrap();
            assert!(c.lines[0].starts_with(&format!("From: {from}")));
            assert!(c.lines[1].starts_with(&format!("To: {to}")));
            let body = c.lines.join("\n");
            for part in ["/work", "/archive", "storage.example:22"] {
                assert!(body.contains(part))
            }
            assert!(!body.to_lowercase().contains("this pc"));
            assert_eq!(c.cmd.1, req);
        }
        let between = json!({"direction":"between","siteName":"Archive","targetSiteName":"Offsite","localFolder":"ignored"});
        assert_eq!(s.batch_route(&between, true), "Archive → Offsite");
        assert_eq!(
            s.review_route(&between, "Offsite · /vault")[2],
            "To: Offsite · /vault"
        );
    }

    #[test]
    fn transfer_height_clamps_default_on_short_window_and_persists_roundtrip() {
        let mut s = Sites {
            visible: true,
            expanded: true,
            ..Sites::default()
        };
        let short = Rect::new(0., 0., 900., 140.);
        assert_eq!(s.layout_transfers(short, 26.), 114.);

        let bounds = Rect::new(10., 50., 900., 800.);
        assert_eq!(s.layout_transfers(bounds, 0.), 300.);
        assert!(s.transfer_event(&Event::Press {
            button: Button::Left,
            x: 100.,
            y: 552.,
            clicks: 1,
        }));
        assert!(s.transfer_event(&Event::PointerMove { x: 100., y: 492. }));
        assert_eq!(s.transfer_height, Some(360.));
        assert!(s.transfer_event(&Event::Release {
            button: Button::Left,
            x: 100.,
            y: 492.,
        }));

        let mut saved = json!({});
        s.save_local_navigation(&mut saved);
        let mut restored = Sites::default();
        restored.restore_local_navigation(&saved, "");
        assert_eq!(restored.transfer_height, Some(360.));
        restored.visible = true;
        restored.expanded = true;
        assert_eq!(restored.layout_transfers(bounds, 0.), 360.);

        restored.dialog = Dialog::Confirm;
        assert!(!restored.transfer_event(&Event::Press {
            button: Button::Left,
            x: 100.,
            y: 492.,
            clicks: 1,
        }));
    }

    #[test]
    fn transfer_reply_opens_running_tab_and_guards_empty_problem_and_folder_file_actions() {
        let mut s = Sites {
            visible: true,
            expanded: true,
            transfers: vec![
                json!({"id":"r","state":"running"}),
                json!({"id":"f","state":"failed","files":1,"filesFailed":1,"problem":""}),
                json!({"id":"d","state":"done"}),
            ],
            detail: "r".into(),
            files: vec![
                json!({"path":"dir","isFolder":true,"state":"running"}),
                json!({"path":"dir/a.bin","isFolder":false,"state":"running"}),
            ],
            ..Sites::default()
        };
        assert_eq!(
            actions(&s.transfers[1]),
            vec![("retry", "Retry"), ("clear", "Remove")]
        );

        s.batch_action("file:stopFile:0");
        assert!(s.queue.is_empty());
        s.batch_action("file:stopFile:1");
        assert_eq!(
            s.queue.pop_front(),
            Some((
                "sites.transfer.stopFile".into(),
                json!({"id":"r","path":"dir/a.bin"})
            ))
        );

        for cmd in [
            "sites.transfer.start",
            "sites.transfer.safeDownload",
            "sites.sync.run",
            "sites.transfer.retry",
            "sites.transfer.resume",
        ] {
            s.filter_action("tab:failed");
            assert!(s.filters.batches(&s.transfers).buttons()[1].2);
            s.transfer_reply(cmd, &json!({"id":"f"}), &json!({"ok":true}));
            assert!(s.filters.batches(&s.transfers).buttons()[0].2, "{cmd}");
            s.queue.clear();
        }

        s.filter_action("tab:done");
        s.transfer_reply(
            "sites.transfer.clear",
            &json!({"id":"d"}),
            &json!({"ok":true}),
        );
        assert!(s.filters.batches(&s.transfers).buttons()[2].2);
    }
}
