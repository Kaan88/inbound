//! Alternative B window chrome. The list owns its filter strip; it does not span the inspector.
use mdshared_ui::{
    gfx::{
        Face::{Semibold, Ui},
        Painter, Path, Rect, Rgb, mix,
    },
    glyph,
};

#[derive(Default, Clone, Copy)]
pub enum Tone {
    #[default]
    Muted,
    Ok,
    Warning,
    Error,
}

#[derive(Default)]
pub struct Remote<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub kind: &'a str,
    pub tone: Tone,
    pub activity: &'a str,
    /// Fraction completed, 0..=1.
    pub progress: f32,
}

/// Hit frame, text viewport, foreground and selection accent for the live editor.
pub type SearchLayout = (Rect, Rect, Rgb, Rgb);

#[derive(Default)]
pub struct Shell<'a> {
    pub dark: bool,
    pub contrast: Option<mdshared_ui::tokens::SystemColors>,
    pub inspector_open: bool,
    pub server: &'a str,
    pub limit: &'a str,
    /// Visible label, generation-bound action, and current running state.
    pub queue: Option<(&'a str, &'a str, bool)>,
    pub query: &'a str,
    pub search_layout: Option<&'a std::cell::Cell<Option<SearchLayout>>>,
    pub focused: bool,
    pub collapsed: bool,
    /// Group keys to fold: all, unf, tor.
    pub folded: &'a [&'a str],
    pub rail_scroll: f32,
    /// Mockup filter key, e.g. all, cat:Music, unf:active, tor:seeding, remote:<id>.
    pub active: &'a str,
    /// Same keys as `active`. Missing counts are unknown, not zero.
    pub counts: &'a [(&'a str, usize)],
    pub categories: &'a [&'a str],
    pub queues: &'a [(i64, String, String)],
    pub remotes: &'a [Remote<'a>],
    pub selected: usize,
    pub download: &'a str,
    pub upload: &'a str,
    /// Download/upload rates in common units, oldest first.
    pub history: &'a [(f32, f32)],
    pub speed_open: bool,
    pub torrent_status: &'a str,
    pub remote_status: &'a str,
    pub connection: &'a str,
    pub tone: Tone,
    pub update: &'a str,
    pub release_notes: bool,
    pub hovered: &'a str,
    /// Only supported actions receive hit targets. None is a read-only shell.
    pub enabled: Option<&'a dyn Fn(&str) -> bool>,
}

impl Shell<'_> {
    fn count(&self, key: &str) -> Option<usize> {
        self.counts.iter().find(|(k, _)| *k == key).map(|(_, n)| *n)
    }

    fn color(&self, dark: u32, light: u32) -> Rgb {
        let [_, r, g, b] = if self.dark { dark } else { light }.to_be_bytes();
        [r, g, b]
    }

    fn ink(&self, tone: Tone) -> Rgb {
        match tone {
            Tone::Muted => self.color(0xa3a3a3, 0x5c5c5c),
            Tone::Ok => self.color(0x5dc879, 0x1b7130),
            Tone::Warning => self.color(0xe0a93e, 0x8a5a00),
            Tone::Error => self.color(0xf58b8b, 0xb3261e),
        }
    }
}

/// The list keeps 320 DIP where possible; below that the Inspector keeps
/// enough room for its controls even with the expanded rail at 720 DIP.
pub fn split_inspector(area: &mut Rect) -> Option<Rect> {
    if area.w < 504. {
        return None;
    }
    let width = ((area.w + area.x) * 0.24)
        .clamp(320., 376.)
        .min((area.w - 320.).max(320.));
    area.w -= width;
    Some(Rect::new(area.right(), area.y, width, area.h))
}

#[derive(Default)]
pub struct Rail {
    pub(crate) accent_progress: Option<f32>,
    bounds: Rect,
    scroll: f32,
    max: f32,
    // Content coordinates include offscreen actions, unlike pointer hits.
    actions: Vec<(String, f32, f32)>,
}

impl Rail {
    pub fn wheel(&mut self, (x, y): (f32, f32), dy: f32) -> bool {
        if !self.bounds.contains(x, y) {
            return false;
        }
        self.scroll = (self.scroll - dy).clamp(0., self.max);
        true
    }

    /// Tab within the rail, including rows outside the current clip.
    pub fn cycle(&mut self, focus: &mut String, reverse: bool) -> bool {
        let Some(i) = self
            .actions
            .iter()
            .position(|(id, ..)| id == focus.as_str())
        else {
            return false;
        };
        let n = self.actions.len();
        let next = if reverse { i + n - 1 } else { i + 1 } % n;
        focus.clone_from(&self.actions[next].0);
        self.reveal(focus);
        true
    }

