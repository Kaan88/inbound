//! Explicit provider review, with one outstanding request per batch.
use super::*;

#[cfg(test)]
mod cached_only;
mod files;
#[cfg(test)]
mod retry;
#[cfg(test)]
mod tests;
pub(super) use files::TorrentFiles;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct CachedOnlyBatch {
    pub(super) cached: usize,
    pub(super) eligible: usize,
    pub(super) torbox: usize,
    pub(super) local: usize,
    pub(super) applied: bool,
}

#[derive(Default, PartialEq, Eq)]
pub(super) enum Panel {
    #[default]
    Closed,
    Links,
    Category,
    Files,
}

#[derive(PartialEq, Eq)]
pub(super) enum Route {
    Plain,
    Direct,
    Unknown,
    Recheck,
    Unsupported,
    Unconfirmed,
    Hoster,
    TorBoxWeb,
    LocalMagnet,
    Folder(String, String, String),
    Torrent,
}

impl Route {
    pub(super) fn direct(&self) -> bool {
        matches!(self, Self::Plain | Self::Direct)
    }
    pub(super) fn remote(&self) -> bool {
        matches!(
            self,
            Self::Hoster | Self::Folder(..) | Self::Torrent | Self::TorBoxWeb
        )
    }
    pub(super) fn name(&self) -> &'static str {
        match self {
            Self::Plain => "Unchecked",
            Self::Direct => "Direct",
            Self::Unknown => "Can't tell",
            Self::Recheck => "Recheck",
            Self::Unsupported => "Unsupported",
            Self::Unconfirmed => "Unconfirmed",
            Self::Hoster => "Hoster",
            Self::TorBoxWeb => "TorBox",
            Self::LocalMagnet => "This PC",
            Self::Folder(..) => "Folder",
            Self::Torrent => "Provider",
        }
    }
}

impl Row {
    pub(super) fn clear_hints(&mut self) {
        self.ordinary_link = false;
        self.web_account = None;
        self.cached = None;
        // A cached-only restriction belongs to the user's input, not the
        // provider's latest cache observation or account.
        self.torrent_badge = None;
    }

    pub(super) fn is_cached(&self) -> bool {
        self.cached == Some(true)
            && !self.accepted
            && matches!(self.via, Route::Torrent | Route::LocalMagnet)
    }

    pub(super) fn eligible(&self) -> bool {
        self.via == Route::LocalMagnet
            || self.via.remote()
            || (self.problem.is_none() && self.via.direct())
    }

    fn candidate(&self, local: bool) -> bool {
        !self.accepted
            && self.via != Route::Unconfirmed
            && (self.problem.is_none()
                || local
                    && self
                        .input_route()
                        .is_some_and(|(name, _)| matches!(name, "Magnet" | "Torrent")))
    }
}

pub(super) enum Save {
    CategoryRead,
    CategoryReady(Value, String),
    CategoryWrite(String),
    PackageRead(String, Vec<String>),
    PackageWaiting(String, Vec<String>),
    PackageReady(String),
    PackageWrite,
}

#[derive(Default)]
pub(super) struct Review {
    pub(super) routes_stale: bool,
    pub(super) panel: Panel,
    pub(super) saving: Option<Save>,
    index: usize,
    pending: Option<usize>,
    checks: VecDeque<usize>,
    // Only the visible pair lives in the form. Moving the editors preserves
    // masking and avoids making plaintext copies on every page turn.
    passwords: HashMap<usize, (Editor, Editor)>,
    later: bool,
    file_rect: Option<Rect>,
    file_press: Option<String>,
}

impl Review {
    pub(super) fn checking(&self) -> bool {
        self.pending.is_some() || !self.checks.is_empty()
    }
}

pub(super) fn full_path(path: &str) -> bool {
    path.starts_with('/')
        || path.starts_with(r"\\")
        || matches!(path.as_bytes(), [drive, b':', b'/' | b'\\', ..] if drive.is_ascii_alphabetic())
}

