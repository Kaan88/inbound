use super::*;
use mdshared_ui::glyph;

struct Ui<'a, 'p> {
    p: &'a mut Painter<'p>,
    hit: &'a mut dyn FnMut(Rect, &str),
    pal: Palette,
    focus: String,
    removing: bool,
    enabled: bool,
    controls: Vec<(String, Rect)>,
}

impl Ui<'_, '_> {
    fn register(&mut self, r: Rect, id: &str) {
        if self.enabled {
            (self.hit)(r, id);
            self.controls.push((id.into(), r));
        }
    }

    fn button(&mut self, r: Rect, id: &str, label: &str, enabled: bool) {
        let c = self.pal;
        let live = self.enabled && enabled;
        if live {
            self.register(r, id);
            if self.focus == id && crate::feedback::keyboard() {
                if self.removing {
                    self.p.rbox(r.inset(-4.), 10., c.accent);
                    self.p.rbox(r.inset(-2.), 8., c.bar);
                } else {
                    self.p.frame(r.inset(-3.), 7., c.popup, c.accent);
                }
            }
        }
        let mut face = Face::Ui;
        let color = match id {
            _ if !live => {
                self.p.frame(r, 5., c.pane, c.line);
                c.muted
            }
            "server.choose" | "server.save" | "server.create" => {
                face = Face::Semibold;
                self.p.rbox(r, 6., c.accent);
                c.on_accent
            }
            "server.confirm" | "server.discard" | "server.remove" => {
                face = Face::Semibold;
                self.p.rbox(r, 6., c.danger);
                [255; 3]
            }
            _ => {
                self.p.frame(r, 6., c.pane, c.line);
                c.text
            }
        };
        self.p
            .text_center(face, if r.h < 30. { 12. } else { 13. }, r, label, color);
    }

    fn row(&mut self, r: Rect, id: &str, label: &str, key: &str, selected: bool) -> Rect {
        let c = self.pal;
        self.register(r, id);
        let focused = self.focus == id && crate::feedback::keyboard();
        if focused || selected {
            self.p
                .frame(r, 4., c.on, if focused { c.accent } else { c.on });
        }
        let mut end = r.right() - 10.;
        if !key.is_empty() {
            let width = if key.len() > 6 { 73. } else { 43. };
            let chip = Rect::new(end - width, r.cy() - 9., width, 18.);
            self.p.frame(chip, 4., c.pane, c.line);
            self.p.text_center(Face::Ui, 11., chip, key, c.muted);
            end = chip.x - 8.;
        }
        let mut x = r.x + 10.;
        if id.starts_with("server.folder:") {
            self.p
                .rbox(Rect::new(x + 1., r.cy() - 5., 6., 4.), 1., [255, 210, 92]);
            self.p
                .rbox(Rect::new(x + 1., r.cy() - 3., 12., 9.), 1., [255, 190, 77]);
            self.p
                .fill(Rect::new(x + 1., r.cy() - 2., 12., 2.), [255, 233, 165]);
            x += 18.;
        }
        self.p
            .text(Face::Ui, 13., x, r.cy(), label, c.text, (end - x).max(0.));
        Rect::new(x, r.y, (end - x).max(0.), r.h)
    }

    fn hint(&mut self, x: f32, y: f32, w: f32, h: f32, msg: &str) {
        let clip = self.p.clip(Rect::new(x, y, w, h));
        self.p
            .paragraph(Face::Ui, 12., x, y, w, msg, self.pal.muted);
        self.p.restore(clip);
    }
}

fn size(bytes: u64) -> String {
    let mut n = bytes as f64;
    for unit in ["B", "KB", "MB", "GB", "TB", "PB"] {
        if n < 1024. || unit == "PB" {
            return format!("{n:.2} {unit}");
        }
        n /= 1024.;
    }
    unreachable!()
}

