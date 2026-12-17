//! Approved grouped two-column main menu (`usability-preview.html`).
//!
//! Layout is computed purely from the row list, window bounds, and optional
//! anchor tab so keyboard column switching (`Left`/`Right`), scrolling, and
//! rendering always share the exact same geometry.

use super::{Colors, Overlay, Row, disabled_reason, outside};
use mdshared_ui::{
    gfx::{
        Face::{Semibold, Ui},
        Painter, Rect, Rgb, mix,
    },
    glyph,
};

pub(super) const SECTION_SCHEDULING: &str = "SCHEDULING";

// 16×16 stroke glyphs matching usability-preview.html and the toolkit's grid.
const ARCHIVE: &str = "M2 3h12v3H2zM3.5 6v7.5h9V6M6.5 9h3";
pub(super) const STOP: &str = "M4 4h8v8H4z";
const TRANSFER: &str = "M2 5.5h12l-3.5-3.5M14 10.5H2l3.5 3.5";
const CLOUD: &str = "M4 12.5a2.8 2.8 0 1 1 .5-5.6a3.5 3.5 0 0 1 7 0a2.8 2.8 0 1 1 .5 5.6z";
const QUEUE: &str = "M2.5 4h11M2.5 8h8M2.5 12h5";
const CHART: &str = "M1.5 11.5l3.5-4 2.5 2 4-6.5 3 4";
const UPLOAD: &str = "M8 13.5V3M4.5 6.5L8 3l3.5 3.5";
const HELP: &str = "M2 8a6 6 0 1 0 12 0a6 6 0 1 0-12 0zM6.2 6.2a1.8 1.8 0 1 1 2.5 1.7c-.5 .2-.7 .6-.7 1.3M7.85 11.4a.15 .15 0 1 0 .3 0a.15 .15 0 1 0-.3 0z";

const NARROW_BREAKPOINT: f32 = 610.;
const SHORT_BREAKPOINT: f32 = 760.;
const WIDE_WIDTH: f32 = 578.;
const NARROW_WIDTH: f32 = 314.;
const OUTER_MARGIN: f32 = 28.;
const CARD_PAD: f32 = 7.; // #menu padding 5px + .menu-grid padding 2px
const COL_PAD_X: f32 = 5.; // .menu-grid > div padding 0 5px
const SCROLLBAR_GUTTER: f32 = 12.;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Column {
    Left,
    Right,
}

#[derive(Clone, Copy)]
pub(super) struct Meta {
    pub column: Column,
    pub section: &'static str,
    pub icon: &'static str,
}

struct Section {
    column: Column,
    title: &'static str,
    items: &'static [(&'static str, &'static str, &'static str, &'static str)],
}

