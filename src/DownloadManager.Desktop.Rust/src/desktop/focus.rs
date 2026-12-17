use super::*;
mod actions;
#[cfg(test)]
mod tests;

pub(super) fn row(id: &str) -> bool {
    ["row:", "package:", "provider:", "torrent-file:"]
        .iter()
        .any(|prefix| id.starts_with(prefix))
}

fn pane(id: &str) -> Option<u8> {
    if id.starts_with("queueStart:")
        || id.starts_with("queueStop:")
        || matches!(
            id,
            "menu"
                | "change.undo"
                | "change.dismiss"
                | "queueMenu"
                | "add"
                | "search"
                | "palette"
                | "limit"
                | "torbox"
                | "inspector"
                | "options"
                | "server"
        )
    {
        Some(0)
    } else if id.starts_with("nav:") || id.starts_with("fold:") || id == "rail.toggle" {
        Some(1)
    } else if row(id)
        || id.starts_with("chip:")
        || id.starts_with("sort:")
        || id.starts_with("archive.")
    {
        Some(2)
    } else if id.starts_with("inspector.") {
        Some(3)
    } else if matches!(id, "speed" | "update" | "whats-new") || id.starts_with("graph:") {
        Some(4)
    } else {
        None
    }
}
impl Desktop {
    pub(super) fn shell_input(&self) -> bool {
        !self.overlay.visible()
            && self.add.is_none()
            && !self.screens.covers_inspector()
            && !self.managed.ui.visible()
            && !self.info.visible()
            && !self.notice_modal()
            && !self.archive.visible()
            && !self.archive.inline()
            && !self.updates.visible()
            && !self.lifecycle.exit_pending
    }

    fn current_row(&self) -> Option<String> {
        self.list
            .package
            .as_ref()
            .map(|id| format!("package:{id}"))
            .or_else(|| self.list.focus.as_ref().map(|id| format!("row:{id}")))
            .or_else(|| {
                self.list
                    .provider
                    .iter()
                    .filter_map(|j| j["id"].as_str())
                    .find(|id| self.list.provider_selected.contains(*id))
                    .map(|id| format!("provider:{id}"))
            })
    }

    pub(super) fn sync_row_focus(&mut self) {
        self.lifecycle.header.clear();
        self.list_focus = true;
        self.key_focus = self.current_row().unwrap_or_default();
    }

    pub(super) fn set_shell_focus(&mut self, id: &str) {
        self.searching = false;
        self.file_search = false;
        self.list_focus = row(id);
        self.lifecycle.header.clear();
        if id.starts_with("sort:") {
            self.lifecycle.header = id.into();
        }
        self.key_focus = id.into();
    }

    pub(super) fn focus_pointer(&mut self, id: &str, x: f32, y: f32) {
        if pane(id).is_some() {
            self.set_shell_focus(id);
        } else if let Some(key) = id.strip_prefix("list:resize:") {
            self.set_shell_focus(&format!("sort:{key}"));
        } else if self.pane.contains(x, y) {
            self.set_shell_focus(&format!("inspector.tab:{}", self.inspector.tab));
        } else {
            self.list_focus = false;
        }
    }