impl Servers {
    fn count(&self) -> usize {
        if self.discard {
            return 0;
        }
        match self.page {
            Page::Menu => self.entries.len() + 1,
            Page::List => self.entries.len(),
            Page::Folder => self.listing["folders"].as_array().map_or(0, Vec::len),
            _ => 0,
        }
    }
    fn row_id(&self, index: usize) -> String {
        match self.page {
            Page::Menu if index == 0 => "server.switch:".into(),
            Page::Menu => format!("server.switch:{}", self.entries[index - 1].id),
            Page::List => format!("server.select:{}", self.entries[index].id),
            _ => format!("server.folder:{index}"),
        }
    }
    fn editor(&mut self, ui: &mut Ui<'_, '_>, r: Rect, i: usize, label: &str, placeholder: &str) {
        let c = ui.pal;
        let id = FIELDS[i];
        let focused = self.focus == id && ui.enabled;
        ui.p.text(Face::Ui, 12., r.x, r.y - 12., label, c.muted, r.w);
        ui.p.frame(
            r,
            6.,
            if ui.enabled { c.field } else { c.pane },
            if focused { c.accent } else { c.line },
        );
        if ui.enabled {
            ui.controls.push((id.into(), r));
        }
        let f = &mut self.fields[i];
        if let Some(clear) = f.clear_rect(r) {
            ui.p.text_center(Face::Ui, 14., clear, "×", c.muted);
        }
        let rect = f.text_rect(r);
        let face = f.face();
        let caret = f.field_mut().draw_with_caret(
            ui.p,
            rect,
            face,
            field::TEXT,
            &FieldColors {
                text: c.text,
                placeholder: c.muted,
                selection: c.selection,
                caret: c.text,
            },
            placeholder,
            focused,
            true,
        );
        if focused {
            self.caret = Some(caret);
        }
    }

    fn rows(&mut self, ui: &mut Ui<'_, '_>, r: Rect, h: f32) {
        let c = ui.pal;
        let n = self.count();
        let menu = self.page == Page::Menu;
        let inset = if menu { 0. } else { 1. };
        self.capacity = (((r.h - inset * 2.) / h) as usize).max(1);
        self.offset = self.offset.min(n.saturating_sub(self.capacity));
        if !menu {
            ui.p.frame(r, 8., c.pane, c.line);
        }
        if n == 0 && self.pending.is_none() {
            let label = if self.page == Page::List {
                "No servers yet."
            } else if self.listing.is_null() {
                ""
            } else if self.listing["path"].is_null() {
                "This server has no folders this app may save to."
            } else {
                "This folder has no folders inside it."
            };
            ui.p.text_center(Face::Ui, 13., r, label, c.muted);
        }
        for i in self.offset..n.min(self.offset + self.capacity) {
            let row = Rect::new(
                r.x + inset,
                r.y + (i - self.offset) as f32 * h + inset,
                r.w - inset * 2. - if n > self.capacity { 12. } else { 0. },
                h,
            );
            if !menu && i > self.offset {
                ui.p.fill(Rect::new(row.x, row.y - 1., row.w, 1.), c.line);
            }
            let id = self.row_id(i);
            match self.page {
                Page::Menu => {
                    let entry = i.checked_sub(1).map(|j| &self.entries[j]);
                    let on = self.active.as_deref() == entry.map(|e| e.id.as_str());
                    let label = format!(
                        "{}{}",
                        if on { "● " } else { "○ " },
                        entry.map_or("This PC", |e| &e.name)
                    );
                    let mut detail = String::new();
                    if let Some(e) = entry {
                        if !e.version.is_empty() {
                            detail.push_str(&format!(" · v{}", e.version.trim_start_matches('v')));
                        }
                        if e.update {
                            detail.push_str(" · update available");
                        }
                    }
                    let key = if i < 10 {
                        format!("Ctrl+{i}")
                    } else {
                        String::new()
                    };
                    let area = ui.row(row, &id, &label, &key, false);
                    let used = ui.p.measure(Face::Ui, 13., &label);
                    if !detail.is_empty() && area.w > used + 12. {
                        ui.p.text(
                            Face::Ui,
                            11.5,
                            area.x + used,
                            row.cy(),
                            &detail,
                            c.muted,
                            area.w - used,
                        );
                    }
                }
                Page::List => {
                    let e = &self.entries[i];
                    ui.row(
                        row,
                        &id,
                        &format!("{} · {}", e.name, e.address.trim_end_matches('/')),
                        "",
                        self.selected.as_ref() == Some(&e.id),
                    );
                }
                _ => {
                    let item = &self.listing["folders"][i];
                    ui.row(
                        row,
                        &id,
                        text(item, "name"),
                        "",
                        item["path"] == self.fields[0].text(),
                    );
                }
            }
        }
        if n > self.capacity && r.h > 0. {
            let thumb = (r.h * self.capacity as f32 / n as f32).max(12.).min(r.h);
            let y = r.y + (r.h - thumb) * self.offset as f32 / (n - self.capacity) as f32;
            self.bar.draw(
                ui.p,
                Rect::new(r.right() - 12., r.y, 12., r.h),
                Rect::new(r.right() - 5., y, 4., thumb),
                c.faint,
            );
        } else {
            self.bar.clear();
        }
    }
    pub(crate) fn invalidate_glass(&mut self) {
        self.surface.invalidate();
    }
    pub(crate) fn attach(&mut self, tab: Option<Rect>, title: String) {
        self.tab = tab.map(|r| (r, title));
    }