// A hoster path may itself be an opaque key. Show only an ordinary-looking
// leaf with an extension; never echo userinfo, parent paths, queries or IDs.
fn password_target(url: &str) -> String {
    let Ok((host, leaf)) = address(url) else {
        return "Hoster link".into();
    };
    if !host
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || ".-:[]".contains(c))
    {
        return "Hoster link".into();
    }
    let leaf = leaf.replace("%20", " ");
    let file = leaf
        .rsplit_once('.')
        .filter(|(name, ext)| {
            !name.is_empty()
                && (1..=10).contains(&ext.len())
                && ext.bytes().all(|b| b.is_ascii_alphanumeric())
                && name
                    .chars()
                    .all(|c| c.is_alphanumeric() || " ._-()".contains(c))
                && name.split(['.', '-', '_']).all(|part| part.len() <= 32)
        })
        .map_or("Hoster link", |_| leaf.as_str());
    format!("{host} · {file}")
}

impl Add {
    pub(super) fn provider_changed(&mut self) {
        if matches!(self.choices.menu, Some(choices::Menu::Route(_))) {
            self.choices.menu = None;
            self.tab_order.clear();
        }
        for row in &mut self.rows {
            row.clear_hints();
        }
        self.review_state.routes_stale = true;
        self.review_state.checks.clear();
        self.refresh_routes();
    }

    // Keep reply correlation and the original route intact while a write
    // is outstanding. Never rebuild the draft from text: that would make
    // accepted and unconfirmed rows eligible for resubmission.
    pub(super) fn refresh_routes(&mut self) {
        if !self.review_state.routes_stale
            || self.submission.is_some()
            || self.review_state.saving.is_some()
            || self.review_state.pending.is_some()
        {
            return;
        }
        self.review_state.routes_stale = false;
        if !self
            .rows
            .iter()
            .any(|r| r.candidate(self.managed.is_none()))
        {
            return;
        }
        self.invalidate();
        self.forget_auth();
        self.clear_passwords();
        if self.review_state.panel == Panel::Files {
            self.review_state.panel = Panel::Links;
            self.control = Some("add.review.done".into());
        }
        let mut changed = false;
        for (i, row) in self.rows.iter_mut().enumerate() {
            if !row.candidate(self.managed.is_none()) || row.via == Route::Plain {
                continue;
            }
            changed = true;
            // An old account's file IDs must not go to a new account.
            // Unknown files after a fresh check must ask, never take all.
            if row.files.take().is_some() {
                self.review_state.later = true;
            }
            // A local magnet is independent of account availability. Only
            // retire provider metadata; changing keys must not change peers.
            if row.via == Route::LocalMagnet {
                continue;
            }
            if row.via == Route::TorBoxWeb {
                // A new account cannot inherit approval, and reverting to
                // direct must not start a download on the user's behalf.
                row.excluded = true;
                row.selected = false;
                row.via = Route::Recheck;
                row.label = format!("Link {} · Choose a route again", i + 1);
                continue;
            }
            row.via = if self.provider_configured || row.problem.is_some() {
                Route::Plain
            } else {
                // Losing a provider does not turn a confirmed folder/hoster
                // (or a prior direct choice) into an ordinary download.
                Route::Recheck
            };
            row.label = format!("Link {} · Check again", i + 1);
            row.selected = row.eligible()
                && !row.excluded
                && (!row.duplicate || !self.skip || row.allow_duplicate);
        }
        if changed {
            self.notice = "Provider availability changed. Review and check links again.".into();
        }
    }

