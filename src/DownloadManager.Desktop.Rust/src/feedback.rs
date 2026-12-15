//! Input modality belongs to the window, not to the last control activated.
use mdshared_ui::{
    gfx::{Painter, Rect},
    host::{Button, Event},
};
use std::cell::Cell;

thread_local! {
    static KEYBOARD: Cell<bool> = const { Cell::new(true) };
}

pub(crate) fn keyboard() -> bool {
    KEYBOARD.get()
}

pub(crate) struct Scope(bool);
impl Drop for Scope {
    fn drop(&mut self) {
        KEYBOARD.set(self.0);
    }
}

#[derive(Default)]
pub(crate) struct Feedback {
    mouse: bool,
    point: Option<(f32, f32)>,
    down: Option<String>,
}

type Hit = (Rect, String);

fn button(hits: &[Hit], point: Option<(f32, f32)>) -> Option<&Hit> {
    let (x, y) = point?;
    // Stop at the topmost hit, including non-buttons. Never highlight
    // through a backdrop, a text editor or a popup.
    let hit @ (r, id) = hits.iter().rev().find(|(r, _)| r.contains(x, y))?;
    if id.is_empty()
        || r.h > 46.
        || r.h < 12.
        || r.w < 12.
        || id.ends_with(".body")
        || id.ends_with(".backdrop")
        || matches!(id.as_str(), "list:blank" | "search" | "filter" | "noop")
        || [
            "window.",
            "row:",
            "sort:",
            "list:",
            "provider:waiting:",
            "field:",
            "overlay:",
            "input:",
        ]
        .iter()
        .any(|s| id.starts_with(s))
    {
        return None;
    }
    Some(hit)
}

impl Feedback {
    pub(crate) fn scope(&self, contrast: bool) -> Scope {
        Scope(KEYBOARD.replace(!self.mouse || contrast))
    }

    pub(crate) fn event(&mut self, event: &Event, hits: &[Hit]) -> bool {
        let old = button(hits, self.point);
        match *event {
            Event::PointerMove { x, y } => {
                self.point = Some((x, y));
                return old.map(std::ptr::from_ref)
                    != button(hits, self.point).map(std::ptr::from_ref);
            }
            Event::Press {
                x,
                y,
                button: which,
                ..
            } => {
                self.mouse = true;
                self.point = Some((x, y));
                self.down = button(hits, self.point)
                    .filter(|_| which == Button::Left)
                    .map(|(_, id)| id.clone());
            }
            Event::Release {
                x,
                y,
                button: Button::Left,
            } => {
                self.point = Some((x, y));
                self.down = None;
            }
            Event::PointerLeave => self.point = None,
            Event::Focus(false) | Event::Scale(_) | Event::PressLost { .. } => {
                self.point = None;
                self.down = None;
            }
            Event::Key(_) | Event::Action(_) => {
                self.mouse = false;
                self.point = None;
            }
            _ => return false,
        }
        true
    }

    pub(crate) fn paint(&self, p: &mut Painter<'_>, hits: &[Hit], dark: bool) {
        let Some((r, id)) = button(hits, self.point) else {
            return;
        };
        if self.down.as_ref().is_some_and(|origin| origin != id) {
            return;
        }
        let pressed = self.down.is_some();
        let (color, alpha) = match (dark, pressed) {
            (_, true) => ([0; 3], 0.19),
            (true, _) => ([255; 3], 0.10),
            (false, _) => ([0; 3], 0.075),
        };
        let radius = if id.starts_with("nav:") && r.w < 155. {
            r.h / 2.
        } else {
            5.
        };
        p.rbox_a(r.inset(0.5), radius, color, alpha);
    }
}

#[test]
fn pointer_feedback_tracks_capture_without_changing_keyboard_targets() {
    let hits = [(Rect::new(5., 5., 82., 30.), "add".into())];
    let mut feedback = Feedback::default();
    let mut gfx = mdshared_ui::gfx::Gfx::new();
    let mut paint = |state: &Feedback| {
        let mut image = mdshared_text::Bitmap::new(120, 40);
        let mut p = Painter::new(&mut image, &mut gfx, 1.);
        p.fill(hits[0].0, [110; 3]);
        state.paint(&mut p, &hits, true);
        image.pixels
    };
    let rest = paint(&feedback);
    feedback.event(&Event::PointerMove { x: 20., y: 14. }, &hits);
    let hover = paint(&feedback);
    assert_ne!(rest, hover);
    feedback.event(
        &Event::Press {
            x: 20.,
            y: 14.,
            button: Button::Left,
            clicks: 1,
        },
        &hits,
    );
    let pressed = paint(&feedback);
    assert_ne!(pressed, hover);
    assert_ne!(pressed, rest);
    feedback.event(&Event::PointerMove { x: 111., y: 14. }, &hits);
    assert_eq!(paint(&feedback), rest);
    feedback.event(
        &Event::Release {
            x: 111.,
            y: 14.,
            button: Button::Left,
        },
        &hits,
    );
    {
        let _frame = feedback.scope(false);
        assert!(!keyboard());
    }
    let _frame = feedback.scope(true);
    assert!(keyboard());
}