    pub(super) fn cycle_focus(&mut self, reverse: bool, within: bool) {
        let anchor = if self.file_search {
            "inspector.filter".into()
        } else if self.searching {
            "search".into()
        } else if self.key_focus.is_empty() && self.list_focus {
            self.current_row().unwrap_or_default()
        } else {
            self.key_focus.clone()
        };
        let current = pane(&anchor).unwrap_or(if self.list_focus { 2 } else { 0 });
        let next = if within {
            let keys = self
                .hits
                .iter()
                .filter(|(_, id)| pane(id) == Some(current))
                .collect::<Vec<_>>();
            let at = keys.iter().position(|(_, id)| id == &anchor);
            if keys.is_empty() {
                return self.cycle_focus(reverse, false);
            }
            let index = match (at, reverse) {
                (Some(i), true) => (i + keys.len() - 1) % keys.len(),
                (Some(i), false) => (i + 1) % keys.len(),
                (None, true) => keys.len() - 1,
                (None, false) => 0,
            };
            Some(&keys[index].1)
        } else {
            (1..=5).find_map(|step| {
                let n = (current + if reverse { 5 - step } else { step }) % 5;
                let preferred = match n {
                    1 => Some(format!(
                        "nav:{}",
                        if self.active == "waitTB" {
                            "waiting"
                        } else {
                            &self.active
                        }
                    )),
                    2 => self.current_row(),
                    3 => Some(format!("inspector.tab:{}", self.inspector.tab)),
                    4 => Some("speed".into()),
                    _ => None,
                };
                self.hits
                    .iter()
                    .filter(|(_, id)| pane(id) == Some(n))
                    .min_by_key(|(_, id)| {
                        if Some(id) == preferred.as_ref() {
                            0
                        } else if id.starts_with("sort:") {
                            2
                        } else {
                            1
                        }
                    })
                    .map(|(_, id)| id)
            })
        };
        if let Some(id) = next.cloned() {
            self.set_shell_focus(&id);
            if row(&id) && self.current_row().as_ref() != Some(&id) {
                self.select_shell_row(&id, Mods::default());
            }
        }
    }
    pub(super) fn focus_frame(&mut self, p: &mut Painter<'_>) {
        if self.shell_input() {
            self.restore_shell_focus();
        }
        if !crate::feedback::keyboard()
            || self.key_focus.is_empty()
            || self.shell_input() && (self.searching || self.file_search)
        {
            return;
        }
        if let Some((r, _)) = self.hits.iter().rfind(|(_, id)| *id == self.key_focus) {
            let ink = self
                .contrast
                .map(|c| c.window_text)
                .unwrap_or(if self.dark {
                    [185, 222, 255]
                } else {
                    [0, 64, 142]
                });
            let r = r.inset(1.);
            if row(&self.key_focus) && self.contrast.is_none() {
                p.rbox(
                    Rect::new(r.x + 1., r.y + 3., 3., (r.h - 6.).max(1.)),
                    1.5,
                    ink,
                );
                return;
            }
            let width = if self.contrast.is_some() { 2. } else { p.px() };
            for y in [r.y, r.bottom() - width] {
                p.fill(Rect::new(r.x, y, r.w, width), ink);
            }
            for x in [r.x, r.right() - width] {
                p.fill(Rect::new(x, r.y, width, r.h), ink);
            }
        }
    }

    pub(super) fn restore_shell_focus(&mut self) {
        if self.searching || self.file_search {
            self.update_opener = None;
            return;
        }
        // Update replaces the shell hits while visible. Only the first shell
        // frame after dismissal can validate the exact opener, without fallback.
        if let Some(id) = self.update_opener.take()
            && self.key_focus.is_empty()
            && pane(&id).is_some()
            && self
                .hits
                .iter()
                .any(|(r, hit)| *hit == id && r.w > 0. && r.h > 0.)
        {
            self.set_shell_focus(&id);
            return;
        }
        // Modal commands can clear list_focus, but their opener remains the
        // keyboard target. Recover only a stable selection, never a row index.
        if self.key_focus.is_empty() || pane(&self.key_focus).is_none() {
            return;
        }
        if self.hits.iter().any(|(_, id)| id == &self.key_focus) {
            self.list_focus = row(&self.key_focus);
            return;
        }
        // Keep the exact command through a pending write, never focus the
        // opposite verb or a different queue when the result comes back.
        if (self.key_focus.starts_with("queueStart:") || self.key_focus.starts_with("queueStop:"))
            && self.pending_write()
        {
            return;
        }
        // The focused endpoint may be outside both the selected range
        // (Ctrl+arrows) and the viewport. Keep chords in the provider list.
        if let Some(id) = self.key_focus.strip_prefix("provider:")
            && self
                .list
                .provider
                .iter()
                .any(|job| actions::provider_id(job) == Some(id))
        {
            self.list_focus = true;
            return;
        }
        let fallback = match pane(&self.key_focus) {
            Some(2) if row(&self.key_focus) => {
                if self.current_row().as_ref() == Some(&self.key_focus) {
                    return; // scrolled out of the viewport
                }
                self.current_row().unwrap_or_default()
            }
            Some(3) => format!("inspector.tab:{}", self.inspector.tab),
            Some(4) => "speed".into(),
            _ => String::new(),
        };
        if self.hits.iter().any(|(_, id)| *id == fallback) {
            self.set_shell_focus(&fallback);
        } else {
            self.set_shell_focus("");
        }
    }
}

#[test]
fn pane_cycle_skips_hidden_inspector_and_targets_current_row() {
    let mut ui = Desktop {
        hits: [
            "menu",
            "add",
            "nav:all",
            "sort:name",
            "row:a",
            "row:b",
            "speed",
        ]
        .map(|key| (Rect::default(), key.into()))
        .into(),
        list_focus: true,
        ..Default::default()
    };
    ui.list.focus = Some("b".into());
    ui.cycle_focus(false, false);
    assert_eq!(ui.key_focus, "speed");
    ui.cycle_focus(false, false);
    assert_eq!(ui.key_focus, "menu");
    ui.cycle_focus(false, true);
    assert_eq!(ui.key_focus, "add");
    ui.cycle_focus(true, false);
    ui.cycle_focus(true, false);
    assert_eq!(ui.key_focus, "row:b");
}
