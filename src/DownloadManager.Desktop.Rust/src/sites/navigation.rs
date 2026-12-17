//! Remote pane navigation. Keep host paging offsets and selection indices in the
//! original listing; filtering and the asynchronous Here sort are projections.
use super::*;
use mdshared_ui::breadcrumb::{
    A11yTarget, DrawLook, Layout, Overflow, PathBar, Segment, Separator, draw_pathbar,
};
use std::time::{Duration, Instant};

#[derive(PartialEq)]
struct Listing {
    endpoint: Value,
    path: String,
    revision: String,
    loaded: usize,
}

struct Trouble {
    listing: Listing,
    request: Value,
    problem: String,
    message: String,
    since: Instant,
    tries: usize,
    due: Option<Instant>,
}

struct Here {
    listing: Listing,
    names: BTreeSet<String>,
}

#[derive(PartialEq)]
struct Press {
    modal: bool,
    filters: compare::Filters,
    listing: Listing,
    remote_ready: bool,
    here_revision: u64,
    trouble: Option<String>,
    two: bool,
    second: Value,
    local_ready: bool,
    local: String,
    local_listing: String,
    local_loaded: usize,
    local_sort: String,
    local_descending: bool,
    remote_selection: Vec<Value>,
    local_selection: Vec<Value>,
    sort: String,
    descending: bool,
    query: String,
    expanded: bool,
    transfer_bulk: Vec<(&'static str, &'static str)>,
    detail: String,
    transfers: Vec<(String, String, String)>,
    files: Vec<(String, String)>,
}

#[derive(Default)]
pub(in crate::sites) struct Navigation {
    filter: Option<Editor>,
    focused: bool,
    bar: PathBar<usize>,
    layout: Option<Layout>,
    drawn: Option<Listing>,
    trouble: Option<Trouble>,
    batches: VecDeque<Here>,
    comparing: Option<Here>,
    here_revision: u64,
    press: Option<Press>,
}

fn segments(path: &str, root: &str) -> Vec<Segment<usize>> {
    // Keys are absolute prefix lengths, not labels (names can repeat).
    let mut out = vec![Segment::new(if root.is_empty() { "/" } else { root }, 1)];
    for (i, _) in path.match_indices('/') {
        let part = path[i + 1..].split('/').next().unwrap_or_default();
        if !part.is_empty() {
            out.push(Segment::new(part, i + 1 + part.len()));
        }
    }
    out
}

fn rank(v: &Value) -> u8 {
    match text(v, "here") {
        "notHere" => 1,
        "someOfIt" => 2,
        "olderHere" => 3,
        "different" => 4,
        "same" => 5,
        _ => 0,
    }
}

fn delay(tries: usize) -> Duration {
    Duration::from_secs(match tries {
        0 => 10,
        1 => 30,
        _ => 60,
    })
}

impl Sites {
    fn press_anchor(&self) -> Press {
        Press {
            modal: self.modal(),
            filters: self.filters,
            listing: self.listing_anchor(),
            remote_ready: self.remote.ready,
            here_revision: self.nav.here_revision,
            trouble: self.nav.trouble.as_ref().map(|t| t.problem.clone()),
            two: self.two,
            second: identity(&self.second.site),
            local_ready: self.local.ready,
            local: self.local.path.clone(),
            local_listing: self.local.listing.clone(),
            local_loaded: self.local.items.len(),
            local_sort: self.local.sort.clone(),
            local_descending: self.local.desc,
            remote_selection: self.remote.selection(),
            local_selection: self.local.selection(),
            sort: self.remote.sort.clone(),
            descending: self.remote.desc,
            query: self.query(),
            expanded: self.expanded,
            transfer_bulk: self
                .bulk_actions()
                .into_iter()
                .filter(|(op, _)| self.expanded || *op == "pause")
                .collect(),
            detail: if self.expanded {
                self.detail.clone()
            } else {
                String::new()
            },
            transfers: if self.expanded {
                self.transfers
                    .iter()
                    .map(|t| {
                        (
                            text(t, "id").to_owned(),
                            text(t, "state").to_owned(),
                            text(t, "problem").to_owned(),
                        )
                    })
                    .collect()
            } else {
                Vec::new()
            },
            files: if self.expanded && !self.detail.is_empty() {
                self.shown_files()
                    .iter()
                    .map(|f| (text(f, "path").to_owned(), text(f, "state").to_owned()))
                    .collect()
            } else {
                Vec::new()
            },
        }
    }

    fn cancel_filter_input(&mut self) {
        if let Some(e) = &mut self.nav.filter {
            e.input.cancel();
            e.field.cancel_press();
            e.field.field_mut().set_preedit(None);
        }
    }

    fn listing_anchor(&self) -> Listing {
        Listing {
            endpoint: identity(&self.site),
            path: self.remote.path.clone(),
            revision: self.remote.listing.clone(),
            loaded: self.remote.items.len(),
        }
    }

    pub(in crate::sites) fn reset_navigation(&mut self) {
        // Keep the in-flight slot occupied until its correlated reply arrives.
        // Even reopening the same path must not accept that old answer.
        let mut comparing = self.nav.comparing.take();
        if let Some(old) = &mut comparing {
            old.names.clear();
        }
        self.nav = Navigation {
            comparing,
            ..Default::default()
        };
    }