    // A Start/Queue click authorizes checking the selected URLs only. A
    // magnet cache lookup or opening a local file needs the separate Check
    // links action, and provider submission needs review of the results.
    pub(super) fn check_before_submit(&mut self) -> Option<(String, Value)> {
        self.review_state.checks = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| {
                row.via == Route::Plain
                    && row.problem.is_none()
                    && !row.accepted
                    && (row.selected || self.rows.len() == 1)
            })
            .map(|(i, _)| i)
            .collect();
        self.invalidate();
        self.review_state.panel = Panel::Links;
        self.control = Some("add.review.done".into());
        self.notice = "Review the routes, then Start or Queue.".into();
        self.classify_next()
    }

    pub(super) fn cached_only_batch(&self) -> Option<CachedOnlyBatch> {
        if self.rows.len() <= 1
            || self.managed.is_some()
            || self.auth
            || !self.provider_configured
            || self.uncertain.is_some()
            || self.review_state.routes_stale
            || self.complete
            || self.needs_classification()
        {
            return None;
        }
        let mut cached = 0usize;
        let mut switchable_non_cached = 0usize;
        let mut torbox = 0usize;
        let mut local = 0usize;
        let mut applied = true;
        for (i, row) in self.rows.iter().enumerate() {
            if !row.selected || row.accepted || !row.eligible() {
                continue;
            }
            if row.via == Route::LocalMagnet && (!self.local_torrents || self.torrents_disabled)
                || row.via == Route::TorBoxWeb && !self.ordinary_web
            {
                return None;
            }
            if row.via.remote() {
                torbox += 1;
            } else {
                local += 1;
            }
            if row.is_cached() {
                if row.via == Route::LocalMagnet && !self.row_can_switch(i) {
                    return None;
                }
                cached += 1;
                applied &= row.via == Route::Torrent && row.only_if_cached;
            } else if self.row_can_switch(i) {
                switchable_non_cached += 1;
                applied &= !row.via.remote();
            } else if row.via.remote() {
                // An uncached/unknown provider-only row (hoster, folder, .torrent file,
                // or uncached magnet without local torrents) cannot move to This PC and
                // must not be approved uncached by this action.
                return None;
            }
        }
        if cached == 0 || switchable_non_cached == 0 {
            return None;
        }
        Some(CachedOnlyBatch {
            cached,
            eligible: cached + switchable_non_cached,
            torbox,
            local,
            applied,
        })
    }

    pub(super) fn apply_cached_only(&mut self) -> bool {
        if !matches!(self.review_state.panel, Panel::Closed | Panel::Links)
            || self.busy()
            || self.probe.is_some()
        {
            return false;
        }
        let Some(batch) = self.cached_only_batch() else {
            return false;
        };
        if batch.applied {
            return false;
        }
        for i in 0..self.rows.len() {
            if !self.rows[i].selected || self.rows[i].accepted || !self.rows[i].eligible() {
                continue;
            }
            if self.rows[i].is_cached() {
                let row = &mut self.rows[i];
                if row.via != Route::Torrent {
                    row.via = Route::Torrent;
                    row.label = format!("Link {} · {}", i + 1, row.via.name());
                }
                row.only_if_cached = true;
            } else if self.row_can_switch(i) {
                let target = if self.rows[i].ordinary_link {
                    Route::Direct
                } else {
                    Route::LocalMagnet
                };
                let row = &mut self.rows[i];
                if row.via != target {
                    row.via = target;
                    row.label = format!("Link {} · {}", i + 1, row.via.name());
                }
                row.only_if_cached = false;
            }
        }
        self.notice =
            "Using TorBox for cached items only. Other selected links will download on this PC."
                .into();
        self.control = Some(
            if self.review_state.panel == Panel::Links {
                "add.review.done"
            } else {
                "add.cancel"
            }
            .into(),
        );
        true
    }

    pub(super) fn busy(&self) -> bool {
        self.submission.is_some()
            || self.picking
            || self.review_state.checking()
            || self.review_state.saving.is_some()
    }

    pub(super) fn reset_review(&mut self) {
        self.review_state = Review::default();
        self.clear_passwords();
        for i in [CATEGORY, EXTENSIONS] {
            self.fields[i] = Editor::new(i);
        }
    }

    pub(super) fn clear_passwords(&mut self) {
        self.review_state.passwords.clear();
        for i in [SITE, ARCHIVE, PACKAGE] {
            self.fields[i] = Editor::new(i);
        }
    }

    fn show_link(&mut self, index: usize) {
        let review = &mut self.review_state;
        if review.index == index {
            return;
        }
        let (site, archive) = review
            .passwords
            .remove(&index)
            .unwrap_or_else(|| (Editor::new(SITE), Editor::new(ARCHIVE)));
        let site = std::mem::replace(&mut self.fields[SITE], site);
        let archive = std::mem::replace(&mut self.fields[ARCHIVE], archive);
        if !site.field.is_empty() || !archive.field.is_empty() {
            review.passwords.insert(review.index, (site, archive));
        }
        review.index = index;
    }

    pub(super) fn review_action(&mut self, action: &str) -> Option<(String, Value)> {
        let i = self.review_state.index;
        if let Some(command) = action.strip_prefix("files.") {
            self.files_action(command);
            return None;
        }
        match action {
            "category" => {
                self.review_state.panel = Panel::Category;
                self.focus = CATEGORY;
                self.control = None;
            }
            "create" if self.review_state.panel == Panel::Category => {
                if self.value(CATEGORY).is_none() {
                    self.notice = "Enter a category name.".into();
                    return None;
                }
                self.review_state.saving = Some(Save::CategoryRead);
                return Some(("settings.get".into(), json!({})));
            }
            "open" => {
                self.due = None;
                self.review_state.panel = Panel::Links;
                self.control = Some("add.review.done".into());
            }
            "done" => {
                self.review_state.panel = Panel::Closed;
                self.control = Some("add.cancel".into());
            }
            "prev" if i > 0 => {
                self.show_link(i - 1);
                self.control = Some("add.review.prev".into());
            }
            "next" if i + 1 < self.rows.len() => {
                self.show_link(i + 1);
                self.control = Some("add.review.next".into());
            }
            "later" => self.review_state.later = !self.review_state.later,
            "direct" if self.review_state.panel == Panel::Links => {
                let row = self.rows.get_mut(i)?;
                if row.via == Route::Unknown && row.problem.is_none() && !row.accepted {
                    row.via = Route::Direct;
                    row.label = format!("Link {} · Direct by request", i + 1);
                    row.selected =
                        !row.excluded && (!self.skip || !row.duplicate || row.allow_duplicate);
                }
            }
            "check" | "retry"
                if self.review_state.panel == Panel::Links
                    && self.probe.is_none()
                    && !self.auth
                    && self.uncertain.is_none() =>
            {
                let local = self.managed.is_none();
                let checks: VecDeque<_> = self
                    .rows
                    .iter()
                    .enumerate()
                    .filter(|(n, r)| {
                        r.candidate(local)
                            && if action == "retry" {
                                *n == i
                            } else {
                                r.via == Route::Plain && (r.selected || r.problem.is_some())
                            }
                    })
                    .map(|(n, _)| n)
                    .collect();
                if checks.is_empty() {
                    return None;
                }
                self.invalidate();
                self.review_state.checks = checks;
                return self.classify_next();
            }
            _ => {}
        }
        None
    }

    pub(super) fn classify_next(&mut self) -> Option<(String, Value)> {
        if self.review_state.pending.is_some() {
            return None;
        }
        let index = self.review_state.checks.pop_front()?;
        self.show_link(index);
        self.review_state.pending = Some(index);
        let row = &self.rows[index];
        let with_files = self.managed.is_none()
            && row
                .input_route()
                .is_some_and(|(name, _)| matches!(name, "Magnet" | "Torrent"));
        Some((
            "remote.classify".into(),
            json!({"text":row.url,"withFiles":with_files}),
        ))
    }

    pub(super) fn classification_failed(&mut self) {
        if self.review_state.pending.is_none() {
            return;
        }
        if self.review_state.routes_stale {
            self.review_state.pending = None;
            return;
        }
        self.classified(&Value::Null);
        while let Some(i) = self.review_state.checks.pop_front() {
            self.review_state.pending = Some(i);
            self.classified(&Value::Null);
        }
        self.notice = "Check failed. Confirmed routes were kept. Retry the check.".into();
    }

    pub(super) fn classified(&mut self, p: &Value) {
        let Some(i) = self.review_state.pending.take() else {
            return;
        };
        if self.review_state.routes_stale {
            return;
        }
        let single = self.rows.len() == 1;
        let row = &mut self.rows[i];
        // Cache status is per check. Route choices belong to the last
        // confirmed classification, even when a retry fails.
        row.torrent_badge = None;
        row.cached = None;
        let web = row.problem.is_none();
        let field = |key: &str| p[key].as_str().filter(|s| !s.trim().is_empty());
        let magnet_cached = if p["ok"] == true
            && self.managed.is_none()
            && field("kind") == Some("magnet")
            && row.input_route().is_some_and(|(kind, _)| kind == "Magnet")
        {
            p["cached"].as_bool()
        } else {
            None
        };
        let unavailable = p["hosterAvailable"] == false
            || p["hosterDailyLinksLeft"] == 0
            || p["hosterDailyBytesLeft"] == 0;
        let route = match field("kind") {
            _ if p["ok"] != true => Route::Unknown,
            Some("undetermined") => Route::Unknown,
            Some("ordinaryLink") if web && p["checkIncomplete"] == true => Route::Unknown,
            Some("ordinaryLink" | "providerDirectLink") if web => Route::Direct,
            Some("hosterLink") if web => Route::Hoster,
            Some("folderLink") if web => {
                match (field("provider"), field("itemKind"), field("itemId")) {
                    (Some(provider), Some(kind), Some(id)) => {
                        Route::Folder(provider.into(), kind.into(), id.into())
                    }
                    _ => Route::Unsupported,
                }
            }
            Some("magnet")
                if self.managed.is_none()
                    && row.input_route().is_some_and(|(kind, _)| kind == "Magnet") =>
            {
                Route::Torrent
            }
            Some("torrentFile")
                if self.managed.is_none()
                    && row.input_route().is_some_and(|(kind, _)| kind == "Torrent") =>
            {
                Route::Torrent
            }
            _ => Route::Unsupported,
        };
        let local_magnet = row.via == Route::LocalMagnet;
        if (row.via.remote() || local_magnet || row.ordinary_link)
            && matches!(route, Route::Unknown | Route::Unsupported)
        {
            self.notice = "Retry inconclusive. Keeping the confirmed route.".into();
            return;
        }
        let ordinary = route == Route::Direct && field("kind") == Some("ordinaryLink");
        let torbox_web = row.via == Route::TorBoxWeb;
        let revision = field("webAccountRevision")
            .filter(|_| field("webProvider") == Some("torbox"))
            .filter(|r| !r.is_empty())
            .map(str::to_owned);
        let changed_web =
            row.ordinary_link && (!ordinary || (torbox_web && row.web_account != revision));
        row.web_account = revision;
        if route == Route::Torrent && row.files.is_some() && p["files"].is_null() {
            row.torrent_badge = TorrentBadge::read(p);
            row.cached = magnet_cached;
            self.notice = "File list unavailable. Keeping the previous file selection.".into();
            return;
        }
        if row.via != route {
            self.fields[SITE] = Editor::new(SITE);
            self.fields[ARCHIVE] = Editor::new(ARCHIVE);
            self.review_state.passwords.remove(&i);
        }
        row.via = route;
        if row.via == Route::Torrent {
            let mut fresh = TorrentFiles::read(p);
            if let (Some(new), Some(previous)) = (&mut fresh, &row.files) {
                new.restore_selection(previous);
            }
            // An empty or malformed refresh blocks submission. Keep prior
            // choices for reconciliation if the file list becomes available.
            if !p["files"].is_null() && fresh.is_none() {
                row.via = Route::Unsupported;
            } else {
                if fresh.as_ref().is_some_and(|files| !files.available()) {
                    row.via = Route::Unsupported;
                }
                row.files = fresh;
            }
        } else {
            row.files = None;
        }
        row.ordinary_link = ordinary;
        if row.via == Route::Torrent {
            row.torrent_badge = TorrentBadge::read(p);
            row.cached = magnet_cached;
            // Validate and retain provider files before applying the local default.
            let default_local = single
                && magnet_cached == Some(true)
                && self.local_torrents
                && !self.torrents_disabled
                && !self.prefer_torrent_provider
                && !row.only_if_cached
                && !row.provider_chosen;
            if local_magnet || default_local {
                row.via = Route::LocalMagnet;
            }
        } else {
            if ordinary && torbox_web && !changed_web {
                row.via = Route::TorBoxWeb;
            }
        }
        // Persist the exclusion through further retries, including recovery
        // from a malformed file list that invalidated a local choice.
        if changed_web || (local_magnet && row.via != Route::LocalMagnet) {
            row.excluded = true;
            self.notice = "Route changed. Review and select the link again.".into();
        }
        let limited = row.via == Route::Hoster && unavailable;
        row.label = format!(
            "Link {} · {}",
            i + 1,
            if limited {
                "Hoster unavailable or daily limit reached"
            } else {
                row.via.name()
            }
        );
        row.excluded |= limited;
        row.selected = row.eligible()
            && !row.excluded
            && (!self.skip || !row.duplicate || row.allow_duplicate);
        if self.review_state.checks.is_empty() {
            let first = self
                .rows
                .iter()
                .position(|r| r.via == Route::Unknown)
                .or_else(|| {
                    self.rows
                        .iter()
                        .position(|r| r.selected && r.files.is_some() && r.via == Route::Torrent)
                })
                .unwrap_or(i);
            self.show_link(first);
        }
    }

    pub(super) fn remote_request(&self, i: usize, mode: &str) -> (String, Value) {
        let row = &self.rows[i];
        let approve_uncached = !(row.only_if_cached && row.via == Route::Torrent);
        let mut body = json!({"destination":self.destination(),
            "queueId":self.queues.get(self.queue).map_or(0,|q|q.id),
            "startMode":mode,"approveUncached":approve_uncached});
        match &row.via {
            Route::TorBoxWeb => {
                body["input"] = json!(row.url);
                body["webProvider"] = json!("torbox");
                body["expectedWebAccount"] = json!(row.web_account);
            }
            Route::Folder(provider, kind, id) => {
                body["provider"] = json!(provider);
                body["itemKind"] = json!(kind);
                body["itemId"] = json!(id);
                body["selection"] = json!("ask");
            }
            Route::Torrent | Route::Hoster => {
                body["input"] = json!(row.url);
                if let Some(files) = &row.files {
                    files.write(&mut body);
                } else if row.via == Route::Torrent && self.review_state.later {
                    body["selection"] = json!("ask");
                }
                if row.via == Route::Hoster && self.managed.is_none() {
                    let pair = if self.review_state.index == i {
                        Some((&self.fields[SITE], &self.fields[ARCHIVE]))
                    } else {
                        self.review_state.passwords.get(&i).map(|(a, b)| (a, b))
                    };
                    if let Some((site, archive)) = pair {
                        for (key, e) in [("linkPassword", site), ("archivePassword", archive)] {
                            if !e.field.is_empty() {
                                body[key] = json!(e.field.text());
                            }
                        }
                    }
                }
            }
            _ => unreachable!("only provider routes use remote.add"),
        }
        ("remote.add".into(), body)
    }

    pub(super) fn save_next(&mut self) -> Option<(String, Value)> {
        let saving = &mut self.review_state.saving;
        match saving.take()? {
            Save::CategoryReady(settings, id) => {
                *saving = Some(Save::CategoryWrite(id));
                Some((
                    "settings.update".into(),
                    json!({"expectedRevision":settings["revision"],"settings":settings}),
                ))
            }
            Save::PackageRead(key, ids) => {
                *saving = Some(Save::PackageWaiting(key, ids));
                Some(("settings.get".into(), json!({})))
            }
            Save::PackageReady(id) => {
                *saving = Some(Save::PackageWrite);
                let request = json!({"packageId":id,"password":self.fields[PACKAGE].field.text()});
                self.fields[PACKAGE] = Editor::new(PACKAGE);
                Some(("archive.setPassword".into(), request))
            }
            waiting => {
                *saving = Some(waiting);
                None
            }
        }
    }

    pub(super) fn save_failed(&mut self) {
        let Some(save) = self.review_state.saving.take() else {
            return;
        };
        self.notice = if matches!(
            save,
            Save::CategoryRead | Save::CategoryReady(..) | Save::CategoryWrite(_)
        ) {
            "Category not confirmed. Check Options before retrying.".into()
        } else {
            self.submission = None;
            self.apply_pending_settings();
            self.clear_passwords();
            "Review added jobs. Package password not confirmed; check Archives.".into()
        };
    }

    pub(super) fn saved(&mut self, kind: &str, p: &Value) {
        let settings = &p["settings"];
        let saving = &mut self.review_state.saving;
        if p["ok"] != true {
            self.save_failed();
            return;
        }
        match saving.as_ref() {
            Some(Save::CategoryRead)
                if matches!(kind, "settings.get" | "settings.result")
                    && settings["revision"].is_u64()
                    && settings["customCategories"].is_array() =>
            {
                let mut fresh = settings.clone();
                let id = Uuid::new_v4().simple().to_string();
                let extensions: Vec<_> = self
                    .value(EXTENSIONS)
                    .unwrap_or_default()
                    .split(|c: char| c.is_whitespace() || matches!(c, ',' | ';'))
                    .filter(|e| !e.is_empty())
                    .collect();
                fresh["customCategories"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({
                        "id":id,"name":self.value(CATEGORY),"extensions":extensions,
                        "destinationDirectory":self.destination().unwrap_or_default()
                    }));
                self.review_state.saving = Some(Save::CategoryReady(fresh, id));
            }
            Some(Save::CategoryWrite(id))
                if matches!(kind, "settings.update" | "settings.result") =>
            {
                let id = id.clone();
                let Some(_) = settings["customCategories"]
                    .as_array()
                    .filter(|items| items.iter().any(|c| c["id"] == id && c["name"].is_string()))
                else {
                    self.save_failed();
                    return;
                };
                *saving = None;
                self.update_settings(settings);
                self.category = self
                    .categories
                    .iter()
                    .position(|c| c.0 == id)
                    .unwrap_or_default();
                self.refresh_category_folder();
                self.fields[CATEGORY] = Editor::new(CATEGORY);
                self.fields[EXTENSIONS] = Editor::new(EXTENSIONS);
                self.focus = 0;
                self.control = Some("add.category".into());
                self.review_state.panel = Panel::Closed;
                self.notice = "Category saved and selected.".into();
            }
            Some(Save::PackageWaiting(key, ids))
                if matches!(kind, "settings.get" | "settings.result") =>
            {
                // A package key isn't a package ID. Verify both ownership and
                // membership before transmitting an extraction secret.
                let package = settings["downloadGroups"]
                    .as_array()
                    .and_then(|groups| {
                        groups.iter().find(|g| {
                            g["key"].as_str() == Some(key.as_str())
                                && g["jobIds"].as_array().is_some_and(|members| {
                                    members.len() == ids.len()
                                        && ids.iter().all(|id| {
                                            members.iter().any(|m| m.as_str() == Some(id.as_str()))
                                        })
                                })
                        })
                    })
                    .and_then(|g| g["id"].as_str())
                    .filter(|id| !id.is_empty());
                if let Some(id) = package {
                    *saving = Some(Save::PackageReady(id.into()));
                } else {
                    self.save_failed();
                }
            }
            Some(Save::PackageWrite)
                if matches!(kind, "archive.setPassword" | "archive.actionResult") =>
            {
                *saving = None;
                self.finish_if_done();
            }
            _ => self.save_failed(),
        }
    }

    pub(super) fn draw_review(&mut self, ui: &mut Form<'_, '_>, card: Rect, s: f32) {
        if self.review_state.panel == Panel::Files {
            self.draw_files(ui, card, s);
            return;
        }
        let w = card.w - 24.;
        let r =
            |x, y, width, height| Rect::new(card.x + 12. + x, card.y + y * s, width, height * s);
        ui.button(r(w - 64., 6., 64., 26.), "add.review.done", "Done", false);
        if self.review_state.panel == Panel::Category {
            ui.label(
                r(0., 6., w - 72., 26.),
                "Create a saved category using the destination below",
            );
            ui.editor(
                self,
                CATEGORY,
                r(0., 40., w * 0.45, 32.),
                "New category name",
            );
            ui.editor(
                self,
                EXTENSIONS,
                r(w * 0.45 + 8., 40., w * 0.55 - 8., 32.),
                "Optional extensions: zip 7z rar",
            );
            ui.label(
                r(0., 79., w, 24.),
                "Matching extensions apply to future downloads. Leave blank for manual selection.",
            );
            ui.label(
                r(0., 108., w - 144., 28.),
                "Saves immediately, even if you cancel this download.",
            );
            ui.button(
                r(w - 138., 108., 138., 28.),
                "add.review.create",
                "Create category",
                true,
            );
            return;
        }
        let i = self.review_state.index;
        let local = self.managed.is_none();
        let Some(row) = self.rows.get(i) else {
            ui.label(r(0., 6., w - 70., 26.), "Paste links first.");
            return;
        };
        let name = if self.review_state.pending == Some(i) {
            "Checking…"
        } else if row.accepted {
            "Added"
        } else if row.problem.is_some() && row.via == Route::Plain {
            row.route().map_or("Unsupported", |r| r.0)
        } else {
            row.via.name()
        };
        let row_action = format!("add.row.{i}");
        ui.check(
            r(0., 6., w - 306., 26.),
            if row.eligible() && !row.accepted {
                &row_action
            } else {
                ""
            },
            &format!("{} / {} · {name}", i + 1, self.rows.len()),
            row.selected,
        );
        ui.button(
            r(w - 302., 6., 30., 26.),
            if i > 0 { "add.review.prev" } else { "" },
            "‹",
            false,
        );
        ui.button(
            r(w - 268., 6., 30., 26.),
            if i + 1 < self.rows.len() {
                "add.review.next"
            } else {
                ""
            },
            "›",
            false,
        );
        let check = row.via == Route::Plain;
        let enabled = !self.auth
            && self.probe.is_none()
            && self.uncertain.is_none()
            && if check {
                self.rows.iter().any(|r| {
                    r.candidate(local)
                        && r.via == Route::Plain
                        && (r.selected || r.problem.is_some())
                })
            } else {
                row.candidate(local)
            };
        ui.button(
            r(w - 232., 6., 160., 26.),
            if !enabled {
                ""
            } else if check {
                "add.review.check"
            } else {
                "add.review.retry"
            },
            if check { "Check links" } else { "Retry check" },
            false,
        );
        let disclosure = if self.auth {
            "Turn off HTTP authentication before a provider check.".into()
        } else if !local {
            format!(
                "Check, Start or Queue sends full URLs and queries to {}.",
                self.target_name()
            )
        } else {
            "Check sends URLs and torrent paths to this PC’s Host and magnet hashes to the provider.".into()
        };
        ui.label(r(0., 35., w, 21.), &disclosure);
        let hoster = row.via == Route::Hoster && local && !row.accepted;
        let cached_batch = self.cached_only_batch();
        if hoster {
            ui.label(
                r(0., 56., w, 21.),
                &format!(
                    "{} · Start or Queue approves uncached fetches.",
                    password_target(&row.url)
                ),
            );
        } else if row.only_if_cached && row.via == Route::Torrent {
            ui.label(
                r(0., 56., w, 21.),
                "Cached only for this item. Other TorBox selections may approve uncached fetches.",
            );
        } else if cached_batch.is_some_and(|b| b.applied) {
            ui.label(
                r(0., 56., w, 21.),
                "Using TorBox for cached items only. Other selected links will download on this PC.",
            );
        } else {
            ui.label(
                r(0., 56., w, 21.),
                "Start or Queue approves provider fetches, including uncached items. Folders ask for files.",
            );
        }
        if let Some(files) = &row.files
            && (row.via == Route::Torrent || (row.via == Route::Unsupported && !files.available()))
        {
            ui.button(
                r(0., 79., w, 27.),
                if row.accepted {
                    ""
                } else {
                    "add.review.files.open"
                },
                &files.summary(),
                false,
            );
        } else if row.via == Route::Unknown && row.problem.is_none() {
            ui.button(
                r(0., 79., 200., 27.),
                "add.review.direct",
                "Download directly",
                false,
            );
        } else if row.via == Route::Torrent {
            ui.check(
                r(0., 79., w, 27.),
                "add.review.later",
                "Choose torrent files later when ready",
                self.review_state.later,
            );
        } else if hoster {
            ui.editor(
                self,
                SITE,
                r(0., 79., w * 0.5 - 4., 28.),
                "Site password → provider",
            );
            ui.editor(
                self,
                ARCHIVE,
                r(w * 0.5 + 4., 79., w * 0.5 - 4., 28.),
                "Archive password → extraction",
            );
        } else {
            ui.label(
                r(0., 79., w, 27.),
                if row.via == Route::Plain && self.provider_configured {
                    "Start and Queue check selected web links before submission."
                } else if row.via == Route::Plain {
                    "Unchecked web links download directly."
                } else {
                    &row.label
                },
            );
        }
        let show_package = local
            && self.package
            && self
                .rows
                .iter()
                .filter(|r| r.selected && r.via.direct())
                .count()
                > 1;
        let cached_slot = cached_batch.map(|batch| {
            let dark = ui.pal.pane[0] < 128;
            let good = if dark { [118, 213, 172] } else { [19, 116, 81] };
            let on_good = if dark { [11, 26, 36] } else { [255; 3] };
            if batch.applied {
                let text = "✓ TorBox for cached only";
                let width = (ui.p.measure(Face::Semibold, 11.5, text).ceil() + 20.).min(w);
                let rect = r(w - width, 114., width, 24.);
                ui.p.rbox(rect, 10., good);
                ui.p.text_center(Face::Semibold, 11.5, rect, text, on_good);
                width + 8.
            } else {
                let text = "Use TorBox for cached only";
                let width = (ui.p.measure(Face::Semibold, 12., text).ceil() + 20.).min(w);
                let rect = r(w - width, 112., width, 28.);
                let enabled = !self.busy() && self.probe.is_none();
                ui.p.frame(
                    rect,
                    6.,
                    if enabled { ui.pal.pane } else { ui.pal.field },
                    if enabled { ui.pal.accent } else { ui.pal.line },
                );
                let clip = ui.p.clip(rect.inset(2.));
                ui.p.text_center(
                    Face::Semibold,
                    12.,
                    rect,
                    text,
                    if enabled { ui.pal.accent } else { ui.pal.muted },
                );
                ui.p.restore(clip);
                if enabled {
                    ui.register(rect, "add.cachedOnly");
                }
                width + 8.
            }
        });
        if show_package {
            ui.editor(
                self,
                PACKAGE,
                r(0., 112., (w - cached_slot.unwrap_or(0.)).max(0.), 28.),
                "Package archive password · grouped direct links only",
            );
        }
    }
}