const SECTIONS: &[Section] = &[
    Section {
        column: Column::Left,
        title: "DOWNLOADS",
        items: &[
            ("add", "Add URL, links or torrent…", "Ctrl+N", glyph::PLUS),
            ("container-import", "Import link container…", "", ARCHIVE),
            ("palette", "Find a command…", "Ctrl+K", glyph::SEARCH),
            ("nav:attention", "Needs attention", "", glyph::WARN),
            ("stop-all", "Stop all", "", STOP),
            ("delete-completed", "Delete completed…", "", glyph::DELETE),
        ],
    },
    Section {
        column: Column::Left,
        title: "REMOTE FILES",
        items: &[
            ("nav:sites-home", "All remotes", "", glyph::FOLDER),
            ("sites-add", "Add a remote…", "", glyph::PLUS),
            ("nav:sites-transfers", "Transfers", "", TRANSFER),
        ],
    },
    Section {
        column: Column::Left,
        title: "TORBOX",
        items: &[
            ("torbox", "My TorBox", "Ctrl+T", CLOUD),
            ("torbox-hosters", "TorBox hosters…", "", glyph::LINK),
        ],
    },
    Section {
        column: Column::Left,
        title: SECTION_SCHEDULING,
        items: &[
            ("queues", "Queues…", "", QUEUE),
            ("scheduler", "Scheduler…", "", glyph::CLOCK),
            ("statistics", "Statistics…", "", CHART),
        ],
    },
    Section {
        column: Column::Left,
        title: "ARCHIVES",
        items: &[
            ("archive.file", "Extract archive…", "", glyph::FOLDER),
            ("archive.selected", "Extract selected", "", ARCHIVE),
            (
                "archive.passwordSelected",
                "Set archive password…",
                "",
                glyph::LOCK,
            ),
        ],
    },
    Section {
        column: Column::Left,
        title: "LISTS",
        items: &[
            ("import-list", "Import download list…", "", glyph::DOWNLOAD),
            ("export-list", "Export download list…", "", UPLOAD),
        ],
    },
    Section {
        column: Column::Right,
        title: "VIEW & SETTINGS",
        items: &[
            ("options", "Options…", "Ctrl+,", glyph::SLIDERS),
            ("columns", "Choose columns…", "", glyph::SPLIT),
            ("inspector", "Inspector", "I", glyph::SPLIT),
            ("speed", "Speed graph", "G", CHART),
            ("theme", "Use light theme", "", glyph::SUN),
        ],
    },
    Section {
        column: Column::Right,
        title: "MAINTENANCE",
        items: &[
            (
                "clean-orphans",
                "Clean up orphaned files…",
                "",
                glyph::DELETE,
            ),
            (
                "browser.diagnostics",
                "Open diagnostics folder",
                "",
                glyph::FOLDER,
            ),
            ("update", "Check for updates…", "", glyph::DOWNLOAD),
        ],
    },
    Section {
        column: Column::Right,
        title: "BROWSER",
        items: &[
            (
                "browser-ext",
                "Get the browser extension…",
                "",
                glyph::WINDOW,
            ),
            #[cfg(windows)]
            (
                "browser.repair",
                "Repair browser integration…",
                "",
                glyph::RELOAD,
            ),
        ],
    },
    Section {
        column: Column::Right,
        title: "HELP",
        items: &[
            ("whats-new", "What’s new", "", glyph::DOC),
            ("about", "About Inbound", "", HELP),
            ("exit", "Exit Inbound on this PC", "", glyph::CLOSE),
        ],
    },
];

pub(super) fn rows() -> Vec<Row> {
    let mut out = Vec::with_capacity(34);
    for section in SECTIONS {
        for &(id, label, hint, icon) in section.items {
            out.push(Row {
                id: id.into(),
                label: label.into(),
                hint: hint.into(),
                active: false,
                menu: Some(Meta {
                    column: section.column,
                    section: section.title,
                    icon,
                }),
            });
        }
    }
    out
}

pub(super) struct PlacedRow {
    pub index: usize,
    pub column: Column,
    /// Coordinates in content-space relative to `(view.x, view.y)`.
    pub rect: Rect,
    /// Top y to reveal when keyboard-focusing this row (includes its section eyebrow if first).
    pub reveal_top: f32,
}

pub(super) struct PlacedHeading {
    pub title: &'static str,
    pub x: f32,
    pub cy: f32,
    pub top: f32,
    pub bottom: f32,
    pub w: f32,
}

pub(super) struct PlacedRule {
    pub x: f32,
    pub y: f32,
    pub w: f32,
}

pub(super) struct Layout {
    pub two_col: bool,
    pub card: Rect,
    pub view: Rect,
    pub divider_x: Option<f32>,
    pub content_h: f32,
    pub items: Vec<PlacedRow>,
    pub headings: Vec<PlacedHeading>,
    pub rules: Vec<PlacedRule>,
}

