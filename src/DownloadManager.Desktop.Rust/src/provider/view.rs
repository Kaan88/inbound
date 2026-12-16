use super::*;
const HEADINGS: [&str; 7] = ["Name", "Type", "Status", "Size", "Files", "Added", "Exp"];
use mdshared_ui::{
    gfx::{
        Face::{Semibold, Ui},
        Painter, Rgb,
    },
    textfield::{FieldColors, FieldHit},
    theme::{DARK, LIGHT},
};

fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::new(x, y, w.max(0.), h.max(0.))
}
struct Canvas<'a, 'p> {
    p: &'a mut Painter<'p>,
    hit: &'a mut dyn FnMut(Rect, &str),
    dark: bool,
    win: Rgb,
    page: Rgb,
    card: Rgb,
    line: Rgb,
    ink: Rgb,
    muted: Rgb,
    accent: Rgb,
    sel: Rgb,
    err: Rgb,
    ok: Rgb,
    warn: Rgb,
}
impl Canvas<'_, '_> {
    fn label(&mut self, r: Rect, s: &str, color: Rgb) {
        if r.w > 0. {
            self.p.text(Ui, 12., r.x, r.cy(), s, color, r.w);
        }
    }
    fn title(&mut self, r: Rect, s: &str, size: f32) {
        self.p.text(Semibold, size, r.x, r.cy(), s, self.ink, r.w);
    }
    fn button(&mut self, r: Rect, id: &str, s: &str, enabled: bool, active: bool) {
        let danger = matches!(id, "delete" | "confirm" | "remove" | "dequeue" | "erase")
            || id.starts_with("confirm-");
        let (fill, ink) = if !enabled {
            (self.win, self.muted)
        } else if active && danger {
            ([196, 43, 28], [255; 3])
        } else if active && self.dark {
            ([74, 163, 240], [11, 26, 36])
        } else if active {
            ([31, 111, 197], [255; 3])
        } else {
            (self.card, if danger { self.err } else { self.ink })
        };
        self.p.frame(
            r,
            5.,
            fill,
            if enabled && active { fill } else { self.line },
        );
        let clip = self.p.clip(r.inset(1.));
        let size = match id {
            "close" => 13.,
            _ if r.h == 26. => 12.,
            _ => 11.5,
        };
        self.p
            .text_center(if active { Semibold } else { Ui }, size, r, s, ink);
        self.p.restore(clip);
        if enabled {
            (self.hit)(r, &format!("provider.{id}"))
        }
    }
    fn chip(&mut self, r: Rect, s: &str, ink: Rgb) {
        self.p.frame(r, 9., self.page, ink);
        let clip = self.p.clip(r.inset(1.));
        self.p.text_center(Ui, 10.5, r, s, ink);
        self.p.restore(clip);
    }
    fn editor(&mut self, r: Rect, e: &mut Editor, id: &str, hint: &str, focus: bool) -> Rect {
        let catalog = matches!(id, "provider.query" | "provider.destination");
        self.p.frame(
            r,
            if catalog { 6. } else { 4. },
            if catalog && self.dark {
                [29; 3]
            } else {
                self.page
            },
            if focus { self.accent } else { self.line },
        );
        let (pad, size) = if id == "provider.search" {
            (11., 13.)
        } else if catalog {
            (11., 12.)
        } else {
            (7., 12.)
        };
        let text = FieldHit {
            area: rect(r.x + pad, r.y, r.w - pad * 2., r.h),
            face: Ui,
            size,
            scale: self.p.scale,
        };
        e.area = Some(FieldArea::new(r, text));
        let caret = e.field.draw_with_caret(
            self.p,
            text.area,
            Ui,
            size,
            &FieldColors {
                text: self.ink,
                placeholder: self.muted,
                selection: self.accent,
                caret: self.ink,
            },
            hint,
            focus,
            true,
        );
        (self.hit)(r, id);
        caret
    }
    fn scroll_bar(&mut self, bar: &mut ScrollBar, r: Rect, offset: &mut f32, height: f32) {
        *offset = offset.clamp(0., (height - r.h).max(0.));
        if height > r.h && r.h > 0. && r.w > 0. {
            bar.max = height - r.h;
            bar.page = r.h;
            let thumb = (r.h * r.h / height).max(15.).min(r.h);
            bar.bar.draw(
                self.p,
                rect(r.right() - 12., r.y, 12., r.h),
                rect(
                    r.right() - 4.,
                    r.y + *offset * (r.h - thumb) / (height - r.h),
                    3.,
                    thumb,
                ),
                self.muted,
            );
        }
    }
    fn panel(&mut self, b: Rect, w: f32, h: f32) -> Rect {
        let w = w.min(b.w - 12.);
        let h = h.min(b.h - 12.);
        let r = rect(b.x + (b.w - w) / 2., b.y + (b.h - h) / 2., w, h);
        self.p.shadow(r, 10., self.dark);
        self.p.frame(r, 10., self.win, self.line);
        r.inset(16.)
    }
}
fn host_matches(host: &Value, needle: &str, down: bool) -> bool {
    !(down && host["available"] == true)
        && (needle.is_empty()
            || text(host, "name").to_lowercase().contains(needle)
            || list(host, "domains").iter().any(|d| {
                d.as_str()
                    .is_some_and(|s| s.to_lowercase().contains(needle))
            }))
}
fn limits(host: &Value) -> String {
    let compact = |v: &Value| bytes(v).replace(".0 ", " ");
    let mut parts = vec![];
    for (used, limit, unit) in [
        ("dailyLinksUsed", "dailyLinkLimit", " links"),
        ("dailyBandwidthUsed", "dailyBandwidthLimit", "/day"),
    ] {
        let format = |v: &Value| {
            if unit == "/day" {
                compact(v)
            } else {
                v.to_string()
            }
        };
        let max = host[limit].as_u64().filter(|n| *n > 0);
        match (host[used].as_u64(), max) {
            (Some(0), Some(_)) if unit == "/day" => {
                parts.push(format!("{}{unit}", format(&host[limit])))
            }
            (Some(_), Some(_)) => parts.push(format!(
                "{}/{}{unit}",
                format(&host[used]),
                format(&host[limit])
            )),
            (None, Some(_)) => parts.push(format!("{}{unit}", format(&host[limit]))),
            (Some(_), None) => parts.push(format!(
                "{}{} used today",
                format(&host[used]),
                if unit == "/day" { "" } else { unit }
            )),
            _ => {}
        }
    }
    if host["perLinkSizeLimit"].as_u64().unwrap_or(0) > 0 {
        parts.push(format!("up to {}/file", compact(&host["perLinkSizeLimit"])))
    }
    parts.join(" · ")
}
fn added(s: &str) -> String {
    let months = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let month = s
        .get(5..7)
        .and_then(|v| v.parse::<usize>().ok())
        .and_then(|m| months.get(m.checked_sub(1)?));
    match (month, s.get(8..10), s.get(..4)) {
        (Some(month), Some(day), Some(year)) => format!("{month} {day} {year}"),
        _ => s.to_owned(),
    }
}