    pub fn reveal(&mut self, focus: &str) {
        if let Some(&(_, top, bottom)) = self.actions.iter().find(|(id, ..)| id == focus) {
            self.scroll = self
                .scroll
                .max(bottom - self.bounds.h)
                .min(top)
                .clamp(0., self.max);
        }
    }
}

#[test]
fn rail_tab_reveals_offscreen_rows_and_wheel_stays_in_bounds() {
    let mut rail = Rail {
        bounds: Rect::new(0., 46., 196., 100.),
        max: 200.,
        actions: vec![
            ("nav:all".into(), 33., 59.),
            ("nav:sites-home".into(), 266., 292.),
        ],
        ..Default::default()
    };
    let mut focus = String::from("nav:all");
    assert!(rail.cycle(&mut focus, false));
    assert_eq!(focus, "nav:sites-home");
    assert_eq!(rail.scroll, 192.);
    assert!(!rail.wheel((10., 30.), 500.));
    assert!(rail.wheel((10., 60.), -500.));
    assert_eq!(rail.scroll, 200.);
    assert!(rail.cycle(&mut focus, true));
    assert_eq!(rail.scroll, 33.);
}

#[test]
fn inspector_fits_at_minimum_width_and_keeps_the_wide_mockup_size() {
    for (window, rail, width) in [
        (700., 54., 320.),
        (720., 196., 320.),
        (1440., 196., 1440. * 0.24),
    ] {
        let mut list = Rect::new(rail, 46., window - rail, 600.);
        let pane = split_inspector(&mut list).unwrap();
        assert_eq!(pane.w, width);
        assert_eq!(pane.x, list.right());
        assert_eq!(pane.right(), window);
    }
}

pub(crate) fn limit_title(limit: &str) -> String {
    if limit.is_empty() {
        "Limit: —".into()
    } else if limit.starts_with("Meeting · ") {
        limit.into()
    } else {
        format!("Limit: {limit}")
    }
}

struct Chrome<'a, 'b> {
    p: &'a mut Painter<'b>,
    s: &'a Shell<'a>,
    hit: &'a mut dyn FnMut(Rect, &str),
    win: Rgb,
    card: Rgb,
    field: Rgb,
    line: Rgb,
    text: Rgb,
    muted: Rgb,
    hover: Rgb,
    accent: Rgb,
    upload: Rgb,
}

/// The workspace and Inspector titles use the bold weight, rather than
/// the semibold used for controls. Keep the normal elision on narrow docks.
pub(crate) fn heading(p: &mut Painter<'_>, bounds: Rect, title: &str, ink: Rgb) {
    use mdshared_ui::richtext::block::{BlockStyle, BlockText, RichLayouts, draw_text};
    if bounds.w <= 0. || title.is_empty() {
        return;
    }
    let block = BlockText::new(title, BlockStyle::new(13., ink, ink).weight(700.));
    let layout = RichLayouts::new().layout(p.gfx, 0, 0, f32::INFINITY, p.scale, &block);
    if layout.width() > bounds.w + p.px() || layout.height() > bounds.h + 4. {
        p.text(Semibold, 13., bounds.x, bounds.cy(), title, ink, bounds.w);
    } else {
        draw_text(p, &layout, bounds.x, bounds.cy() - layout.height() * 0.5);
    }
}

pub fn draw(
    p: &mut Painter<'_>,
    bounds: Rect,
    state: &Shell<'_>,
    hit: &mut dyn FnMut(Rect, &str),
) -> Rect {
    draw_with_banners(p, bounds, state, hit, |_, r, _| r)
}