impl Layout {
    pub(super) fn compute(rows: &[Row], bounds: Rect, tab: Option<Rect>) -> Self {
        let two_col = bounds.w > NARROW_BREAKPOINT;
        let compact_h = bounds.h <= SHORT_BREAKPOINT;
        let row_h = (bounds.h * 0.038).clamp(28., 34.).round();
        let (eyebrow_top, eyebrow_bot) = if compact_h { (4., 2.) } else { (7., 3.) };
        let heading_h = eyebrow_top + 15. + eyebrow_bot;
        let hr_margin = if compact_h { 3. } else { 5. };
        let hr_h = hr_margin * 2. + 1.;

        let target_w = if two_col { WIDE_WIDTH } else { NARROW_WIDTH };
        let w = target_w.min((bounds.w - OUTER_MARGIN).max(0.));
        let top = tab.map_or(44., |t| t.bottom() - bounds.y);
        let x = if let Some(t) = tab {
            let anchor = if t.x + w > bounds.right() - 12. && t.right() - w >= bounds.x {
                t.right() - w
            } else {
                t.x
            };
            (anchor - bounds.x).clamp(0., (bounds.w - w).max(0.))
        } else {
            10_f32.min((bounds.w - w).max(0.))
        };

        // First measure content height (independent of scrollbar width).
        let content_h = measure_height(rows, two_col, row_h, heading_h, hr_h);
        let max_h_spec = if two_col {
            (bounds.h * 0.84).min((bounds.h - 96.).max(0.))
        } else {
            bounds.h * 0.68
        };
        let avail_below = (bounds.h - top - 10.).max(0.);
        let max_card_h = max_h_spec.min(avail_below);
        let card_h = (content_h + 2. * CARD_PAD).min(max_card_h);
        let card = Rect::new(bounds.x + x, bounds.y + top, w, card_h);
        let view = Rect::new(
            card.x + CARD_PAD,
            card.y + CARD_PAD,
            (card.w - 2. * CARD_PAD).max(0.),
            (card.h - 2. * CARD_PAD).max(0.),
        );

        let bar_w = if content_h > view.h + 0.5 && view.h >= 24. {
            SCROLLBAR_GUTTER
        } else {
            0.
        };
        let usable_w = (view.w - bar_w).max(0.);

        let (divider_x, left_x, left_w, right_x, right_w) = if two_col {
            let half = (usable_w / 2.).floor();
            let lx = COL_PAD_X;
            let lw = (half - 2. * COL_PAD_X).max(0.);
            let rx = half + 1. + COL_PAD_X;
            let rw = (usable_w - half - 1. - 2. * COL_PAD_X).max(0.);
            (Some(view.x + half), lx, lw, rx, rw)
        } else {
            let col_w = (usable_w - 2. * COL_PAD_X).max(0.);
            (None, COL_PAD_X, col_w, COL_PAD_X, col_w)
        };

        let mut items = Vec::with_capacity(rows.len());
        let mut headings = Vec::with_capacity(SECTIONS.len());
        let mut rules = Vec::with_capacity(SECTIONS.len());

        if two_col {
            let mut y_left = 0_f32;
            let mut y_right = 0_f32;
            let mut prev_left: Option<&'static str> = None;
            let mut prev_right: Option<&'static str> = None;
            for (index, row) in rows.iter().enumerate() {
                let meta = row.menu.unwrap_or(Meta {
                    column: Column::Left,
                    section: "",
                    icon: glyph::DOC,
                });
                let (y, prev, col_x, col_w) = match meta.column {
                    Column::Left => (&mut y_left, &mut prev_left, left_x, left_w),
                    Column::Right => (&mut y_right, &mut prev_right, right_x, right_w),
                };
                let mut reveal_top = *y;
                if *prev != Some(meta.section) {
                    if prev.is_some() {
                        rules.push(PlacedRule {
                            x: col_x + 6.,
                            y: *y + hr_margin,
                            w: (col_w - 12.).max(0.),
                        });
                        *y += hr_h;
                    }
                    reveal_top = *y;
                    headings.push(PlacedHeading {
                        title: meta.section,
                        x: col_x + 9.,
                        cy: *y + eyebrow_top + 7.5,
                        top: *y,
                        bottom: *y + heading_h,
                        w: (col_w - 18.).max(0.),
                    });
                    *y += heading_h;
                    *prev = Some(meta.section);
                }
                items.push(PlacedRow {
                    index,
                    column: meta.column,
                    rect: Rect::new(col_x, *y, col_w, row_h),
                    reveal_top,
                });
                *y += row_h;
            }
        } else {
            let mut y = 0_f32;
            let mut prev: Option<&'static str> = None;
            for (index, row) in rows.iter().enumerate() {
                let meta = row.menu.unwrap_or(Meta {
                    column: Column::Left,
                    section: "",
                    icon: glyph::DOC,
                });
                let mut reveal_top = y;
                if prev != Some(meta.section) {
                    if prev.is_some() {
                        rules.push(PlacedRule {
                            x: left_x + 6.,
                            y: y + hr_margin,
                            w: (left_w - 12.).max(0.),
                        });
                        y += hr_h;
                    }
                    reveal_top = y;
                    headings.push(PlacedHeading {
                        title: meta.section,
                        x: left_x + 9.,
                        cy: y + eyebrow_top + 7.5,
                        top: y,
                        bottom: y + heading_h,
                        w: (left_w - 18.).max(0.),
                    });
                    y += heading_h;
                    prev = Some(meta.section);
                }
                items.push(PlacedRow {
                    index,
                    column: Column::Left,
                    rect: Rect::new(left_x, y, left_w, row_h),
                    reveal_top,
                });
                y += row_h;
            }
        }

        Self {
            two_col,
            card,
            view,
            divider_x,
            content_h,
            items,
            headings,
            rules,
        }
    }

