//! Input modality belongs to the window, not to the last control activated.
use mdshared_ui::{
    anim::{Animator, document},
    gfx::{Painter, Rect},
    host::{Button, Event},
    keys::KeyName,
};
use std::cell::Cell;

thread_local! {
    static KEYBOARD: Cell<bool> = const { Cell::new(true) };
    static GLASS: Cell<bool> = const { Cell::new(false) };
}

pub(crate) fn glass() -> bool {
    GLASS.get()
}

pub(crate) struct Materials(bool);
impl Materials {
    pub(crate) fn enter(enabled: bool) -> Self {
        Self(GLASS.replace(enabled))
    }
}
impl Drop for Materials {
    fn drop(&mut self) {
        GLASS.set(self.0);
    }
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
    traversal: bool,
    point: Option<(f32, f32)>,
    down: Option<Control>,
    hot: Option<Control>,
    leaving: Option<Control>,
}

type Hit = (Rect, String);

// The same action may appear in the toolbar, a menu and the Inspector.
// Capture and fades belong only to the rectangle the pointer visited.
#[derive(Hash, PartialEq, Eq)]
struct Control(String, [u32; 4]);

fn bounds(r: &Rect) -> [u32; 4] {
    [r.x, r.y, r.w, r.h].map(f32::to_bits)
}

impl Control {
    fn new((r, id): &Hit) -> Self {
        Self(id.clone(), bounds(r))
    }
    fn matches(&self, (r, id): &Hit) -> bool {
        self.0 == *id && self.1 == bounds(r)
    }
}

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
    pub(crate) fn navigation(&mut self, event: &Event, moved: bool) {
        if moved
            && matches!(event, Event::Key(k) if matches!(k.name, Some(KeyName::Up | KeyName::Down | KeyName::Left | KeyName::Right)))
        {
            self.traversal = true;
            self.point = None;
        }
    }
    pub(crate) fn scope(&self, contrast: bool) -> Scope {
        Scope(KEYBOARD.replace(self.traversal || contrast))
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
                self.traversal = false;
                self.point = Some((x, y));
                self.down = button(hits, self.point)
                    .filter(|_| which == Button::Left)
                    .map(Control::new);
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
            Event::Key(ref key) => {
                // Text, modifiers and shortcuts aren't focus traversal. In particular,
                // Ctrl-click must not turn the mouse selection into a keyboard tab stop.
                if !matches!(key.name, Some(KeyName::Tab | KeyName::F(6))) {
                    return false;
                }
                self.traversal = true;
                self.point = None;
            }
            Event::Action(_) => {
                self.traversal = true;
                self.point = None;
            }
            _ => return false,
        }
        true
    }

    pub(crate) fn paint(
        &mut self,
        p: &mut Painter<'_>,
        hits: &[Hit],
        dark: bool,
        mut anim: Option<&mut Animator>,
    ) {
        let current = button(hits, self.point)
            .filter(|hit| self.down.as_ref().is_none_or(|origin| origin.matches(hit)));
        if !match (&self.hot, current) {
            (Some(old), Some(hit)) => old.matches(hit),
            (None, None) => true,
            _ => false,
        } {
            self.leaving = self.hot.take();
            self.hot = current.map(Control::new);
        }
        // Only fade a control if it is still visible in this layer. Never replay
        // old geometry on top of a dialog, or hold a pressed state after release.
        if let Some(id) = self.leaving.as_ref() {
            if let Some(a) = anim.as_deref_mut()
                && self.down.is_none()
                && let Some(hit) = hits.iter().rev().find(|hit| id.matches(hit))
                && let opacity = a.value(("hover", &id.0, id.1), 0_f32, document::HOVER)
                && opacity > 0.
            {
                tint(p, hit, dark, false, opacity);
            } else {
                self.leaving = None;
            }
        }
        if let Some(hit) = current {
            let pressed = self.down.is_some();
            let opacity = anim.map_or(1., |a| {
                a.value_from(
                    ("hover", &hit.1, bounds(&hit.0)),
                    0_f32,
                    1.,
                    document::HOVER,
                )
            });
            tint(p, hit, dark, pressed, if pressed { 1. } else { opacity });
        }
    }
}

