//! Alternative B popups. The shell owns dispatch and the frozen deletion targets.
use crate::list::{COLUMNS, List};
use mdshared_ui::{
    gfx::{
        Face::{Semibold, Ui},
        Painter, Rect, Rgb, mix,
    },
    host::{Cx, Event},
    keys::KeyName,
    textfield::{FieldArea, FieldColors, FieldHit, FieldInput, FieldOutcome, TextField},
    theme::{DARK, LIGHT},
};
use serde_json::Value;

type Command = (&'static str, &'static str, &'static str);
const MENU: &[Command] = &[
    ("add", "Add URL / Links / Torrent…", "Ctrl+N"),
    ("container-import", "Import Link Container…", ""),
    ("palette", "Command Palette…", "Ctrl+K"),
    ("torbox", "My TorBox…", "Ctrl+T"),
    ("torbox-hosters", "TorBox Hosters…", ""),
    ("scheduler", "Scheduler…", ""),
    ("queues", "Queues…", ""),
    ("statistics", "Statistics…", ""),
    ("columns", "Choose columns…", ""),
    ("options", "Options…", "Ctrl+,"),
    ("whats-new", "What's New…", ""),
    ("update", "Check for Updates…", ""),
    ("browser-ext", "Get the Browser Extension…", ""),
    ("about", "About", ""),
    ("theme", "Toggle Dark / Light Mode", ""),
];
const PALETTE: &[Command] = &[
    ("add", "Add URL, Links, Magnet or Torrent…", "Ctrl+N"),
    ("container-import", "Import Link Container…", "Menu"),
    ("remotes", "Switch to Remote Files", "Two panes"),
    ("torbox", "Open My TorBox", "Ctrl+T"),
    ("scheduler", "Open Scheduler…", "Menu"),
    ("queues", "Open Queues…", "Menu"),
    ("statistics", "Show Statistics…", "Menu"),
    ("columns", "Choose list columns…", "Shift+F10"),
    ("limit:10", "Set Global Speed Limit → 10 MB/s", "Throttle"),
    ("server", "Show downloads of another server…", "Servers"),
    ("options", "Open Options", "Ctrl+,"),
    ("whats-new", "What's New…", "Help"),
];

#[derive(Default, PartialEq, Eq, Clone, Copy)]
enum Kind {
    #[default]
    Closed,
    Menu,
    Palette,
    Columns,
    Delete,
}

struct Row {
    id: String,
    label: &'static str,
    hint: &'static str,
    active: bool,
}

#[derive(Default)]
pub struct Overlay {
    kind: Kind,
    rows: Vec<Row>,
    query: TextField,
    editor: FieldInput,
    field_area: Option<FieldArea>,
    caret: Option<Rect>,
    focus: usize,
    keyboard: bool,
    pointer: Option<(f32, f32)>,
    scroll: f32,
    reveal: bool,
    files: bool,
    summary: Option<(usize, String, String)>,
}

impl Overlay {
    pub fn focused(&self) -> &str {
        match self.kind {
            Kind::Delete => match self.focus {
                0 => "confirm.toggleFiles",
                1 if self.files => "confirm.deleteFiles",
                1 => "confirm.remove",
                _ => "cancel",
            },
            Kind::Palette if !self.keyboard => "palette.query",
            _ => self.rows.get(self.focus).map_or("", |r| r.id.as_str()),
        }
    }
    pub fn open(&mut self, id: &str) {
        if id == "confirm.toggleFiles" && self.kind == Kind::Delete {
            self.files = !self.files;
            self.focus = 0;
            return;
        }
        self.close();
        self.kind = match id {
            "menu" => Kind::Menu,
            "palette" => Kind::Palette,
            "columns" => Kind::Columns,
            "delete" => Kind::Delete,
            _ => return,
        };
        if self.kind == Kind::Delete {
            self.focus = 2; // checkbox, Delete, Cancel
            return;
        }
        if self.kind == Kind::Columns {
            for col in &COLUMNS {
                self.rows.push(Row {
                    id: format!("column:{}", col.key),
                    label: col.label,
                    hint: "",
                    active: !matches!(col.key, "name" | "icon"),
                });
            }
            self.rows.push(Row {
                id: "column:reset".into(),
                label: "Reset columns",
                hint: "",
                active: true,
            });
        } else {
            let commands = if self.kind == Kind::Menu {
                MENU
            } else {
                PALETTE
            };
            self.rows = commands
                .iter()
                .map(|&(id, label, hint)| Row {
                    id: id.into(),
                    label,
                    hint,
                    active: false,
                })
                .collect();
        }
        self.first();
        if self.kind == Kind::Palette {
            self.editor = FieldInput::new().timer_name("inbound.palette.input");
        }
    }

    /// Give the query and its context menu first refusal before command navigation.
    pub fn input<M: 'static>(&mut self, cx: &mut Cx<'_, M>, event: &Event) -> bool {
        let Some(area) = self.field_area else {
            return false;
        };
        let outcome = self.editor.on_event(cx, &mut self.query, area, true, event);
        if outcome == FieldOutcome::Edited {
            self.first();
        }
        outcome.taken()
    }

    pub fn timer<M: 'static>(&mut self, cx: &mut Cx<'_, M>, name: &str) {
        if let Some(area) = self.field_area {
            self.editor.on_timer(cx, &mut self.query, area, name);
        }
    }

    pub fn caret(&self) -> Option<Rect> {
        self.caret
    }

    pub fn visible(&self) -> bool {
        self.kind != Kind::Closed
    }
    pub fn close(&mut self) {
        *self = Self::default();
    }

    /// For `add` dispatch, copy into Add::set_links before closing the palette.
    pub fn pasted_link(&self) -> Option<&str> {
        let text = self.query.text().trim();
        let (scheme, _) = text.split_once(':')?;
        ["http", "https", "magnet"]
            .iter()
            .any(|s| scheme.eq_ignore_ascii_case(s))
            .then_some(text)
    }

    fn shown(&self) -> Vec<usize> {
        if self.pasted_link().is_some() {
            return self
                .rows
                .iter()
                .position(|r| r.id == "add")
                .into_iter()
                .collect();
        }
        let needle = self.query.text().to_lowercase();
        self.rows
            .iter()
            .enumerate()
            .filter_map(|(i, r)| {
                (needle.is_empty() || r.label.to_lowercase().contains(&needle)).then_some(i)
            })
            .collect()
    }

    fn first(&mut self) {
        self.focus = self
            .shown()
            .into_iter()
            .find(|&i| self.rows[i].active)
            .unwrap_or(usize::MAX);
        self.scroll = 0.;
        self.reveal = true;
    }

    fn capabilities(&mut self, enabled: &dyn Fn(&str) -> bool) {
        if matches!(self.kind, Kind::Menu | Kind::Palette) {
            for row in &mut self.rows {
                row.active = enabled(&row.id);
            }
            if !self.rows.get(self.focus).is_some_and(|r| r.active) {
                self.first();
            }
        }
    }

    fn primary(&self) -> &'static str {
        if self.files {
            "confirm.deleteFiles"
        } else {
            "confirm.remove"
        }
    }

    pub fn event(&mut self, event: &Event) -> Option<String> {
        use KeyName::*;
        if !self.visible() {
            return None;
        }
        let palette = self.kind == Kind::Palette;
        let delete = self.kind == Kind::Delete;
        let k = match event {
            Event::PointerMove { x, y } => {
                self.pointer = Some((*x, *y));
                return None;
            }
            Event::PointerLeave => {
                self.pointer = None;
                return None;
            }
            Event::Wheel { dy, .. } => {
                self.scroll = (self.scroll - dy).max(0.);
                self.reveal = false;
                return None;
            }
            Event::Text(text) if palette => {
                if self.query.commit_ime(text) {
                    self.first();
                }
                return None;
            }
            Event::Preedit(preedit) if palette => {
                self.query.set_preedit(preedit.clone());
                return None;
            }
            Event::Key(k) => k,
            _ => return None,
        };
        let key = k.name.as_ref()?;
        match key {
            Escape => return Some("cancel".into()),
            Char('k') if k.mods.ctrl && !delete && !k.repeat => {
                return Some(if palette { "cancel" } else { "palette" }.into());
            }
            Enter | Space if *key == Enter || !palette => {
                if k.repeat || k.mods.ctrl || k.mods.alt {
                    return None;
                }
                if delete {
                    return match self.focus {
                        0 => {
                            self.open("confirm.toggleFiles");
                            None
                        }
                        1 if !matches!(self.summary, Some((0, _, _))) => {
                            Some(self.primary().into())
                        }
                        _ => Some("cancel".into()),
                    };
                }
                return self
                    .rows
                    .get(self.focus)
                    .filter(|r| r.active)
                    .map(|r| r.id.clone());
            }
            Up | Down | Tab => {}
            Left | Right if delete => {}
            Home | End if !palette => {}
            _ if palette => {
                if self.query.handle_key(key, k.mods, k.text.as_deref(), true) == Some(true) {
                    self.first();
                }
                return None;
            }
            _ => return None,
        }
        let choices: Vec<_> = if delete {
            vec![0, 1, 2]
        } else {
            self.shown()
                .into_iter()
                .filter(|&i| self.rows[i].active)
                .collect()
        };
        let n = choices.len();
        if n == 0 {
            return None;
        }
        let pos = choices.iter().position(|&i| i == self.focus).unwrap_or(0);
        let backwards = matches!(key, Up | Left) || (*key == Tab && k.mods.shift);
        let next = match key {
            Home => 0,
            End => n - 1,
            _ if !self.keyboard && matches!(self.kind, Kind::Menu | Kind::Columns) => {
                if backwards {
                    n - 1
                } else {
                    0
                }
            }
            _ if backwards => (pos + n - 1) % n,
            _ => (pos + 1) % n,
        };
        self.keyboard = true;
        self.focus = choices[next];
        self.reveal = true;
        None
    }

    fn hot(&self, r: Rect) -> bool {
        self.pointer.is_some_and(|(x, y)| r.contains(x, y))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        p: &mut Painter<'_>,
        bounds: Rect,
        list: &List,
        jobs: &[Value],
        dark: bool,
        enabled: &dyn Fn(&str) -> bool,
        hit: &mut dyn FnMut(Rect, &str),
    ) {
        if !self.visible() {
            return;
        }
        let c = Colors::new(dark);
        let clip = p.clip(bounds);
        self.capabilities(enabled);
        if self.kind == Kind::Delete {
            self.confirm(p, bounds, jobs, &c, hit);
            p.restore(clip);
            return;
        }
        let palette = self.kind == Kind::Palette;
        let columns = self.kind == Kind::Columns;
        let shown = self.shown();
        let mut rows = Vec::new();
        let mut height = 0.;
        for i in shown {
            let reset = columns && i == COLUMNS.len();
            let gap = if reset {
                9.
            } else if self.kind == Kind::Menu && matches!(i, 5 | 10) {
                7.
            } else {
                0.
            };
            let h = if palette {
                34.
            } else if columns && !reset {
                25.
            } else {
                30.
            };
            height += gap;
            rows.push((i, height, h, gap));
            height += h;
        }
        let (width, pad, header, top): (f32, f32, f32, f32) = if palette {
            p.fill_a(bounds, [0; 3], 0.35);
            (600_f32.min(bounds.w * 0.92), 1., 46., 52.)
        } else if columns {
            (236., 6., 26., 76.)
        } else {
            (250., 6., 0., 44.)
        };
        let w = width.min((bounds.w - 20.).max(0.));
        let x = if palette {
            (bounds.w - w) / 2.
        } else if columns {
            (bounds.w - w - 18.).max(0.)
        } else {
            10.
        };
        let h = (height + header + 2. * pad).min((bounds.h - top - 10.).max(0.));
        let card = Rect::new(bounds.x + x, bounds.y + top, w, h);
        popup(p, bounds, card, if palette { 10. } else { 8. }, &c, hit);
        let inside = p.clip(card.inset(1.));
        if palette {
            let frame = Rect::new(card.x + 1., card.y + 1., w - 2., 45.);
            let text = FieldHit {
                area: Rect::new(frame.x + 16., frame.y, (frame.w - 32.).max(0.), frame.h),
                face: Ui,
                size: 14.,
                scale: p.scale,
            };
            self.field_area = Some(FieldArea::new(frame, text));
            self.caret = Some(self.query.draw_with_caret(
                p,
                text.area,
                text.face,
                text.size,
                &FieldColors {
                    text: c.text,
                    placeholder: c.muted,
                    selection: c.accent,
                    caret: c.text,
                },
                "Type a command, server or remote, or paste a URL…",
                true,
                true,
            ));
            p.fill(Rect::new(card.x + 1., card.y + 46., w - 2., 1.), c.line);
        } else if columns {
            p.text(
                Ui,
                12.,
                card.x + 16.,
                card.y + 18.,
                if list.torrents {
                    "Columns · torrent view"
                } else {
                    "Columns"
                },
                c.muted,
                w - 32.,
            );
        }
        let view = Rect::new(
            card.x + pad,
            card.y + pad + header,
            w - 2. * pad,
            (h - header - 2. * pad).max(0.),
        );
        if self.reveal {
            if let Some(&(_, y, rh, _)) = rows.iter().find(|r| r.0 == self.focus) {
                self.scroll = self.scroll.min(y).max(y + rh - view.h);
            }
            self.reveal = false;
        }
        self.scroll = self.scroll.min((height - view.h).max(0.));
        let clip_rows = p.clip(view);
        for (i, y, rh, gap) in rows {
            let row = &self.rows[i];
            let r = Rect::new(view.x, view.y + y - self.scroll, view.w, rh);
            if gap > 0. {
                p.fill(Rect::new(r.x, r.y - (gap + 1.) / 2., r.w, 1.), c.line);
            }
            let start = r.y.max(view.y);
            let end = r.bottom().min(view.bottom());
            if end <= start {
                continue;
            }
            let target = Rect::new(r.x, start, r.w, end - start);
            if row.active {
                hit(target, &row.id);
                if self.hot(target) || (self.focus == i && (palette || self.keyboard)) {
                    if palette {
                        p.fill(r, c.on);
                    } else {
                        p.rbox(r, 5., c.hover);
                    }
                }
            }
            let fade = |color| {
                if row.active {
                    color
                } else {
                    mix(c.popup, color, 0.55)
                }
            };
            let margin = if palette { 14. } else { 10. };
            let mut left = r.x + margin;
            let mut right = r.right() - margin;
            if columns && i < COLUMNS.len() {
                if list.visible(COLUMNS[i].key) {
                    p.text(Ui, 12.5, left, r.cy(), "✓", fade(c.accent), 18.);
                }
                left += 18.;
            }
            if !row.hint.is_empty() {
                let kw = p.measure(Ui, 10.5, row.hint) + 14.;
                let key = Rect::new(right - kw, r.cy() - 9., kw, 18.);
                p.frame(key, 4., fade(c.card), fade(c.line));
                p.text_center(Ui, 10.5, key, row.hint, fade(c.muted));
                right -= kw + 4.;
            }
            p.text(
                Ui,
                if palette { 13. } else { 12.5 },
                left,
                r.cy(),
                row.label,
                fade(c.text),
                (right - left).max(0.),
            );
        }
        p.restore(clip_rows);
        p.restore(inside);
        if palette {
            let theme = if dark { DARK } else { LIGHT };
            self.editor.draw_menu(p, &theme, bounds);
        }
        p.restore(clip);
    }

    fn confirm(
        &mut self,
        p: &mut Painter<'_>,
        b: Rect,
        jobs: &[Value],
        c: &Colors,
        hit: &mut dyn FnMut(Rect, &str),
    ) {
        // Keep the subject stable even if a snapshot arrives while the dialog is open.
        self.summary.get_or_insert_with(|| {
            let n = jobs.len();
            let mut name = format!("{n} downloads");
            let mut bytes = 0_f64;
            for j in jobs {
                if n == 1 {
                    name = j["fileName"].as_str().unwrap_or("this download").to_owned();
                }
                bytes += j["receivedBytes"].as_f64().unwrap_or_default();
            }
            let mut amount = format!("{bytes:.0} B");
            for unit in ["KB", "MB", "GB", "TB", "PB"] {
                if bytes < 1024. {
                    break;
                }
                bytes /= 1024.;
                amount = format!("{bytes:.1} {unit}");
            }
            (
                n,
                name,
                format!("Also delete the downloaded files from disk ({amount} so far)"),
            )
        });
        let (count, name, label) = self.summary.as_ref().unwrap();
        let w = 500_f32.min((b.w - 36.).max(0.) * 0.94);
        let h = 192.;
        let r = Rect::new(b.x + (b.w - w) / 2., b.y + (b.h - h) / 2., w, h);
        p.fill_a(b, [0; 3], if c.dark { 0.54 } else { 0.28 });
        popup(p, b, r, 10., c, hit);
        let left = r.x + 19.;
        let right = r.right() - 19.;
        p.text(
            Semibold,
            16.,
            left,
            r.y + 28.,
            if *count == 1 {
                "Delete selected download?"
            } else {
                "Delete selected downloads?"
            },
            c.text,
            w - 74.,
        );
        let close = Rect::new(right - 30., r.y + 15., 30., 26.);
        hit(close, "cancel");
        if self.hot(close) {
            p.rbox(close, 6., c.hover);
        }
        p.text_center(Ui, 14., close, "×", c.text);
        p.fill(Rect::new(r.x + 1., r.y + 55., w - 2., 1.), c.line);
        let cy = r.y + 81.;
        let prefix = p.text(Ui, 13., left, cy, "Remove ", c.text, w - 38.);
        let suffix = p.measure(Ui, 13., " from the list?");
        let used = p.text(
            Semibold,
            13.,
            left + prefix,
            cy,
            name,
            c.text,
            (w - 38. - prefix - suffix).max(0.),
        );
        p.text(
            Ui,
            13.,
            left + prefix + used,
            cy,
            " from the list?",
            c.text,
            suffix + 1.,
        );
        let check = Rect::new(left, r.y + 98., w - 38., 22.);
        hit(check, "confirm.toggleFiles");
        let box_rect = Rect::new(left + 4., check.cy() - 6.5, 13., 13.);
        if self.focus == 0 {
            focus(p, box_rect, 2., c.popup, c.hi);
        }
        if self.files {
            p.rbox(box_rect, 2., c.accent);
            p.text_center(
                Semibold,
                12.,
                box_rect,
                "✓",
                if c.dark { [11, 26, 36] } else { [255; 3] },
            );
        } else {
            p.frame(
                box_rect,
                2.,
                c.card,
                if self.hot(check) { c.accent } else { c.muted },
            );
        }
        p.text(Ui, 12.5, left + 27., check.cy(), label, c.text, w - 65.);
        let footer = Rect::new(r.x + 1., r.bottom() - 56., w - 2., 55.);
        p.rbox(footer, 9., c.bar);
        p.fill(Rect::new(footer.x, footer.y, footer.w, 12.), c.bar);
        p.fill(Rect::new(footer.x, footer.y, footer.w, 1.), c.line);
        let cw = p.measure(Ui, 12.5, "Cancel") + 26.;
        let dw = p.measure(Semibold, 12.5, "Delete") + 26.;
        let primary = Rect::new(right - cw - 8. - dw, footer.y + 13., dw, 30.);
        let cancel = Rect::new(right - cw, primary.y, cw, 30.);
        if self.focus == 1 {
            focus(p, primary, 6., c.bar, c.hi);
        }
        if self.focus == 2 {
            focus(p, cancel, 6., c.bar, c.hi);
        }
        p.rbox(primary, 6., [196, 43, 28]);
        p.text_center(Semibold, 12.5, primary, "Delete", [255; 3]);
        p.frame(
            cancel,
            6.,
            if self.hot(cancel) { c.hover } else { c.card },
            c.line,
        );
        p.text_center(Ui, 12.5, cancel, "Cancel", c.text);
        if *count > 0 {
            hit(primary, self.primary());
        }
        hit(cancel, "cancel");
    }
}

