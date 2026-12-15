use super::*;
use mdshared_ui::{
    controls::field,
    gfx::{Face, Painter},
    host::{Cx, Event},
    keys::KeyName,
    textfield::{FieldColors, FieldOutcome},
    theme::{DARK, LIGHT},
};

impl Maintenance {
    pub fn caret(&self) -> Option<Rect> {
        self.caret
    }
    pub fn timer<M: 'static>(&mut self, cx: &mut Cx<'_, M>, name: &str) {
        if self.view == View::Path && self.focus == FIELD {
            self.field.on_timer(cx, &mut self.input, self.rect, name);
        }
    }
    fn focus<M: 'static>(&mut self, cx: &mut Cx<'_, M>, id: &'static str) {
        if self.focus == FIELD && id != FIELD {
            cx.cancel_ime_composition();
            cx.set_ime_focus(None);
            self.field.field_mut().set_preedit(None);
            self.field.cancel_press();
            self.input.cancel();
            self.caret = None;
        }
        self.focus = id;
        cx.request_redraw_all();
    }
    fn scroll_input(&mut self, event: &Event) -> bool {
        self.bar
            .event(event, &mut self.scroll, self.max_scroll, self.scroll_page)
    }
    pub fn event<M: 'static>(&mut self, cx: &mut Cx<'_, M>, event: &Event) -> bool {
        if !self.visible() {
            return false;
        }
        // Only a matching release may activate a button. A cancelled click
        // must not leave a destructive action armed for Enter.
        if matches!(event, Event::Press { .. }) && self.focus != FIELD {
            self.focus(cx, CLOSE);
        }
        if self.scroll_input(event) {
            cx.request_redraw_all();
            return true;
        }
        if self.view == View::Path {
            let focused = self.focus == FIELD;
            if focused {
                cx.set_ime_focus(Some(self.caret.unwrap_or(self.rect)));
            }
            let outcome = self
                .input
                .framed_event(cx, &mut self.field, self.rect, focused, event);
            if outcome == FieldOutcome::Focus {
                self.focus(cx, FIELD);
            }
            if outcome.taken() {
                return true;
            }
        }
        match event {
            Event::Press { x, y, .. } => {
                if self
                    .controls
                    .iter()
                    .any(|(id, r)| *id != FIELD && r.contains(*x, *y))
                {
                    self.focus(cx, CLOSE);
                }
                return false;
            }
            Event::Wheel { dy, .. } => self.scroll = (self.scroll - dy).clamp(0., self.max_scroll),
            Event::Key(k) => match k.name {
                Some(KeyName::Escape) => {
                    self.focus(cx, CLOSE);
                    self.action(CLOSE);
                }
                Some(KeyName::Tab) if !self.controls.is_empty() => {
                    let n = self.controls.len();
                    let i = self
                        .controls
                        .iter()
                        .position(|(id, _)| *id == self.focus)
                        .unwrap_or(0);
                    self.focus(
                        cx,
                        self.controls[(i + if k.mods.shift { n - 1 } else { 1 }) % n].0,
                    );
                }
                Some(KeyName::Down) => self.scroll = (self.scroll + 36.).min(self.max_scroll),
                Some(KeyName::Up) => self.scroll = (self.scroll - 36.).max(0.),
                Some(KeyName::Enter | KeyName::Space)
                    if !k.repeat && !k.mods.alt && !k.mods.ctrl =>
                {
                    let id = if self.focus == FIELD {
                        if k.name != Some(KeyName::Enter) || self.field.field().preedit().is_some()
                        {
                            return true;
                        }
                        SUBMIT
                    } else {
                        self.focus
                    };
                    if self.controls.iter().any(|(action, _)| *action == id) {
                        self.focus(cx, id);
                        if let Some(req) = self.action(id) {
                            self.next = Some(req)
                        }
                    }
                }
                _ => {}
            },
            _ => return false,
        }
        cx.request_redraw_all();
        true
    }
    fn buttons(&self) -> Vec<(&'static str, &'static str)> {
        let mut out = match self.view {
            View::Path => vec![(
                SUBMIT,
                if self.title == EXPORT {
                    "Export"
                } else {
                    "Import"
                },
            )],
            View::Orphans => vec![(QUARANTINE, "Quarantine"), (DELETE, "Delete")],
            View::Clean(delete) => vec![(
                CONFIRM,
                if delete {
                    "Delete all"
                } else {
                    "Quarantine all"
                },
            )],
            View::Import => vec![(CONFIRM, "Add")],
            View::Replace => vec![(CONFIRM, "Replace")],
            View::Review(provider) => vec![
                (
                    CONFIRM,
                    if provider {
                        "Use provider"
                    } else {
                        "Add directly"
                    },
                ),
                (SKIP, "Skip"),
            ],
            _ => vec![],
        };
        out.push((
            CLOSE,
            if matches!(self.view, View::Result | View::Waiting) {
                "Close"
            } else {
                "Cancel"
            },
        ));
        out
    }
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
        self.controls.clear();
        self.caret = None;
        let pal = if dark { DARK } else { LIGHT };
        let editing = self.view == View::Path;
        let extra = if editing { 76. } else { 0. };
        let width = bounds.w.min(540.);
        let w = (width - 40.).max(1.);
        let full = p.paragraph_height(Face::Ui, 13., w - 10., &self.message);
        let h = full.min((bounds.h - 134. - extra).clamp(22., 320.));
        self.max_scroll = (full - h).max(0.);
        self.scroll_page = h;
        self.scroll = self.scroll.min(self.max_scroll);
        let height = 134. + h + extra;
        let panel = Rect::new(
            bounds.cx() - width / 2.,
            bounds.cy() - height / 2.,
            width,
            height,
        );
        let x = panel.x + 20.;
        let y = panel.y + 50.;
        p.shadow(panel, 10., dark);
        p.frame(panel, 10., pal.popup, pal.popup_line);
        p.text(
            Face::Semibold,
            18.,
            x,
            panel.y + 25.,
            self.title,
            pal.text,
            w,
        );
        let clip = p.clip(Rect::new(x, y, w, h));
        p.paragraph(
            Face::Ui,
            13.,
            x,
            y - self.scroll,
            w - 10.,
            &self.message,
            pal.muted,
        );
        p.restore(clip);
        if self.max_scroll > 0. {
            let thumb = (h * h / full).max(16.);
            self.bar.draw(
                p,
                Rect::new(x + w - 12., y, 12., h),
                Rect::new(
                    x + w - 4.,
                    y + (h - thumb) * self.scroll / self.max_scroll,
                    4.,
                    thumb,
                ),
                pal.muted,
            );
        } else {
            self.bar.clear();
        }
        if editing {
            p.text(
                Face::Ui,
                13.,
                x,
                y + h + 22.,
                if self.title == EXPORT {
                    "Export file"
                } else {
                    "Import file"
                },
                pal.text,
                w,
            );
            let r = Rect::new(x, y + h + 37., w, 32.);
            self.rect = r;
            self.controls.push((FIELD, r));
            let focused = self.focus == FIELD;
            field::draw_frame(
                p,
                &pal,
                r,
                field::FrameStyle::Toolkit,
                field::FrameState {
                    focused,
                    ..Default::default()
                },
            );
            if let Some(clear) = self.field.clear_rect(r) {
                p.text_center(Face::Ui, 15., clear, "×", pal.muted);
            }
            let rect = self.field.text_rect(r);
            let face = self.field.face();
            let caret = self.field.field_mut().draw_with_caret(
                p,
                rect,
                face,
                field::TEXT,
                &FieldColors {
                    text: pal.text,
                    placeholder: pal.muted,
                    selection: pal.selection,
                    caret: pal.text,
                },
                "Full path to a JSON download list",
                focused,
                true,
            );
            self.caret = focused.then_some(caret);
        }
        let y = panel.bottom() - 50.;
        p.fill(Rect::new(panel.x + 1., y - 16., width - 2., 1.), pal.line);
        let buttons = self.buttons();
        let bw = ((w + 8.) / buttons.len() as f32 - 8.).min(122.);
        for (i, &(id, label)) in buttons.iter().enumerate() {
            let r = Rect::new(
                x + w + 8. - (buttons.len() - i) as f32 * (bw + 8.),
                y,
                bw,
                32.,
            );
            if self.focus == id && crate::feedback::keyboard() {
                p.rbox(r.inset(-2.), 6., pal.accent);
                p.rbox(r.inset(-1.), 5., pal.popup);
            }
            let color = if id == SUBMIT
                || id == QUARANTINE
                || id == CONFIRM && !matches!(self.view, View::Clean(true) | View::Replace)
            {
                p.rbox(r, 4., pal.accent);
                pal.on_accent
            } else {
                p.frame(r, 4., pal.field, pal.line);
                if id == DELETE
                    || id == CONFIRM && matches!(self.view, View::Clean(true) | View::Replace)
                {
                    pal.warn
                } else {
                    pal.text
                }
            };
            p.text_center(Face::Ui, 13., r, label, color);
            hit(r, id);
            self.controls.push((id, r));
        }
        if editing {
            self.input.draw_menu(p, &pal, bounds);
        }
    }
}

#[cfg(all(test, windows))]
#[test]
fn message_scrollbar_pages_and_clears_when_dialog_changes() {
    use mdshared_text::Bitmap;
    use mdshared_ui::{gfx::Gfx, host::Button};
    let mut dialog = Maintenance::default();
    dialog.show(View::Result, CLEAN, "Leftover file\n".repeat(100));
    let mut bitmap = Bitmap::new(600, 400);
    let mut gfx = Gfx::new();
    dialog.draw(
        &mut Painter::new(&mut bitmap, &mut gfx, 1.),
        Rect::new(0., 0., 600., 400.),
        true,
        &mut |_, _| {},
    );
    let press = Event::Press {
        x: 541.,
        y: 250.,
        button: Button::Left,
        clicks: 1,
    };
    assert!(dialog.scroll_input(&press));
    assert_eq!(dialog.scroll, 266.);
    assert!(dialog.scroll_input(&Event::Release {
        x: 200.,
        y: 360.,
        button: Button::Left
    }));
    dialog.show(View::Result, CLEAN, "Done");
    assert!(!dialog.scroll_input(&press));
}