pub fn draw_with_banners(
    p: &mut Painter<'_>,
    bounds: Rect,
    state: &Shell<'_>,
    hit: &mut dyn FnMut(Rect, &str),
    banners: impl FnOnce(&mut Painter<'_>, Rect, &mut dyn FnMut(Rect, &str)) -> Rect,
) -> Rect {
    let mut rail = Rail {
        scroll: state.rail_scroll,
        ..Default::default()
    };
    draw_with_rail(p, bounds, state, &mut rail, hit, banners)
}

pub fn draw_with_rail(
    p: &mut Painter<'_>,
    bounds: Rect,
    state: &Shell<'_>,
    navigation: &mut Rail,
    hit: &mut dyn FnMut(Rect, &str),
    banners: impl FnOnce(&mut Painter<'_>, Rect, &mut dyn FnMut(Rect, &str)) -> Rect,
) -> Rect {
    let clip = p.clip(bounds);
    let mut ui = Chrome {
        p,
        s: state,
        hit,
        win: state.color(0x212328, 0xf7f8fa),
        card: state.color(0x2a2c30, 0xffffff),
        field: state.color(0x191b1f, 0xfefeff),
        line: state.color(0x393b40, 0xdcdcdc),
        text: state.color(0xededf0, 0x202228),
        muted: state.ink(Tone::Muted),
        hover: state.color(0x35383e, 0xe6e6e6),
        accent: state.color(0x79c4ff, 0x0965b8),
        upload: state.color(0xf0a35e, 0xb35c00),
    };
    if let Some(c) = state.contrast {
        ui.win = c.window;
        ui.card = c.window;
        ui.field = c.window;
        ui.line = c.window_text;
        ui.text = c.window_text;
        ui.muted = c.window_text;
        ui.hover = c.window;
        ui.accent = c.hot_light;
        ui.upload = c.window_text;
    }
    let top = bounds.h.min(46.);
    let bottom = (bounds.h - top).min(28.);
    let compact = state.collapsed || bounds.w < 720.;
    let rail = if bounds.w < 240. {
        0.
    } else if compact {
        54.
    } else {
        (bounds.w * 0.14).clamp(172., 202.)
    };
    ui.p.fill(bounds, ui.win);
    if top == 46. {
        ui.toolbar(Rect::new(bounds.x, bounds.y, bounds.w, top));
    }
    let rest = banners(
        ui.p,
        Rect::new(
            bounds.x,
            bounds.y + top,
            bounds.w,
            (bounds.h - top - bottom).max(0.),
        ),
        ui.hit,
    );
    let body = Rect::new(rest.x + rail, rest.y, rest.w - rail, rest.h.max(0.));
    navigation.actions.clear();
    navigation.bounds = Rect::new(bounds.x, body.y, rail, body.h);
    if rail > 0. && body.h > 0. {
        ui.rail(navigation, bounds.w < 720.);
    }
    if bottom == 28. {
        ui.status(Rect::new(
            bounds.x,
            bounds.bottom() - bottom,
            bounds.w,
            bottom,
        ));
    }
    ui.p.fill(body, state.color(0x191a1c, 0xffffff));
    ui.p.restore(clip);
    body
}

pub(crate) const MENU: &str = "M2 3h12M2 8h12M2 13h12";
const CLOUD: &str = "M4 13a3 3 0 0 1 0-6a4 4 0 0 1 8 0a3 3 0 0 1 0 6z";
const TORRENT: &str = "M2 5h12l-3-3M14 11H2l3 3";

impl Chrome<'_, '_> {
    fn target(&mut self, r: Rect, id: &str) -> bool {
        let enabled = self.s.enabled.is_some_and(|f| f(id));
        if enabled && r.w > 0. && r.h > 0. {
            (self.hit)(r, id);
        }
        enabled
    }

    fn button(&mut self, r: Rect, id: &str, icon: &str, label: &str) {
        let enabled = self.target(r, id);
        let hot = enabled && self.s.hovered == id;
        let (bg, fg) = match id {
            "add" => (
                if hot {
                    self.s.color(0x60cdff, 0x005fb8)
                } else {
                    self.accent
                },
                self.s.color(0x0b1a24, 0xffffff),
            ),
            "menu" | "rail.toggle" => (if hot { self.hover } else { self.win }, self.text),
            "limit" => (self.field, self.text),
            "torbox" if self.s.active == "torbox" => {
                (self.s.color(0x2b3d51, 0xdfedfc), self.accent)
            }
            _ => (if hot { self.hover } else { self.card }, self.text),
        };
        let fade = |color| {
            if enabled {
                color
            } else {
                mix(self.win, color, 0.42)
            }
        };
        if matches!(id, "add" | "menu" | "rail.toggle") {
            self.p.rbox(r, 6., fade(bg));
        } else {
            self.p.frame(r, 6., fade(bg), fade(self.line));
        }
        let face = if id == "add" { Semibold } else { Ui };
        let arrow = matches!(id, "server" | "limit") && !label.is_empty();
        let mut x = r.x
            + match id {
                "limit" => 15.,
                "torbox" => 7.,
                _ => 10.,
            };
        if !icon.is_empty() {
            self.p.icon(
                icon,
                13.,
                if label.is_empty() { r.cx() } else { x + 6.5 },
                r.cy(),
                fade(fg),
            );
            x += 17.;
        }
        if arrow {
            let inset = if id == "limit" { 9. } else { 13. };
            self.p
                .icon(glyph::DOWN, 11., r.right() - inset, r.cy(), fade(fg));
        }
        if !label.is_empty() {
            if icon.is_empty() && !arrow {
                let offset = match id {
                    "add" => -0.5,
                    "inspector" => -0.5,
                    _ => 0.,
                };
                self.p.text_center(
                    face,
                    12.,
                    Rect {
                        y: r.y + offset,
                        ..r
                    },
                    label,
                    fade(fg),
                );
            } else {
                let right = r.right()
                    - if id == "limit" {
                        17.
                    } else if arrow {
                        21.
                    } else if id == "torbox" {
                        5.
                    } else {
                        9.
                    };
                let cy = if id == "limit" {
                    (r.cy() * self.p.scale * 2.).round() / (self.p.scale * 2.)
                } else {
                    r.cy()
                };
                self.p.text(face, 12., x, cy, label, fade(fg), right - x);
            }
        }
    }

    fn toolbar(&mut self, r: Rect) {
        self.p
            .fill(Rect::new(r.x, r.bottom() - 1., r.w, 1.), self.line);
        let y = r.y + 9.5;
        if r.w < 52. {
            return;
        }
        let menu = Rect::new(r.x + 10., y, 30.78125, 26.);
        self.button(menu, "menu", MENU, "");
        if r.w < 94. {
            return;
        }
        let small = r.w < 500.;
        let label = "+ Add";
        let add_w = if small {
            34.
        } else {
            (self.p.measure(Semibold, 12., label) + 16.).max(67.5625)
        };
        let add = Rect::new(menu.right() + 8., y, add_w, 26.);
        if small {
            self.button(add, "add", glyph::PLUS, "");
        } else {
            self.button(add, "add", "", label);
        }
        let left = add.right() + 8.;
        let mut right = r.right() - 10.;
        let s = self.s;
        let server_w = (self.p.measure(Ui, 12., s.server) + 50.).clamp(91.46875, 172.);
        let limit = limit_title(s.limit);
        let limit_w = (self.p.measure(Ui, 12., &limit) + 36.).clamp(126., 164.);
        let inspect = if s.inspector_open {
            "Hide Inspector"
        } else {
            "Inspector"
        };
        let insp_w = if s.inspector_open { 97.375 } else { 69.359375 };
        // Reserve space for search and queue controls before expanding labels.
        let reserve = if s.queue.is_some() { 650. } else { 320. };
        let compact = right - left < server_w + limit_w + insp_w + reserve;
        for (id, icon, text, w) in [
            ("server", glyph::SYSTEM, s.server, server_w),
            ("options", glyph::GEAR, "", 30.125),
            (
                "inspector",
                if compact { glyph::SPLIT } else { "" },
                inspect,
                insp_w,
            ),
            ("torbox", CLOUD, "My TorBox", 90.21875),
            (
                "limit",
                if compact { glyph::SLIDERS } else { "" },
                limit.as_str(),
                limit_w,
            ),
        ] {
            let w = if compact { 32. } else { w };
            if right - w - left < 92. {
                break;
            }
            right -= w;
            self.button(
                Rect::new(right, y, w, 26.),
                id,
                icon,
                if compact { "" } else { text },
            );
            right -= 8.;
        }
        let room = right - left;
        if room < 38. {
            return;
        }
        let has_queue = s.queue.is_some() && room >= 245.;
        let w = (room - if has_queue { 158. } else { 0. }).min(520.);
        let pill = Rect::new(left, r.y + 6.5, w, 32.);
        if let Some((label, action, running)) = s.queue
            && has_queue
        {
            let x = pill.right() + 9.;
            let width = (right - x - 30.).min(186.);
            let label = format!("{} {label}", if running { "Stop" } else { "Start" });
            let label = self.p.elide(Ui, 12., &label, width - 37.);
            self.button(
                Rect::new(x, y - 2., width, 30.),
                action,
                if running { glyph::STOP } else { glyph::PLAY },
                &label,
            );
            self.button(
                Rect::new(x + width, y - 2., 30., 30.),
                "queueMenu",
                glyph::DOWN,
                "",
            );
        }
        let text_y = (pill.cy() * self.p.scale * 2.).round() / (self.p.scale * 2.);
        let key_w = if w >= 138. { 43.53125 + 11. } else { 0. };
        let frame = Rect {
            w: w - key_w,
            ..pill
        };
        let enabled = self.target(frame, "search");
        self.p.frame(
            pill,
            16.,
            self.field,
            if enabled && s.focused {
                self.accent
            } else {
                self.line
            },
        );
        self.p
            .icon(glyph::SEARCH, 15., left + 20., pill.cy(), self.muted);
        let mut end = pill.right() - 11.;
        if key_w > 0. {
            let key = Rect::new(pill.right() - key_w, pill.cy() - 9., key_w - 11., 18.);
            let available = self.target(key, "palette");
            self.p.frame(
                key,
                4.,
                if available && s.hovered == "palette" {
                    self.hover
                } else {
                    self.card
                },
                self.line,
            );
            self.p.text_center(
                Ui,
                10.5,
                Rect {
                    y: text_y - 9.,
                    ..key
                },
                "Ctrl+K",
                if available {
                    self.muted
                } else {
                    mix(self.card, self.text, 0.42)
                },
            );
            end = key.x - 8.;
        }
        let text_x = left + 38.859375;
        if end > text_x + 2. {
            if enabled && let Some(layout) = s.search_layout {
                let area = Rect::new(text_x, pill.y, end - text_x, pill.h);
                layout.set(Some((frame, area, self.text, self.accent)));
                if s.focused {
                    return;
                }
            }
            let text = if s.query.is_empty() {
                "Search or paste a link"
            } else {
                s.query
            };
            let color = if !enabled || s.query.is_empty() {
                s.color(0x767676, 0x858585)
            } else {
                self.text
            };
            if s.query.is_empty() {
                // An input clips the placeholder at its padding edge, without
                // inserting a second ellipsis before the shortcut.
                let clip = self
                    .p
                    .clip(Rect::new(text_x, pill.y, end - text_x - 2., pill.h));
                self.p
                    .text(Ui, 12.5, text_x, text_y, text, color, f32::INFINITY);
                self.p.restore(clip);
            } else {
                self.p
                    .text(Ui, 12.5, text_x, pill.cy(), text, color, end - text_x);
            }
        }
    }

    fn rail_heading(&mut self, mut x: f32, cy: f32, label: &str) {
        // Both uppercase section headings use 0.04em letter spacing.
        for ch in label.chars() {
            let mut buf = [0; 4];
            let glyph = ch.encode_utf8(&mut buf);
            x += self
                .p
                .text(Semibold, 11., x, cy, glyph, self.muted, f32::INFINITY)
                + 0.44;
        }
    }

    fn rail(&mut self, navigation: &mut Rail, forced_compact: bool) {
        let r = navigation.bounds;
        let s = self.s;
        let compact = forced_compact || s.collapsed;
        let clip = self.p.clip(r);
        self.p
            .fill(Rect::new(r.right() - 1., r.y, 1., r.h), self.line);
        let open = |key: &str| !compact && !s.folded.contains(&key);
        let torrents = crate::filters::TORRENT_VIEWS
            .into_iter()
            .filter(|&(key, _)| {
                matches!(key, "tor:downloading" | "tor:seeding" | "tor:stopped")
                    || s.active == key
                    || s.count(key).unwrap_or(0) > 0
            });
        let rows =
            12 + if compact {
                0
            } else {
                1 + s.queues.len() + usize::from(!s.categories.is_empty())
            } + s.remotes.len()
                + if open("all") { s.categories.len() } else { 0 }
                + if open("unf") { 3 } else { 0 }
                + if open("tor") {
                    torrents.clone().count()
                } else {
                    0
                };
        let height = 40. + 27. * rows as f32 + if compact { 0. } else { 54. };
        navigation.max = (height - r.h).max(0.);
        navigation.scroll = navigation.scroll.clamp(0., navigation.max);
        let origin = r.y - navigation.scroll;
        let mut y = origin + 8.;
        let mut register = |id: &str, rect: Rect| {
            if s.enabled.is_some_and(|f| f(id)) {
                navigation
                    .actions
                    .push((id.into(), rect.y - origin, rect.bottom() - origin));
            }
        };
        if !compact {
            let heading = ((y + 11.) * self.p.scale + self.p.scale.fract()).ceil() * self.p.px();
            self.rail_heading(r.x + 10., heading, "WORKSPACE");
        }
        let toggle = Rect::new(
            if compact {
                r.cx() - 11.
            } else {
                r.right() - 31.34375
            },
            y,
            22.,
            22.,
        );
        if forced_compact {
            // The width breakpoint forces the narrow rail. There is no expand action.
            self.p
                .icon(glyph::SIDEBAR, 14., toggle.cx(), toggle.cy(), self.muted);
        } else {
            register("rail.toggle", toggle);
            if toggle.y >= r.y && toggle.bottom() <= r.bottom() {
                self.button(toggle, "rail.toggle", "", if compact { "»" } else { "«" });
            }
        }
        y += 25.;
        let mut row = |id: &str, icon: &str, label: &str, remote: Option<&Remote<'_>>| {
            let rect = Rect::new(r.x + 6., y, r.w - 13., 26.);
            y += 27.;
            let group = !compact && matches!(id, "tor" | "unf");
            if id == "categories" {
                register("fold:all", rect);
                let top = rect.y.max(r.y);
                let h = rect.bottom().min(r.bottom()) - top;
                if h > 0. {
                    self.target(Rect::new(rect.x, top, rect.w, h), "fold:all");
                    self.rail_heading(rect.x + 8., rect.cy() + 2., label);
                    self.p.icon(
                        if open("all") {
                            glyph::DOWN
                        } else {
                            glyph::RIGHT
                        },
                        11.,
                        rect.right() - 12.,
                        rect.cy(),
                        self.muted,
                    );
                }
                return;
            }
            let action = format!("nav:{id}");
            if !id.is_empty() {
                register(&action, rect);
                if group {
                    register(&format!("fold:{id}"), rect);
                }
            }
            let top = rect.y.max(r.y);
            let h = rect.bottom().min(r.bottom()) - top;
            if h <= 0. {
                return;
            }
            if id.is_empty() {
                self.rail_heading(rect.x + 8., rect.cy() + 2., label);
                return;
            }
            let inset = if group { 21. } else { 0. };
            let enabled = self.target(Rect::new(rect.x + inset, top, rect.w - inset, h), &action);
            let active = s.active == id
                || (compact
                    && (id == "all" && s.active.starts_with("cat:")
                        || s.active.starts_with(&format!("{id}:"))));
            let bg = if active {
                s.contrast
                    .map_or_else(|| s.color(0x2b3d51, 0xdfedfc), |c| c.highlight)
            } else if enabled && s.hovered == action {
                self.hover
            } else {
                self.win
            };
            self.p.rbox(rect, 6., bg);
            if active {
                let mark = 8. + 6. * navigation.accent_progress.unwrap_or(1.);
                self.p.rbox(
                    Rect::new(rect.x + 2., rect.y + 13. - mark * 0.5, 3., mark),
                    1.5,
                    self.accent,
                );
            }
            let fade = |c| {
                if active && let Some(hc) = s.contrast {
                    hc.highlight_text
                } else if enabled {
                    c
                } else {
                    mix(bg, c, 0.42)
                }
            };
            let cy = rect.cy();
            let mut x = rect.x + 9.;
            if group {
                let toggle = format!("fold:{id}");
                let available = self.target(Rect::new(rect.x, top, inset, h), &toggle);
                let ink = if !available {
                    mix(bg, self.text, 0.42)
                } else if s.hovered == toggle {
                    self.text
                } else {
                    self.muted
                };
                self.p.icon(
                    if open(id) { glyph::DOWN } else { glyph::RIGHT },
                    11.,
                    rect.x + 12.,
                    cy + 2.5,
                    ink,
                );
                x += 14.;
            }
            if let Some(item) = remote {
                let cx = if compact { rect.cx() } else { x + 3.5 };
                self.p.rbox(
                    Rect::new(cx - 3.5, cy - 3.5, 7., 7.),
                    3.5,
                    fade(s.ink(item.tone)),
                );
                x += 15.;
                if item.progress > 0. {
                    self.p.rbox(
                        Rect::new(
                            rect.x + 8.,
                            rect.bottom() - 3.,
                            (rect.w * item.progress).min(rect.w - 16.),
                            2.,
                        ),
                        1.,
                        fade(self.accent),
                    );
                }
            } else if !icon.is_empty() {
                let color = if id == "tor" {
                    s.color(0xb180d7, 0x7c4dbd)
                } else {
                    self.text
                };
                self.p.icon(
                    icon,
                    14.,
                    if compact { rect.cx() } else { x + 7. },
                    cy,
                    fade(color),
                );
                x += 22.;
            } else {
                x = rect.x + 34.;
            }
            if compact {
                return;
            }
            let mut end = rect.right() - 9.;
            let face = if active { Semibold } else { Ui };
            if let Some(item) = remote {
                let w = (self.p.measure(Ui, 10., item.kind) + 12.).min(67.);
                end -= w;
                self.p
                    .frame(Rect::new(end, cy - 7.5, w, 16.), 8., bg, self.line);
                self.p.text(
                    Ui,
                    10.,
                    end + 6.,
                    cy + 1.,
                    item.kind,
                    fade(self.muted),
                    w - 12.,
                );
                if !item.activity.is_empty() {
                    let w = self.p.measure(Ui, 11., item.activity).min(40.);
                    end -= w + 3.;
                    self.p.text(
                        Ui,
                        11.,
                        end,
                        cy,
                        item.activity,
                        fade(s.color(0x6db3f2, 0x1b65b4)),
                        w,
                    );
                }
            } else if let Some(n) = s.count(id).filter(|_| id != "waitTB") {
                let count = n.to_string();
                let w = self.p.measure(face, 11., &count).min(62.);
                end -= w;
                self.p
                    .text(face, 11., end, cy, &count, fade(self.muted), w + 1.);
            }
            // Keep the indented labels on one physical baseline as a 27 DIP
            // row alternates between pixel and half-pixel origins.
            let child = icon.is_empty() && remote.is_none();
            let label_y = if child {
                ((cy + 5.) * self.p.scale).round() / self.p.scale - 5.
            } else {
                cy
            };
            self.p.text(
                face,
                if child { 12. } else { 12.5 },
                x,
                label_y,
                label,
                fade(self.text),
                (end - x - 8.).max(0.),
            );
        };
        row("all", glyph::DOWNLOAD, "All Downloads", None);
        row("unf", glyph::HALF, "Unfinished", None);
        if open("unf") {
            for name in ["Active", "Queued", "Failed"] {
                row(&format!("unf:{}", name.to_lowercase()), "", name, None);
            }
        }
        row("completed", glyph::CHECK, "Completed", None);
        row("tor", TORRENT, "Torrents", None);
        if open("tor") {
            for (key, name) in torrents {
                row(key, "", name, None);
            }
        }
        row("extractions", glyph::BOX, "Extractions", None);
        row("pwd", glyph::LOCK, "Needs password", None);
        if !compact {
            row("", "", "TORBOX", None);
        }
        row("torbox", CLOUD, "My TorBox", None);
        let waiting = s.count("waitTB").map_or_else(
            || "Waiting for TorBox".to_string(),
            |n| format!("Waiting for TorBox ({n})"),
        );
        row("waitTB", glyph::CLOCK, &waiting, None);
        row("fromTB", glyph::DOWNLOAD, "From TorBox", None);
        if !compact {
            row("", "", "REMOTE FILES", None);
        }
        row("sites-home", glyph::GLOBE, "All remotes", None);
        for item in s.remotes {
            row(&format!("remote:{}", item.id), "", item.name, Some(item));
        }
        row("sites-transfers", TORRENT, "Transfers", None);
        if !compact {
            row("", "", "QUEUES", None);
            for (_, key, name) in s.queues {
                row(key, glyph::CLOCK, name, None);
            }
        }
        row("queues", MENU, "Manage live queues", None);
        if !compact && !s.categories.is_empty() {
            row("categories", "", "CATEGORIES", None);
            if open("all") {
                for name in s.categories {
                    row(&format!("cat:{name}"), "", name, None);
                }
            }
        }
        self.p.restore(clip);
    }

    fn plot(&mut self, r: Rect, expanded: bool) {
        let samples = self.s.history;
        if samples.len() < 2 || r.w <= 0. {
            return;
        }
        let peak = samples.iter().fold(1f32, |m, &(d, u)| {
            m.max(d).max(if expanded { u } else { 0. })
        });
        for upload in [false, true] {
            if upload && !expanded {
                break;
            }
            let mut path = Path::new();
            for (i, &(d, u)) in samples.iter().enumerate() {
                let x = r.x + r.w * i as f32 / (samples.len() - 1) as f32;
                let y = r.bottom() - 2. - (r.h - 4.) * (if upload { u } else { d }).max(0.) / peak;
                path = if i == 0 {
                    path.move_to(x, y)
                } else {
                    path.line_to(x, y)
                };
            }
            self.p.stroke_path(
                &path,
                if expanded && !upload { 2. } else { 1.6 },
                if upload { self.upload } else { self.accent },
                1.,
            );
        }
    }

    fn status(&mut self, r: Rect) {
        self.p.fill(Rect::new(r.x, r.y, r.w, 1.), self.line);
        let s = self.s;
        let cy = r.cy() + 0.5;
        let mut end = r.right() - 10.;
        let mut x = r.x + 10.;
        if !s.update.is_empty() && r.w >= 640. {
            let w = self.p.measure(Ui, 11.5, s.update).min(150.);
            end -= w;
            let enabled = self.target(
                Rect::new(end, r.y, w, r.h),
                if s.release_notes {
                    "whats-new"
                } else {
                    "update"
                },
            );
            self.p.text(
                Ui,
                11.5,
                end,
                cy,
                s.update,
                if enabled { self.accent } else { self.muted },
                w + 1.,
            );
            end -= 10.;
        }
        if !s.connection.is_empty() && end - x > 12. {
            let w = (self.p.measure(Ui, 11.5, s.connection) + 10.)
                .min((r.w * 0.42).max(96.))
                .min(end - x);
            end -= w;
            let ink = s.ink(s.tone);
            self.p.rbox(Rect::new(end, cy - 3., 6., 6.), 3., ink);
            if w > 22. {
                self.p
                    .text(Ui, 11.5, end + 10., cy, s.connection, ink, w - 9.);
            }
            end -= 10.;
        }
        let rates = [("↓", s.download, self.text), ("↑", s.upload, self.upload)];
        let mut labels = Vec::new();
        // Each rate already includes its trailing gap. The fixed portion is
        // two padded edges, the plot, its trailing gap and the chevron.
        const SPARK_BASE: f32 = 2. * 9. + 48. + 8. + 6.375;
        let mut width = SPARK_BASE;
        for (arrow, rate, color) in rates {
            if rate.is_empty() {
                continue;
            }
            let label = format!("{arrow} {rate}");
            let w = self.p.measure(Ui, 11.5, &label) + 8.;
            if width + w > end - x {
                break;
            }
            width += w;
            labels.push((label, w, color));
        }
        // Keep the summary stationary when live rates become unavailable.
        // Reserve the reference rate slots only when both fit.
        if labels.len() == 2 {
            let down = labels[0].1.max(67.125 + 8.);
            let up = labels[1].1.max(54.328125 + 8.);
            let reserved = SPARK_BASE + down + up;
            if reserved <= end - x {
                labels[0].1 = down;
                width = reserved;
            }
        }
        if width <= end - x {
            let spark = Rect::new(x, cy - 10., width, 20.);
            let enabled = self.target(spark, "speed");
            let hot = enabled && s.hovered == "speed";
            self.p.frame(
                spark,
                5.,
                self.card,
                if hot { self.accent } else { self.line },
            );
            self.plot(Rect::new(x + 9., cy - 7., 48., 14.), false);
            x += 65.;
            for (label, w, color) in labels {
                self.p.text(Ui, 11.5, x, cy, &label, color, w);
                x += w;
            }
            self.p.icon(
                if s.speed_open { glyph::DOWN } else { glyph::UP },
                10.,
                spark.right() - 12.1875,
                cy,
                if enabled { self.text } else { self.muted },
            );
            x = spark.right() + 10.;
        }
        let mut counts = Vec::new();
        for (key, name) in [
            ("all", "downloads"),
            ("unf:active", "active"),
            ("unf:queued", "queued"),
        ] {
            if let Some(n) = s.count(key) {
                let name = if key == "all" && n == 1 {
                    "download"
                } else {
                    name
                };
                counts.push(format!("{n} {name}"));
            }
        }
        if !counts.is_empty() || s.selected > 0 {
            counts.push(format!("{} selected", s.selected));
            let summary = counts.join(" · ");
            let w = self.p.measure(Ui, 11.5, &summary);
            if end - x > 45. {
                self.p.text(Ui, 11.5, x, cy, &summary, self.muted, end - x);
            }
            x += w + 10.;
        }
        for (text, color) in [
            (s.torrent_status, self.muted),
            (s.remote_status, s.color(0x6db3f2, 0x1b65b4)),
        ] {
            if text.is_empty() {
                continue;
            }
            let w = self.p.measure(Ui, 11., text) + 18.;
            if x + w <= end {
                let chip = Rect::new((x * self.p.scale).floor() / self.p.scale, cy - 10.5, w, 21.);
                self.p.frame(
                    chip,
                    10.,
                    self.win,
                    if color == self.muted {
                        self.line
                    } else {
                        color
                    },
                );
                self.p.text_center(Ui, 11., chip, text, color);
                x += w + 10.;
            }
        }
    }
}