fn focus(p: &mut Painter<'_>, r: Rect, radius: f32, bg: Rgb, ink: Rgb) {
    p.rbox(r.inset(-4.), radius + 4., ink);
    p.rbox(r.inset(-2.), radius + 2., bg);
}

fn popup(
    p: &mut Painter<'_>,
    b: Rect,
    r: Rect,
    radius: f32,
    c: &Colors,
    hit: &mut dyn FnMut(Rect, &str),
) {
    for area in [
        Rect::new(b.x, b.y, b.w, r.y - b.y),
        Rect::new(b.x, r.bottom(), b.w, b.bottom() - r.bottom()),
        Rect::new(b.x, r.y, r.x - b.x, r.h),
        Rect::new(r.right(), r.y, b.right() - r.right(), r.h),
    ] {
        if area.w > 0. && area.h > 0. {
            hit(area, "cancel");
        }
    }
    p.shadow(r, radius, c.dark);
    p.frame(r, radius, c.popup, c.edge);
}

struct Colors {
    dark: bool,
    popup: Rgb,
    edge: Rgb,
    line: Rgb,
    text: Rgb,
    muted: Rgb,
    accent: Rgb,
    hi: Rgb,
    hover: Rgb,
    on: Rgb,
    card: Rgb,
    bar: Rgb,
}
impl Colors {
    fn new(dark: bool) -> Self {
        let color = |d: u32, l: u32| {
            let [_, r, g, b] = if dark { d } else { l }.to_be_bytes();
            [r, g, b]
        };
        Self {
            dark,
            popup: color(0x2c2c2c, 0xfcfcfc),
            edge: color(0x444444, 0xd5d5d5),
            line: color(0x383838, 0xdcdcdc),
            text: color(0xe6e6e6, 0x1b1b1b),
            muted: color(0xa3a3a3, 0x5c5c5c),
            accent: color(0x4aa3f0, 0x1f6fc5),
            hi: color(0x60cdff, 0x005fb8),
            hover: color(0x353535, 0xe6e6e6),
            on: color(0x333a48, 0xdce7f6),
            card: color(0x292929, 0xffffff),
            bar: color(0x262626, 0xf5f5f5),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mdshared_ui::{host::KeyPress, keys::KeyName::*};

    fn key(o: &mut Overlay, name: KeyName) -> Option<String> {
        o.event(&Event::Key(KeyPress {
            name: Some(name),
            mods: Default::default(),
            text: None,
            repeat: false,
        }))
    }
    #[test]
    fn delete_requires_deliberate_focus_and_files_opt_in() {
        let mut o = Overlay::default();
        o.open("delete");
        assert_eq!(key(&mut o, Enter).as_deref(), Some("cancel"));
        key(&mut o, Left);
        assert_eq!(key(&mut o, Enter).as_deref(), Some("confirm.remove"));
        key(&mut o, Left);
        assert_eq!(key(&mut o, Space), None);
        key(&mut o, Tab);
        assert_eq!(key(&mut o, Enter).as_deref(), Some("confirm.deleteFiles"));
        o.open("delete");
        assert_eq!(key(&mut o, Space).as_deref(), Some("cancel"));
        key(&mut o, Left);
        assert_eq!(key(&mut o, Enter).as_deref(), Some("confirm.remove"));
        assert_eq!(key(&mut o, Escape).as_deref(), Some("cancel"));
    }
    #[test]
    fn pasted_link_opens_add_without_putting_url_in_action_id() {
        let mut o = Overlay::default();
        o.open("palette");
        o.capabilities(&|id| id == "add");
        o.event(&Event::Text("https://example.org/download".into()));
        assert_eq!(key(&mut o, Enter).as_deref(), Some("add"));
        assert_eq!(o.pasted_link(), Some("https://example.org/download"));
        o.close();
        assert_eq!(o.pasted_link(), None);
    }
    #[test]
    fn palette_filters_and_discards_unavailable_matches() {
        let mut o = Overlay::default();
        o.open("palette");
        o.capabilities(&|id| matches!(id, "options" | "add"));
        o.event(&Event::Text("Open".into()));
        assert_eq!(key(&mut o, Enter).as_deref(), Some("options"));
        o.event(&Event::Text(" Q".into()));
        assert_eq!(key(&mut o, Enter), None);
        key(&mut o, Backspace);
        assert_eq!(key(&mut o, Enter).as_deref(), Some("options"));
    }
    #[test]
    fn arrows_skip_locked_columns_and_disabled_commands() {
        let mut o = Overlay::default();
        o.open("columns");
        key(&mut o, Down);
        assert_eq!(key(&mut o, Space).as_deref(), Some("column:q"));
        key(&mut o, Up);
        assert_eq!(key(&mut o, Enter).as_deref(), Some("column:reset"));
        o.open("menu");
        o.capabilities(&|id| matches!(id, "add" | "palette"));
        key(&mut o, Down);
        key(&mut o, Down);
        assert_eq!(key(&mut o, Enter).as_deref(), Some("palette"));
        o.close();
        assert_eq!(key(&mut o, Enter), None);
    }
}
