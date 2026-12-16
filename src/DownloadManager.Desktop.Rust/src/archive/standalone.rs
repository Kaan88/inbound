use super::*;
use mdshared_ui::keys::Mods;

/// Result of handling a shell key against standalone extraction records.
#[derive(Debug, PartialEq, Eq)]
pub enum StandaloneKey {
    /// Key was not handled by standalone extraction records.
    Ignored,
    /// Focus or paging changed, or a blocked/stale record key was safely absorbed.
    Handled,
    /// Run this existing safe archive action (`archive.primary:<id>`,
    /// `archive.details:<id>`, or `archive.remove:<id>`).
    Action(String),
}

enum StandaloneFocus<'a> {
    Primary(&'a str),
    Details(&'a str),
    Previous,
    Next,
    Other,
}

impl<'a> StandaloneFocus<'a> {
    fn parse(key_focus: &'a str) -> Self {
        if key_focus == "archive.previous" {
            Self::Previous
        } else if key_focus == "archive.next" {
            Self::Next
        } else if let Some(id) = key_focus.strip_prefix("archive.primary:") {
            Self::Primary(id)
        } else if let Some(id) = key_focus.strip_prefix("archive.details:") {
            Self::Details(id)
        } else {
            Self::Other
        }
    }
}

impl Archive {
    fn standalone_rows<'a>(&'a self, jobs: &'a [Value], query: &str) -> Vec<&'a Value> {
        let query = query.trim().to_lowercase();
        self.records(jobs, false)
            .filter(|s| {
                !text(s, "id").trim().is_empty()
                    && (query.is_empty()
                        || ["name", "directory", "destination", "stateText"]
                            .iter()
                            .any(|k| text(s, k).to_lowercase().contains(&query))
                        || label(s).to_lowercase().contains(&query))
            })
            .collect()
    }

    fn is_linked_set(&self, id: &str, jobs: &[Value]) -> bool {
        let Some(set) = self.set(id) else {
            return false;
        };
        set["jobIds"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .any(|job_id| jobs.iter().any(|j| j["id"] == job_id))
    }

    fn page_size(&self) -> usize {
        if self.record_page_size == 0 {
            6
        } else {
            self.record_page_size
        }
    }

    /// Place between the notice bar and the job list in All and Extractions.
    /// A disk or server record has no job ID and must never enter job selection.
    pub fn standalone(
        &mut self,
        p: &mut Painter<'_>,
        area: Rect,
        dark: bool,
        jobs: &[Value],
        query: &str,
        hit: &mut dyn FnMut(Rect, &str),
    ) -> Rect {
        let rows = self.standalone_rows(jobs, query);
        if rows.is_empty() || area.h < 93. {
            self.record_page = 0;
            self.record_page_size = 0;
            return area;
        }
        let size = ((area.h / 93.) as usize).clamp(1, 6);
        let pages = rows.len().div_ceil(size);
        let page = self.record_page.min(pages - 1);
        let pal = if dark { DARK } else { LIGHT };
        let mut ui = Ui { p, hit, pal, dark };
        let mut rest = area;
        if pages > 1 {
            let r = ui.record_row(&mut rest);
            ui.p.text(
                Face::Semibold,
                12.,
                r.x,
                r.cy(),
                &format!("Extraction records · {} / {pages}", page + 1),
                pal.muted,
                r.w - 150.,
            );
            ui.button(
                Rect::new(r.right() - 144., r.y, 72., 24.),
                "archive.previous",
                "Previous",
                page > 0,
                false,
                false,
            );
            ui.button(
                Rect::new(r.right() - 64., r.y, 64., 24.),
                "archive.next",
                "Next",
                page + 1 < pages,
                false,
                false,
            );
        }
        for set in rows.into_iter().skip(page * size).take(size) {
            let r = ui.record_row(&mut rest);
            let id = text(set, "id");
            let name_w = (r.w - 100.) * 0.55;
            ui.p.text(
                Face::Ui,
                12.5,
                r.x,
                r.cy(),
                text(set, "name"),
                pal.text,
                name_w - 10.,
            );
            ui.p.text(
                Face::Ui,
                12.,
                r.x + name_w,
                r.cy(),
                &label(set),
                if set["needsPassword"] == true {
                    pal.warn
                } else {
                    pal.muted
                },
                r.w - name_w - 95.,
            );
            if self.pending.is_none() {
                (ui.hit)(
                    Rect::new(r.x, r.y, r.w - 90., r.h),
                    &format!("archive.primary:{id}"),
                );
            }
            ui.button(
                Rect::new(r.right() - 80., r.y, 80., 24.),
                &format!("archive.details:{id}"),
                "Details…",
                self.pending.is_none(),
                false,
                false,
            );
        }
        self.record_page = page;
        self.record_page_size = size;
        rest
    }

    /// Keep a focused standalone record on the active page across list updates.
    /// Returns true if `key_focus` names a live standalone record or active pager control.
    pub fn reveal_standalone(&mut self, key_focus: &str, jobs: &[Value], query: &str) -> bool {
        let size = self.page_size();
        let (pages, found) = {
            let rows = self.standalone_rows(jobs, query);
            if rows.is_empty() {
                return false;
            }
            let pages = rows.len().div_ceil(size);
            let found = match StandaloneFocus::parse(key_focus) {
                StandaloneFocus::Primary(id) | StandaloneFocus::Details(id) => {
                    rows.iter().position(|s| text(s, "id") == id)
                }
                _ => None,
            };
            (pages, found)
        };
        self.record_page = self.record_page.min(pages - 1);
        match StandaloneFocus::parse(key_focus) {
            StandaloneFocus::Primary(_) | StandaloneFocus::Details(_) => {
                if let Some(index) = found {
                    self.record_page = index / size;
                    true
                } else {
                    false
                }
            }
            StandaloneFocus::Previous => pages > 1 && self.record_page > 0,
            StandaloneFocus::Next => pages > 1 && self.record_page + 1 < pages,
            StandaloneFocus::Other => false,
        }
    }

    /// Keyboard navigation and safe record actions for standalone extraction rows.
    /// Never modifies job selection or emits file-deleting commands.
    #[allow(clippy::too_many_arguments)]
    pub fn standalone_key(
        &mut self,
        key_focus: &mut String,
        all_jobs: &[Value],
        query: &str,
        has_list_rows: bool,
        name: KeyName,
        mods: Mods,
        repeat: bool,
    ) -> StandaloneKey {
        if self.visible() || self.inline() || mods.alt {
            return StandaloneKey::Ignored;
        }
        let focus = StandaloneFocus::parse(key_focus);
        // A Details button on a linked download row belongs to the job list, not here.
        if let StandaloneFocus::Details(id) = focus
            && self.is_linked_set(id, all_jobs)
        {
            return StandaloneKey::Ignored;
        }
        let rows: Vec<String> = self
            .standalone_rows(all_jobs, query)
            .into_iter()
            .map(|s| text(s, "id").to_owned())
            .collect();
        let size = self.page_size();
        let pages = rows.len().div_ceil(size).max(1);
        self.record_page = self.record_page.min(pages - 1);

        match focus {
            StandaloneFocus::Other => {
                if !key_focus.is_empty()
                    || has_list_rows
                    || rows.is_empty()
                    || mods.ctrl
                    || mods.shift
                {
                    return StandaloneKey::Ignored;
                }
                match name {
                    KeyName::Down | KeyName::Home => {
                        self.record_page = 0;
                        *key_focus = format!("archive.primary:{}", rows[0]);
                        StandaloneKey::Handled
                    }
                    KeyName::Up | KeyName::End => {
                        self.record_page = pages - 1;
                        *key_focus = format!("archive.primary:{}", rows[rows.len() - 1]);
                        StandaloneKey::Handled
                    }
                    _ => StandaloneKey::Ignored,
                }
            }
            StandaloneFocus::Previous | StandaloneFocus::Next => {
                let is_prev = matches!(focus, StandaloneFocus::Previous);
                if rows.is_empty() {
                    if matches!(
                        name,
                        KeyName::Up
                            | KeyName::Down
                            | KeyName::Left
                            | KeyName::Right
                            | KeyName::Home
                            | KeyName::End
                            | KeyName::PageUp
                            | KeyName::PageDown
                            | KeyName::Enter
                            | KeyName::Space
                            | KeyName::Delete
                    ) {
                        key_focus.clear();
                        return StandaloneKey::Handled;
                    }
                    return StandaloneKey::Ignored;
                }
                if mods.ctrl {
                    return StandaloneKey::Ignored;
                }
                match name {
                    KeyName::Delete => StandaloneKey::Handled,
                    KeyName::Down if !mods.shift => {
                        let first = (self.record_page * size).min(rows.len() - 1);
                        *key_focus = format!("archive.primary:{}", rows[first]);
                        StandaloneKey::Handled
                    }
                    KeyName::Home if !mods.shift => {
                        self.record_page = 0;
                        *key_focus = format!("archive.primary:{}", rows[0]);
                        StandaloneKey::Handled
                    }
                    KeyName::End if !mods.shift => {
                        self.record_page = pages - 1;
                        *key_focus = format!("archive.primary:{}", rows[rows.len() - 1]);
                        StandaloneKey::Handled
                    }
                    KeyName::Left if !mods.shift => {
                        if !is_prev && pages > 1 && self.record_page > 0 {
                            *key_focus = "archive.previous".into();
                        }
                        StandaloneKey::Handled
                    }
                    KeyName::Right if !mods.shift => {
                        if is_prev && pages > 1 && self.record_page + 1 < pages {
                            *key_focus = "archive.next".into();
                        }
                        StandaloneKey::Handled
                    }
                    KeyName::PageUp | KeyName::PageDown if !mods.shift => {
                        if pages > 1 {
                            self.record_page = if name == KeyName::PageUp {
                                self.record_page.saturating_sub(1)
                            } else {
                                (self.record_page + 1).min(pages - 1)
                            };
                            self.keep_pager_focus(key_focus, pages);
                        }
                        StandaloneKey::Handled
                    }
                    KeyName::Enter | KeyName::Space if !mods.shift => {
                        if !repeat {
                            if pages > 1 {
                                if is_prev && self.record_page > 0 {
                                    self.record_page -= 1;
                                } else if !is_prev && self.record_page + 1 < pages {
                                    self.record_page += 1;
                                }
                                self.keep_pager_focus(key_focus, pages);
                            } else {
                                *key_focus = format!("archive.primary:{}", rows[0]);
                            }
                        }
                        StandaloneKey::Handled
                    }
                    _ => StandaloneKey::Ignored,
                }
            }
            StandaloneFocus::Primary(id) | StandaloneFocus::Details(id) => {
                let on_details = matches!(focus, StandaloneFocus::Details(_));
                let pos = rows.iter().position(|row_id| row_id == id);
                let Some(idx) = pos else {
                    if mods.ctrl {
                        return StandaloneKey::Ignored;
                    }
                    match name {
                        KeyName::Up
                        | KeyName::Down
                        | KeyName::Home
                        | KeyName::End
                        | KeyName::PageUp
                        | KeyName::PageDown
                            if !mods.shift =>
                        {
                            if let Some(first) = rows.first() {
                                self.record_page = 0;
                                *key_focus = format!("archive.primary:{first}");
                            } else {
                                key_focus.clear();
                            }
                            return StandaloneKey::Handled;
                        }
                        KeyName::Left
                        | KeyName::Right
                        | KeyName::Enter
                        | KeyName::Space
                        | KeyName::Delete => {
                            key_focus.clear();
                            return StandaloneKey::Handled;
                        }
                        KeyName::F(10) if mods.shift => {
                            key_focus.clear();
                            return StandaloneKey::Handled;
                        }
                        _ => return StandaloneKey::Ignored,
                    }
                };
                if mods.ctrl {
                    return StandaloneKey::Ignored;
                }
                match name {
                    KeyName::Up
                    | KeyName::Down
                    | KeyName::PageUp
                    | KeyName::PageDown
                    | KeyName::Home
                    | KeyName::End
                        if !mods.shift =>
                    {
                        let target = match name {
                            KeyName::Up => idx.saturating_sub(1),
                            KeyName::Down => (idx + 1).min(rows.len() - 1),
                            KeyName::PageUp => idx.saturating_sub(size),
                            KeyName::PageDown => (idx + size).min(rows.len() - 1),
                            KeyName::Home => 0,
                            _ => rows.len() - 1,
                        };
                        self.record_page = target / size;
                        *key_focus = format!("archive.primary:{}", rows[target]);
                        StandaloneKey::Handled
                    }
                    KeyName::Right if !mods.shift => {
                        self.record_page = idx / size;
                        if !on_details {
                            *key_focus = format!("archive.details:{}", rows[idx]);
                        }
                        StandaloneKey::Handled
                    }
                    KeyName::Left if !mods.shift => {
                        self.record_page = idx / size;
                        if on_details {
                            *key_focus = format!("archive.primary:{}", rows[idx]);
                        }
                        StandaloneKey::Handled
                    }
                    KeyName::Enter | KeyName::Space if !mods.shift => {
                        if repeat || self.pending.is_some() {
                            return StandaloneKey::Handled;
                        }
                        self.record_page = idx / size;
                        let verb = if on_details {
                            "archive.details"
                        } else {
                            "archive.primary"
                        };
                        StandaloneKey::Action(format!("{verb}:{}", rows[idx]))
                    }
                    KeyName::F(10) if mods.shift => {
                        if repeat || self.pending.is_some() {
                            return StandaloneKey::Handled;
                        }
                        self.record_page = idx / size;
                        StandaloneKey::Action(format!("archive.details:{}", rows[idx]))
                    }
                    KeyName::Delete => {
                        if repeat || self.pending.is_some() {
                            return StandaloneKey::Handled;
                        }
                        self.record_page = idx / size;
                        if self
                            .set(&rows[idx])
                            .is_some_and(|s| text(s, "state") == "extracting")
                        {
                            self.notice = "An archive that is still extracting stays on the list. Cancel the extraction first.".into();
                            return StandaloneKey::Handled;
                        }
                        StandaloneKey::Action(format!("archive.remove:{}", rows[idx]))
                    }
                    _ => StandaloneKey::Ignored,
                }
            }
        }
    }

    fn keep_pager_focus(&self, key_focus: &mut String, pages: usize) {
        if key_focus == "archive.previous" && self.record_page == 0 && pages > 1 {
            *key_focus = "archive.next".into();
        } else if key_focus == "archive.next" && self.record_page + 1 >= pages && pages > 1 {
            *key_focus = "archive.previous".into();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(id: &str, name: &str, state: &str) -> Value {
        json!({"id":id,"name":name,"state":state,"jobIds":[]})
    }

    fn shift() -> Mods {
        Mods {
            shift: true,
            ..Default::default()
        }
    }

    #[test]
    fn standalone_arrows_and_paging_follow_filtered_records_and_reveal() {
        let mut a = Archive {
            record_page_size: 2,
            ..Default::default()
        };
        a.update(&[
            set("s1", "alpha.zip", "completed"),
            set("s2", "beta.zip", "failed"),
            set("s3", "gamma.zip", "downloaded"),
            set("s4", "delta.zip", "completed"),
            json!({"id":"linked","name":"linked.zip","state":"completed","jobIds":["j1"]}),
        ]);
        let jobs = [json!({"id":"j1"})];
        let mut focus = String::new();
        assert_eq!(
            a.standalone_key(
                &mut focus,
                &jobs,
                "",
                true,
                KeyName::Down,
                Mods::default(),
                false
            ),
            StandaloneKey::Ignored
        );
        assert_eq!(
            a.standalone_key(
                &mut focus,
                &jobs,
                "",
                false,
                KeyName::Down,
                Mods::default(),
                false
            ),
            StandaloneKey::Handled
        );
        assert_eq!(focus, "archive.primary:s1");
        assert_eq!(a.record_page, 0);

        assert_eq!(
            a.standalone_key(
                &mut focus,
                &jobs,
                "",
                true,
                KeyName::Down,
                Mods::default(),
                false
            ),
            StandaloneKey::Handled
        );
        assert_eq!(focus, "archive.primary:s2");
        assert_eq!(a.record_page, 0);

        assert_eq!(
            a.standalone_key(
                &mut focus,
                &jobs,
                "",
                true,
                KeyName::Down,
                Mods::default(),
                false
            ),
            StandaloneKey::Handled
        );
        assert_eq!(focus, "archive.primary:s3");
        assert_eq!(a.record_page, 1);

        assert_eq!(
            a.standalone_key(
                &mut focus,
                &jobs,
                "",
                true,
                KeyName::Right,
                Mods::default(),
                false
            ),
            StandaloneKey::Handled
        );
        assert_eq!(focus, "archive.details:s3");
        assert_eq!(
            a.standalone_key(
                &mut focus,
                &jobs,
                "",
                true,
                KeyName::Left,
                Mods::default(),
                false
            ),
            StandaloneKey::Handled
        );
        assert_eq!(focus, "archive.primary:s3");

        assert_eq!(
            a.standalone_key(
                &mut focus,
                &jobs,
                "",
                true,
                KeyName::End,
                Mods::default(),
                false
            ),
            StandaloneKey::Handled
        );
        assert_eq!(focus, "archive.primary:s4");
        assert_eq!(a.record_page, 1);

        assert_eq!(
            a.standalone_key(
                &mut focus,
                &jobs,
                "",
                true,
                KeyName::PageUp,
                Mods::default(),
                false
            ),
            StandaloneKey::Handled
        );
        assert_eq!(focus, "archive.primary:s2");
        assert_eq!(a.record_page, 0);

        // Removing earlier records keeps a focused record visible via reveal_standalone.
        a.record_page = 1;
        a.update(&[set("s4", "delta.zip", "completed")]);
        focus = "archive.primary:s4".into();
        assert!(a.reveal_standalone(&focus, &jobs, ""));
        assert_eq!(a.record_page, 0);
    }

    #[test]
    fn standalone_keys_emit_only_safe_archive_actions_and_never_delete_files() {
        let mut a = Archive::default();
        let mut locked = set("s1", "locked.zip", "failed");
        locked["needsPassword"] = json!(true);
        let running = set("s2", "busy.zip", "extracting");
        let done = set("s3", "done.zip", "completed");
        a.update(&[locked, running, done]);
        let mut focus = "archive.primary:s1".to_owned();

        assert_eq!(
            a.standalone_key(
                &mut focus,
                &[],
                "",
                false,
                KeyName::Enter,
                Mods::default(),
                false
            ),
            StandaloneKey::Action("archive.primary:s1".into())
        );
        assert_eq!(
            a.standalone_key(&mut focus, &[], "", false, KeyName::F(10), shift(), false),
            StandaloneKey::Action("archive.details:s1".into())
        );
        // Both Delete and Shift+Delete route only to record removal (never disk deletion).
        for mods in [Mods::default(), shift()] {
            let action = a.standalone_key(&mut focus, &[], "", false, KeyName::Delete, mods, false);
            assert_eq!(action, StandaloneKey::Action("archive.remove:s1".into()));
            let StandaloneKey::Action(id) = action else {
                unreachable!()
            };
            assert!(a.action(&id).is_none() && a.view == View::Remove);
            assert_eq!(
                a.action("archive.confirm"),
                Some(("archive.remove".into(), json!({"setId":"s1"})))
            );
            a.reply("archive.actionResult", &json!({"ok":true}));
        }

        // Extracting records stay on the list and absorb Delete with a notice.
        focus = "archive.primary:s2".into();
        assert_eq!(
            a.standalone_key(
                &mut focus,
                &[],
                "",
                false,
                KeyName::Delete,
                Mods::default(),
                false
            ),
            StandaloneKey::Handled
        );
        assert!(a.notice.contains("still extracting"));
        assert!(!a.visible());

        // Details focus activates details directly; repeat keys are absorbed.
        focus = "archive.details:s3".into();
        assert_eq!(
            a.standalone_key(
                &mut focus,
                &[],
                "",
                false,
                KeyName::Enter,
                Mods::default(),
                true
            ),
            StandaloneKey::Handled
        );
        assert_eq!(
            a.standalone_key(
                &mut focus,
                &[],
                "",
                false,
                KeyName::Space,
                Mods::default(),
                false
            ),
            StandaloneKey::Action("archive.details:s3".into())
        );
    }

    #[test]
    fn standalone_pager_keeps_enabled_focus_and_ignores_linked_details_and_stale_targets() {
        let mut a = Archive {
            record_page_size: 2,
            ..Default::default()
        };
        a.update(&[
            set("s1", "one.zip", "completed"),
            set("s2", "two.zip", "completed"),
            set("s3", "three.zip", "completed"),
            json!({"id":"linked","name":"linked.zip","state":"completed","jobIds":["j1"]}),
        ]);
        let jobs = [json!({"id":"j1"})];

        // Linked job's Details button belongs to the job list, not standalone navigation.
        let mut linked_focus = "archive.details:linked".to_owned();
        assert_eq!(
            a.standalone_key(
                &mut linked_focus,
                &jobs,
                "",
                true,
                KeyName::Down,
                Mods::default(),
                false
            ),
            StandaloneKey::Ignored
        );
        assert_eq!(
            a.standalone_key(
                &mut linked_focus,
                &jobs,
                "",
                true,
                KeyName::Delete,
                Mods::default(),
                false
            ),
            StandaloneKey::Ignored
        );

        // Pager Next flips to page 1 and hands focus to Previous once Next disables.
        let mut pager = "archive.next".to_owned();
        assert_eq!(
            a.standalone_key(
                &mut pager,
                &jobs,
                "",
                true,
                KeyName::Enter,
                Mods::default(),
                false
            ),
            StandaloneKey::Handled
        );
        assert_eq!(a.record_page, 1);
        assert_eq!(pager, "archive.previous");
        assert_eq!(
            a.standalone_key(
                &mut pager,
                &jobs,
                "",
                true,
                KeyName::Down,
                Mods::default(),
                false
            ),
            StandaloneKey::Handled
        );
        assert_eq!(pager, "archive.primary:s3");

        // Retired standalone ID absorbs Delete/Enter without leaking to job actions.
        let mut stale = "archive.primary:gone".to_owned();
        assert_eq!(
            a.standalone_key(
                &mut stale,
                &jobs,
                "",
                true,
                KeyName::Delete,
                Mods::default(),
                false
            ),
            StandaloneKey::Handled
        );
        assert!(stale.is_empty());
        stale = "archive.primary:gone".into();
        assert_eq!(
            a.standalone_key(
                &mut stale,
                &jobs,
                "",
                true,
                KeyName::Down,
                Mods::default(),
                false
            ),
            StandaloneKey::Handled
        );
        assert_eq!(stale, "archive.primary:s1");
        assert_eq!(a.record_page, 0);
    }
}