    pub(in crate::sites) fn listing_ready(&self) -> bool {
        self.remote.ready && self.nav.trouble.is_none()
    }

    pub(in crate::sites) fn linked_column(&self) -> bool {
        !self.two && !text(&self.site, "localFolder").trim().is_empty()
    }

    pub(in crate::sites) fn navigation_loaded(&mut self, body: &Value) {
        self.nav.trouble = None;
        self.nav.focused = false;
        self.cancel_filter_input();
        if num(body, "offset") == 0 {
            self.nav.drawn = None;
            self.nav.batches.clear();
            if let Some(old) = &mut self.nav.comparing {
                old.names.clear();
            }
        } else {
            // Appending a checked page preserves the preceding page's hints.
            for batch in self
                .nav
                .batches
                .iter_mut()
                .chain(self.nav.comparing.iter_mut())
            {
                batch.listing.loaded = self.remote.items.len();
            }
        }
        if text(&self.site, "localFolder").trim().is_empty() {
            return;
        }
        let names: Vec<_> = rows(body, "items")
            .iter()
            .filter(|v| folder(v) && v["here"] == "folderHere" && leaf(name(v)))
            .map(|v| name(v).to_owned())
            .collect();
        for chunk in names.chunks(100) {
            self.nav.batches.push_back(Here {
                listing: self.listing_anchor(),
                names: chunk.iter().cloned().collect(),
            });
        }
    }

    // A separate read-only slot: the Host may take up to a minute per batch.
    // It never owns Sites.pending, so navigation and file actions remain usable.
    pub(in crate::sites) fn next_here(&mut self) -> Option<Command> {
        if self.nav.comparing.is_some()
            || self.pending.is_some()
            || !self.queue.is_empty()
            || !self.visible
            || !self.remote.ready
            || self.id().is_empty()
            || !self.enabled()
            || self.modal()
        {
            return None;
        }
        while let Some(batch) = self.nav.batches.pop_front() {
            if batch.listing == self.listing_anchor() {
                let body = json!({"id":self.id(),"path":self.remote.path,"names":batch.names});
                self.nav.comparing = Some(batch);
                return Some(("sites.here".into(), body));
            }
        }
        None
    }

    pub fn here_reply(&mut self, kind: &str, body: &Value) {
        let Some(mut batch) = self.nav.comparing.take() else {
            return;
        };
        if batch.names.is_empty()
            || batch.listing != self.listing_anchor()
            || !self.remote.ready
            || self.id().is_empty()
        {
            return;
        }
        if kind != "sites.hereResult" || body["ok"] != true || body["path"] != self.remote.path {
            self.nav.batches.clear();
            return;
        }
        let mut changed = false;
        for answer in rows(body, "folders") {
            if rank(answer) != 0
                && batch.names.remove(name(answer))
                && let Some(item) = self
                    .remote
                    .items
                    .iter_mut()
                    .find(|v| folder(v) && name(v) == name(answer) && v["here"] == "folderHere")
            {
                item["here"] = answer["here"].clone();
                changed = true;
            }
        }
        if changed {
            self.nav.here_revision = self.nav.here_revision.wrapping_add(1);
        }
        // A changed diff can hide a selection before the next paint.
        self.comparison();
    }

    fn query(&self) -> String {
        self.nav
            .filter
            .as_ref()
            .map(|e| e.field.text().trim().to_lowercase())
            .unwrap_or_default()
    }

    fn filter_changed(&mut self) {
        let query = self.query();
        let pane = &mut self.remote;
        pane.scroll = 0;
        pane.picked.retain(|&i| {
            pane.items
                .get(i)
                .is_some_and(|v| name(v).to_lowercase().contains(&query))
        });
    }

    pub(in crate::sites) fn navigation_rows(&mut self) -> compare::Comparison {
        let mut result = self.comparison();
        if self.nav.trouble.is_some() || !self.remote.ready {
            result.remote.clear();
            return result;
        }
        let query = self.query();
        let linked = self.linked_column();
        let pane = &self.remote;
        if !query.is_empty() {
            result
                .remote
                .retain(|&(i, _)| name(&pane.items[i]).to_lowercase().contains(&query));
        }
        let second_unready =
            self.two && self.has_second() && (!self.local.ready || self.local.path.is_empty());
        if linked || second_unready {
            for (_, label) in &mut result.remote {
                *label = ""; // Draw the Host's exact Here state, or nothing while a second remote is not ready.
            }
            if linked && pane.sort == "here" {
                result.remote.sort_by(|&(i, _), &(j, _)| {
                    let (a, b) = (&pane.items[i], &pane.items[j]);
                    let order = rank(a).cmp(&rank(b));
                    folder(b)
                        .cmp(&folder(a))
                        .then(if pane.desc { order.reverse() } else { order })
                        .then_with(|| name(a).to_lowercase().cmp(&name(b).to_lowercase()))
                        .then_with(|| name(a).cmp(name(b)))
                });
            }
        }
        result
    }

    pub(in crate::sites) fn filter_menu_open(&self) -> bool {
        self.nav
            .filter
            .as_ref()
            .is_some_and(|e| e.input.menu_open())
    }

