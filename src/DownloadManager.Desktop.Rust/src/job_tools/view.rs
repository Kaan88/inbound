use super::*;
use mdshared_ui::{
    controls::field,
    gfx::{Face, Painter},
    host::{Cx, Event},
    keys::KeyName,
    textfield::{FieldColors, FieldOutcome},
    theme::{DARK, LIGHT, Palette},
};

pub(super) const PAGE: usize = 5;
const FIELDS: [&str; 2] = ["jt.field0", "jt.field1"];

struct Ui<'a, 'p> {
    p: &'a mut Painter<'p>,
    c: Palette,
    hit: &'a mut dyn FnMut(Rect, &str),
    order: &'a mut Vec<String>,
    focus: &'a str,
    busy: bool,
}
impl Ui<'_, '_> {
    fn button(&mut self, r: Rect, id: &str, label: &str, primary: bool) {
        let enabled = !self.busy || id == "jt.cancel";
        let focused = self.focus == id && enabled && crate::feedback::keyboard();
        let line = if focused { self.c.accent } else { self.c.line };
        let ink = if primary && enabled {
            self.p.rbox(r, 5., self.c.accent);
            self.c.on_accent
        } else {
            self.p.frame(r, 5., self.c.field, line);
            if enabled { self.c.text } else { self.c.muted }
        };
        if enabled {
            self.order.push(id.into());
            (self.hit)(r, id);
            if focused && primary {
                self.p
                    .frame(r.inset(2.), 4., self.c.accent, self.c.on_accent);
            }
        }
        let clip = self.p.clip(r.inset(2.));
        if id.starts_with("jt.dir:") || id.starts_with("jt.choice:") {
            self.p
                .text(Face::Ui, 12., r.x + 10., r.cy(), label, ink, r.w - 20.);
        } else {
            self.p.text_center(Face::Ui, 12., r, label, ink);
        }
        self.p.restore(clip);
    }
}
impl JobTools {
    pub fn draw(
        &mut self,
        p: &mut Painter<'_>,
        bounds: Rect,
        dark: bool,
        hit: &mut dyn FnMut(Rect, &str),
    ) {
        if !self.visible() {
            return;
        }
        self.caret = None;
        self.order.clear();
        let folders = self.folders.is_some();
        let paths = self.paths();
        let count = if self.blocked {
            self.category_failures.len()
        } else if folders {
            paths.len()
        } else {
            self.choices.len()
        };
        let pages = count > PAGE;
        let body = if folders || count > 0 {
            count.min(PAGE) as f32 * 34.
                + if pages { 36. } else { 0. }
                + if folders { 38. } else { 0. }
        } else if self.blocked {
            0.
        } else {
            self.fields.len() as f32 * 60.
        };
        let w = bounds.w.min(540.);
        let h = bounds
            .h
            .min(146. + body + if !self.error.is_empty() { 24. } else { 0. });
        let panel = Rect::new(bounds.cx() - w / 2., bounds.cy() - h / 2., w, h);
        let c = if dark { DARK } else { LIGHT };
        let x = panel.x + 20.;
        let width = w - 40.;
        let right = x + width;
        let busy = self.pending.is_some() || !self.remaining.is_empty();
        p.shadow(panel, 10., dark);
        p.frame(panel, 10., c.popup, c.popup_line);
        p.text(
            Face::Semibold,
            16.,
            x,
            panel.y + 25.,
            if folders {
                "Choose a server folder"
            } else {
                self.title
            },
            c.text,
            width,
        );
        let note = if busy {
            if self.sent == 0 {
                "Waiting for the Host…".into()
            } else {
                format!(
                    "Request {} of {} · Closing stops remaining changes.",
                    self.sent,
                    self.sent + self.remaining.len()
                )
            }
        } else if let Some(v) = &self.folders {
            v["path"].as_str().unwrap_or("Allowed folders").into()
        } else if self.blocked && count > 0 {
            "Category changes that could not be confirmed:".into()
        } else {
            self.note.clone()
        };
        p.text(Face::Ui, 12., x, panel.y + 54., &note, c.muted, width);
        let mut ui = Ui {
            p,
            c,
            hit,
            order: &mut self.order,
            focus: &self.focus,
            busy,
        };
        let mut y = panel.y + 74.;
        if !self.blocked || count > 0 {
            if let Some(v) = &self.folders {
                ui.button(Rect::new(x, y, 90., 30.), "jt.roots", "Roots", false);
                if v["parent"].is_string() {
                    ui.button(Rect::new(x + 98., y, 90., 30.), "jt.up", "Up", false);
                }
                if v["truncated"] == true {
                    ui.p.text(
                        Face::Ui,
                        12.,
                        x + 200.,
                        y + 15.,
                        "More folders: enter the path manually.",
                        ui.c.muted,
                        width - 200.,
                    );
                }
                y += 38.;
            } else {
                for (i, e) in self.fields.iter_mut().enumerate() {
                    let label = match (self.mode, i) {
                        ("moveRename", 0) => "File name",
                        (_, 1) => "Folder",
                        _ => "Package name",
                    };
                    ui.p.text(Face::Ui, 12., x, y + 8., label, ui.c.muted, width);
                    let browse = i == 1 && self.picker;
                    let r = Rect::new(x, y + 20., width - if browse { 94. } else { 0. }, 32.);
                    e.rect = r;
                    let focused = !busy && self.focus == FIELDS[i];
                    if !busy {
                        ui.order.push(FIELDS[i].into());
                    }
                    field::draw_frame(
                        ui.p,
                        &ui.c,
                        r,
                        field::FrameStyle::Toolkit,
                        field::FrameState {
                            focused,
                            disabled: busy,
                            ..Default::default()
                        },
                    );
                    if let Some(clear) = e.field.clear_rect(r) {
                        ui.p.text_center(Face::Ui, 14., clear, "×", ui.c.muted);
                    }
                    let rect = e.field.text_rect(r);
                    let face = e.field.face();
                    let caret = e.field.field_mut().draw_with_caret(
                        ui.p,
                        rect,
                        face,
                        field::TEXT,
                        &FieldColors {
                            text: ui.c.text,
                            placeholder: ui.c.muted,
                            selection: ui.c.selection,
                            caret: ui.c.text,
                        },
                        label,
                        focused,
                        true,
                    );
                    if focused {
                        self.caret = Some(caret);
                    }
                    if browse {
                        ui.button(
                            Rect::new(right - 86., r.y, 86., 32.),
                            "jt.browse",
                            "Browse…",
                            false,
                        );
                    }
                    y += 60.;
                }
            }
            for i in self.start..(self.start + PAGE).min(count) {
                let r = Rect::new(x, y, width, 30.);
                if self.blocked {
                    ui.p.text(
                        Face::Ui,
                        12.,
                        x,
                        r.cy(),
                        &self.category_failures[i],
                        ui.c.danger,
                        width,
                    );
                } else if folders {
                    ui.button(r, &format!("jt.dir:{i}"), &paths[i], false);
                } else {
                    let mark = if i == self.choice { "●" } else { "○" };
                    ui.button(
                        r,
                        &format!("jt.choice:{i}"),
                        &format!("{mark}   {}", self.choices[i].0),
                        false,
                    );
                }
                y += 34.;
            }
            if pages {
                if self.start > 0 {
                    ui.button(Rect::new(x, y, 84., 30.), "jt.prev", "Previous", false);
                }
                if self.start + PAGE < count {
                    ui.button(
                        Rect::new(right - 84., y, 84., 30.),
                        "jt.next",
                        "Next",
                        false,
                    );
                }
                let page = format!("{} / {}", self.start / PAGE + 1, count.div_ceil(PAGE));
                ui.p.text_center(
                    Face::Ui,
                    12.,
                    Rect::new(x + 88., y, width - 176., 30.),
                    &page,
                    ui.c.muted,
                );
            }
        }
        let footer = Rect::new(panel.x + 1., panel.bottom() - 60., w - 2., 59.);
        if !self.error.is_empty() {
            ui.p.text(
                Face::Ui,
                12.,
                x,
                footer.y - 17.,
                &self.error,
                ui.c.danger,
                width,
            );
        }
        ui.p.rbox(footer, 9., ui.c.bar);
        ui.p.fill(Rect { h: 10., ..footer }, ui.c.bar);
        ui.p.fill(Rect { h: 1., ..footer }, ui.c.line);
        let button = |offset| Rect::new(right - 96. - offset, footer.cy() - 15., 96., 30.);
        if !self.blocked && !busy {
            if folders {
                if self.folders.as_ref().is_some_and(|v| v["path"].is_string()) {
                    ui.button(button(104.), "jt.use", "Choose", true);
                }
            } else if count == 0 || (self.start..self.start + PAGE).contains(&self.choice) {
                let label = match self.mode {
                    "redownload" if self.review_source.is_some() => "Direct",
                    "redownload" => "Redownload",
                    "moveRename" | "renamePackage" => "Save",
                    "group" => "Group",
                    "ungroup" | "detachQueue" => "Remove",
                    _ => "Apply",
                };
                if self.review_source.is_some() {
                    ui.button(
                        Rect::new(x, footer.cy() - 15., (width - 208.).min(175.), 30.),
                        "jt.routes",
                        "Review in Smart Add…",
                        false,
                    );
                }
                ui.button(button(104.), "jt.apply", label, true);
            }
        }
        ui.button(
            button(0.),
            "jt.cancel",
            if busy || self.blocked {
                "Close"
            } else if folders {
                "Back"
            } else {
                "Cancel"
            },
            false,
        );
        if !folders && !busy && !self.blocked {
            for e in &mut self.fields {
                e.input.draw_menu(ui.p, &ui.c, bounds);
            }
        }
    }
    pub fn timer<M: 'static>(&mut self, cx: &mut Cx<'_, M>, name: &str) {
        for (i, e) in self.fields.iter_mut().enumerate() {
            if self.focus == FIELDS[i] && self.folders.is_none() {
                e.field.on_timer(cx, &mut e.input, e.rect, name);
            }
        }
    }
    fn focus<M: 'static>(&mut self, cx: &mut Cx<'_, M>, id: String) {
        if self.focus == id {
            return;
        }
        cx.cancel_ime_composition();
        for (i, e) in self.fields.iter_mut().enumerate() {
            if id != FIELDS[i] {
                e.field.field_mut().set_preedit(None);
                e.field.cancel_press();
                e.input.cancel();
            }
        }
        self.focus = id;
        self.caret = None;
        cx.request_redraw_all();
    }
    pub fn event<M: 'static>(&mut self, cx: &mut Cx<'_, M>, event: &Event) -> bool {
        if !self.visible() {
            return false;
        }
        let menu = self.fields.iter().position(|e| e.input.menu_open());
        if let Event::Key(k) = event
            && menu.is_none()
        {
            let n = self.order.len();
            if k.name == Some(KeyName::Tab) && n > 0 {
                let pos = self
                    .order
                    .iter()
                    .position(|id| id == &self.focus)
                    .unwrap_or(n - 1);
                self.focus(
                    cx,
                    self.order[(pos + if k.mods.shift { n - 1 } else { 1 }) % n].clone(),
                );
                return true;
            }
            let field = FIELDS.contains(&self.focus.as_str());
            if matches!(k.name, Some(KeyName::Escape | KeyName::Enter))
                || (!field && k.name == Some(KeyName::Space))
            {
                if !k.repeat && self.keyboard.is_none() {
                    let id = if k.name == Some(KeyName::Escape) {
                        "jt.cancel".into()
                    } else if field {
                        "jt.apply".into()
                    } else {
                        self.focus.clone()
                    };
                    self.keyboard = self.action(&id);
                    cx.request_redraw_all();
                }
                return true;
            }
        }
        if self.folders.is_some() || self.pending.is_some() || self.blocked {
            return false;
        }
        cx.set_ime_focus(self.caret);
        for (i, e) in self.fields.iter_mut().enumerate() {
            if menu.is_some_and(|m| m != i) {
                continue;
            }
            let outcome =
                e.input
                    .framed_event(cx, &mut e.field, e.rect, self.focus == FIELDS[i], event);
            if outcome == FieldOutcome::Focus {
                self.focus(cx, FIELDS[i].into());
                return true;
            }
            if outcome == FieldOutcome::Edited {
                self.error.clear();
                cx.request_redraw_all();
            }
            if outcome.taken() {
                return true;
            }
        }
        false
    }
}
