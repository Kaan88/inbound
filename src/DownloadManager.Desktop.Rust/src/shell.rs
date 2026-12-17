//! Alternative B window chrome. The list owns its filter strip; it does not span the inspector.
mod rail_icons;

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
    /// Queue IDs currently running, rendered with a green status dot in the rail.
    pub running_queues: &'a [i64],
    pub remotes: &'a [Remote<'a>],
    pub selected: usize,
    pub free_space: &'a str,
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

    fn queue_running(&self, id: i64, key: &str, name: &str) -> bool {
        if self.running_queues.contains(&id) {
            return true;
        }
        let Some((bar_label, action, true)) = self.queue else {
            return false;
        };
        let rest = action
            .strip_prefix("queueStop:")
            .or_else(|| action.strip_prefix("queueStart:"))
            .unwrap_or(action);
        if let Some((k_id, k_gen)) = key.strip_prefix("queue:").and_then(|s| s.split_once(':'))
            && rest.contains(':')
            && rest.contains('-')
        {
            return rest
                .strip_prefix(k_id)
                .and_then(|s| s.strip_prefix('-'))
                .and_then(|s| s.strip_prefix(k_gen))
                .is_some_and(|s| s.starts_with(':'));
        }
        bar_label == name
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

#[test]
fn queue_running_matches_explicit_ids_and_toolbar_queue_generation() {
    let gen0 = "e503282d-962b-4d24-901a-0ee1fdf6e4f0";
    let gen1 = "e503282d-962b-4d24-901a-0ee1fdf6e4f1";
    let by_list = Shell {
        running_queues: &[7],
        queue: Some(("Same", &format!("queueStart:0-{gen0}:Same"), false)),
        ..Default::default()
    };
    assert!(by_list.queue_running(7, &format!("queue:7:{gen1}"), "Same"));
    assert!(!by_list.queue_running(0, &format!("queue:0:{gen0}"), "Same"));

    let by_toolbar = Shell {
        queue: Some(("Same", &format!("queueStop:7-{gen1}:Same"), true)),
        ..Default::default()
    };
    assert!(by_toolbar.queue_running(7, &format!("queue:7:{gen1}"), "Same"));
    assert!(!by_toolbar.queue_running(0, &format!("queue:0:{gen0}"), "Same"));
    assert!(!by_toolbar.queue_running(7, &format!("queue:7:{gen0}"), "Same"));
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
        win: state.color(0x202020, 0xf7f8fa),
        card: state.color(0x292929, 0xffffff),
        field: state.color(0x1d1d1d, 0xfefeff),
        line: state.color(0x383838, 0xdcdcdc),
        text: state.color(0xe6e6e6, 0x202228),
        muted: state.ink(Tone::Muted),
        hover: state.color(0x353535, 0xe6e6e6),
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
    ui.p.fill(body, state.color(0x181818, 0xffffff));
    ui.p.restore(clip);
    body
}

pub(crate) const MENU: &str = "M2 3h12M2 8h12M2 13h12";
const CLOUD: &str = "M4 13a3 3 0 0 1 0-6a4 4 0 0 1 8 0a3 3 0 0 1 0 6z";
const SPEED: &str = "M2 12.5a6.5 6.5 0 1 1 12 0H2zM8 10.5l3-3.7M3.6 9.5h.8M11.6 9.5h.8M8 5v.8";
const TOOLBAR_BTN_H: f32 = 30.;
const TOOLBAR_GAP: f32 = 8.;
const QUEUE_MENU_W: f32 = 29.;

impl Chrome<'_, '_> {
    fn target(&mut self, r: Rect, id: &str) -> bool {
        let enabled = self.s.enabled.is_some_and(|f| f(id));
        if enabled && r.w > 0. && r.h > 0. {
            (self.hit)(r, id);
        }
        enabled
    }

    fn selected_colors(&self) -> (Rgb, Rgb, Rgb) {
        let bg = self
            .s
            .contrast
            .map_or_else(|| self.s.color(0x2b3d51, 0xdfedfc), |c| c.highlight);
        let fg = self.s.contrast.map_or(self.accent, |c| c.highlight_text);
        let border = self
            .s
            .contrast
            .map_or_else(|| mix(bg, self.accent, 0.38), |c| c.highlight_text);
        (bg, fg, border)
    }

    fn button(&mut self, r: Rect, id: &str, icon: &str, label: &str) {
        let enabled = self.target(r, id);
        let hot = enabled && self.s.hovered == id;
        let (sel_bg, sel_fg, sel_border) = self.selected_colors();
        let active_toggle = (id == "inspector" && self.s.inspector_open)
            || (id == "torbox" && self.s.active == "torbox");
        let flat = matches!(id, "add" | "menu" | "options" | "rail.toggle")
            || (id == "inspector" && !self.s.inspector_open);
        let (bg, fg, border) = match id {
            "add" => (
                if hot && self.s.contrast.is_none() {
                    self.s.color(0x60cdff, 0x005fb8)
                } else {
                    self.accent
                },
                self.s
                    .contrast
                    .map_or_else(|| self.s.color(0x0b1a24, 0xffffff), |c| c.window),
                self.accent,
            ),
            "menu" | "options" | "rail.toggle" => (
                if hot { self.hover } else { self.win },
                self.text,
                self.line,
            ),
            "inspector" if self.s.inspector_open => (
                if hot && self.s.contrast.is_none() {
                    mix(sel_bg, self.hover, 0.25)
                } else {
                    sel_bg
                },
                sel_fg,
                sel_border,
            ),
            "inspector" => (
                if hot { self.hover } else { self.win },
                self.text,
                self.line,
            ),
            "torbox" if self.s.active == "torbox" => (
                if hot && self.s.contrast.is_none() {
                    mix(sel_bg, self.hover, 0.25)
                } else {
                    sel_bg
                },
                sel_fg,
                sel_border,
            ),
            "torbox" => (
                if hot { self.hover } else { self.card },
                self.accent,
                self.line,
            ),
            _ => (
                if hot { self.hover } else { self.card },
                self.text,
                self.line,
            ),
        };
        let fade = |color| {
            if enabled {
                color
            } else {
                mix(self.win, color, 0.42)
            }
        };
        if flat && !(hot && self.s.contrast.is_some()) {
            self.p.rbox(r, 6., fade(bg));
        } else {
            self.p.frame(
                r,
                6.,
                fade(bg),
                if active_toggle {
                    fade(border)
                } else {
                    fade(self.line)
                },
            );
        }
        let face = if id == "add" { Semibold } else { Ui };
        let font_size = if id == "add" { 12.5 } else { 12. };
        let icon_fg = if id == "limit" && self.s.limit.starts_with("Meeting · ") {
            self.accent
        } else {
            fg
        };
        if id == "server" && label.is_empty() {
            self.p.icon(icon, 13., r.x + 12.5, r.cy(), fade(icon_fg));
            let dot = self
                .s
                .contrast
                .map_or_else(|| self.s.ink(self.s.tone), |c| c.window_text);
            self.p
                .rbox(Rect::new(r.x + 23., r.cy() - 3., 6., 6.), 3., fade(dot));
            return;
        }
        if id == "add" && !icon.is_empty() && !label.is_empty() {
            let tw = self.p.measure(face, font_size, label);
            let start = (r.x + (r.w - (13. + 6. + tw)) * 0.5).max(r.x + 10.);
            self.p.icon(icon, 13., start + 6.5, r.cy(), fade(fg));
            self.p.text(
                face,
                font_size,
                start + 19.,
                r.cy(),
                label,
                fade(fg),
                (r.right() - 8. - (start + 19.)).max(0.),
            );
            return;
        }
        let arrow = matches!(id, "server" | "limit") && !label.is_empty();
        let mut x = r.x + 10.;
        if !icon.is_empty() {
            self.p.icon(
                icon,
                13.,
                if label.is_empty() { r.cx() } else { x + 6.5 },
                r.cy(),
                fade(icon_fg),
            );
            x += if id == "server" { 17. } else { 18. };
        }
        if id == "server" {
            let dot = self
                .s
                .contrast
                .map_or_else(|| self.s.ink(self.s.tone), |c| c.window_text);
            self.p.rbox(
                Rect::new(r.right() - 29., r.cy() - 3., 6., 6.),
                3.,
                fade(dot),
            );
        }
        if arrow {
            let inset = if id == "limit" { 12. } else { 13. };
            self.p
                .icon(glyph::DOWN, 11., r.right() - inset, r.cy(), fade(fg));
        }
        if !label.is_empty() {
            if icon.is_empty() && !arrow {
                self.p.text_center(face, font_size, r, label, fade(fg));
            } else {
                let right = if id == "server" {
                    r.right() - 36.
                } else if id == "limit" {
                    r.right() - 22.
                } else {
                    r.right() - 10.
                };
                let cy = if id == "limit" {
                    (r.cy() * self.p.scale * 2.).round() / (self.p.scale * 2.)
                } else {
                    r.cy()
                };
                self.p
                    .text(face, font_size, x, cy, label, fade(fg), (right - x).max(0.));
            }
        }
    }

    fn queue_split(&mut self, main: Rect, label: &str, action: &str, running: bool) {
        let seam = (main.right() * self.p.scale).round() / self.p.scale;
        let left = Rect::new(main.x, main.y, (seam - main.x).max(1.), main.h);
        let right = Rect::new(seam, main.y, QUEUE_MENU_W, main.h);
        let whole = Rect::new(main.x, main.y, left.w + right.w, main.h);
        let left_enabled = self.target(left, action);
        let right_enabled = self.target(right, "queueMenu");
        let left_hot = left_enabled && self.s.hovered == action;
        let right_hot = right_enabled && self.s.hovered == "queueMenu";
        let fade = |en, color| {
            if en {
                color
            } else {
                mix(self.win, color, 0.42)
            }
        };
        let left_bg = fade(left_enabled, if left_hot { self.hover } else { self.card });
        let right_bg = fade(
            right_enabled,
            if right_hot { self.hover } else { self.card },
        );
        let border = fade(left_enabled || right_enabled, self.line);
        if left_bg == right_bg {
            self.p.frame(whole, 6., left_bg, border);
        } else {
            let clip = self.p.clip(left);
            self.p.frame(whole, 6., left_bg, border);
            self.p.restore(clip);
            let clip = self.p.clip(right);
            self.p.frame(whole, 6., right_bg, border);
            self.p.restore(clip);
        }
        self.p
            .fill(Rect::new(seam, main.y + 1., 1., main.h - 2.), border);
        let icon_ink = self.s.contrast.map_or_else(
            || {
                if running {
                    self.accent
                } else {
                    self.s.ink(Tone::Ok)
                }
            },
            |c| c.window_text,
        );
        self.p.icon(
            if running { glyph::STOP } else { glyph::PLAY },
            13.,
            left.x + 16.5,
            left.cy(),
            fade(left_enabled, icon_ink),
        );
        let max_text = (left.w - 38.).max(0.);
        let elided = self.p.elide(Ui, 12., label, max_text);
        self.p.text(
            Ui,
            12.,
            left.x + 28.,
            left.cy(),
            &elided,
            fade(left_enabled, self.text),
            max_text,
        );
        self.p.icon(
            glyph::DOWN,
            11.,
            right.cx(),
            right.cy(),
            fade(right_enabled, self.text),
        );
    }

    fn toolbar(&mut self, r: Rect) {
        self.p
            .fill(Rect::new(r.x, r.bottom() - 1., r.w, 1.), self.line);
        let y = r.y + 8.;
        if r.w < 52. {
            return;
        }
        let menu = Rect::new(r.x + 10., y, 30., TOOLBAR_BTN_H);
        self.button(menu, "menu", MENU, "");
        if r.w < 94. {
            return;
        }
        let small = r.w < 500.;
        let add_w = if small {
            30.
        } else {
            (self.p.measure(Semibold, 12.5, "Add") + 54.).max(79.)
        };
        let add = Rect::new(menu.right() + TOOLBAR_GAP, y, add_w, TOOLBAR_BTN_H);
        self.button(add, "add", glyph::PLUS, if small { "" } else { "Add" });
        let left = add.right() + TOOLBAR_GAP;
        let mut right = r.right() - 10.;
        let s = self.s;
        let server_w = (self.p.measure(Ui, 12., s.server) + 64.).clamp(104., 184.);
        let limit = limit_title(s.limit);
        let limit_w = (self.p.measure(Ui, 12., &limit) + 52.).clamp(131., 188.);
        let limit_icon = if s.limit.starts_with("Meeting · ") {
            rail_icons::CLOCK
        } else {
            SPEED
        };
        // Fixed Inspector width regardless of inspector_open so toggling never shifts the bar.
        let insp_w = (self.p.measure(Ui, 12., "Inspector") + 38.).max(94.);
        let torbox_w = (self.p.measure(Ui, 12., "My TorBox") + 38.).max(92.);
        let sep_extra = 7.;
        let full_right = server_w
            + TOOLBAR_GAP
            + 30.
            + TOOLBAR_GAP
            + insp_w
            + TOOLBAR_GAP
            + sep_extra
            + torbox_w
            + TOOLBAR_GAP
            + limit_w
            + TOOLBAR_GAP;
        let mid_right = 36.
            + TOOLBAR_GAP
            + 30.
            + TOOLBAR_GAP
            + 30.
            + TOOLBAR_GAP
            + 30.
            + TOOLBAR_GAP
            + limit_w
            + TOOLBAR_GAP;
        let min_middle = 180. + if s.queue.is_some() { 145. } else { 0. };
        let avail = right - left;
        let wide_all = avail >= full_right + min_middle;
        let wide_limit = wide_all || avail >= mid_right + min_middle;
        for (id, icon, text, w, expanded) in [
            ("server", glyph::SYSTEM, s.server, server_w, wide_all),
            ("options", glyph::SLIDERS, "", 30., false),
            ("inspector", glyph::SPLIT, "Inspector", insp_w, wide_all),
            ("torbox", CLOUD, "My TorBox", torbox_w, wide_all),
            ("limit", limit_icon, limit.as_str(), limit_w, wide_limit),
        ] {
            if id == "torbox" && wide_all && right - sep_extra - left >= 92. {
                let sep_x = right - 3.;
                self.p.fill(Rect::new(sep_x, r.y + 14., 1., 18.), self.line);
                right -= sep_extra;
            }
            let compact_w = if id == "server" { 36. } else { 30. };
            let w = if expanded { w } else { compact_w };
            if right - w - left < 92. {
                break;
            }
            right -= w;
            self.button(
                Rect::new(right, y, w, TOOLBAR_BTN_H),
                id,
                icon,
                if expanded { text } else { "" },
            );
            right -= TOOLBAR_GAP;
        }
        let room = right - left;
        if room < 38. {
            return;
        }
        let queue_control = s
            .queue
            .filter(|_| room >= 245.)
            .map(|(label, action, running)| {
                let text = format!("{} {label}", if running { "Stop" } else { "Start" });
                let desired = (self.p.measure(Ui, 12., &text) + 38.).clamp(108., 186.);
                let total = desired + QUEUE_MENU_W + TOOLBAR_GAP;
                let main_w = if room - total >= 138. {
                    desired
                } else {
                    (room - 108. - QUEUE_MENU_W - TOOLBAR_GAP).clamp(72., desired)
                };
                (text, action, running, main_w)
            });
        let w = (room
            - queue_control
                .as_ref()
                .map_or(0., |(_, _, _, mw)| *mw + QUEUE_MENU_W + TOOLBAR_GAP))
        .min(490.);
        let pill = Rect::new(left, y, w, TOOLBAR_BTN_H);
        if let Some((text, action, running, main_w)) = queue_control {
            self.queue_split(
                Rect::new(pill.right() + TOOLBAR_GAP, y, main_w, TOOLBAR_BTN_H),
                &text,
                action,
                running,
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
            15.,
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
        // The preview uses 0.055em tracking on the uppercase headings.
        for ch in label.chars() {
            let mut buf = [0; 4];
            let glyph = ch.encode_utf8(&mut buf);
            x += self
                .p
                .text(Semibold, 11., x, cy, glyph, self.muted, f32::INFINITY)
                + 0.605;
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
        let row_height = if compact { 27. } else { 30. };
        let heading_height = 31.;
        let row_top = 33.;
        let mut rows = 12 + s.remotes.len();
        let mut headings = 0;
        if !compact {
            rows += s.queues.len();
            headings = 3 + usize::from(!s.categories.is_empty());
        }
        if open("all") {
            rows += s.categories.len();
        }
        if open("unf") {
            rows += 3;
        }
        if open("tor") {
            rows += torrents.clone().count();
        }
        let height = row_top + row_height * rows as f32 + heading_height * headings as f32 + 7.;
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
        y = origin + row_top;
        enum Graphic<'a> {
            Icon,
            Remote(&'a Remote<'a>),
            Dot(Tone),
        }
        let mut row = |id: &str, label: &str, graphic: Graphic<'_>| {
            let remote = match graphic {
                Graphic::Remote(item) => Some(item),
                _ => None,
            };
            let is_heading = id.is_empty() || id == "categories";
            let height = if is_heading {
                heading_height
            } else {
                row_height
            };
            let rect = Rect::new(
                r.x + 7.,
                y,
                r.w - 15.,
                if compact { height - 1. } else { height },
            );
            y += height;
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
                let mark = 8. + (rect.h - 20.) * navigation.accent_progress.unwrap_or(1.);
                self.p.rbox(
                    Rect::new(rect.x, rect.cy() - mark * 0.5, 3., mark),
                    1.5,
                    s.contrast.map_or(self.accent, |c| c.highlight_text),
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
            let child = id.starts_with("cat:") || id.starts_with("unf:") || id.starts_with("tor:");
            match graphic {
                Graphic::Remote(item) => {
                    let cx = if compact { rect.cx() } else { x + 7. };
                    self.p.rbox(
                        Rect::new(cx - 3., cy - 3., 6., 6.),
                        3.,
                        fade(s.ink(item.tone)),
                    );
                    x += 21.;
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
                }
                Graphic::Dot(tone) => {
                    let cx = if compact { rect.cx() } else { x + 7. };
                    let dot = s.contrast.map_or_else(|| s.ink(tone), |hc| hc.window_text);
                    self.p
                        .rbox(Rect::new(cx - 3., cy - 3., 6., 6.), 3., fade(dot));
                    x += 21.;
                }
                Graphic::Icon => {
                    if child {
                        x += 15.;
                    }
                    let (path, color) = rail_icons::icon(s, id);
                    self.p.icon(
                        path,
                        16.,
                        if compact { rect.cx() } else { x + 7. },
                        cy,
                        fade(color),
                    );
                    x += 21.;
                }
            }
            if compact {
                return;
            }
            let mut end = rect.right() - 9.;
            let face = if active { Semibold } else { Ui };
            if let Some(item) = remote {
                let w = self.p.measure(Ui, 11.5, item.kind).min(67.);
                end -= w;
                self.p
                    .text(Ui, 11.5, end, cy, item.kind, fade(self.muted), w + 1.);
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
            } else if let Some(n) = s.count(id) {
                let count = n.to_string();
                let w = self.p.measure(face, 11., &count).min(62.);
                end -= w;
                self.p
                    .text(face, 11., end, cy, &count, fade(self.muted), w + 1.);
            }
            // Keep the indented labels on one physical baseline as a 27 DIP
            // row alternates between pixel and half-pixel origins.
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
        row("all", "All Downloads", Graphic::Icon);
        row("unf", "Unfinished", Graphic::Icon);
        if open("unf") {
            for name in ["Active", "Queued", "Failed"] {
                row(&format!("unf:{}", name.to_lowercase()), name, Graphic::Icon);
            }
        }
        row("completed", "Completed", Graphic::Icon);
        row("tor", "Torrents", Graphic::Icon);
        if open("tor") {
            for (key, name) in torrents {
                row(key, name, Graphic::Icon);
            }
        }
        row("extractions", "Extractions", Graphic::Icon);
        row("pwd", "Needs password", Graphic::Icon);
        if !compact {
            row("", "TORBOX", Graphic::Icon);
        }
        row("torbox", "My TorBox", Graphic::Icon);
        row("waitTB", "Waiting for TorBox", Graphic::Icon);
        row("fromTB", "From TorBox", Graphic::Icon);
        if !compact {
            row("", "REMOTE FILES", Graphic::Icon);
        }
        row("sites-home", "All remotes", Graphic::Icon);
        for item in s.remotes {
            row(
                &format!("remote:{}", item.id),
                item.name,
                Graphic::Remote(item),
            );
        }
        row("sites-transfers", "Transfers", Graphic::Icon);
        if !compact {
            row("", "QUEUES", Graphic::Icon);
            for &(id, ref key, ref name) in s.queues {
                let tone = if s.queue_running(id, key, name) {
                    Tone::Ok
                } else {
                    Tone::Muted
                };
                row(key, name, Graphic::Dot(tone));
            }
        }
        row("queues", "Manage live queues", Graphic::Icon);
        if !compact && !s.categories.is_empty() {
            row("categories", "CATEGORIES", Graphic::Icon);
            if open("all") {
                for name in s.categories {
                    row(&format!("cat:{name}"), name, Graphic::Icon);
                }
            }
        }
        self.p.restore(clip);
    }

    fn sparkline(&mut self, r: Rect) {
        let samples = self.s.history;
        if samples.len() < 2 || r.w <= 0. {
            return;
        }
        let peak = samples.iter().fold(1f32, |m, &(d, u)| m.max(d).max(u)) * 1.15;
        let clip = self.p.clip(r);
        for (upload, color) in [(false, self.accent), (true, self.upload)] {
            let mut path = Path::new();
            let mut previous = None;
            for (i, &(d, u)) in samples.iter().enumerate() {
                let x = r.x + r.w * i as f32 / (samples.len() - 1) as f32;
                let rate = if upload { u } else { d };
                let y = r.bottom() - 2. - (r.h - 5.) * rate.max(0.) / peak;
                path = match previous {
                    None => path.move_to(x, y),
                    Some((px, py)) => {
                        let mid = (x + px) * 0.5;
                        path.curve_to((mid, py), (mid, y), x, y)
                    }
                };
                previous = Some((x, y));
            }
            if self.s.contrast.is_none() {
                let fill = path
                    .clone()
                    .line_to(r.right(), r.bottom())
                    .line_to(r.x, r.bottom())
                    .close();
                self.p.fill_path(&fill, color, 0.16);
            }
            self.p.stroke_path(&path, 1.25, color, 1.);
        }
        self.p.restore(clip);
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
        if !s.free_space.is_empty() && r.w >= 930. {
            let w = self.p.measure(Ui, 11.5, s.free_space);
            if end - x > w + 620. {
                end -= w;
                self.p
                    .text(Ui, 11.5, end, cy, s.free_space, self.muted, w + 1.);
                end -= 10.;
                self.p
                    .fill(Rect::new(end, cy - 7., self.p.px(), 14.), self.line);
                end -= 10.;
            }
        }
        let rates = [("↓", s.download, self.accent), ("↑", s.upload, self.upload)];
        let mut labels = Vec::new();
        let wide = r.w >= 930.;
        let plot_width = if wide { 107. } else { 48. };
        // Horizontal padding, the chart, gap before the first rate and chevron.
        let base_width = 2. * 7. + plot_width + 7. + 14.;
        let mut width = base_width;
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
        // Reserve stable rate slots when there is room for both.
        if labels.len() == 2 {
            let down = labels[0].1.max(if wide { 90. + 7. } else { 67. + 8. });
            let up = labels[1].1.max(if wide { 81. + 7. } else { 54. + 8. });
            let reserved = base_width + down + up;
            if reserved <= end - x {
                labels[0].1 = down;
                labels[1].1 = up;
                width = reserved;
            }
        }
        if width <= end - x {
            let spark = Rect::new(end - width, cy - 12.5, width, 25.);
            let enabled = self.target(spark, "speed");
            let hot = enabled && s.hovered == "speed";
            if hot {
                self.p.frame(spark, 5., self.hover, self.accent);
            }
            self.sparkline(Rect::new(spark.x + 7., cy - 10.5, plot_width, 21.));
            let mut x = spark.x + 14. + plot_width;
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
            end = spark.x - 10.;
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