impl Provider {
    pub fn draw(
        &mut self,
        p: &mut Painter<'_>,
        bounds: Rect,
        dark: bool,
        hit: &mut dyn FnMut(Rect, &str),
    ) {
        self.table_bar.page = 0.;
        self.tree_bar.page = 0.;
        self.modal_bar.page = 0.;
        if !self.visible() || bounds.w < 80. || bounds.h < 80. {
            self.table_bar.bar.clear();
            self.tree_bar.bar.clear();
            self.modal_bar.bar.clear();
            return;
        }
        let color = |d: u32, l: u32| {
            let [_, r, g, b] = if dark { d } else { l }.to_be_bytes();
            [r, g, b]
        };
        let clip = p.clip(bounds);
        let mut c = Canvas {
            p,
            hit,
            dark,
            win: color(0x202020, 0xf5f5f5),
            page: color(0x181818, 0xffffff),
            card: color(0x303030, 0xffffff),
            line: color(0x414141, 0xdcdcdc),
            ink: color(0xe6e6e6, 0x1b1b1b),
            muted: color(0xaaaaaa, 0x5c5c5c),
            accent: color(0x60cdff, 0x005fb8),
            sel: color(0x333a48, 0xdce7f6),
            err: color(0xff9999, 0xb51d2b),
            ok: color(0x72dd96, 0x137445),
            warn: color(0xf8c46c, 0x885510),
        };
        for field in &mut self.fields {
            field.area = None
        }
        self.tree_rect = None;
        self.header = None;
        self.grips.clear();
        self.row_hits.clear();
        self.menu_rect = None;
        self.caret = None;
        if self.waiting.is_some() {
            self.draw_waiting(&mut c, bounds);
        } else if self.page && self.modal() {
            let mut back = Canvas {
                p: c.p,
                hit: &mut |_, _| {},
                ..c
            };
            self.draw_page(
                &mut back,
                if self.hosters {
                    self.workspace.unwrap_or(bounds)
                } else {
                    bounds
                },
            );
        } else if self.page {
            self.workspace = Some(bounds);
            self.draw_page(&mut c, bounds)
        }
        if self.columns {
            let r = c.panel(bounds, 360., 351.);
            c.title(rect(r.x, r.y, r.w, 25.), "TorBox columns", 17.);
            for (i, name) in HEADINGS.iter().enumerate() {
                let y = r.y + 34. + i as f32 * 35.;
                let on = self.table.visible(i);
                c.button(
                    rect(r.x, y, r.w - 118., 28.),
                    &format!("column:{i}"),
                    &format!("{} {name}", if on { "☑" } else { "☐" }),
                    i != 0,
                    on,
                );
                c.button(
                    rect(r.right() - 110., y, 110., 28.),
                    &format!("reset:{i}"),
                    "Reset width",
                    true,
                    false,
                );
            }
            c.button(
                rect(r.right() - 88., r.bottom() - 30., 88., 30.),
                "cancel",
                "Done",
                true,
                true,
            );
        } else if self.hosters {
            // The shell already dimmed everything except the catalog repainted above.
            if self.page {
                c.p.fill_a(
                    self.workspace.unwrap_or(bounds),
                    [0; 3],
                    if dark { 0.54 } else { 0.28 },
                );
            }
            self.draw_hosts(&mut c, bounds)
        } else if let Some((x, y)) = self.menu
            && let Some(row) = self.row()
        {
            let job = self.job(&row.item);
            let mut actions = vec![
                ("choose", "Choose files and download…", true),
                ("download", "Download all", !failed(&row.item)),
            ];
            if job.is_some_and(on_list) {
                actions.push(("show", "Show in download list", true))
            }
            if job.is_some_and(checkable) {
                actions.push(("check", "Check now", true))
            }
            actions.extend([
                ("copy", "Copy name", true),
                ("refresh", "Refresh list", true),
                ("delete", "Delete from TorBox…", self.can_delete()),
                ("cancel", "Cancel", true),
            ]);
            let h = actions.len() as f32 * 29. + 10.;
            let menu = rect(
                x.min(bounds.right() - 230.).max(bounds.x),
                y.min(bounds.bottom() - h).max(bounds.y),
                230.,
                h,
            );
            self.menu_rect = Some(menu);
            let mut pal = if c.dark {
                mdshared_ui::theme::DARK
            } else {
                mdshared_ui::theme::LIGHT
            };
            pal.popup = c.card;
            pal.popup_line = c.line;
            crate::overlay::MenuSurface::default().draw(c.p, menu, &pal, None);
            for (i, (cmd, label, enabled)) in actions.iter().enumerate() {
                let r = rect(menu.x + 6., menu.y + 5. + i as f32 * 29., 218., 29.);
                c.label(
                    r.inset(6.),
                    label,
                    if !enabled {
                        c.muted
                    } else if *cmd == "delete" {
                        c.err
                    } else {
                        c.ink
                    },
                );
                if *enabled {
                    (c.hit)(r, &format!("provider.{cmd}"))
                }
            }
        } else if self.folder_menu {
            let r = c.panel(
                bounds,
                500.,
                (self.folders.len() as f32 * 33. + 80.).min(400.),
            );
            c.title(rect(r.x, r.y, r.w - 40., 28.), "Destination folder", 16.);
            c.button(
                rect(r.right() - 28., r.y, 28., 28.),
                "cancel",
                "×",
                true,
                false,
            );
            let view = rect(r.x, r.y + 37., r.w, r.h - 37.);
            c.scroll_bar(
                &mut self.modal_bar,
                view,
                &mut self.folder_scroll,
                self.folders.len() as f32 * 33.,
            );
            let clip = c.p.clip(view);
            for (i, path) in self.folders.iter().enumerate() {
                let y = view.y + i as f32 * 33. - self.folder_scroll;
                if y + 30. <= view.y || y >= view.bottom() {
                    continue;
                }
                let pad = if self.modal_bar.page > 0. { 12. } else { 6. };
                let row = rect(view.x, y, view.w - pad, 30.);
                if self.destination() == path {
                    c.p.rbox(row, 5., c.sel)
                }
                c.label(row.inset(6.), path, c.ink);
                let top = y.max(view.y);
                (c.hit)(
                    rect(row.x, top, row.w, row.bottom().min(view.bottom()) - top),
                    &format!("provider.pick:{i}"),
                );
            }
            c.p.restore(clip);
        } else if self.confirm.is_some() {
            let r = c.panel(bounds, 470., 176.);
            c.title(rect(r.x, r.y, r.w, 24.), "Delete from TorBox?", 17.);
            c.label(
                rect(r.x, r.y + 32., r.w, 22.),
                self.row().map_or("", Row::name),
                c.ink,
            );
            c.label(
                rect(r.x, r.y + 57., r.w, 22.),
                "This cannot be undone. Files already on this computer are kept.",
                c.muted,
            );
            c.button(
                rect(r.right() - 224., r.bottom() - 30., 132., 30.),
                "confirm",
                "Delete from TorBox",
                true,
                false,
            );
            c.button(
                rect(r.right() - 84., r.bottom() - 30., 84., 30.),
                "cancel",
                "Cancel",
                true,
                true,
            );
        }
        if self.modal() || self.table_bar.page == 0. {
            self.table_bar.bar.clear();
        }
        if self.modal() || self.tree_bar.page == 0. {
            self.tree_bar.bar.clear();
        }
        if self.modal_bar.page == 0. {
            self.modal_bar.bar.clear();
        }
        if let Some(i) = self.focus {
            let theme = if dark { DARK } else { LIGHT };
            self.fields[i].input.draw_menu(c.p, &theme, bounds);
        }
        c.p.restore(clip);
    }
    fn draw_waiting(&mut self, c: &mut Canvas<'_, '_>, bounds: Rect) {
        let Some(w) = &mut self.waiting else { return };
        let free = self.pending.is_empty();
        let menu = w.mode.is_empty();
        let choose = w.mode == "choose";
        let actions: Vec<_> = waiting::ACTIONS
            .iter()
            .copied()
            .filter(|(id, _)| w.offers(id))
            .collect();
        let (width, height) = match w.mode {
            "" => (390., 136. + actions.len() as f32 * 34.),
            "choose" => (650., 530.),
            "password" => (490., 258.),
            "done" => (540., 180. + w.errors.len().min(8) as f32 * 24.),
            _ => (510., 202.),
        };
        let r = c.panel(bounds, width, height);
        let y = r.bottom() - 30.;
        let title = match w.mode {
            "" => "TorBox",
            "password" => "Enter the link’s password",
            "remove" => "Remove from the download list?",
            "dequeue" => "Remove from the TorBox queue?",
            "erase" => "Delete permanently from TorBox?",
            "done" => "Some requests failed",
            _ => waiting::ACTIONS
                .iter()
                .find(|(id, _)| *id == w.mode)
                .map_or("TorBox", |(_, s)| *s),
        };
        c.title(rect(r.x, r.y, r.w, 24.), title, 17.);
        c.label(rect(r.x, r.y + 27., r.w, 23.), &w.name(), c.ink);
        let top = r.y + 56.;
        if !free {
            c.label(
                rect(r.x, top, r.w, 25.),
                if self.pending == "remote.files" {
                    "Getting files from TorBox…"
                } else {
                    "Waiting for the Host…"
                },
                c.muted,
            );
        } else if menu {
            for (i, (id, label)) in actions.iter().enumerate() {
                c.button(
                    rect(r.x, top + i as f32 * 34., r.w, 29.),
                    id,
                    label,
                    true,
                    false,
                );
            }
        } else if w.confirming() {
            let (warning, button) = match w.mode {
                "remove" => (
                    "Only the list entry is removed. TorBox keeps the item and its queue entry.",
                    "Remove from list",
                ),
                "dequeue" => (
                    "Remove from TorBox’s queue and this list. Other items are kept.",
                    "Remove from queue",
                ),
                _ => (
                    "This cannot be undone. Already downloaded files are kept.",
                    "Delete from TorBox",
                ),
            };
            c.label(rect(r.x, top, r.w, 25.), warning, c.muted);
            c.button(
                rect(r.right() - 254., y, 158., 30.),
                &format!("confirm-{}", w.mode),
                button,
                true,
                false,
            );
        } else if w.mode == "done" {
            let clip = c.p.clip(rect(r.x, top, r.w, y - top - 6.));
            c.scroll_bar(
                &mut self.modal_bar,
                rect(r.x, top, r.w, y - top - 6.),
                &mut w.tree.scroll,
                w.errors.len() as f32 * 24.,
            );
            for (i, error) in w.errors.iter().enumerate() {
                c.label(
                    rect(r.x, top + i as f32 * 24. - w.tree.scroll, r.w - 8., 24.),
                    error,
                    c.err,
                );
            }
            c.p.restore(clip);
        } else if let Some(job) = w.current(&self.jobs) {
            if w.mode == "password" {
                let field = &mut self.fields[PASSWORD];
                self.caret = Some(c.editor(
                    rect(r.x, top, r.w, 32.),
                    field,
                    "provider.password",
                    "Source site password",
                    true,
                ));
                if job["hasArchivePassword"] != true {
                    c.button(
                        rect(r.x, top + 40., 252., 28.),
                        "archives",
                        if w.archives {
                            "☑ Use for this item’s archives too"
                        } else {
                            "☐ Use for this item’s archives too"
                        },
                        true,
                        w.archives,
                    );
                }
                c.button(
                    rect(r.right() - 268., y, 172., 30.),
                    "submit",
                    "Retry with this password",
                    !field.field.text().is_empty(),
                    true,
                );
            } else if choose && w.ready {
                let early = job["state"] != "awaitingSelection";
                let count = w.tree.chosen().len();
                c.button(
                    rect(r.x, top, 80., 26.),
                    "all",
                    "Select all",
                    w.tree.selectable > 0,
                    false,
                );
                c.button(
                    rect(r.x + 86., top, 84., 26.),
                    "none",
                    "Select none",
                    w.tree.selectable > 0,
                    false,
                );
                c.label(
                    rect(r.x + 180., top, r.w - 270., 26.),
                    &format!(
                        "{count}/{} files · {}",
                        w.tree.selectable,
                        selected_bytes(&w.tree)
                    ),
                    c.muted,
                );
                c.button(
                    rect(r.right() - 82., top, 82., 26.),
                    "reload",
                    "Refresh",
                    true,
                    false,
                );
                let tree = rect(r.x, top + 36., r.w, y - top - 72.);
                c.p.frame(tree, 6., c.page, c.line);
                self.tree_rect = Some(tree.inset(5.));
                draw_tree(c, tree.inset(5.), &mut w.tree, &mut self.modal_bar, true);
                c.button(
                    rect(r.x, y, 175., 30.),
                    "download",
                    if early {
                        "Download all when ready"
                    } else {
                        "Download all files"
                    },
                    early || w.tree.selectable > 0,
                    false,
                );
                c.button(
                    rect(r.right() - 231., y, 135., 30.),
                    "selected",
                    "Download selected",
                    count > 0,
                    true,
                );
            }
            c.label(rect(r.x, y - 30., r.w, 24.), &self.notice, c.err);
        } else {
            c.label(
                rect(r.x, top, r.w, 25.),
                "This row changed. Reopen it from the list.",
                c.muted,
            );
        }
        if free && w.can_continue() && (!self.notice.is_empty() || w.current(&self.jobs).is_none())
        {
            c.button(
                rect(r.right() - 327., y, 88., 30.),
                "continue",
                "Continue",
                true,
                false,
            );
        }
        c.button(
            rect(r.right() - 88., y, 88., 30.),
            "cancel",
            if !free || w.mode == "done" {
                "Close"
            } else {
                "Cancel"
            },
            true,
            w.confirming(),
        );
    }
    fn up(&self) -> usize {
        self.hosts.iter().filter(|h| h["available"] == true).count()
    }
    fn draw_hosts(&mut self, c: &mut Canvas<'_, '_>, b: Rect) {
        let w = 700f32.min(b.w - 12.);
        let h = 519f32.min(b.h - 12.);
        let panel = rect(
            b.x + ((b.w - w) / 2.).round(),
            b.y + ((b.h - h) / 2.).round(),
            w,
            h,
        );
        let r = rect(panel.x + 19., panel.y, w - 38., h);
        let footer = r.bottom() - 56.;
        let edge = c.line;
        if c.dark {
            c.win = [44; 3];
            c.card = [41; 3];
            c.page = [29; 3];
            c.line = [56; 3];
        }
        c.p.shadow(panel, 10., c.dark);
        c.p.frame(panel, 10., c.win, edge);
        let clip = c.p.clip(rect(panel.x, footer, w, 56.));
        c.p.frame(panel, 10., if c.dark { [38; 3] } else { c.win }, edge);
        c.p.restore(clip);
        for y in [panel.y + 55., footer] {
            c.p.fill(rect(panel.x + 1., y, w - 2., 1.), c.line);
        }
        c.title(
            rect(r.x, r.y, r.w - 32., 56.),
            &format!("TorBox Hosters ({} of {} up)", self.up(), self.hosts.len()),
            16.,
        );
        let close = rect(r.right() - 30., r.y + 13., 30., 30.);
        c.p.text_center(Ui, 19., close, "×", c.ink);
        (c.hit)(close, "provider.close");
        let caret = c.editor(
            rect(r.x, r.y + 72., r.w - 160., 30.),
            &mut self.fields[SEARCH],
            "provider.search",
            "Search hosts…",
            self.focus == Some(SEARCH),
        );
        if self.focus == Some(SEARCH) {
            self.caret = Some(caret)
        }
        let down = rect(r.right() - 152., r.y + 72., 90., 30.);
        let check = rect(down.x + 4., down.y + 8., 13., 13.);
        if self.down {
            c.p.rbox(check, 2., c.accent);
            c.p.text_center(Semibold, 12., check, "✓", c.page);
        } else {
            c.p.frame(check, 2., [255; 3], [145; 3]);
        }
        c.p.text(Ui, 13., down.x + 27., down.cy(), "Down only", c.ink, 63.);
        (c.hit)(down, "provider.down");
        c.button(
            rect(r.right() - 58., r.y + 74., 58., 26.),
            "reload",
            "Reload",
            self.pending.is_empty() && !self.unsupported,
            false,
        );
        let view = rect(r.x, r.y + 114., r.w, r.h - 186.);
        let query = self.fields[SEARCH].field.text().trim().to_lowercase();
        let hosts: Vec<_> = self
            .hosts
            .iter()
            .filter(|h| host_matches(h, &query, self.down))
            .collect();
        let height = |h: &Value| if text(h, "note").is_empty() { 57. } else { 75. };
        c.scroll_bar(
            &mut self.modal_bar,
            rect(view.x, view.y, view.w + 10., view.h),
            &mut self.hosts_scroll,
            hosts.iter().map(|h| height(h)).sum::<f32>()
                + 12. * hosts.len().saturating_sub(1) as f32,
        );
        let clip = c.p.clip(view);
        let mut y = view.y - self.hosts_scroll;
        if hosts.is_empty() && self.pending.is_empty() {
            c.label(
                view,
                if self.hosts.is_empty() {
                    "No hosts listed."
                } else {
                    "No host matches."
                },
                c.muted,
            )
        }
        for host in hosts {
            if y >= view.bottom() {
                break;
            }
            let h = height(host);
            if y + h > view.y {
                let row = rect(view.x, y, view.w, h);
                c.p.frame(row, 8., c.card, c.line);
                c.title(
                    rect(row.x + 12., y + 11., row.w - 80., 20.),
                    text(host, "name"),
                    13.,
                );
                c.label(
                    rect(row.x + 12., y + 29., row.w - 80., 17.),
                    &limits(host),
                    c.muted,
                );
                if !text(host, "note").is_empty() {
                    c.label(
                        rect(row.x + 12., y + 48., row.w - 24., 18.),
                        text(host, "note"),
                        c.muted,
                    )
                }
                let up = host["available"] == true;
                let width = if up { 32. } else { 46. };
                let badge = rect(row.right() - 12. - width, row.cy() - 10.5, width, 21.);
                let ink = if up { c.ok } else { c.err };
                c.p.frame(badge, 10.5, c.card, ink);
                c.p.text_center(Ui, 11., badge, if up { "Up" } else { "Down" }, ink);
            }
            y += h + 12.;
        }
        c.p.restore(clip);
        c.label(
            rect(r.x, footer + 13., r.w - 68., 30.),
            if self.pending == "remote.account.get" {
                "Checking account…"
            } else if self.pending == "remote.hosters" {
                "Reading the host list…"
            } else {
                &self.host_note
            },
            c.muted,
        );
        c.button(
            rect(r.right() - 58., footer + 13., 58., 30.),
            "close",
            "Close",
            true,
            false,
        )
    }
    fn draw_page(&mut self, c: &mut Canvas<'_, '_>, b: Rect) {
        if c.dark {
            c.line = [56; 3];
            c.card = [41; 3];
        }
        c.p.fill(b, c.win);
        let x = b.x + 14.;
        let y = b.y + 10.;
        let right = b.right() - 14.;
        let w = right - x;
        let free = self.pending.is_empty() && !self.unsupported;
        let narrow = w < 690.;
        let controls_y = y + if narrow { 46. } else { 8. };
        let tabs_y = controls_y + 35.;
        c.title(rect(x, y + 2., w, 22.), "☁ My TorBox", 16.);
        let plan = text(&self.account, "plan");
        let total: usize = self.pages.iter().map(|p| p.rows.len()).sum();
        let unit = if total == 1 { "item" } else { "items" };
        let mut summary = format!("{total} {unit} so far");
        if !plan.is_empty() {
            summary.push_str(&format!(" · {plan} plan"));
        }
        c.label(
            rect(x, y + 22., if narrow { w } else { w - 506. }, 17.),
            &summary,
            c.muted,
        );
        let query_w = 200f32.min(w - 307.);
        let caret = c.editor(
            rect(right - 300. - query_w, controls_y, query_w, 26.),
            &mut self.fields[QUERY],
            "provider.query",
            "Filter My TorBox…",
            self.focus == Some(QUERY),
        );
        if self.focus == Some(QUERY) {
            self.caret = Some(caret)
        }
        c.button(
            rect(right - 290., controls_y, 75., 26.),
            "refresh",
            "↻ Refresh",
            free,
            false,
        );
        c.button(
            rect(right - 205., controls_y, 79., 26.),
            "check",
            "Check now",
            free && self.jobs.iter().any(checkable),
            false,
        );
        let host_label = if self.hosts.is_empty() {
            "Hosters".into()
        } else {
            format!("Hosters ({}/{})", self.up(), self.hosts.len())
        };
        c.button(
            rect(right - 116., controls_y, 116., 26.),
            "hosters",
            &host_label,
            free && self.capable("hosterList"),
            false,
        );
        let mut left = x;
        for (i, tab) in TABS.iter().enumerate() {
            if !self.available(i) {
                continue;
            }
            let page = &self.pages[i];
            let label = if page.loaded {
                format!(
                    "{tab} ({}{})",
                    page.rows.len(),
                    if page.more { "+" } else { "" }
                )
            } else {
                tab.to_string()
            };
            let face = if i == self.tab { Semibold } else { Ui };
            let width =
                c.p.measure(face, 12., &label)
                    .ceil()
                    .min((w - 215.).max(90.) * [0.29, 0.46, 0.25][i]);
            let r = rect(left, tabs_y, width, 30.);
            c.p.text_center(
                face,
                12.,
                r,
                &label,
                if i == self.tab { c.ink } else { c.muted },
            );
            if i == self.tab {
                c.p.fill(rect(left, tabs_y + 30., width, 1.), c.accent)
            }
            if free {
                (c.hit)(r, &format!("provider.tab:{i}"))
            }
            left += width + 14.;
        }
        let mut left = right - 181.;
        for (i, label) in ["All", "Cached", "On list"].iter().enumerate() {
            let r = rect(left, tabs_y + 2., [38., 63., 56.][i], 25.);
            let on = self.filter == i;
            c.p.frame(
                r,
                12.5,
                if on { c.sel } else { c.win },
                if on { c.accent } else { c.line },
            );
            c.p.text_center(
                if on { Semibold } else { Ui },
                12.,
                r,
                label,
                if on { c.ink } else { c.muted },
            );
            if free {
                (c.hit)(r, &format!("provider.filter:{i}"));
            }
            left = r.right() + 12.;
        }
        c.p.fill(rect(b.x, tabs_y + 31., b.w, 1.), c.line);
        let y = tabs_y + 42.;
        let note = match self.pending {
            "remote.account.get" => "Checking account…",
            "remote.item.get" => "Asking TorBox…",
            "remote.deleteRemote" => "Deleting from TorBox…",
            "remote.add" | "remote.select" => "Sending your choice…",
            "remote.checkNow" => "Checking TorBox…",
            "host.pickFolder" => "Choosing folder…",
            _ if self.notice.is_empty() => self.target_note(),
            _ => &self.notice,
        };
        let h = b.bottom() - y - if note.is_empty() { 10. } else { 34. };
        if !note.is_empty() {
            c.label(rect(x, b.bottom() - 30., w, 25.), note, c.ink)
        }
        if self.detail_hidden {
            self.table(c, rect(x, y, w, h), free);
            return;
        }
        let detail = 360f32.min(w * 0.54).max(268.);
        let table = rect(x, y, w - detail - 12., h);
        self.table(c, table, free);
        self.detail(c, rect(right - detail, y, detail, h), free)
    }
    fn table(&mut self, c: &mut Canvas<'_, '_>, r: Rect, free: bool) {
        c.p.frame(r, 8., c.page, c.line);
        let clip = c.p.clip(rect(r.x, r.y, r.w, 29.));
        c.p.frame(r, 8., c.win, c.line);
        c.p.restore(clip);
        let widths = self.table.widths(r.w);
        self.header = Some(rect(r.x, r.y, r.w, 29.));
        if self.header_focus.is_some_and(|i| widths[i] == 0.) {
            self.header_focus = widths.iter().position(|&w| w > 0.);
        }
        let mut x = r.x + 1.;
        for (i, name) in HEADINGS.iter().enumerate() {
            if widths[i] == 0. {
                continue;
            }
            let width = widths[i] + if i == 0 && widths[6] > 0. { 9. } else { 0. };
            let header = rect(x, r.y + 1., width.min(r.right() - x - 1.), 28.);
            let arrow = match self.table.sort {
                Some((k, d)) if k == i => {
                    if d {
                        " ↓"
                    } else {
                        " ↑"
                    }
                }
                _ => "",
            };
            let tool = if i == 0 { 26. } else { 0. };
            if i == 0 {
                c.button(
                    rect(header.right() - 28., r.y + 4., 22., 21.),
                    "columns",
                    "☷",
                    free,
                    false,
                );
            }
            let sort = rect(x, header.y, header.w - tool - 4., header.h);
            if free && !self.modal() && self.header_focus == Some(i) && crate::feedback::keyboard()
            {
                c.p.frame(
                    rect(x + 1., sort.y + 1., sort.w - 2., sort.h - 2.),
                    4.,
                    c.sel,
                    c.accent,
                );
            }
            let label = format!("{name}{arrow}");
            let clip = c.p.clip(sort);
            if matches!(i, 3 | 4) {
                c.p.text_right(
                    Semibold,
                    12.,
                    header.right() - 8.,
                    header.cy(),
                    &label,
                    c.muted,
                );
            } else {
                c.p.text(
                    Semibold,
                    12.,
                    x + 8.,
                    header.cy(),
                    &label,
                    c.muted,
                    sort.w - 8.,
                );
            }
            c.p.restore(clip);
            if free {
                self.grips
                    .push((rect(header.right() - 4., header.y, 8., header.h), i));
                (c.hit)(sort, &format!("provider.sort:{i}"))
            }
            x = header.right();
        }
        c.p.fill(rect(r.x + 1., r.y + 29., r.w - 2., 1.), c.line);
        let rows = self.visible_rows();
        let view = rect(
            r.x + 1.,
            r.y + 30.,
            r.w - 2.,
            r.h - 32. - if self.current().more { 41. } else { 0. },
        );
        let step = if widths[2] == 0. && self.table.visible(2) {
            46.
        } else {
            31.
        };
        let page = &mut self.pages[self.tab];
        if std::mem::take(&mut page.reveal)
            && let Some(index) = page.selected
            && let Some(position) = rows.iter().position(|i| *i == index)
        {
            let y = position as f32 * step;
            if y < page.scroll || y + step > page.scroll + view.h {
                page.scroll = (y - (view.h - step) / 2.).max(0.);
            }
        }
        c.scroll_bar(
            &mut self.table_bar,
            view,
            &mut self.pages[self.tab].scroll,
            rows.len() as f32 * step,
        );
        let page = &self.pages[self.tab];
        let today = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .map(|t| (t.as_secs() / 86400) as i64);
        let scroll_pad = if rows.len() as f32 * step > view.h {
            12.
        } else {
            0.
        };
        let clip = c.p.clip(view);
        if rows.is_empty() {
            let empty = if !page.rows.is_empty() {
                "No matching items."
            } else if page.loaded {
                "No items in this category."
            } else if self.pending == "remote.item.get" {
                "Loading…"
            } else {
                "Select Refresh to try again."
            };
            c.p.text_center(Ui, 12., view, empty, c.muted);
        }
        for (n, &i) in rows.iter().enumerate().skip((page.scroll / step) as usize) {
            let y = view.y + n as f32 * step - page.scroll;
            if y >= view.bottom() {
                break;
            }
            let row = &page.rows[i];
            let item = &row.item;
            let job = self.job(item);
            let progress = job.and_then(|j| self.local.progress(j));
            let state = progress
                .as_ref()
                .map_or_else(|| status(item, job), |p| p.status.as_str());
            let tone = if failed(item) || progress.as_ref().is_some_and(|p| p.failed) {
                c.err
            } else if progress.as_ref().is_some_and(|p| p.completed) {
                c.ok
            } else if job.is_some_and(on_list) && state != "Cached on TorBox" {
                c.accent
            } else if item["stage"] == "ready" {
                c.muted
            } else {
                c.warn
            };
            let area = rect(view.x, y, view.w - scroll_pad, step);
            if page.selected == Some(i) {
                c.p.fill(area, c.sel)
            }
            c.p.fill_a(rect(area.x, area.bottom() - 1., area.w, 1.), [128; 3], 0.07);
            let mut x = area.x + 8.;
            let line = if step > 31. { 23. } else { step };
            let label = progress.as_ref().map_or("On list", |p| p.tag.as_str());
            let tag = if !job.is_some_and(on_list) {
                0.
            } else if label == "On list" {
                49.
            } else {
                90.
            };
            c.label(rect(x, y, widths[0] - 10. - tag, line), row.name(), c.ink);
            let mut badge = None;
            if tag > 0. {
                let name_width =
                    c.p.measure(Ui, 12., row.name())
                        .min((widths[0] - tag - 10.).max(0.));
                let chip = rect(x + name_width + 4., y + (line - 17.) / 2., tag - 4., 17.);
                if free
                    && chip.y >= view.y
                    && chip.bottom() <= view.bottom()
                    && let Some(id) = job.map(|j| text(j, "id")).filter(|id| !id.is_empty())
                {
                    badge = Some((chip, format!("provider.show:{id}")));
                }
                c.chip(
                    chip,
                    label,
                    if progress.is_some() { tone } else { c.accent },
                )
            }
            if step > 31. {
                c.label(rect(x, y + 21., area.w - 8., 21.), state, tone)
            }
            x += widths[0] + if widths[6] > 0. { 9. } else { 0. };
            let size = bytes(&item["size"]);
            let created = added(text(item, "createdAt"));
            let expiry = text(item, "expiresAt");
            let expires = match (crate::list::timestamp(expiry), today) {
                (Some(t), Some(day)) => format!("{} d", (t / 86400.).floor() as i64 - day),
                _ => expiry.to_owned(),
            };
            let files = item["fileCount"]
                .as_u64()
                .map(|n| n.to_string())
                .unwrap_or_default();
            for (k, value) in [
                ["Torrent", "Web", "Usenet"][self.tab],
                state,
                &size,
                &files,
                &created,
                &expires,
            ]
            .iter()
            .enumerate()
            {
                let width = widths[k + 1];
                if width > 0. {
                    if matches!(k, 2 | 3) {
                        let clip = c.p.clip(rect(x - 6., y, width, step));
                        c.p.text_right(
                            Ui,
                            12.,
                            x + width - 16.,
                            y + step / 2.,
                            value,
                            if k == 2 { c.ink } else { c.muted },
                        );
                        c.p.restore(clip);
                    } else {
                        c.label(
                            rect(x, y, width - 10., step),
                            value,
                            if k == 1 { tone } else { c.muted },
                        );
                    }
                    x += width
                }
            }
            if free {
                self.row_hits.push((
                    rect(
                        area.x,
                        y.max(view.y),
                        area.w,
                        area.bottom().min(view.bottom()) - y.max(view.y),
                    ),
                    i,
                ));
                let row = self.row_hits.last().unwrap().0;
                let select = format!("provider.row:{i}");
                if let Some((chip, show)) = badge.filter(|(r, _)| r.right() < row.right()) {
                    (c.hit)(rect(row.x, row.y, chip.x - row.x, row.h), &select);
                    (c.hit)(rect(chip.x, row.y, chip.w, row.h), &show);
                    (c.hit)(
                        rect(chip.right(), row.y, row.right() - chip.right(), row.h),
                        &select,
                    );
                } else {
                    (c.hit)(row, &select);
                }
            }
        }
        c.p.restore(clip);
        if page.more {
            c.p.fill(rect(r.x + 1., r.bottom() - 42., r.w - 2., 1.), c.line);
            let width = (r.w - 8.).min(134.);
            c.button(
                rect(r.x + (r.w - width) / 2., r.bottom() - 34., width, 26.),
                "more",
                &format!("Load more ({} shown)", rows.len()),
                free,
                false,
            )
        }
    }
    fn detail(&mut self, c: &mut Canvas<'_, '_>, r: Rect, free: bool) {
        let Some(row) = self.row() else {
            c.label(r, "Select an item to see its files.", c.muted);
            return;
        };
        let job = self.job(&row.item);
        let progress = job.and_then(|j| self.local.progress(j));
        let state = progress
            .as_ref()
            .map_or_else(|| status(&row.item, job), |p| p.status.as_str());
        let can = free && !failed(&row.item);
        let chosen = row.tree.chosen().len();
        let selectable = free && row.tree.selectable > 0;
        let badge_w = (c.p.measure(Ui, 11., state).ceil() + 18.).min(r.w * 0.5);
        let badge = rect(r.right() - badge_w, r.y, badge_w, 21.);
        c.title(rect(r.x, r.y, r.w - badge_w - 8., 21.), row.name(), 13.);
        if state == "Cached on TorBox" {
            c.p.rbox(
                badge,
                10.5,
                if c.dark {
                    [74, 163, 240]
                } else {
                    [31, 111, 197]
                },
            );
            c.p.text_center(
                Ui,
                11.,
                badge,
                state,
                if c.dark { [11, 26, 36] } else { [255; 3] },
            );
        } else {
            c.chip(
                badge,
                state,
                if failed(&row.item) || progress.as_ref().is_some_and(|p| p.failed) {
                    c.err
                } else if progress.as_ref().is_some_and(|p| p.completed) {
                    c.ok
                } else {
                    c.accent
                },
            );
        }
        c.button(
            rect(r.x, r.y + 30., 69., 26.),
            "all",
            "Select all",
            selectable,
            false,
        );
        c.button(
            rect(r.x + 77., r.y + 30., 83., 26.),
            "none",
            "Select none",
            selectable,
            false,
        );
        let selection = format!(
            "{chosen}/{} files · {}",
            row.tree.selectable,
            selected_bytes(&row.tree)
        );
        let summary = match (row.item["fileCount"].as_u64(), row.item["size"].as_u64()) {
            (Some(1), Some(_)) => format!("1 file · {}", bytes(&row.item["size"])),
            (Some(count), Some(_)) => format!("{count} files · {}", bytes(&row.item["size"])),
            _ => selection.clone(),
        };
        c.label(
            rect(r.x + 168., r.y + 30., r.w - 168., 26.),
            &summary,
            c.muted,
        );
        let problem = if failed(&row.item) {
            text(&row.item, "error")
        } else {
            job.map_or("", |j| text(j, "failureMessage"))
        };
        let top = if !problem.is_empty() {
            c.label(rect(r.x, r.y + 60., r.w, 21.), problem, c.err);
            89.
        } else if let Some(progress) = progress {
            c.label(
                rect(r.x, r.y + 60., r.w, 21.),
                &format!("{} · {}", progress.tag, progress.status),
                if progress.failed { c.err } else { c.muted },
            );
            89.
        } else {
            65.
        };
        let footer = r.bottom() - 120.;
        let tree = rect(r.x, r.y + top, r.w, footer - r.y - top - 9.);
        c.p.frame(tree, 8., c.page, c.line);
        if row.tree.nodes.is_empty() {
            let message = if failed(&row.item) {
                "This item failed on TorBox."
            } else if row.item["stage"] == "ready" {
                "TorBox lists no files for this item."
            } else {
                "Files pending. Download all starts when ready."
            };
            c.label(tree.inset(10.), message, c.muted)
        }
        let locked = self.locked().is_some();
        let field = rect(r.x, footer, r.w - 118., 26.);
        if locked {
            c.p.frame(field, 4., c.page, c.line);
            c.label(field.inset(5.), self.destination(), c.muted)
        } else {
            let caret = c.editor(
                field,
                &mut self.fields[DEST],
                "provider.destination",
                "Default folder",
                self.focus == Some(DEST),
            );
            if self.focus == Some(DEST) {
                self.caret = Some(caret)
            }
        }
        c.button(
            rect(field.right() + 8., footer, 72., 26.),
            "browse",
            "Browse…",
            free && !locked && !self.server,
            false,
        );
        let cycle = !locked && !self.folders.is_empty();
        c.button(
            rect(r.right() - 30., footer, 30., 26.),
            if cycle { "folder" } else { "space" },
            if cycle { "★" } else { "↻" },
            free,
            false,
        );
        let hint = if locked {
            "Already on the list. New files use this folder.".into()
        } else if let Some(s) = self
            .space
            .as_ref()
            .filter(|s| text(s, "path") == self.destination())
        {
            if s["insideContainer"] == true {
                "Inside container: files may be lost on rebuild.".into()
            } else {
                format!(
                    "{} free of {}",
                    bytes(&s["freeBytes"]),
                    bytes(&s["totalBytes"])
                )
            }
        } else if self.destination().is_empty() {
            "Use the Host’s default download folder.".into()
        } else {
            "Destination folder".into()
        };
        let hint_area = rect(r.x, footer + 30., r.w, 26.);
        c.label(hint_area, &hint, c.muted);
        if free && !self.destination().is_empty() {
            (c.hit)(hint_area, "provider.space")
        }
        let y = r.bottom() - 60.;
        if summary != selection {
            c.label(rect(r.x, y + 34., r.w - 150., 26.), &selection, c.muted);
        }
        c.button(
            rect(r.x, y, 138., 26.),
            "selected",
            "↓ Download selected",
            can && chosen > 0,
            true,
        );
        c.button(
            rect(r.x + 146., y, 89., 26.),
            "download",
            "Download all",
            can,
            false,
        );
        c.button(
            rect(r.right() - 142., y + 34., 142., 26.),
            "delete",
            "Delete from TorBox…",
            free && self.can_delete(),
            true,
        );
        self.tree_rect = Some(tree.inset(9.));
        if let Some(i) = self.current().selected {
            draw_tree(
                c,
                tree.inset(9.),
                &mut self.pages[self.tab].rows[i].tree,
                &mut self.tree_bar,
                free,
            )
        }
    }
}
#[test]
fn folded_selection_totals_count_only_checked_safe_leaves() {
    let mut tree = Tree::new(
        &[
            json!({"relativePath":"d/sub/a","fileId":"a","selectable":true,"size":1024}),
            json!({"relativePath":"d/sub/b","fileId":"b","selectable":true,"size":512}),
            json!({"relativePath":"d/sub/c","fileId":"c","selectable":true,"infected":true,"size":999}),
        ],
        None,
    );
    assert_eq!(tree.nodes[4].note, "Infected");
    assert_eq!(selected_bytes(&tree), "1.5 KB");
    tree.action("tick", Some(2));
    tree.action("fold", Some(1));
    assert_eq!(tree.counts(0), (1, 2));
    assert_eq!(tree.counts(1), (1, 2));
    assert_eq!(selected_bytes(&tree), "512 B");
    tree.action("tick", Some(0));
    assert_eq!(tree.chosen(), ["a", "b"]);
    assert_eq!(selected_bytes(&tree), "1.5 KB");
}

