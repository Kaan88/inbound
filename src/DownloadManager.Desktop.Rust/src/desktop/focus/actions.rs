use super::*;

// Match List::provider_rows, including rows outside the painted viewport.
pub(super) fn provider_id(job: &Value) -> Option<&str> {
    if matches!(job["state"].as_str(), Some("removed" | "localStarted"))
        || job["provider"].as_str().is_none_or(str::is_empty)
    {
        return None;
    }
    job["id"].as_str().filter(|id| !id.is_empty())
}

impl Desktop {
    pub(in crate::desktop) fn select_shell_row(&mut self, id: &str, mods: Mods) {
        if let Some(key) = id.strip_prefix("provider:") {
            let rows: Vec<_> = self.list.provider.iter().filter_map(provider_id).collect();
            let Some(end) = rows.iter().position(|&id| id == key) else {
                return;
            };
            let selected = &mut self.list.provider_selected;
            if mods.shift {
                // Recover the opposite end of the focused run in current display
                // order. Never reuse a row index across provider snapshots.
                let mut start = self
                    .key_focus
                    .strip_prefix("provider:")
                    .and_then(|focus| rows.iter().position(|&id| id == focus))
                    .unwrap_or(end);
                if !mods.ctrl && selected.contains(rows[start]) {
                    if start > 0 && selected.contains(rows[start - 1]) {
                        while start > 0 && selected.contains(rows[start - 1]) {
                            start -= 1;
                        }
                    } else {
                        while start + 1 < rows.len() && selected.contains(rows[start + 1]) {
                            start += 1;
                        }
                    }
                }
                if !mods.ctrl {
                    selected.clear();
                }
                selected.extend(
                    rows[start.min(end)..=start.max(end)]
                        .iter()
                        .copied()
                        .map(str::to_owned),
                );
            } else {
                if !mods.ctrl {
                    selected.clear();
                }
                if !mods.ctrl || !selected.remove(key) {
                    selected.insert(key.into());
                }
            }
            self.list.clear();
            self.details();
        } else {
            self.list.provider_selected.clear();
            self.activate(id, mods);
        }
        self.set_shell_focus(id);
    }

    pub(super) fn waiting_command(&self, action: &str) -> Option<String> {
        let key = self.key_focus.strip_prefix("provider:")?;
        let selected = &self.list.provider_selected;
        // Ctrl+Space can leave the focus rectangle on a deselected row.
        // The menu describes the remaining selection; direct shortcuts must
        // still require an explicitly selected focus target.
        if !self.online
            || selected.is_empty()
            || !self.list.selected.is_empty()
            || (!selected.contains(key)
                && (action != "menu"
                    || !self
                        .list
                        .provider
                        .iter()
                        .filter_map(provider_id)
                        .any(|id| id == key)))
        {
            return None;
        }
        let ids: Vec<_> = self
            .list
            .provider
            .iter()
            .filter_map(provider_id)
            .filter(|id| selected.contains(*id) && !id.contains(','))
            .collect();
        (ids.len() == selected.len())
            .then(|| format!("provider:waiting:{action}:{}", ids.join(",")))
    }

    pub(in crate::desktop) fn waiting_action(&mut self, action: &str) {
        if let Some(command) = self.waiting_command(action) {
            self.command(&command);
            self.list_focus = true;
        }
    }

    fn provider_selection_key(&mut self, name: &KeyName, mods: Mods, repeat: bool) -> bool {
        let Some(key) = self.key_focus.strip_prefix("provider:") else {
            return false;
        };
        let rows: Vec<_> = self.list.provider.iter().filter_map(provider_id).collect();
        let Some(at) = rows.iter().position(|&id| id == key) else {
            // A snapshot retired the target. Don't redirect a chord to local jobs.
            return true;
        };
        let next = match name {
            KeyName::Char('a') if mods.ctrl && !mods.shift => {
                if !repeat {
                    let selected = rows.into_iter().map(str::to_owned).collect();
                    self.list.clear();
                    self.list.provider_selected = selected;
                    self.details();
                }
                return true;
            }
            KeyName::Space if mods.ctrl && !mods.shift => {
                if !repeat {
                    self.select_shell_row(&self.key_focus.clone(), mods);
                }
                return true;
            }
            KeyName::Up => at.saturating_sub(1),
            KeyName::Down if at + 1 < rows.len() => at + 1,
            KeyName::Down => return mods.shift || mods.ctrl || self.visible().is_empty(),
            _ => return false,
        };
        if next == at {
            return true;
        }
        let id = format!("provider:{}", rows[next]);
        if mods.ctrl && !mods.shift {
            self.set_shell_focus(&id);
        } else {
            self.select_shell_row(&id, mods);
        }
        if let Some((view, _)) = self.hits.iter().find(|(_, hit)| hit == "list:blank") {
            let top = next as f32 * self.list.row_height();
            self.list.scroll_y = self
                .list
                .scroll_y
                .clamp(top - (view.h - self.list.row_height()).max(0.), top);
        }
        true
    }