    /// Move focus to the target column's item with the closest vertical `y`
    /// position, matching `usability-preview.html` `ArrowLeft`/`ArrowRight`.
    /// Returns `None` in narrow single-column mode.
    pub(super) fn move_horizontal(
        &self,
        focus: usize,
        keyboard: bool,
        target: Column,
    ) -> Option<usize> {
        if !self.two_col {
            return None;
        }
        let ref_y = if keyboard {
            self.items
                .iter()
                .find(|it| it.index == focus)
                .map(|it| it.rect.y)
        } else {
            self.items.first().map(|it| it.rect.y)
        }?;

        let mut best: Option<(usize, f32)> = None;
        for item in &self.items {
            if item.column != target {
                continue;
            }
            let dist = (item.rect.y - ref_y).abs();
            if best.is_none_or(|(_, best_dist)| dist + 0.01 < best_dist) {
                best = Some((item.index, dist));
            }
        }
        best.map(|(idx, _)| idx)
    }
}

fn measure_height(rows: &[Row], two_col: bool, row_h: f32, heading_h: f32, hr_h: f32) -> f32 {
    if two_col {
        let mut y_left = 0_f32;
        let mut y_right = 0_f32;
        let mut prev_left: Option<&'static str> = None;
        let mut prev_right: Option<&'static str> = None;
        for row in rows {
            let meta = row.menu.unwrap_or(Meta {
                column: Column::Left,
                section: "",
                icon: glyph::DOC,
            });
            let (y, prev) = match meta.column {
                Column::Left => (&mut y_left, &mut prev_left),
                Column::Right => (&mut y_right, &mut prev_right),
            };
            if *prev != Some(meta.section) {
                if prev.is_some() {
                    *y += hr_h;
                }
                *y += heading_h;
                *prev = Some(meta.section);
            }
            *y += row_h;
        }
        y_left.max(y_right)
    } else {
        let mut y = 0_f32;
        let mut prev: Option<&'static str> = None;
        for row in rows {
            let meta = row.menu.unwrap_or(Meta {
                column: Column::Left,
                section: "",
                icon: glyph::DOC,
            });
            if prev != Some(meta.section) {
                if prev.is_some() {
                    y += hr_h;
                }
                y += heading_h;
                prev = Some(meta.section);
            }
            y += row_h;
        }
        y
    }
}

fn draw_eyebrow(p: &mut Painter<'_>, x: f32, cy: f32, max_w: f32, label: &str, color: Rgb) {
    let end = x + max_w;
    let mut cx = x;
    for ch in label.chars() {
        if cx >= end {
            break;
        }
        let mut buf = [0; 4];
        let glyph = ch.encode_utf8(&mut buf);
        let w = p.measure(Semibold, 11., glyph);
        if cx + w > end {
            break;
        }
        p.text(Semibold, 11., cx, cy, glyph, color, f32::INFINITY);
        cx += w + 0.55;
    }
}

