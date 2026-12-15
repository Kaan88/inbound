use super::*;

impl Desktop {
    pub(in crate::desktop) fn select_shell_row(&mut self, id: &str, mods: Mods) {
        if let Some(key) = id.strip_prefix("provider:") {
            if !self.list.provider.iter().any(|j| j["id"] == key) {
                return;
            }
            self.list.clear();
            if !mods.ctrl {
                self.list.provider_selected.clear();
            }
            if !mods.ctrl || !self.list.provider_selected.remove(key) {
                self.list.provider_selected.insert(key.into());
            }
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
        if !self.online || !selected.contains(key) || !self.list.selected.is_empty() {
            return None;
        }
        let ids: Vec<_> = self
            .list
            .provider
            .iter()
            .filter(|j| !matches!(j["state"].as_str(), Some("removed" | "localStarted")))
            .filter_map(|j| j["id"].as_str())
            .filter(|id| selected.contains(*id) && !id.is_empty() && !id.contains(','))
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

    fn step_provider(&mut self, name: KeyName) -> bool {
        let Some(at) = self.hits.iter().position(|(_, id)| id == &self.key_focus) else {
            return true;
        };
        let next = if name == KeyName::Down {
            self.hits[at + 1..]
                .iter()
                .find(|(_, id)| id.starts_with("provider:"))
        } else {
            self.hits[..at]
                .iter()
                .rfind(|(_, id)| id.starts_with("provider:"))
        };
        if let Some((_, id)) = next.cloned() {
            self.select_shell_row(&id, Mods::default());
            return true;
        }
        name == KeyName::Up || self.visible().is_empty()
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
                KeyName::Up | KeyName::Down => return self.step_provider(name),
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
                self.command("columns");
            } else if self.list_focus && self.online && !self.list.selected.is_empty() {
                let target = self.current_row();
                if let Some((r, _)) = self.hits.iter().find(|(_, id)| {
                    Some(id) == target.as_ref() || (id == &self.key_focus && row(id))
                }) {
                    self.overlay.jobs(r.x + 40., r.bottom());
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