    pub(in crate::desktop) fn primary_row(&mut self) {
        if self.key_focus.starts_with("provider:") {
            self.waiting_action("enter");
        } else if let Some(id) = self.list.package.clone() {
            self.command(&format!("expand:{id}"));
            self.list_focus = true;
        } else if self.list.focused_torrent_file().is_some() {
            self.open_torrent_files();
        } else if self.list.selected.len() == 1
            && let Some(id) = &self.list.focus
            && self.list.selected.contains(id)
            && let Some(job) = self.visible().iter().find(|j| j["id"] == *id)
        {
            if self.online
                && job["state"] == "completed"
                && job["fileRemovedAfterExtraction"] != true
            {
                self.command("open");
                self.list_focus = true;
            } else {
                self.hide_inspector = false;
                self.details();
            }
        }
    }

    pub(in crate::desktop) fn row_space(&mut self) {
        if self.list.package.is_some() || self.list.focused_torrent_file().is_some() {
            self.primary_row();
            return;
        }
        if !self.online || self.list.selected.len() != 1 || !self.list.provider_selected.is_empty()
        {
            return;
        }
        let Some(id) = self
            .list
            .focus
            .as_ref()
            .filter(|id| self.list.selected.contains(*id))
        else {
            return;
        };
        let Some(job) = self.visible().iter().find(|j| j["id"] == *id) else {
            return;
        };
        if job["state"] == "queued" {
            if self.supports("settings")
                && super::super::queue_menu::waiting_note(&self.settings, job).is_some()
            {
                self.command("inspector.queue");
            } else {
                self.primary_row();
            }
        } else if job["canPause"] == true {
            self.command("stop");
        } else if job["canResume"] == true {
            self.command("resume");
        } else if job["state"] == "completed" && self.shell_file_allowed(job, false) {
            self.command("inspector.folder");
        } else {
            self.hide_inspector = false;
            self.details();
        }
    }

    fn shortcut(&mut self, ch: char, mods: Mods) -> bool {
        match (ch, mods.shift) {
            ('m', false) => {
                if self.online
                    && self.supports("moveSourceGuard")
                    && self.list.selected.len() == 1
                    && self.list.package.is_none()
                    && self.list.focused_torrent_file().is_none()
                    && self.visible().iter().any(|j| {
                        j["id"]
                            .as_str()
                            .is_some_and(|id| self.list.selected.contains(id))
                            && j["torrent"].is_null()
                    })
                {
                    self.command("moveRename");
                }
            }
            ('s', true) if !self.list.provider_view && self.list.visible("size") => {
                self.list.activate("sort:size", &[], false, false);
                self.list.descending = true;
            }
            ('o', true) => self.command("server"),
            ('0', false) => self.command("local"),
            ('1'..='9', false) => {
                self.server_action(&format!("server.number:{ch}"));
            }
            _ => return false,
        }
        true
    }