    pub(in crate::sites) fn address_bar_busy(&self) -> bool {
        self.nav.focused || self.filter_menu_open()
    }

    pub(in crate::sites) fn navigation_event<M: 'static>(
        &mut self,
        cx: &mut Cx<'_, M>,
        event: &Event,
    ) -> bool {
        use mdshared_ui::host::Button;
        if matches!(
            event,
            Event::Focus(false)
                | Event::Scale(_)
                | Event::PressLost {
                    button: Button::Left
                }
        ) {
            self.nav.press = None;
            self.nav.focused = false;
            self.cancel_filter_input();
        }
        if matches!(
            event,
            Event::Release {
                button: Button::Left,
                ..
            }
        ) && let Some(press) = self.nav.press.take()
            && press != self.press_anchor()
        {
            return true;
        }
        if self.modal() || self.id().is_empty() || self.pending.is_some() || !self.remote.ready {
            self.nav.focused = false;
            self.cancel_filter_input();
            if matches!(
                event,
                Event::Press {
                    button: Button::Left,
                    ..
                }
            ) {
                self.nav.press =
                    (!self.modal() && !self.id().is_empty()).then(|| self.press_anchor());
            }
            return false;
        }
        if let Event::Key(k) = event {
            if k.mods.ctrl && !k.mods.alt && !k.mods.shift && k.name == Some(KeyName::Char('f')) {
                self.nav.focused = true;
                let e = self
                    .nav
                    .filter
                    .get_or_insert_with(|| Editor::new("filter", "Filter", ""));
                e.input.close_menu();
                e.field.field_mut().select_all();
                return true;
            }
            if self.nav.focused && k.name == Some(KeyName::Escape) {
                if let Some(e) = &mut self.nav.filter
                    && e.input.close_menu()
                {
                    return true;
                }
                if let Some(e) = &mut self.nav.filter {
                    e.input.cancel();
                    e.field.cancel_press();
                    e.field.field_mut().set_preedit(None);
                    e.field.field_mut().set_text("");
                }
                self.nav.focused = false;
                self.filter_changed();
                return true;
            }
            if self.nav.focused && k.name == Some(KeyName::Tab) {
                self.nav.focused = false;
                self.cancel_filter_input();
                return true;
            }
        }
        let menu_open = self.filter_menu_open();
        let mut taken = false;
        if let Some(e) = &mut self.nav.filter
            && e.bounds.w > 0.
        {
            if self.nav.focused {
                cx.set_ime_focus(self.caret);
            }
            let outcome = e
                .input
                .framed_event(cx, &mut e.field, e.bounds, self.nav.focused, event);
            if matches!(outcome, FieldOutcome::Focus | FieldOutcome::Edited)
                || outcome.taken() && matches!(event, Event::Press { .. })
            {
                self.nav.focused = true;
            } else if !outcome.taken() && matches!(event, Event::Press { .. } | Event::Focus(false))
            {
                self.nav.focused = false;
                self.cancel_filter_input();
            }
            if outcome == FieldOutcome::Edited {
                self.filter_changed();
            }
            taken = outcome.taken()
                || menu_open && matches!(event, Event::Wheel { .. })
                || self.nav.focused && matches!(event, Event::Key(_) | Event::Text(_));
        }
        if !taken
            && matches!(
                event,
                Event::Press {
                    button: Button::Left,
                    ..
                }
            )
        {
            self.nav.press = Some(self.press_anchor());
        }
        taken
    }

    pub(in crate::sites) fn navigation_timer<M: 'static>(
        &mut self,
        cx: &mut Cx<'_, M>,
        name: &str,
    ) {
        if self.nav.focused
            && let Some(e) = &mut self.nav.filter
            && e.field.on_timer(cx, &mut e.input, e.bounds, name).redraw()
        {
            cx.request_redraw_all();
        }
    }

    pub(in crate::sites) fn navigation_menu(
        &mut self,
        p: &mut Painter<'_>,
        pal: &Palette,
        workspace: Rect,
    ) {
        if self.nav.focused
            && let Some(e) = &mut self.nav.filter
        {
            e.input.draw_menu(p, pal, workspace);
        }
    }

    pub(in crate::sites) fn navigation_started(&mut self) {
        self.nav.trouble = None;
        self.nav.focused = false;
        self.cancel_filter_input();
        self.remote.picked.clear();
    }

    pub(in crate::sites) fn navigation_failure(&mut self, req: &Value, body: &Value, now: Instant) {
        self.nav.focused = false;
        self.cancel_filter_input();
        if req["id"] != self.id() || self.id().is_empty() || body["cancelled"] == true {
            self.nav.trouble = None;
            return;
        }
        self.remote.ready = false;
        if num(req, "offset") == 0 && req["path"] != self.remote.path {
            // No rows from the old folder under the new path, even during recovery.
            self.remote.items.clear();
            self.remote.listing.clear();
            self.remote.total = 0;
            self.remote.path = text(req, "path").into();
        }
        self.remote.picked.clear();
        let listing = self.listing_anchor();
        let previous = self
            .nav
            .trouble
            .take()
            .filter(|t| t.request == *req && t.listing == listing);
        let (since, tries) = previous.map_or((now, 0), |t| (t.since, t.tries));
        let problem = text(body, "problem");
        let next = now + delay(tries);
        let due = (problem == "cantReach"
            && tries < 5
            && next.duration_since(since) < Duration::from_secs(600))
        .then_some(next);
        self.nav.trouble = Some(Trouble {
            listing,
            request: req.clone(),
            problem: problem.into(),
            message: self.notice.clone(),
            since,
            tries,
            due,
        });
    }

    pub(crate) fn retry_at(&self) -> Option<Instant> {
        if !self.visible
            || self.id().is_empty()
            || self.modal()
            || self.pending.is_some()
            || !self.queue.is_empty()
            || !self.enabled()
        {
            return None;
        }
        self.nav.trouble.as_ref()?.due
    }

    pub(crate) fn retry_tick(&mut self, now: Instant) -> bool {
        if !self.retry_at().is_some_and(|at| at <= now) {
            return false;
        }
        let mut t = self.nav.trouble.take().unwrap();
        if t.listing != self.listing_anchor() {
            return false;
        }
        t.due = None;
        if now.duration_since(t.since) >= Duration::from_secs(600) {
            self.nav.trouble = Some(t);
            return false;
        }
        t.tries += 1;
        self.push("sites.browse", t.request.clone());
        self.nav.trouble = Some(t);
        true
    }

    fn fix_label(&self, problem: &str) -> Option<&'static str> {
        match problem {
            "hostKeyChanged" | "hostKeyNotAccepted" if self.site["kind"] == "sftp" => {
                Some("Check the key")
            }
            "certificateNotTrusted" => Some("Check certificate"),
            "passwordNeeded" if self.site["unsaved"] == true => Some("Type password"),
            "signInNeeded" if has(&self.site, "signIn") => Some("Sign in"),
            _ if self.site["unsaved"] != true => Some("Edit remote"),
            _ => None,
        }
    }

    pub(in crate::sites) fn navigation_action(&mut self, id: &str) -> bool {
        if self.address_action(id) {
            return true;
        }
        if id == "retryTick" {
            self.retry_tick(Instant::now());
            return true;
        }
        self.nav.focused = false;
        self.cancel_filter_input();
        if id == "bulk:pause" && !self.expanded {
            // The toolbar can request the existing bulk review without
            // opening the drawer that normally owns this action.
            self.expanded = true;
            let handled = self.activity_action(id);
            self.expanded = false;
            return handled;
        }
        if id.starts_with("pick:") || id.starts_with("dir:") {
            let i = id
                .split_once(':')
                .and_then(|(_, i)| i.parse::<usize>().ok());
            return !self
                .navigation_rows()
                .remote
                .iter()
                .any(|&(index, _)| Some(index) == i);
        }
        if id.starts_with("lpick:") || id.starts_with("ldir:") || id.starts_with("leftDir:") {
            let i = id
                .split_once(':')
                .and_then(|(_, i)| i.parse::<usize>().ok());
            return !self.two
                || !self.local.ready
                || !self
                    .navigation_rows()
                    .local
                    .iter()
                    .any(|&(index, _)| Some(index) == i);
        }
        if id == "up" {
            if self.remote.ready {
                return false;
            }
            if self.nav.trouble.is_some() && self.remote.path.starts_with('/') {
                let trimmed = self.remote.path.trim_end_matches('/');
                if !trimmed.is_empty() {
                    let parent = trimmed
                        .rsplit_once('/')
                        .map(|(p, _)| if p.is_empty() { "/" } else { p })
                        .unwrap_or("/")
                        .to_owned();
                    self.browse(&parent, false);
                }
            }
            return true;
        }
        if id == "sort:here" {
            if self.remote.ready && self.linked_column() {
                let pane = &mut self.remote;
                pane.desc = pane.sort == "here" && !pane.desc;
                pane.sort = "here".into();
                pane.scroll = 0;
            }
            return true;
        }
        if let Some(key) = id.strip_prefix("crumb:") {
            if (!self.remote.ready && self.nav.trouble.is_none())
                || !self.remote.path.starts_with('/')
                || self.nav.drawn.as_ref() != Some(&self.listing_anchor())
            {
                return true;
            }
            if let Some(layout) = &self.nav.layout {
                if matches!(key, "left" | "right") {
                    let target = if key == "left" {
                        A11yTarget::ScrollLeft
                    } else {
                        A11yTarget::ScrollRight
                    };
                    let _ = self.nav.bar.activate_a11y(layout, target);
                } else if let Ok(index) = key.parse::<usize>()
                    && index + 1 < self.nav.bar.segments().len()
                    && layout.segment_rect(index).is_some()
                    && let Some(part) = self.nav.bar.segments().get(index)
                    && let Some(path) = self.remote.path.get(..part.key).map(str::to_owned)
                    && path != self.remote.path
                {
                    self.browse(&path, false);
                }
            }
            return true;
        }
        if !matches!(id, "retryBrowse" | "fixBrowse") {
            return false;
        }
        let Some(t) = self.nav.trouble.take() else {
            return true;
        };
        if t.listing != self.listing_anchor() || t.request["id"] != self.id() {
            return true;
        }
        if id == "retryBrowse" {
            self.push("sites.browse", t.request);
        } else {
            match self.fix_label(&t.problem) {
                Some("Edit remote") => {
                    self.editing = true;
                    self.push("sites.kinds", json!({}));
                }
                Some("Type password") => self.single(Dialog::Password, "password", "Password", ""),
                Some("Sign in") => self.oauth_prompt(),
                Some(_) => self.push("sites.browse", t.request.clone()), // Existing trust review, never auto-accept.
                None => {}
            }
            self.nav.trouble = Some(Trouble { due: None, ..t });
        }
        true
    }
}