    pub fn draw(
        &mut self,
        p: &mut Painter<'_>,
        bounds: Rect,
        dark: bool,
        hit: &mut dyn FnMut(Rect, &str),
    ) {
        self.caret = None;
        if self.discard || !matches!(self.page, Page::Menu | Page::List | Page::Folder) {
            self.bar.clear();
        }
        if !self.visible() {
            return;
        }
        let pal = if dark {
            Palette {
                pane: [41; 3],
                bar: [38; 3],
                popup_line: [68; 3],
                accent: if self.page == Page::Remove {
                    DARK.accent
                } else {
                    [74, 163, 240]
                },
                ..DARK
            }
        } else {
            LIGHT
        };
        let mut ui = Ui {
            p,
            hit,
            pal,
            focus: self.focus.clone(),
            removing: self.page == Page::Remove,
            enabled: self.pending.is_none(),
            controls: std::mem::take(&mut self.controls),
        };
        ui.controls.clear();
        if self.page != Page::Menu {
            ui.p.fill_a(bounds, [0; 3], if dark { 0.54 } else { 0.28 });
        }
        if self.page == Page::Menu {
            let n = self.count().min(((bounds.h - 138.) / 30.).max(1.) as usize);
            let h = n as f32 * 30.;
            let width = 300f32.min(bounds.w - 20.);
            let panel = Rect::new(
                bounds.right() - width - 10.,
                self.tab.as_ref().map_or(bounds.y - 2., |(r, _)| r.bottom()),
                width,
                h + if self.message.is_empty() { 81. } else { 127. },
            );
            if let Some(r) =
                self.surface
                    .draw(ui.p, panel, &pal, self.tab.as_ref().map(|(r, _)| *r))
                && let Some((_, name)) = &self.tab
            {
                ui.p.icon(
                    glyph::SYSTEM,
                    13.,
                    if r.w <= 40. { r.cx() } else { r.x + 16.5 },
                    r.cy(),
                    pal.text,
                );
                if r.w > 40. {
                    ui.p.text(Face::Ui, 12., r.x + 27., r.cy(), name, pal.text, r.w - 48.);
                    ui.p.icon(glyph::UP, 11., r.right() - 13., r.cy(), pal.text);
                }
            }
            let x = panel.x + 6.;
            let w = panel.w - 12.;
            self.rows(&mut ui, Rect::new(x, panel.y + 6., w, h), 30.);
            let y = panel.y + h + 10.;
            ui.p.fill(Rect::new(x, y, w, 1.), pal.line);
            ui.row(
                Rect::new(x, y + 5., w, 30.),
                "server.list",
                "Servers…",
                "Ctrl+Shift+O",
                false,
            );
            ui.row(
                Rect::new(x, y + 35., w, 30.),
                "server.add",
                "Add server…",
                "",
                false,
            );
            ui.hint(x + 8., y + 70., w - 16., 43., &self.message);
        } else {
            self.dialog(&mut ui, bounds, dark);
        }
        self.controls = ui.controls;
        if let Some(i) = self.focused_field() {
            self.inputs[i].draw_menu(ui.p, &pal, bounds);
        }
    }