    pub(in crate::desktop) fn focus_key(
        &mut self,
        name: KeyName,
        mods: Mods,
        repeat: bool,
    ) -> bool {
        if !self.shell_input() || mods.alt {
            return false;
        }
        if !mods.ctrl && matches!(name, KeyName::Tab | KeyName::F(6)) {
            let within = name == KeyName::Tab;
            if !(within && self.rail.cycle(&mut self.key_focus, mods.shift)) {
                self.cycle_focus(mods.shift, within);
            }
            self.rail.reveal(&self.key_focus);
            return true;
        }
        if self.searching || self.file_search {
            return false;
        }
        if !mods.shift && !mods.ctrl && matches!(name, KeyName::Char('g' | 'i')) {
            if !repeat {
                self.command(if name == KeyName::Char('g') {
                    "speed"
                } else {
                    "inspector"
                });
            }
            return true;
        }
        if self.online
            && matches!(self.active.as_str(), "all" | "extractions")
            && (self.key_focus.starts_with("archive.") || self.key_focus.is_empty())
        {
            use crate::archive::StandaloneKey;
            let has_rows = !self.visible().is_empty() || !self.list.provider.is_empty();
            match self.archive.standalone_key(
                &mut self.key_focus,
                &self.jobs,
                self.query.text(),
                has_rows,
                name.clone(),
                mods,
                repeat,
            ) {
                StandaloneKey::Ignored => {}
                StandaloneKey::Handled => {
                    self.list_focus = false;
                    return true;
                }
                StandaloneKey::Action(action) => {
                    self.activate(&action, mods);
                    return true;
                }
            }
        }
        if (matches!(name, KeyName::Up | KeyName::Down)
            || mods.ctrl && !mods.shift && matches!(name, KeyName::Char('a') | KeyName::Space))
            && self.provider_selection_key(&name, mods, repeat)
        {
            return true;
        }
        if mods.ctrl {
            return !repeat && matches!(name, KeyName::Char(ch) if self.shortcut(ch, mods));
        }
        if pane(&self.key_focus) == Some(3) && !mods.shift {
            let page = (self.pane.h - 48.).max(1.);
            let max = self.inspector.max_scroll.max(0.);
            let y = self.inspector.scroll;
            let next = match name {
                KeyName::PageUp => Some(y - page),
                KeyName::PageDown => Some(y + page),
                KeyName::Home => Some(0.),
                KeyName::End => Some(max),
                _ => None,
            };
            if let Some(next) = next {
                self.inspector.scroll = next.clamp(0., max);
                return true;
            }
        }
        if !self.lifecycle.header.is_empty() && mods.shift {
            let delta = match name {
                KeyName::Left => Some(-1),
                KeyName::Right => Some(1),
                KeyName::Home => Some(0),
                _ => None,
            };
            if let Some(delta) = delta {
                return self.list.resize_key(&self.lifecycle.header, delta);
            }
        }
        if self.key_focus.starts_with("provider:") {
            let action = match name {
                KeyName::Enter => "enter",
                KeyName::F(5) => "check",
                KeyName::Delete => "remove",
                KeyName::F(10) if mods.shift => "menu",
                _ => return false,
            };
            if !repeat {
                self.waiting_action(action);
            }
            return true;
        }
        if name == KeyName::F(10) && mods.shift {
            if !self.lifecycle.header.is_empty() {
                if let Some((r, _)) = self
                    .hits
                    .iter()
                    .find(|(_, id)| *id == self.lifecycle.header)
                {
                    self.overlay.columns_at(r.x, r.bottom());
                } else {
                    self.command("columns");
                }
            } else if self.list_focus && self.online && !self.list.selected.is_empty() {
                let target = self.current_row();
                if let Some((r, _)) = self.hits.iter().find(|(_, id)| {
                    Some(id) == target.as_ref() || (id == &self.key_focus && row(id))
                }) {
                    self.overlay.jobs(r.x + 40., r.bottom());
                    self.add_next_command();
                }
            }
            return true;
        }
        if matches!(name, KeyName::Left | KeyName::Right)
            && !mods.shift
            && self.list_focus
            && let Some(id) = self.list.package.clone()
        {
            self.list.expand_group(&id);
            if name == KeyName::Left {
                self.list.toggle_package(&id);
            }
            self.refresh_inline_files();
            return true;
        }
        if matches!(name, KeyName::Enter | KeyName::Space) && !self.key_focus.is_empty() {
            if !repeat && self.hits.iter().any(|(_, id)| id == &self.key_focus) {
                if row(&self.key_focus) {
                    if name == KeyName::Enter {
                        self.primary_row();
                    } else if !mods.shift && self.list_focus {
                        self.row_space();
                    }
                } else {
                    self.activate(&self.key_focus.clone(), mods);
                }
            }
            return true;
        }
        false
    }
}