fn selected_bytes(tree: &Tree) -> String {
    bytes(&Value::from(
        tree.nodes
            .iter()
            .filter(|n| n.checked)
            .fold(0u64, |sum, n| sum.saturating_add(n.size)),
    ))
}
fn draw_tree(c: &mut Canvas<'_, '_>, r: Rect, tree: &mut Tree, bar: &mut ScrollBar, free: bool) {
    let visible = tree.visible();
    let indent = if tree.nodes.iter().any(|n| n.folder) {
        17.
    } else {
        7.
    };
    c.scroll_bar(bar, r, &mut tree.scroll, visible.len() as f32 * 25.);
    let right = r.right() - if bar.page > 0. { 12. } else { 0. };
    let clip = c.p.clip(r);
    for (line, i) in visible
        .into_iter()
        .enumerate()
        .skip((tree.scroll / 25.) as usize)
    {
        let y = r.y + line as f32 * 25. - tree.scroll;
        if y >= r.bottom() {
            break;
        }
        let n = &tree.nodes[i];
        let x = r.x + 12. * n.depth.min(7) as f32;
        let top = y.max(r.y);
        let h = (y + 25.).min(r.bottom()) - top;
        if n.folder {
            c.title(rect(x, y, 15., 25.), if n.folded { "›" } else { "⌄" }, 14.);
            if free {
                (c.hit)(rect(x, top, 16., h), &format!("provider.fold:{i}"))
            }
        }
        let (chosen, total) = tree.counts(i);
        let mark = rect(x + indent, y + 6., 13., 13.);
        if chosen == 0 {
            c.p.frame(
                mark,
                2.,
                if total > 0 { [255; 3] } else { c.card },
                [145; 3],
            );
        } else {
            c.p.rbox(mark, 2., [0, 117, 255]);
            c.p.text_center(
                Semibold,
                12.,
                mark,
                if chosen == total { "✓" } else { "−" },
                [255; 3],
            );
        }
        let label = if n.note.is_empty() {
            n.name.clone()
        } else {
            format!("{} · {}", n.note, n.name)
        };
        let mut start = x + indent + 23.;
        if right - start > 155. {
            if !crate::file_icons::draw(c.p, &n.name, n.folder, start + 8., y + 12.5) {
                c.p.icon(
                    if n.folder {
                        "M1 4H6L8 6H15V14H1Z"
                    } else {
                        "M3 1H9L13 5V15H3ZM9 1V5H13"
                    },
                    14.,
                    start + 8.,
                    y + 12.5,
                    c.muted,
                );
            }
            start += 20.;
        }
        c.p.text(
            Ui,
            13.,
            start,
            y + 12.5,
            &label,
            if total > 0 { c.ink } else { c.muted },
            (right - start - 71.).max(0.),
        );
        c.p.text_right(
            Ui,
            12.,
            right - 3.,
            y + 12.5,
            &bytes(&Value::from(n.size)),
            c.muted,
        );
        if free && total > 0 {
            (c.hit)(
                rect(mark.x - 1., top, right - mark.x + 1., h),
                &format!("provider.tick:{i}"),
            )
        }
    }
    if let Some(region) = tree.region() {
        c.p.fill_a(region, c.accent, 0.22);
    }
    c.p.restore(clip);
}
#[cfg(test)]
#[test]
fn host_search_checks_aliases_and_down_filter() {
    let h = json!({"name":"Cloud","domains":["Download.example"],"available":true,"dailyLinkLimit":50,"dailyLinksUsed":0,"perLinkSizeLimit":1073741824});
    assert!(host_matches(&h, "download", false));
    assert!(!host_matches(&h, "cloud", true));
    assert_eq!(limits(&h), "0/50 links · up to 1 GB/file");
}
