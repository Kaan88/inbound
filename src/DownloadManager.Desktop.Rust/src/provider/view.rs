use super::*;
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
        let danger = matches!(id, "delete" | "confirm");
        let (fill, ink) = if !enabled {
            (self.win, self.muted)
        } else if active {
            (
                if danger {
                    [181, 34, 47]
                } else {
                    [30, 108, 194]
                },
                [255; 3],
            )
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
        self.p.text_center(Ui, 11.5, r, s, ink);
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
        self.p.frame(
            r,
            4.,
            self.page,
            if focus { self.accent } else { self.line },
        );
        let text = FieldHit {
            area: rect(r.x + 7., r.y, r.w - 14., r.h),
            face: Ui,
            size: 12.,
            scale: self.p.scale,
        };
        e.area = Some(FieldArea::new(r, text));
        let caret = e.field.draw_with_caret(
            self.p,
            text.area,
            Ui,
            12.,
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
    fn scroll_bar(&mut self, r: Rect, offset: &mut f32, height: f32) {
        *offset = offset.clamp(0., (height - r.h).max(0.));
        if height > r.h && r.h > 0. {
            let thumb = (r.h * r.h / height).max(15.).min(r.h);
            self.p.rbox(
                rect(
                    r.right() - 4.,
                    r.y + *offset * (r.h - thumb) / (height - r.h),
                    3.,
                    thumb,
                ),
                1.5,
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
    let mut parts = vec![];
    for (used, limit, unit) in [
        ("dailyLinksUsed", "dailyLinkLimit", " links"),
        ("dailyBandwidthUsed", "dailyBandwidthLimit", "/day"),
    ] {
        let format = |v: &Value| {
            if unit == "/day" {
                bytes(v)
            } else {
                v.to_string()
            }
        };
        let max = host[limit].as_u64().filter(|n| *n > 0);
        match (host[used].as_u64(), max) {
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
        parts.push(format!("up to {}/file", bytes(&host["perLinkSizeLimit"])))
    }
    parts.join(" · ")
}
fn day(s: &str) -> &str {
    s.get(..10).unwrap_or(s)
}

impl Provider {
    pub fn draw(
        &mut self,
        p: &mut Painter<'_>,
        bounds: Rect,
        dark: bool,
        hit: &mut dyn FnMut(Rect, &str),
    ) {
        if !self.visible() || bounds.w < 80. || bounds.h < 80. {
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
        self.row_hits.clear();
        self.menu_rect = None;
        self.caret = None;
        if self.page && self.modal() {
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
        if self.hosters {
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
                ("delete", "Delete from TorBox…", true),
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
            c.p.shadow(menu, 7., c.dark);
            c.p.frame(menu, 7., c.card, c.line);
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
                let row = rect(view.x, y, view.w - 6., 30.);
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
                true,
            );
            c.button(
                rect(r.right() - 84., r.bottom() - 30., 84., 30.),
                "cancel",
                "Cancel",
                true,
                false,
            );
        }
        if let Some(i) = self.focus {
            let theme = if dark { DARK } else { LIGHT };
            self.fields[i].input.draw_menu(c.p, &theme, bounds);
        }
        c.p.restore(clip);
    }
    fn up(&self) -> usize {
        self.hosts.iter().filter(|h| h["available"] == true).count()
    }
    fn draw_hosts(&mut self, c: &mut Canvas<'_, '_>, b: Rect) {
        let r = c.panel(b, 700., 554.);
        c.title(
            rect(r.x, r.y, r.w - 32., 26.),
            &format!("TorBox Hosters ({} of {} up)", self.up(), self.hosts.len()),
            17.,
        );
        c.button(
            rect(r.right() - 26., r.y, 26., 25.),
            "close",
            "×",
            true,
            false,
        );
        let caret = c.editor(
            rect(r.x, r.y + 37., r.w - 191., 29.),
            &mut self.fields[SEARCH],
            "provider.search",
            "Search hosts…",
            self.focus == Some(SEARCH),
        );
        if self.focus == Some(SEARCH) {
            self.caret = Some(caret)
        }
        c.button(
            rect(r.right() - 181., r.y + 38., 96., 27.),
            "down",
            if self.down {
                "☑ Down only"
            } else {
                "☐ Down only"
            },
            true,
            false,
        );
        c.button(
            rect(r.right() - 76., r.y + 38., 76., 27.),
            "reload",
            "Reload",
            self.pending.is_empty() && !self.unsupported,
            false,
        );
        let view = rect(r.x, r.y + 78., r.w, r.h - 123.);
        let query = self.fields[SEARCH].field.text().trim().to_lowercase();
        let hosts: Vec<_> = self
            .hosts
            .iter()
            .filter(|h| host_matches(h, &query, self.down))
            .collect();
        let height = |h: &Value| if text(h, "note").is_empty() { 65. } else { 82. };
        c.scroll_bar(
            view,
            &mut self.hosts_scroll,
            hosts.iter().map(|h| height(h)).sum(),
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
                let row = rect(view.x, y, view.w - 7., h - 6.);
                c.p.frame(row, 7., c.card, c.line);
                c.title(
                    rect(row.x + 12., y + 8., row.w - 88., 20.),
                    text(host, "name"),
                    13.,
                );
                c.label(
                    rect(row.x + 12., y + 30., row.w - 88., 18.),
                    &limits(host),
                    c.muted,
                );
                if h > 65. {
                    c.label(
                        rect(row.x + 12., y + 48., row.w - 24., 18.),
                        text(host, "note"),
                        c.muted,
                    )
                }
                let up = host["available"] == true;
                c.chip(
                    rect(row.right() - 63., row.cy() - 10., 50., 20.),
                    if up { "Up" } else { "Down" },
                    if up { c.ok } else { c.err },
                );
            }
            y += h;
        }
        c.p.restore(clip);
        c.label(
            rect(r.x, r.bottom() - 30., r.w - 98., 30.),
            if self.pending == "remote.hosters" {
                "Reading the host list…"
            } else {
                &self.host_note
            },
            c.muted,
        );
        c.button(
            rect(r.right() - 90., r.bottom() - 30., 90., 30.),
            "close",
            "Close",
            true,
            false,
        )
    }
    fn draw_page(&mut self, c: &mut Canvas<'_, '_>, b: Rect) {
        c.p.fill(b, c.win);
        let x = b.x + 14.;
        let y = b.y + 10.;
        let right = b.right() - 14.;
        let w = right - x;
        let free = self.pending.is_empty() && !self.unsupported;
        let narrow = w < 690.;
        let controls_y = y + if narrow { 46. } else { 6. };
        let tabs_y = controls_y + 37.;
        c.title(rect(x, y, w, 22.), "☁  My TorBox", 16.);
        let plan = text(&self.account, "plan");
        let total: usize = self.pages.iter().map(|p| p.rows.len()).sum();
        let summary = if plan.is_empty() {
            format!("{total} items so far")
        } else {
            format!("{total} items so far · {plan} plan")
        };
        c.label(
            rect(x, y + 22., if narrow { w } else { w - 506. }, 17.),
            &summary,
            c.muted,
        );
        let query_w = 200f32.min(w - 307.);
        let caret = c.editor(
            rect(right - 298. - query_w, controls_y, query_w, 27.),
            &mut self.fields[QUERY],
            "provider.query",
            "Filter My TorBox…",
            self.focus == Some(QUERY),
        );
        if self.focus == Some(QUERY) {
            self.caret = Some(caret)
        }
        c.button(
            rect(right - 288., controls_y, 76., 27.),
            "refresh",
            "↻ Refresh",
            free,
            false,
        );
        c.button(
            rect(right - 204., controls_y, 80., 27.),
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
            rect(right - 116., controls_y, 116., 27.),
            "hosters",
            &host_label,
            free,
            false,
        );
        let mut left = x;
        for (i, tab) in TABS.iter().enumerate() {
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
            let width = [102., 144., 92.][i] * (w - 201.).clamp(180., 338.) / 338.;
            let r = rect(left, tabs_y, width, 30.);
            c.p.text_center(
                Semibold,
                12.,
                r,
                &label,
                if i == self.tab { c.accent } else { c.muted },
            );
            if i == self.tab {
                c.p.fill(rect(left + 6., tabs_y + 29., width - 12., 2.), c.accent)
            }
            if free {
                (c.hit)(r, &format!("provider.tab:{i}"))
            }
            left += width;
        }
        for (i, label) in ["All", "Cached", "On list"].iter().enumerate() {
            c.button(
                rect(right - 195. + i as f32 * 67., tabs_y + 1., 61., 24.),
                &format!("filter:{i}"),
                label,
                free,
                self.filter == i,
            )
        }
        c.p.fill(rect(b.x, tabs_y + 31., b.w, 1.), c.line);
        let y = tabs_y + 42.;
        let note = match self.pending {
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
        let detail = 360f32.min(w * 0.54).max(268.);
        let table = rect(x, y, w - detail - 12., h);
        self.table(c, table, free);
        self.detail(c, rect(right - detail, y, detail, h), free)
    }
    fn table(&mut self, c: &mut Canvas<'_, '_>, r: Rect, free: bool) {
        c.p.frame(r, 8., c.page, c.line);
        let mut widths = [0., 66., 150., 74., 44., 86., 64.];
        for i in [6, 5, 1, 4, 3, 2] {
            if r.w - widths.iter().sum::<f32>() < 132. {
                widths[i] = 0.
            }
        }
        widths[0] = (r.w - widths.iter().sum::<f32>() - 6.).max(0.);
        let mut x = r.x + 2.;
        for (i, name) in ["Name", "Type", "Status", "Size", "Files", "Added", "Exp"]
            .iter()
            .enumerate()
        {
            if widths[i] == 0. {
                continue;
            }
            let header = rect(x, r.y + 1., widths[i], 28.);
            let arrow = match self.sort {
                Some((k, d)) if k == i => {
                    if d {
                        " ↓"
                    } else {
                        " ↑"
                    }
                }
                _ => "",
            };
            c.title(header.inset(4.), &format!("{name}{arrow}"), 11.);
            if free {
                (c.hit)(header, &format!("provider.sort:{i}"))
            }
            x += widths[i];
        }
        c.p.fill(rect(r.x + 1., r.y + 29., r.w - 2., 1.), c.line);
        let rows = self.visible_rows();
        let view = rect(
            r.x + 1.,
            r.y + 30.,
            r.w - 2.,
            r.h - 32. - if self.current().more { 41. } else { 0. },
        );
        let step = if widths[2] == 0. { 46. } else { 29. };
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
            view,
            &mut self.pages[self.tab].scroll,
            rows.len() as f32 * step,
        );
        let page = &self.pages[self.tab];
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
            } else if job.is_some_and(on_list) {
                c.accent
            } else if item["stage"] == "ready" {
                c.muted
            } else {
                c.warn
            };
            let area = rect(view.x, y, view.w - 5., step);
            if page.selected == Some(i) {
                c.p.fill(area, c.sel)
            }
            let mut x = area.x + 5.;
            let line = if step > 29. { 23. } else { step };
            let label = progress.as_ref().map_or("On list", |p| p.tag.as_str());
            let tag = if !job.is_some_and(on_list) {
                0.
            } else if label == "On list" {
                49.
            } else {
                90.
            };
            c.label(rect(x, y, widths[0] - 10. - tag, line), row.name(), c.ink);
            if tag > 0. {
                c.chip(
                    rect(
                        x + widths[0] - tag - 6.,
                        y + (line - 17.) / 2.,
                        tag - 4.,
                        17.,
                    ),
                    label,
                    tone,
                )
            }
            if step > 29. {
                c.label(rect(x, y + 21., area.w - 8., 21.), state, tone)
            }
            x += widths[0];
            let size = bytes(&item["size"]);
            let files = item["fileCount"]
                .as_u64()
                .map(|n| n.to_string())
                .unwrap_or_default();
            for (k, value) in [
                ["Torrent", "Web", "Usenet"][self.tab],
                state,
                &size,
                &files,
                day(text(item, "createdAt")),
                day(text(item, "expiresAt")),
            ]
            .iter()
            .enumerate()
            {
                let width = widths[k + 1];
                if width > 0. {
                    c.label(
                        rect(x, y, width - 6., step),
                        value,
                        if k == 1 { tone } else { c.muted },
                    );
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
                (c.hit)(
                    rect(
                        area.x,
                        y.max(view.y),
                        area.w,
                        area.bottom().min(view.bottom()) - y.max(view.y),
                    ),
                    &format!("provider.row:{i}"),
                )
            }
        }
        c.p.restore(clip);
        if page.more {
            let width = (r.w - 8.).min(168.);
            c.button(
                rect(r.x + (r.w - width) / 2., r.bottom() - 34., width, 27.),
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
        c.title(rect(r.x, r.y, r.w - 135., 24.), row.name(), 13.);
        c.chip(
            rect(r.right() - 130., r.y + 2., 130., 20.),
            state,
            if failed(&row.item) || progress.as_ref().is_some_and(|p| p.failed) {
                c.err
            } else if progress.as_ref().is_some_and(|p| p.completed) {
                c.ok
            } else {
                c.accent
            },
        );
        c.button(
            rect(r.x, r.y + 31., 70., 26.),
            "all",
            "Select all",
            selectable,
            false,
        );
        c.button(
            rect(r.x + 76., r.y + 31., 81., 26.),
            "none",
            "Select none",
            selectable,
            false,
        );
        c.label(
            rect(r.x + 165., r.y + 31., r.w - 165., 26.),
            &format!(
                "{chosen}/{} files · {}",
                row.tree.nodes.iter().filter(|n| !n.folder).count(),
                bytes(&row.item["size"])
            ),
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
            66.
        };
        let footer = r.bottom() - 98.;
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
        let field = rect(r.x, footer, r.w - 118., 28.);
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
            rect(field.right() + 6., footer, 76., 28.),
            "browse",
            "Browse…",
            free && !locked && !self.server,
            false,
        );
        let cycle = !locked && !self.folders.is_empty();
        c.button(
            rect(r.right() - 30., footer, 30., 28.),
            if cycle { "folder" } else { "space" },
            if cycle { "▾" } else { "↻" },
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
        let y = r.bottom() - 31.;
        let k = (r.w - 12.) / 348.;
        c.button(
            rect(r.x, y, 125. * k, 30.),
            "selected",
            if k < 0.9 {
                "Selected"
            } else {
                "↓ Download selected"
            },
            can && chosen > 0,
            true,
        );
        c.button(
            rect(r.x + 125. * k + 6., y, 86. * k, 30.),
            "download",
            if k < 0.9 { "All files" } else { "Download all" },
            can,
            false,
        );
        c.button(
            rect(r.right() - 137. * k, y, 137. * k, 30.),
            "delete",
            "Delete from TorBox…",
            free,
            false,
        );
        self.tree_rect = Some(tree);
        if let Some(i) = self.current().selected {
            draw_tree(
                c,
                tree.inset(5.),
                &mut self.pages[self.tab].rows[i].tree,
                free,
            )
        }
    }
}
fn draw_tree(c: &mut Canvas<'_, '_>, r: Rect, tree: &mut Tree, free: bool) {
    let mut visible = vec![];
    let mut i = 0;
    while let Some(n) = tree.nodes.get(i) {
        visible.push(i);
        i = if n.folded { n.end } else { i + 1 }
    }
    c.scroll_bar(r, &mut tree.scroll, visible.len() as f32 * 25.);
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
        let mark = if chosen == 0 {
            "☐"
        } else if chosen == total {
            "☑"
        } else {
            "⊟"
        };
        c.title(rect(x + 17., y, 19., 25.), mark, 14.);
        let label = if n.note.is_empty() {
            n.name.clone()
        } else {
            format!("{} · {}", n.note, n.name)
        };
        c.label(
            rect(x + 37., y, r.right() - x - 108., 25.),
            &label,
            if total > 0 { c.ink } else { c.muted },
        );
        c.label(
            rect(r.right() - 66., y, 61., 25.),
            &bytes(&Value::from(n.size)),
            c.muted,
        );
        if free && total > 0 {
            (c.hit)(
                rect(x + 16., top, r.right() - x - 16., h),
                &format!("provider.tick:{i}"),
            )
        }
    }
    c.p.restore(clip);
}
#[cfg(test)]
#[test]
fn host_search_checks_aliases_and_down_filter() {
    let h = json!({"name":"Cloud","domains":["Download.example"],"available":true,"dailyLinkLimit":50,"dailyLinksUsed":0,"perLinkSizeLimit":1073741824});
    assert!(host_matches(&h, "download", false));
    assert!(!host_matches(&h, "cloud", true));
    assert_eq!(limits(&h), "0/50 links · up to 1.0 GB/file");
}