impl Ui<'_, '_> {
    pub(super) fn navigation(&mut self, s: &mut Sites, b: Rect) {
        let path = r(b.x + 44., b.y + 50., b.w - 88., 27.);
        let fw = (path.w * 0.35).clamp(68., 175.).min(path.w);
        let field = r(path.right() - fw, path.y, fw, path.h);
        let area = r(path.x, path.y, path.w - fw - 5., path.h);
        let filter_enabled = self.active && s.remote.ready;
        let crumbs_enabled = self.active
            && (s.remote.ready || s.nav.trouble.is_some())
            && s.remote.path.starts_with('/');
        let path_enabled = self.active && (s.remote.ready || s.nav.trouble.is_some());
        let anchor = s.listing_anchor();
        if s.nav
            .drawn
            .as_ref()
            .is_none_or(|old| old.path != anchor.path || old.endpoint != anchor.endpoint)
        {
            s.nav.bar = PathBar::new()
                .with_separator(Separator::Arrow)
                .with_overflow(Overflow::Scroll)
                .with_segments(segments(&s.remote.path, name(&s.site)));
        }
        s.nav.drawn = Some(anchor);
        let layout = s.nav.bar.layout_mut(self.p, area);
        draw_pathbar(
            self.p,
            &self.pal,
            &layout,
            &mut s.nav.bar,
            DrawLook {
                disabled: !crumbs_enabled,
                ..Default::default()
            },
            false,
        );
        let segment_count = s.nav.bar.segments().len();
        if crumbs_enabled {
            for part in layout.visible_segments() {
                if part.index + 1 < segment_count && part.rect.w > 0. && part.rect.h > 0. {
                    self.hit(part.rect, &format!("crumb:{}", part.index));
                }
            }
            if let Some(rect) = layout.scroll_left_rect()
                && rect.w > 0.
                && rect.h > 0.
            {
                self.hit(rect, "crumb:left");
            }
            if let Some(rect) = layout.scroll_right_rect()
                && rect.w > 0.
                && rect.h > 0.
            {
                self.hit(rect, "crumb:right");
            }
        }
        if path_enabled {
            let empty = layout.empty_rect();
            if empty.w > 0. && empty.h > 0. {
                self.hit(empty, "path");
            }
        }
        s.nav.layout = Some(layout);
        let e = s
            .nav
            .filter
            .get_or_insert_with(|| Editor::new("filter", "Filter", ""));
        let focused = filter_enabled && s.nav.focused;
        let saved_active = self.active;
        self.active = filter_enabled;
        if let Some(caret) = self.editor(e, field, focused) {
            s.caret = Some(caret);
        }
        self.active = saved_active;
        if !focused && e.field.text().is_empty() {
            self.label(field.inset(4.), "Filter · Ctrl+F", self.pal.muted);
        }
        let top = b.y + 114. + s.pane_grid(false).header_extra();
        let avail = (b.bottom() - 2. - top).max(0.);
        if let Some((kind, req)) = &s.pending
            && kind == "sites.browse"
        {
            if avail > 0. {
                let band = r(b.x + 3., top, b.w - 6., 33_f32.min(avail));
                let clip = self.p.clip(band);
                self.p.fill(band, self.pal.pane);
                let target = text(req, "path");
                let label = if target.is_empty() {
                    "Loading…".to_owned()
                } else {
                    format!("Loading {target}…")
                };
                self.label(band.inset(4.), &label, self.pal.muted);
                self.p.restore(clip);
            }
            return;
        }
        if let Some(t) = &s.nav.trouble
            && avail > 0.
        {
            let band = r(b.x + 3., top, b.w - 6., 66_f32.min(avail));
            let clip = self.p.clip(band);
            self.p.fill(band, self.pal.pane);
            let retry = t
                .due
                .map(|_| format!("Retrying in {}s · ", delay(t.tries).as_secs()))
                .unwrap_or_default();
            let message = format!("{retry}{}", t.message);
            let fix_label = s.fix_label(&t.problem);
            if band.h >= 42. {
                let compact = band.h < 60.;
                let label_h = if compact { 18. } else { 29. };
                let btn_y = band.y + if compact { 19. } else { 31. };
                self.label(
                    r(band.x + 4., band.y, band.w - 8., label_h),
                    &message,
                    self.pal.warn,
                );
                let btn_h = (band.bottom() - 2. - btn_y).clamp(0., 27.);
                if btn_h >= 16. {
                    let retry_w = (band.w - 12.).clamp(0., 82.);
                    if retry_w > 0. {
                        self.btn(
                            r(band.x + 6., btn_y, retry_w, btn_h),
                            "retryBrowse",
                            "Retry now",
                            false,
                        );
                    }
                    if let Some(label) = fix_label {
                        let fix_w = (band.w - 100.).clamp(0., 125.);
                        if fix_w > 0. {
                            self.btn(
                                r(band.x + 94., btn_y, fix_w, btn_h),
                                "fixBrowse",
                                label,
                                false,
                            );
                        }
                    }
                }
            } else if band.h >= 20. {
                let btn_h = (band.h - 4.).clamp(16., 27.);
                let btn_y = band.y + (band.h - btn_h) * 0.5;
                let retry_w = (band.w - 12.).clamp(0., 82.);
                let mut msg_x = band.x + 6.;
                if retry_w > 0. {
                    self.btn(
                        r(band.x + 6., btn_y, retry_w, btn_h),
                        "retryBrowse",
                        "Retry now",
                        false,
                    );
                    msg_x = band.x + 6. + retry_w + 6.;
                }
                if let Some(label) = fix_label {
                    let fix_w = (band.right() - 6. - msg_x).clamp(0., 125.);
                    if fix_w > 0. {
                        self.btn(r(msg_x, btn_y, fix_w, btn_h), "fixBrowse", label, false);
                        msg_x += fix_w + 6.;
                    }
                }
                if band.right() - 4. - msg_x > 24. {
                    self.label(
                        r(msg_x, band.y, band.right() - 4. - msg_x, band.h),
                        &message,
                        self.pal.warn,
                    );
                }
            } else {
                self.label(band.inset(2.), &message, self.pal.warn);
            }
            self.p.restore(clip);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loaded(items: Value) -> Sites {
        let mut s = Sites {
            visible: true,
            hello: json!({"capabilities":["sites"]}),
            site: json!({"id":"nas","host":"demo","localFolder":"D:\\linked"}),
            ..Default::default()
        };
        let body = json!({"path":"/pub","items":items,"listing":"rev"});
        s.remote.path = "/pub".into();
        s.remote.listing = "rev".into();
        s.remote.items = rows(&body, "items").to_vec();
        s.remote.ready = true;
        s.navigation_loaded(&body);
        s
    }

    #[test]
    fn comparison_hints_stay_with_the_linked_listing() {
        let mut s = loaded(json!([{"name":"sub","isFolder":true,"here":"olderHere"}]));
        let before = s.press_anchor();
        s.filter_action("filter:diff");
        assert!(s.press_anchor() != before);
        assert_eq!(s.navigation_rows().remote.len(), 1);
        s.remote.ready = false;
        assert_eq!(s.navigation_rows().buttons()[1].1, "Diff only (0)");
        s.remote.ready = true;
        s.two = true;
        s.remote.picked.insert(0);
        assert!(!s.linked_column());
        // Keep selected rows visible until comparison can safely prune them.
        assert_eq!(s.navigation_rows().remote, [(0, "")]);
        assert!(s.remote.picked.contains(&0));
        s.local.ready = true;
        s.local.items.push(json!({"name":"root","isFolder":true}));
        s.filter_action("filter:newer");
        assert_eq!(s.navigation_rows().local.len(), 1);
        s.expanded = true;
        let before = s.press_anchor();
        s.filter_action("tab:done");
        assert!(s.press_anchor() != before);
    }

    #[test]
    fn prefix_keys_are_byte_offsets_even_with_duplicate_unicode_names() {
        let path = "/ş/ş/猫";
        let targets: Vec<_> = segments(path, "QA")
            .iter()
            .map(|s| &path[..s.key])
            .collect();
        assert_eq!(targets, ["/", "/ş", "/ş/ş", path]);
    }

    #[test]
    fn filter_drops_hidden_selection_without_changing_paging_or_row_ids() {
        let mut s = loaded(json!([{"name":"a"},{"name":"MÜZİK"}]));
        s.remote.picked.extend([0, 1]);
        s.nav.filter = Some(Editor::new("filter", "", " mü "));
        s.filter_changed();
        assert_eq!(s.navigation_rows().remote, [(1, "")]);
        assert_eq!(s.remote.items.len(), 2);
        assert_eq!(s.remote.picked, BTreeSet::from([1]));
        assert!(s.navigation_action("pick:0"));
        assert!(!s.navigation_action("pick:1"));
    }

    #[test]
    fn here_is_bounded_and_late_or_unrequested_answers_do_not_change_rows() {
        let items: Vec<_> = (0..101)
            .map(|i| json!({"name":i.to_string(),"isFolder":true,"here":"folderHere"}))
            .collect();
        let mut s = loaded(Value::Array(items));
        let (cmd, req) = s.next_here().unwrap();
        assert_eq!(cmd, "sites.here");
        assert_eq!(rows(&req, "names").len(), 100);
        assert!(s.pending.is_none() && s.next_here().is_none());
        s.here_reply("sites.hereResult", &json!({"ok":true,"path":"/pub","folders":[
            {"name":"0","here":"same"},{"name":"1","here":null},{"name":"100","here":"different"}
        ]}));
        assert_eq!(s.remote.items[0]["here"], "same");
        assert_eq!(s.remote.items[1]["here"], "folderHere");
        assert_eq!(s.remote.items[100]["here"], "folderHere");
        assert_eq!(s.next_here().unwrap().1["names"], json!(["100"]));
        s.remote.listing = "other".into();
        s.here_reply(
            "sites.hereResult",
            &json!({"ok":true,"path":"/pub","folders":[{"name":"100","here":"same"}]}),
        );
        assert_eq!(s.remote.items[100]["here"], "folderHere");
    }

    #[test]
    fn here_sort_preserves_picked_file_and_folders_first_in_both_directions() {
        let mut s = loaded(json!([
            {"name":"b","here":"same"}, {"name":"a","here":"notHere"},
            {"name":"c","isFolder":true,"here":"same"}
        ]));
        s.remote.picked.insert(0);
        for order in [[2, 1, 0], [2, 0, 1]] {
            assert!(s.navigation_action("sort:here"));
            let indices: Vec<_> = s.navigation_rows().remote.iter().map(|v| v.0).collect();
            assert_eq!(indices, order);
            assert_eq!(s.remote.selection()[0]["name"], "b");
            assert!(s.queue.is_empty());
        }
    }

    #[test]
    fn background_comparison_does_not_take_over_a_foreground_browse() {
        let mut s = loaded(json!([{"name":"sub","isFolder":true,"here":"folderHere"}]));
        assert_eq!(s.next_command().unwrap().0, "sites.here");
        let (kind, request) = s.action("sites.dir:0").unwrap();
        assert_eq!(kind, "sites.browse");
        assert_eq!(request["path"], "/pub/sub");
        s.reply(
            "sites.browseResult",
            &json!({
                "ok":true, "path":"/pub/sub", "listing":"new", "total":1,
                "items":[{"name":"sub","isFolder":true,"here":"folderHere"}]
            }),
        );
        s.here_reply(
            "sites.hereResult",
            &json!({
                "ok":true, "path":"/pub", "folders":[{"name":"sub","here":"same"}]
            }),
        );
        assert_eq!(s.remote.items[0]["here"], "folderHere");
        assert_eq!(s.next_command().unwrap().0, "sites.remember");
        s.reply("sites.result", &json!({"ok":true}));
        assert_eq!(s.next_command().unwrap().1["path"], "/pub/sub");
    }

    #[test]
    fn manual_retry_uses_failed_child_and_never_replays_a_mutation() {
        let mut s = loaded(json!([{"name":"sub","isFolder":true}]));
        let read = s.action("sites.dir:0").unwrap();
        s.reply(
            "sites.browseResult",
            &json!({"ok":false,"problem":"cantReach"}),
        );
        assert!(s.retry_at().is_some());
        assert!(s.action("sites.delete").is_none());
        assert_eq!(s.action("sites.retryBrowse").unwrap(), read);
        s.reply(
            "sites.browseResult",
            &json!({"ok":false,"problem":"passwordNeeded"}),
        );
        assert!(s.retry_at().is_none());
        assert_eq!(s.action("sites.fixBrowse").unwrap().0, "sites.kinds");
    }

    #[test]
    fn retries_only_the_failed_read_with_a_bounded_backoff() {
        let mut s = loaded(json!([{"name":"old"}]));
        s.remote.picked.insert(0);
        let mut now = Instant::now();
        let req = json!({"id":"nas","path":"/other","limit":500});
        let failure = json!({"problem":"cantReach"});
        for seconds in [10, 30, 60, 60, 60] {
            s.navigation_failure(&req, &failure, now);
            assert!(s.remote.picked.is_empty() && s.remote.items.is_empty());
            assert!(!s.retry_tick(now));
            now += Duration::from_secs(seconds);
            assert!(s.retry_tick(now));
            assert_eq!(
                s.queue.pop_front(),
                Some(("sites.browse".into(), req.clone()))
            );
        }
        s.navigation_failure(&req, &failure, now);
        assert!(s.retry_at().is_none());
        s.navigation_failure(&req, &json!({"problem":"hostKeyChanged"}), now);
        assert!(s.retry_at().is_none());
        s.remote.path = "/elsewhere".into();
        assert!(s.navigation_action("retryBrowse"));
        assert!(s.queue.is_empty());
    }

    #[test]
    fn filter_menu_cancels_on_navigation_transitions_and_actions() {
        let mut gfx = mdshared_ui::gfx::Gfx::new();
        for transition in ["action", "start", "load", "fail"] {
            let mut s = loaded(json!([{"name":"alpha"}]));
            let mut e = Editor::new("filter", "Filter", "alp");
            e.bounds = Rect::new(0., 0., 140., 27.);
            let area = e.field.input_area(e.bounds, 1.);
            e.input.secondary_press(
                e.field.field_mut(),
                &mut gfx,
                area,
                (10., 10.),
                Instant::now(),
            );
            s.nav.filter = Some(e);
            s.nav.focused = true;
            assert!(s.filter_menu_open() && s.address_bar_busy(), "{transition}");
            match transition {
                "action" => {
                    s.navigation_action("sort:here");
                }
                "start" => s.navigation_started(),
                "load" => s.navigation_loaded(&json!({"path":"/pub","offset":0,"items":[]})),
                _ => s.navigation_failure(
                    &json!({"id":"nas","path":"/pub"}),
                    &json!({"problem":"cantReach"}),
                    Instant::now(),
                ),
            }
            assert!(
                !s.filter_menu_open() && !s.address_bar_busy(),
                "{transition} leaked open filter menu"
            );
        }
    }

    #[test]
    fn press_anchor_detects_two_pane_here_and_expanded_transfer_shifts_without_byte_tick_churn() {
        let mut s = loaded(json!([{"name":"sub","isFolder":true,"here":"folderHere"}]));
        s.two = true;
        s.local.ready = true;
        s.local.path = "/work".into();
        s.local.listing = "l1".into();
        s.transfers = vec![json!({
            "id":"b1","state":"running","bytes":1000,"bytesDone":100,"speed":50
        })];
        let base = s.press_anchor();

        // Byte ticks leave the collapsed toolbar alone, but losing Pause
        // transfers can shift neighboring controls.
        s.transfers[0]["bytesDone"] = json!(200);
        assert!(s.press_anchor() == base);
        s.transfers[0]["state"] = json!("done");
        let collapsed = s.press_anchor();
        assert!(collapsed != base);

        // Expanding the drawer invalidates a pre-expand press.
        s.expanded = true;
        let expanded = s.press_anchor();
        assert!(expanded != collapsed);

        // Live byte/speed ticks in the expanded drawer keep the same button layout.
        s.transfers[0]["bytesDone"] = json!(600);
        s.transfers[0]["speed"] = json!(999);
        assert!(s.press_anchor() == expanded);

        // A state change or expanded-file state change invalidates the press.
        s.transfers[0]["state"] = json!("failed");
        assert!(s.press_anchor() != expanded);
        let no_retry = s.press_anchor();
        s.transfers[0]["filesFailed"] = json!(1);
        assert!(s.press_anchor() != no_retry);
        let failed = s.press_anchor();
        s.detail = "b1".into();
        s.files = vec![json!({"path":"a.bin","state":"running"})];
        let with_file = s.press_anchor();
        assert!(with_file != failed);
        s.files[0]["state"] = json!("done");
        assert!(s.press_anchor() != with_file);

        // Background here_reply, local listing updates, second remote changes, and modals invalidate.
        let before_here = s.press_anchor();
        assert_eq!(s.next_here().unwrap().0, "sites.here");
        s.here_reply(
            "sites.hereResult",
            &json!({"ok":true,"path":"/pub","folders":[{"name":"sub","here":"same"}]}),
        );
        assert!(s.press_anchor() != before_here);

        let before_local = s.press_anchor();
        s.local.listing = "l2".into();
        assert!(s.press_anchor() != before_local);

        let before_second = s.press_anchor();
        s.second.site = json!({"id":"other","host":"other.example"});
        assert!(s.press_anchor() != before_second);

        let before_modal = s.press_anchor();
        s.dialog = Dialog::Info;
        assert!(s.press_anchor() != before_modal);
    }

    #[test]
    fn two_remote_mode_never_exposes_linked_here_column_or_stale_local_labels() {
        let mut s = loaded(json!([
            {"name":"only.txt","here":"notHere"},
            {"name":"same.txt","here":"same"}
        ]));
        s.two = true;
        s.second.site = json!({"id":"other","host":"other.example"});
        s.local.ready = false;
        assert!(!s.linked_column());
        assert!(s.navigation_action("sort:here"));
        assert_ne!(s.remote.sort, "here");
        let rows = s.navigation_rows();
        assert_eq!(rows.remote, [(0, ""), (1, "")]);
        s.filter_action("filter:diff");
        assert!(s.navigation_rows().remote.is_empty());
    }

    #[test]
    fn left_pane_hidden_rows_are_blocked_in_two_pane_and_remote_only() {
        let mut s = loaded(json!([
            {"name":"same.txt","size":10,"modified":"2026-12-15T01:00:00Z"},
            {"name":"remote.txt","size":20,"modified":"2026-12-15T01:00:00Z"}
        ]));
        s.remote.total = 2;
        s.two = true;
        s.local.ready = true;
        s.local.path = "/work".into();
        s.local.items = vec![
            json!({"name":"same.txt","size":10,"modified":"2026-12-15T01:00:00Z"}),
            json!({"name":"local.txt","size":30,"modified":"2026-12-15T01:00:00Z"}),
            json!({"name":"sub","isFolder":true,"path":"/work/sub"}),
        ];
        s.local.total = 3;
        s.filter_action("filter:diff");
        // Hidden "same.txt" (0) and hidden folder "sub" (2) are blocked; visible "local.txt" (1) passes.
        assert!(s.navigation_action("lpick:0"));
        assert!(!s.navigation_action("lpick:1"));
        assert!(s.navigation_action("ldir:2"));
        assert!(s.navigation_action("leftDir:2"));
        // In Remote-only mode, left-pane row actions are always blocked.
        s.filter_action("filter:all");
        s.two = false;
        assert!(s.navigation_action("lpick:1"));
        assert!(s.navigation_action("ldir:2"));
        assert!(s.navigation_action("leftDir:2"));
    }
}