    fn dialog(&mut self, ui: &mut Ui<'_, '_>, bounds: Rect, dark: bool) {
        let c = ui.pal;
        let selected = self.selected().map_or("", |e| e.name.as_str());
        let server = self
            .find(self.active.as_deref())
            .map_or("server", |e| e.name.as_str())
            .to_owned();
        let insecure = address(self.fields[1].text()).is_some_and(|a| a.insecure);
        let status = if self.pending.is_some() || !self.message.is_empty() {
            40.
        } else {
            0.
        };
        let truncated = self.listing["truncated"] == true;
        let (title, width, height) = if self.discard {
            ("Discard your changes?".into(), 520., 190.)
        } else {
            match self.page {
                Page::List => (
                    "Servers".into(),
                    620.,
                    254. + 36. * self.entries.len().clamp(1, 6) as f32 + status,
                ),
                Page::Remove => (format!("Remove {selected}?"), 520., 144. + status),
                Page::Pair => (
                    if self.require_password {
                        format!("Pair again with {selected}")
                    } else if self.selected.is_some() {
                        format!("Edit {selected}")
                    } else {
                        "Add a server".into()
                    },
                    560.,
                    if insecure {
                        460. + status
                    } else {
                        365. + status
                    },
                ),
                Page::Folder => (format!("Choose a folder on {server}"), 560., 512. + status),
                Page::NewFolder => ("New folder".into(), 480., 225.),
                _ => return,
            }
        };
        let width = f32::min(width, bounds.w - 12.);
        const REMOVE_TEXT: &str = "This PC forgets the server and asks the server to forget this PC's pairing. Its downloads stay on the server.";
        let mut remove_lines = Vec::new();
        let height = if self.page == Page::Remove && !self.discard {
            // 56 DIP header and footer, plus 16 DIP padding above and below the text.
            remove_lines =
                ui.p.paragraph_lines(Face::Ui, 13., width - 38., REMOVE_TEXT, c.text);
            height + 17. * remove_lines.len() as f32
        } else if matches!(self.page, Page::List | Page::Folder) && !self.discard {
            let min_height = if self.page == Page::Folder {
                360.
            } else {
                290.
            };
            f32::min(height, bounds.h - 8.).max(min_height + status)
        } else {
            height
        };
        let panel = Rect::new(
            bounds.cx() - width / 2.,
            bounds.cy() - height / 2.,
            width,
            height,
        );
        for spread in [42., 32., 23., 15., 8., 2.] {
            let mut shade = panel.inset(-spread);
            shade.y += 20.;
            ui.p.rbox_a(shade, 10. + spread, [0; 3], if dark { 0.10 } else { 0.04 });
        }
        ui.p.frame(panel, 10., c.popup, c.popup_line);
        let x = panel.x + 19.;
        let w = width - 38.;
        let y = panel.y + 72.;
        let foot = panel.bottom() - 43.;
        let body_end = foot - 29. - status;
        let cancel_w = if self.discard {
            104.
        } else if self.page == Page::List {
            58.
        } else {
            65.
        };
        let primary_w = match self.page {
            Page::Remove => 75.,
            Page::Folder => 136.,
            Page::Pair if !self.discard => {
                if self.selected.is_some() {
                    58.
                } else {
                    50.
                }
            }
            _ => 86.,
        };
        let cancel = Rect::new(x + w - cancel_w, foot, cancel_w, 30.);
        let primary = Rect::new(cancel.x - primary_w - 8., foot, primary_w, 30.);
        let close = Rect::new(x + w - 30., panel.y + 15., 30., 26.);
        ui.p.text(Face::Semibold, 16., x, close.cy(), &title, c.text, w - 38.);
        ui.p.icon(
            glyph::CLOSE,
            15.,
            close.cx(),
            close.cy(),
            if ui.enabled { c.text } else { c.muted },
        );
        if ui.enabled {
            // The footer already supplies Cancel's keyboard stop and discard guard.
            (ui.hit)(close, CANCEL);
        }
        ui.p.fill(
            Rect::new(panel.x + 1., panel.y + 55., width - 2., 1.),
            c.line,
        );
        ui.p.rbox(
            Rect::new(panel.x + 1., foot - 13., width - 2., 55.),
            9.,
            c.bar,
        );
        ui.p.fill(Rect::new(panel.x + 1., foot - 13., width - 2., 10.), c.bar);
        ui.p.fill(Rect::new(panel.x + 1., foot - 13., width - 2., 1.), c.line);
        if self.discard {
            ui.hint(x, y, w, 48., "Your changes haven’t been saved.");
            ui.button(primary, "server.discard", "Discard", true);
            ui.button(cancel, CANCEL, "Keep editing", true);
            return;
        }
        match self.page {
            Page::List => {
                ui.hint(
                    x, y, w, 60.,
                    "Another computer running Inbound (the Windows app with its web UI turned on, \
                     or the server) can be shown in this window. Choose which one with the switcher \
                     at the right of the toolbar or the left of the status bar, Tasks › Show \
                     Downloads Of, or Ctrl+0 to Ctrl+9.",
                );
                self.rows(ui, Rect::new(x, y + 65., w, body_end - y - 107.), 36.);
                let mut left = x;
                for (i, (id, label, bw)) in [
                    ("server.add", "Add…", 61.),
                    ("server.edit", "Edit…", 60.),
                    ("server.remove", "Remove…", 87.),
                    ("server.show", "Show", 57.),
                ]
                .into_iter()
                .enumerate()
                {
                    if i > 0 && self.entries.is_empty() {
                        break;
                    }
                    ui.button(
                        Rect::new(left, body_end - 30., bw, 30.),
                        id,
                        label,
                        match id {
                            "server.add" => true,
                            "server.show" => self.selected().is_some(),
                            _ => self.can_change(),
                        },
                    );
                    left += bw + 8.;
                }
            }
            Page::Remove => {
                for (i, line) in remove_lines.into_iter().enumerate() {
                    ui.p.text(
                        Face::Ui,
                        13.,
                        x,
                        y + 8.5 + i as f32 * 17.,
                        REMOVE_TEXT[line.range].trim_end(),
                        c.text,
                        w,
                    );
                }
                ui.button(primary, "server.confirm", "Remove", self.can_change());
            }
            Page::Pair => {
                self.editor(ui, Rect::new(x, y + 20., w, 30.), 0, "Name", "Home server");
                self.editor(
                    ui,
                    Rect::new(x, y + 82., w, 30.),
                    1,
                    "Address",
                    "Host name, host:port or https://…",
                );
                let edit = self.selected.is_some() && !self.require_password;
                self.editor(
                    ui,
                    Rect::new(x, y + 144., w, 30.),
                    2,
                    if edit {
                        "The server’s password (only to pair again)"
                    } else {
                        "The server’s password"
                    },
                    if edit {
                        "Leave empty to keep the pairing"
                    } else {
                        ""
                    },
                );
                ui.hint(
                    x,
                    y + 186.,
                    w,
                    42.,
                    "The password is used once, to pair this PC with the server, and isn't kept. \
                     The server lists this PC under Options, Sign-in and browsers, where the \
                     pairing can be removed.",
                );
                if insecure {
                    let check = Rect::new(x + 4., y + 236., 13., 13.);
                    ui.register(Rect::new(x, y + 229., w, 27.), "server.http");
                    if self.focus == "server.http" && crate::feedback::keyboard() {
                        ui.p.frame(check.inset(-3.), 4., c.popup, c.accent);
                    }
                    let blue = [0, 120, 255];
                    ui.p.frame(
                        check,
                        2.,
                        if self.confirmed { blue } else { c.field },
                        if self.confirmed { blue } else { c.faint },
                    );
                    if self.confirmed {
                        ui.p.icon(glyph::CHECK, 12., check.cx(), check.cy(), [255; 3]);
                    }
                    ui.p.text(
                        Face::Ui,
                        13.,
                        x + 27.,
                        check.cy(),
                        "Allow this server’s sign-in to cross the network unencrypted (http://)",
                        c.text,
                        w - 26.,
                    );
                    ui.hint(
                        x,
                        y + 264.,
                        w,
                        62.,
                        "Anyone on the same network could read what this app and the server send \
                         each other, including the sign-in that lets this PC control it. Use this \
                         only on a network you trust, or use an https:// address.",
                    );
                }
                ui.button(Rect::new(x, foot, 52., 30.), "server.test", "Test", true);
                ui.button(
                    primary,
                    "server.save",
                    if edit { "Save" } else { "Pair" },
                    true,
                );
            }
            Page::Folder => {
                ui.hint(
                    x,
                    y,
                    w,
                    23.,
                    &format!("These are the folders on {server} that this app may save to."),
                );
                self.editor(
                    ui,
                    Rect::new(x, y + 50., w, 30.),
                    0,
                    "Folder",
                    "Choose one of the server’s folders below",
                );
                let opened = self.listing["path"].is_string();
                ui.button(
                    Rect::new(x, y + 92., 96., 26.),
                    "server.up",
                    "↑ Up one level",
                    opened,
                );
                ui.button(
                    Rect::new(x + 104., y + 92., 89., 26.),
                    "server.new",
                    "New folder…",
                    opened,
                );
                let note_y = body_end - if truncated { 36. } else { 16. };
                self.rows(ui, Rect::new(x, y + 130., w, note_y - y - 142.), 32.);
                let mut note = self.listing["freeBytes"]
                    .as_u64()
                    .map_or_else(String::new, |free| format!("{} free", size(free)));
                if let Some(total) = self.listing["totalBytes"].as_u64()
                    && !note.is_empty()
                {
                    note.push_str(&format!(" of {}", size(total)));
                }
                if truncated {
                    note.push_str(
                        "   Only the first 2,000 folders are listed. Type a path to open another.",
                    );
                }
                ui.hint(x, note_y, w, 36., &note);
                ui.button(
                    primary,
                    "server.choose",
                    "Choose this folder",
                    self.can_browse() && !self.fields[0].text().trim().is_empty(),
                );
            }
            Page::NewFolder => {
                self.editor(
                    ui,
                    Rect::new(x, y + 23., w, 32.),
                    1,
                    "Name of the new folder",
                    "",
                );
                ui.button(
                    primary,
                    "server.create",
                    "Create",
                    !self.fields[1].text().trim().is_empty(),
                );
            }
            _ => {}
        }
        let message = if self.pending.is_some() {
            "Please wait…"
        } else {
            &self.message
        };
        let clip = ui.p.clip(Rect::new(x, foot - 53., w, 37.));
        ui.p.paragraph(
            Face::Ui,
            12.,
            x,
            foot - 53.,
            w,
            message,
            if self.pending.is_some() {
                c.muted
            } else {
                c.warn
            },
        );
        ui.p.restore(clip);
        ui.button(
            cancel,
            CANCEL,
            if self.page == Page::List {
                "Close"
            } else {
                "Cancel"
            },
            true,
        );
    }

