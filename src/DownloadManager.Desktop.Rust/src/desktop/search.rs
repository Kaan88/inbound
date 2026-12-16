//! The toolbar owns the pill geometry; the editor owns its selection, IME and scroll.
use super::*;
use crate::field_input::FieldInput;
use mdshared_ui::{
    submenu::Outcome,
    textarea::MenuAction,
    textfield::{FieldArea, FieldColors, FieldHit, FieldOutcome, TextField},
    theme::{DARK, LIGHT},
};

pub(super) struct Search {
    field: TextField,
    input: FieldInput,
    area: Option<FieldArea>,
    caret: Option<Rect>,
}

impl Default for Search {
    fn default() -> Self {
        let mut field = TextField::new();
        field.set_undo(true);
        Self {
            field,
            input: FieldInput::new().timer_name("inbound.search.input"),
            area: None,
            caret: None,
        }
    }
}

impl Search {
    pub(super) fn text(&self) -> &str {
        self.field.text()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.field.is_empty()
    }

    pub(super) fn set_text(&mut self, text: &str) {
        self.input.cancel();
        self.field.set_text(text);
    }

    pub(super) fn draw(
        &mut self,
        p: &mut Painter,
        layout: Option<shell::SearchLayout>,
        focused: bool,
    ) {
        self.caret = None;
        if !focused || layout.is_none() {
            self.input.cancel();
            self.field.set_preedit(None);
        }
        self.area = layout.map(|(frame, area, text, accent)| {
            let hit = FieldHit {
                area,
                face: Face::Ui,
                size: 12.5,
                scale: p.scale,
            };
            // The shell paints its normal ellipsized label when unfocused.
            if focused {
                self.caret = Some(self.field.draw_with_caret(
                    p,
                    area,
                    hit.face,
                    hit.size,
                    &FieldColors {
                        text,
                        placeholder: text,
                        selection: accent,
                        caret: text,
                    },
                    "",
                    true,
                    true,
                ));
            }
            FieldArea::new(frame, hit)
        });
    }

    pub(super) fn draw_menu(&mut self, p: &mut Painter, bounds: Rect, dark: bool) {
        let theme = if dark { DARK } else { LIGHT };
        self.input.draw_menu(p, &theme, bounds);
    }

    pub(super) fn timer(&mut self, cx: &mut Cx<'_, Update>, name: &str) {
        if let Some(area) = self.area {
            self.input.on_timer(cx, &mut self.field, area, name);
        }
    }
}

fn links(text: &str) -> bool {
    let text = text.trim();
    !text.is_empty()
        && text
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .all(|s| {
                ["https://", "http://", "magnet:?"].iter().any(|prefix| {
                    s.len() > prefix.len()
                        && s.get(..prefix.len())
                            .is_some_and(|v| v.eq_ignore_ascii_case(prefix))
                })
            })
}

impl Desktop {
    pub(super) fn search_caret(&self) -> Option<Rect> {
        self.query
            .caret
            .filter(|_| self.searching && self.shell_input())
    }

    fn focus_search(&mut self) {
        self.set_shell_focus("search");
        self.searching = true;
        self.pressed = None;
    }

    fn blur_search(&mut self) {
        self.searching = false;
        self.query.input.cancel();
        self.query.field.set_preedit(None);
    }

    fn paste_search(&mut self, text: &str) {
        if links(text) {
            // Keep links out of the filter, its undo history and action IDs.
            if self.online && self.shell_input() {
                self.blur_search();
                self.prefill(text.trim());
            }
        } else if let Some(line) = text.lines().next()
            && self.query.field.insert(line)
        {
            self.refresh();
        }
    }

    pub(super) fn search_event(&mut self, cx: &mut Cx<'_, Update>, event: &Event) -> bool {
        if !self.shell_input() {
            return false;
        }
        // A narrow toolbar can hide the editor without clearing the filter.
        if !self.file_search
            && self.query.field.preedit().is_none()
            && !self.query.input.menu_open()
            && let Event::Key(key) = event
            && key.name == Some(KeyName::F(3))
            && !key.mods.ctrl
            && !key.mods.alt
        {
            self.find_match(key.mods.shift);
            cx.request_redraw_all();
            return true;
        }
        let Some(area) = self.query.area else {
            return false;
        };
        // Intercept Paste before the single-line editor flattens a batch or
        // saves a signed URL to undo history. The toolkit still owns menu state.
        if self.query.input.edit_menu().is_some()
            && matches!(
                event,
                Event::Press {
                    button: Button::Left,
                    ..
                } | Event::Key(_)
            )
            && self.query.input.bar_event(cx, event)
        {
            return true;
        }
        if let Some(menu) = self.query.input.edit_menu_mut() {
            let outcome = match event {
                Event::Press {
                    button: Button::Left,
                    x,
                    y,
                    ..
                } => menu.click(*x, *y),
                Event::Key(key) => {
                    let Some(name) = &key.name else { return true };
                    menu.key(name)
                }
                _ => return self.edit_search(cx, event, area),
            };
            match outcome {
                Outcome::Chosen(action) => {
                    self.query.input.close_menu();
                    if action == MenuAction::Paste {
                        if let Some(text) = mdshared_ui::platform::clipboard_text() {
                            self.paste_search(&text);
                        }
                    } else if self.query.field.apply_edit_action(action)
                        && !matches!(action, MenuAction::Copy | MenuAction::SelectAll)
                    {
                        self.refresh();
                    }
                }
                Outcome::Close | Outcome::Outside => {
                    self.query.input.close_menu();
                }
                _ => {}
            }
            cx.request_redraw_all();
            return true;
        }
        if let Event::Key(key) = event {
            match key.name {
                Some(KeyName::Char('f')) if key.mods.ctrl && !key.mods.alt => {
                    self.focus_search();
                    self.query.field.select_all();
                }
                Some(KeyName::Char('v')) if self.searching && key.mods.ctrl && !key.mods.alt => {
                    if !key.repeat
                        && let Some(text) = mdshared_ui::platform::clipboard_text()
                    {
                        self.paste_search(&text);
                    }
                }
                Some(KeyName::Escape) if self.searching && self.query.field.preedit().is_some() => {
                    cx.cancel_ime_composition();
                    self.query.field.set_preedit(None);
                }
                Some(KeyName::Escape) if self.searching => {
                    self.blur_search();
                    self.search("");
                }
                Some(KeyName::Enter) if self.searching => self.blur_search(),
                _ => return self.edit_search(cx, event, area),
            }
            cx.request_redraw_all();
            return true;
        }
        self.edit_search(cx, event, area)
    }