impl Overlay {
    pub(super) fn draw_main_menu(
        &mut self,
        p: &mut Painter<'_>,
        bounds: Rect,
        dark: bool,
        c: &Colors,
        enabled: &dyn Fn(&str) -> bool,
        hit: &mut dyn FnMut(Rect, &str),
    ) {
        self.menu_bounds = Some(bounds);
        let layout = Layout::compute(&self.rows, bounds, self.tab);

        if self.reveal {
            if let Some(item) = layout.items.iter().find(|it| it.index == self.focus) {
                let top = if item.rect.bottom() - item.reveal_top <= layout.view.h {
                    item.reveal_top
                } else {
                    item.rect.y
                };
                self.scroll = self.scroll.min(top).max(item.rect.bottom() - layout.view.h);
            }
            self.reveal = false;
        }
        self.bar_max = (layout.content_h - layout.view.h).max(0.);
        self.bar_page = layout.view.h;
        self.scroll = self.scroll.clamp(0., self.bar_max);
        let bar = mdshared_ui::scroll::scrollbar(
            layout.view,
            layout.content_h,
            layout.view.h,
            self.scroll,
        );

        let fade = self.entrance.filter(|&t| t < 1.).map(|t| {
            let h = self.tab.map_or(0., |r| r.h);
            (
                p.snapshot(
                    Rect::new(
                        layout.card.x,
                        layout.card.y - h,
                        layout.card.w,
                        layout.card.h + h,
                    )
                    .inset(-46.),
                ),
                t,
            )
        });

        outside(bounds, layout.card, hit);
        if layout.card.w > 0. && layout.card.h > 0. {
            hit(layout.card, "noop");
        }
        self.menu_surface(p, layout.card, c);

        let inside = p.clip(layout.card.inset(1.));
        let view = layout.view;
        let clip_rows = p.clip(view);

        if let Some(div_x) = layout.divider_x {
            p.fill(
                Rect::new(div_x, view.y, 1., view.h.min(layout.content_h)),
                c.edge,
            );
        }

        for rule in &layout.rules {
            let y = view.y + rule.y - self.scroll;
            if y >= view.y && y < view.bottom() && rule.w > 0. {
                p.fill(Rect::new(view.x + rule.x, y, rule.w, 1.), c.line);
            }
        }

        for heading in &layout.headings {
            let top = view.y + heading.top - self.scroll;
            let bottom = view.y + heading.bottom - self.scroll;
            if bottom <= view.y || top >= view.bottom() || heading.w <= 0. {
                continue;
            }
            draw_eyebrow(
                p,
                view.x + heading.x,
                view.y + heading.cy - self.scroll,
                heading.w,
                heading.title,
                c.hi,
            );
        }

        let mut hint = None;
        for item in &layout.items {
            let row = &self.rows[item.index];
            let r = Rect::new(
                view.x + item.rect.x,
                view.y + item.rect.y - self.scroll,
                item.rect.w,
                item.rect.h,
            );
            let start = r.y.max(view.y);
            let end = r.bottom().min(view.bottom());
            if end <= start {
                continue;
            }
            let target = Rect::new(r.x, start, r.w, end - start);
            if row.active {
                hit(target, &row.id);
            }
            let selected = self.focus == item.index && self.keyboard;
            let hovered = self.hot(target);
            if hovered || selected {
                if selected {
                    p.frame(r, 5., c.hover, c.accent);
                } else {
                    p.rbox_a(
                        r,
                        5.,
                        c.hover,
                        if crate::feedback::glass() { 0.80 } else { 1. },
                    );
                }
                if !row.active && (hovered || self.pointer.is_none()) {
                    hint = Some((target, disabled_reason(&row.id, enabled)));
                }
            }

            let fade_color = |color| {
                if row.active {
                    color
                } else {
                    mix(c.popup, color, 0.55)
                }
            };

            let icon = if row.id == "theme" {
                if dark { glyph::SUN } else { glyph::MOON }
            } else {
                row.menu.map_or(glyph::DOC, |m| m.icon)
            };
            p.icon(icon, 14.5, r.x + 16., r.cy(), fade_color(c.text));

            let left = r.x + 32.;
            let mut right = r.right() - 8.;
            if !row.hint.is_empty() {
                let hw = p.measure(Ui, 11.5, &row.hint);
                if right - hw > left + 16. {
                    p.text_right(Ui, 11.5, right, r.cy(), &row.hint, fade_color(c.muted));
                    right -= hw + 8.;
                }
            }
            let label = if row.id == "theme" {
                if dark {
                    "Use light theme"
                } else {
                    "Use dark theme"
                }
            } else {
                row.label.as_str()
            };
            p.text(
                Ui,
                12.5,
                left,
                r.cy(),
                label,
                fade_color(c.text),
                (right - left).max(0.),
            );
        }

        p.restore(clip_rows);
        if let Some((track, mut thumb)) = bar {
            thumb.x = track.right() - 7.;
            thumb.w = 4.;
            self.bar.draw(p, track, thumb, c.muted);
        } else {
            self.bar.clear();
        }
        p.restore(inside);
        if let Some((under, alpha)) = fade {
            p.fade(&under, alpha);
        }
        if let Some((target, reason)) = hint {
            let width = (p.measure(Ui, 12., reason) + 20.).min(bounds.w);
            let x = target.x.min(bounds.right() - width).max(bounds.x);
            let y = if target.bottom() + 32. <= bounds.bottom() {
                target.bottom() + 3.
            } else {
                target.y - 31.
            };
            let tip = Rect::new(x, y, width, 28.);
            p.frame(tip, 5., c.bar, c.edge);
            p.text(
                Ui,
                12.,
                x + 10.,
                tip.cy(),
                reason,
                c.text,
                (width - 20.).max(0.),
            );
        }
    }
}