    fn focused_field(&self) -> Option<usize> {
        FIELDS
            .iter()
            .position(|&id| id == self.focus && self.controls.iter().any(|(key, _)| key == id))
    }
    fn focus<M: 'static>(&mut self, cx: &mut Cx<'_, M>, id: String) {
        if self.focus != id
            && let Some(i) = self.focused_field()
        {
            cx.cancel_ime_composition();
            cx.set_ime_focus(None);
            self.fields[i].field_mut().set_preedit(None);
            self.fields[i].cancel_press();
            self.inputs[i].cancel();
        }
        self.focus = id;
        self.caret = None;
        cx.request_redraw_all();
    }
    pub fn timer<M: 'static>(&mut self, cx: &mut Cx<'_, M>, name: &str) {
        if let Some(i) = self.focused_field()
            && let Some((_, r)) = self.controls.iter().find(|(id, _)| id == &self.focus)
        {
            self.fields[i].on_timer(cx, &mut self.inputs[i], *r, name);
        }
    }
    fn scroll_input(&mut self, event: &Event) -> bool {
        let max = self.count().saturating_sub(self.capacity);
        let Some(offset) =
            self.bar
                .offset(event, self.offset as f32, max as f32, self.capacity as f32)
        else {
            return false;
        };
        self.offset = (offset.round() as usize).min(max);
        true
    }
    pub fn event<M: 'static>(&mut self, cx: &mut Cx<'_, M>, event: &Event) -> bool {
        if !self.visible() {
            return false;
        }
        if self.scroll_input(event) {
            cx.request_redraw_all();
            return true;
        }
        if self.pending.is_some() {
            if self.pending == Some("folders.browse")
                && matches!(event, Event::Key(k) if k.name == Some(KeyName::Escape) && !k.repeat)
            {
                self.queued = Some(CANCEL.into());
            }
            return matches!(
                event,
                Event::Key(_) | Event::Text(_) | Event::Wheel { .. } | Event::Press { .. }
            );
        }
        let active = self.focused_field();
        if active.is_some() {
            cx.set_ime_focus(self.caret);
        }
        for i in active
            .into_iter()
            .chain((0..3).filter(|i| Some(*i) != active))
        {
            let Some((_, r)) = self.controls.iter().find(|(id, _)| id == FIELDS[i]) else {
                continue;
            };
            let result =
                self.inputs[i].framed_event(cx, &mut self.fields[i], *r, Some(i) == active, event);
            if result == FieldOutcome::Focus {
                self.focus(cx, FIELDS[i].into());
            }
            if result == FieldOutcome::Edited {
                self.message.clear();
                if i == 1 {
                    self.confirmed = false;
                }
                cx.request_redraw_all();
            }
            if result.taken() {
                return true;
            }
        }
        let n = self.count();
        match event {
            Event::Press { x, y, .. } => {
                if let Some((id, _)) = self.controls.iter().find(|(_, r)| r.contains(*x, *y)) {
                    self.focus(cx, id.clone());
                } else if self.page == Page::Menu {
                    self.queued = Some(CANCEL.into());
                    return true;
                }
                false
            }
            Event::Wheel { dy, .. } => {
                self.offset = self
                    .offset
                    .saturating_add_signed(if *dy < 0. { 3 } else { -3 })
                    .min(n.saturating_sub(self.capacity));
                cx.request_redraw_all();
                true
            }
            Event::Key(k) => {
                match k.name {
                    Some(KeyName::Escape) if !k.repeat => self.queued = Some(CANCEL.into()),
                    Some(KeyName::Char(d))
                        if self.page == Page::Menu
                            && k.mods.ctrl
                            && d.is_ascii_digit()
                            && !k.repeat =>
                    {
                        let i = (d as u8 - b'0') as usize;
                        if i < n {
                            self.queued = Some(self.row_id(i));
                        }
                    }
                    Some(KeyName::Tab) if !self.controls.is_empty() => {
                        let len = self.controls.len();
                        let i = self
                            .controls
                            .iter()
                            .position(|(id, _)| id == &self.focus)
                            .unwrap_or(0);
                        let j = (i + if k.mods.shift { len - 1 } else { 1 }) % len;
                        self.focus(cx, self.controls[j].0.clone());
                    }
                    Some(KeyName::Up | KeyName::Down) if n > 0 && active.is_none() => {
                        let i = self
                            .controls
                            .iter()
                            .filter(|(id, _)| {
                                id.starts_with("server.switch:")
                                    || id.starts_with("server.select:")
                                    || id.starts_with("server.folder:")
                            })
                            .position(|(id, _)| id == &self.focus);
                        let j = i.map_or(self.offset, |i| {
                            (self.offset
                                + i
                                + if k.name == Some(KeyName::Up) {
                                    n - 1
                                } else {
                                    1
                                })
                                % n
                        });
                        self.offset = self
                            .offset
                            .min(j)
                            .max((j + 1).saturating_sub(self.capacity));
                        self.focus(cx, self.row_id(j));
                        if self.page == Page::List {
                            self.selected = Some(self.entries[j].id.clone());
                        }
                    }
                    Some(KeyName::Enter | KeyName::Space)
                        if !k.repeat && !k.mods.alt && !k.mods.ctrl =>
                    {
                        if let Some(i) = active {
                            if k.name == Some(KeyName::Enter)
                                && self.fields[i].field().preedit().is_none()
                            {
                                self.queued = Some(
                                    match self.page {
                                        Page::Folder => "server.browse",
                                        Page::NewFolder => "server.create",
                                        _ => "server.save",
                                    }
                                    .into(),
                                );
                            }
                        } else if self.controls.iter().any(|(id, _)| id == &self.focus) {
                            self.queued = Some(self.focus.clone());
                        }
                    }
                    _ => {}
                }
                cx.request_redraw_all();
                true
            }
            Event::Text(_) | Event::Preedit(_) => true,
            _ => false,
        }
    }
}

#[cfg(all(test, windows))]
#[test]
fn menu_scrollbar_pages_by_visible_rows_and_consumes_release_over_row() {
    use mdshared_text::Bitmap;
    use mdshared_ui::{gfx::Gfx, host::Button};
    let mut servers = Servers::default();
    let entries: Vec<_> = (0..20)
        .map(|i| {
            json!({
                "id": format!("{i:032x}"), "address":format!("https://server{i}.example/")
            })
        })
        .collect();
    servers.load(&entries, None);
    servers.show(Page::Menu);
    let mut bitmap = Bitmap::new(500, 300);
    let mut gfx = Gfx::new();
    servers.draw(
        &mut Painter::new(&mut bitmap, &mut gfx, 1.),
        Rect::new(0., 0., 500., 300.),
        true,
        &mut |_, _| {},
    );
    assert!(servers.scroll_input(&Event::Press {
        x: 475.,
        y: 120.,
        button: Button::Left,
        clicks: 1,
    }));
    assert_eq!(servers.offset, 5);
    assert!(servers.scroll_input(&Event::Release {
        x: 300.,
        y: 50.,
        button: Button::Left
    }));
    assert!(servers.take_action().is_none());
}