    fn edit_search(&mut self, cx: &mut Cx<'_, Update>, event: &Event, area: FieldArea) -> bool {
        if !self.searching && !matches!(event, Event::Press { .. }) {
            return false;
        }
        let query = &mut self.query;
        let outcome = query
            .input
            .on_event(cx, &mut query.field, area, self.searching, event);
        match outcome {
            FieldOutcome::Focus => self.focus_search(),
            FieldOutcome::Edited => self.refresh(),
            FieldOutcome::Unused if self.searching && matches!(event, Event::Press { .. }) => {
                cx.cancel_ime_composition();
                cx.set_ime_focus(None);
                self.blur_search();
                cx.request_redraw_all();
            }
            _ => {}
        }
        outcome.taken()
    }

    fn find_match(&mut self, reverse: bool) {
        if self.visible().is_empty() {
            if self.query.area.is_some() {
                self.focus_search();
                self.query.field.select_all();
            }
            return;
        }
        self.blur_search();
        self.list.provider_selected.clear();
        let rows = if self.active == "all" && self.query.is_empty() {
            &self.jobs
        } else {
            &self.filtered
        };
        self.list
            .move_focus_by(rows, false, |current, count| match (current, reverse) {
                (None | Some(0), true) => count - 1,
                (Some(i), true) => i - 1,
                (Some(i), false) => (i + 1) % count,
                (None, false) => 0,
            });
        self.sync_row_focus();
        self.details();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paste_keeps_links_out_of_search_and_replaces_selected_plain_text() {
        let mut ui = Desktop::default();
        ui.search("old");
        ui.focus_search();
        ui.query.field.select_all();
        ui.paste_search("İstanbul\nsecond");
        assert_eq!(ui.query.text(), "İstanbul");
        ui.paste_search("magnet:?xt=urn:btih:example");
        assert!(ui.searching && ui.add.is_none());
        ui.online = true;
        ui.paste_search(" HTTPS://example.org/one\nhttps://example.org/two ");
        assert!(ui.add_text_matches("HTTPS://example.org/one\nhttps://example.org/two"));
        assert_eq!(ui.query.text(), "İstanbul");
        assert!(!ui.searching);
    }

    #[test]
    fn find_next_without_filter_uses_live_rows_and_reopens_empty_search() {
        let mut ui = Desktop {
            jobs: vec![json!({"id":"b"}), json!({"id":"a"})],
            ..Default::default()
        };
        ui.search("no matches");
        let mut bitmap = mdshared_text::Bitmap::new(1600, 1000);
        let mut gfx = mdshared_ui::gfx::Gfx::new();
        ui.draw(
            &mut Painter::new(&mut bitmap, &mut gfx, 1.),
            Rect::new(0., 0., 1600., 1000.),
        );
        ui.find_match(false);
        assert!(ui.searching);
        ui.search("");
        for id in ["b", "a", "b"] {
            ui.find_match(false);
            assert_eq!(ui.list.focus.as_deref(), Some(id));
            assert!(!ui.searching);
        }
    }

    #[test]
    fn find_wraps_both_ways_in_display_order() {
        let mut ui = Desktop {
            jobs: vec![
                json!({"id":"b","fileName":"match-b"}),
                json!({"id":"x","fileName":"other"}),
                json!({"id":"a","fileName":"match-a"}),
            ],
            ..Default::default()
        };
        ui.search("match");
        ui.list.sort = Some("name");
        for (reverse, id) in [(true, "b"), (false, "a"), (true, "b"), (true, "a")] {
            ui.find_match(reverse);
            assert_eq!(ui.list.focus.as_deref(), Some(id));
        }
    }
}