fn tint(p: &mut Painter<'_>, (r, id): &Hit, dark: bool, pressed: bool, opacity: f32) {
    let (color, alpha) = match (dark, pressed) {
        (_, true) => ([0; 3], 0.19),
        (true, _) => ([255; 3], 0.10),
        (false, _) => ([0; 3], 0.075),
    };
    let radius = if id.starts_with("chip:") {
        r.h / 2.
    } else {
        5.
    };
    p.rbox_a_over_chrome(r.inset(0.5), radius, color, alpha * opacity);
}

#[test]
fn repeated_commands_do_not_share_capture_or_fade_targets() {
    let hits = [
        (Rect::new(0., 0., 80., 30.), "inspector.float".into()),
        (Rect::new(0., 60., 80., 30.), "inspector.float".into()),
    ];
    let mut state = Feedback::default();
    state.event(
        &Event::Press {
            x: 10.,
            y: 10.,
            button: Button::Left,
            clicks: 1,
        },
        &hits,
    );
    let origin = state.down.unwrap();
    assert!(origin.matches(&hits[0]));
    assert!(!origin.matches(&hits[1]));
    assert!(std::ptr::eq(
        hits.iter().rev().find(|hit| origin.matches(hit)).unwrap(),
        &hits[0]
    ));
}

#[test]
fn arrow_navigation_reveals_destructive_focus_but_not_a_caret_move() {
    let mut feedback = Feedback::default();
    let mut overlay = crate::overlay::Overlay::default();
    overlay.open("delete");
    let arrow = Event::Key(mdshared_ui::host::KeyPress {
        name: Some(KeyName::Left),
        mods: Default::default(),
        text: None,
        repeat: false,
    });
    feedback.event(&arrow, &[]);
    feedback.navigation(&arrow, false);
    let _mouse = feedback.scope(false);
    assert!(!keyboard());
    assert_eq!(overlay.focused(), "cancel");
    assert!(overlay.event(&arrow).is_none());
    assert_ne!(overlay.focused(), "cancel");
    feedback.navigation(&arrow, overlay.focused() != "cancel");
    let _navigation = feedback.scope(false);
    assert!(keyboard());
}

#[test]
fn popup_dismiss_regions_never_light_up_the_toolbar() {
    let mut hits = vec![(Rect::new(0., 0., 1300., 44.), "overlay:backdrop".into())];
    assert!(button(&hits, Some((300., 12.))).is_none());
    hits.push((
        Rect::new(40., 100., 180., 22.),
        "confirm.toggleFiles".into(),
    ));
    hits.push((Rect::new(240., 200., 74., 26.), "cancel".into()));
    assert!(button(&hits, Some((300., 12.))).is_none());
    assert!(button(&hits, Some((260., 215.))).is_some());
}

#[test]
fn pointer_feedback_tracks_capture_without_changing_keyboard_targets() {
    let hits = [(Rect::new(5., 5., 82., 30.), "add".into())];
    let mut feedback = Feedback::default();
    let mut gfx = mdshared_ui::gfx::Gfx::new();
    let mut paint = |state: &mut Feedback| {
        let mut image = mdshared_text::Bitmap::new(120, 40);
        let mut p = Painter::new(&mut image, &mut gfx, 1.);
        p.fill(hits[0].0, [110; 3]);
        state.paint(&mut p, &hits, true, None);
        image.pixels
    };
    let rest = paint(&mut feedback);
    feedback.event(&Event::PointerMove { x: 20., y: 14. }, &hits);
    let hover = paint(&mut feedback);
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
    let pressed = paint(&mut feedback);
    assert_ne!(pressed, hover);
    assert_ne!(pressed, rest);
    feedback.event(&Event::PointerMove { x: 111., y: 14. }, &hits);
    assert_eq!(paint(&mut feedback), rest);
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
    for name in [
        None,
        Some(KeyName::Char('a')),
        Some(KeyName::Down),
        Some(KeyName::Escape),
        Some(KeyName::F(5)),
        Some(KeyName::Tab),
    ] {
        let traversal = name == Some(KeyName::Tab);
        feedback.event(
            &Event::Key(mdshared_ui::host::KeyPress {
                name,
                mods: Default::default(),
                text: None,
                repeat: false,
            }),
            &hits,
        );
        let _frame = feedback.scope(false);
        assert_eq!(keyboard(), traversal);
    }
}
