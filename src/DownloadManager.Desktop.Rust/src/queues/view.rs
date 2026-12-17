use super::*;

#[derive(Clone, Copy, Default)]
pub(super) enum ConfirmationFocus {
    #[default]
    Cancel,
    Destination,
    Primary,
}

impl Queues {
    fn confirmation_id(&self) -> Option<&'static str> {
        if !self.discard && self.page != Page::Delete {
            return None;
        }
        Some(match self.confirmation_focus {
            ConfirmationFocus::Cancel => "queue.cancel",
            ConfirmationFocus::Destination if self.discard => "queue.cancel",
            ConfirmationFocus::Destination => "queue.destination",
            ConfirmationFocus::Primary if self.discard => "queue.discard",
            ConfirmationFocus::Primary => "queue.confirm",
        })
    }

    // Route activations through Desktop::command so a window-close discard
    // retains its original intent and delete uses the normal request path.
    pub(crate) fn confirmation_action(&mut self, event: &Event) -> Option<&'static str> {
        use ConfirmationFocus::*;
        let Event::Key(k) = event else { return None };
        let id = self.confirmation_id()?;
        if self.pending.is_some() || self.continuing || k.repeat || k.mods.ctrl || k.mods.alt {
            return None;
        }
        match k.name.as_ref()? {
            KeyName::Tab => {
                let choice = !self.discard && self.queues().len() > 2;
                self.confirmation_focus = match (self.confirmation_focus, k.mods.shift) {
                    (Cancel, false) | (Primary, true) if choice => Destination,
                    (Cancel, _) | (Destination, false) => Primary,
                    _ => Cancel,
                };
                None
            }
            KeyName::Left if !k.mods.shift => {
                if matches!(self.confirmation_focus, Cancel) {
                    self.confirmation_focus = Primary;
                }
                None
            }
            KeyName::Right if !k.mods.shift => {
                if matches!(self.confirmation_focus, Primary) {
                    self.confirmation_focus = Cancel;
                }
                None
            }
            KeyName::Up if !k.mods.shift => {
                if !self.discard && self.queues().len() > 2 {
                    self.confirmation_focus = Destination;
                }
                None
            }
            KeyName::Down if !k.mods.shift => {
                if matches!(self.confirmation_focus, Destination) {
                    self.confirmation_focus = Cancel;
                }
                None
            }
            KeyName::Escape => {
                self.confirmation_focus = Cancel;
                Some("queue.cancel")
            }
            KeyName::Enter | KeyName::Space if !k.mods.shift => {
                if id != "queue.destination" {
                    self.confirmation_focus = Cancel;
                }
                Some(id)
            }
            _ => None,
        }
    }
}

struct Ui<'a, 'b> {
    p: &'a mut Painter<'b>,
    hit: &'a mut dyn FnMut(Rect, &str),
    pal: Palette,
    clip: Rect,
    busy: bool,
    focused: Option<&'static str>,
}
impl Ui<'_, '_> {
    fn focus_ring(&mut self, r: Rect, id: &str) {
        if !self.busy && self.focused == Some(id) && crate::feedback::keyboard() {
            self.p.frame(
                Rect::new(r.x - 3., r.y - 3., r.w + 6., r.h + 6.),
                9.,
                self.pal.pane,
                self.pal.accent,
            );
        }
    }
    fn paragraph(&mut self, a: Rect, s: &str, main: bool) -> f32 {
        let size = if main { 13. } else { 12. };
        let mut line = String::new();
        let mut y = a.y;
        let ink = if main { self.pal.text } else { self.pal.muted };
        for word in s.split_whitespace() {
            let next = if line.is_empty() {
                word.to_owned()
            } else {
                format!("{line} {word}")
            };
            if !line.is_empty() && self.p.measure(Face::Ui, size, &next) > a.w {
                self.p.text(Face::Ui, size, a.x, y + 8., &line, ink, a.w);
                y += 17.4;
                line = word.to_owned();
            } else {
                line = next;
            }
        }
        self.p.text(Face::Ui, size, a.x, y + 8., &line, ink, a.w);
        y + 17.4
    }
    fn select_box(&mut self, r: Rect, id: &str, label: &str, enabled: bool) {
        let pal = self.pal;
        self.focus_ring(r, id);
        self.p.frame(r, 6., pal.field, pal.line);
        self.p.text(
            Face::Ui,
            12.5,
            r.x + 14.,
            r.cy(),
            label,
            pal.text,
            (r.w - 34.).max(0.),
        );
        self.p.text_center(
            Face::Semibold,
            14.,
            Rect::new(r.right() - 18., r.y, 18., r.h),
            "⌄",
            pal.text,
        );
        if enabled {
            self.register(r, id);
        }
    }
    fn label(&mut self, r: Rect, s: &str, bold: bool) {
        self.p.text(
            if bold { Face::Semibold } else { Face::Ui },
            if bold { 14. } else { 12. },
            r.x,
            r.cy(),
            s,
            if bold { self.pal.text } else { self.pal.muted },
            r.w.max(0.),
        );
    }
    fn register(&mut self, r: Rect, id: &str) {
        let y = r.y.max(self.clip.y);
        let end = r.bottom().min(self.clip.bottom());
        if !self.busy
            && end > y
            && r.w > 0.
            && r.x >= self.clip.x
            && r.right() <= self.clip.right() + 0.1
        {
            (self.hit)(Rect::new(r.x, y, r.w, end - y), &format!("queue.{id}"));
        }
    }
    fn button(&mut self, r: Rect, id: &str, s: &str, on: bool, enabled: bool) {
        let pal = self.pal;
        let enabled = enabled && !self.busy;
        let danger = id.starts_with("delete") || id == "confirm" || id == "discard";
        let chip = id.starts_with("day:");
        let ink = if !enabled {
            pal.faint
        } else if danger {
            [255; 3]
        } else if on && !chip {
            pal.on_accent
        } else {
            pal.text
        };
        self.focus_ring(r, id);
        if chip {
            self.p.frame(
                r,
                12.,
                if on { pal.selection } else { pal.pane },
                if on { pal.accent } else { pal.line },
            );
        } else if enabled && danger {
            self.p.rbox(r, 6., [196, 43, 28]);
        } else if enabled && on {
            self.p.rbox(r, 5., pal.accent);
        } else {
            self.p.frame(r, 6., pal.pane, pal.line);
        }
        let clip = self.p.clip(r.inset(2.));
        self.p.text_center(
            if danger || on {
                Face::Semibold
            } else {
                Face::Ui
            },
            if r.h >= 30. { 13. } else { 12. },
            r,
            s,
            ink,
        );
        self.p.restore(clip);
        if enabled {
            self.register(r, id);
        }
    }
    fn check(&mut self, r: Rect, id: &str, s: &str, on: bool, enabled: bool) {
        let b = Rect::new(r.x + 4., r.cy() - 6.5, 13., 13.);
        let pal = self.pal;
        if on {
            self.p
                .rbox(b, 2., if enabled { [0, 117, 255] } else { pal.faint });
            self.p.text_center(Face::Semibold, 12., b, "✓", [255; 3]);
        } else {
            self.p.frame(b, 2., [255; 3], pal.faint);
        }
        self.p.text(
            Face::Ui,
            12.5,
            r.x + 27.,
            r.cy(),
            s,
            if enabled { pal.text } else { pal.muted },
            (r.w - 27.).max(0.),
        );
        if enabled {
            self.register(r, id);
        }
    }
    fn input(&mut self, state: &mut Queues, r: Rect, key: &'static str, enabled: bool) {
        let visible = r.y >= self.clip.y && r.bottom() <= self.clip.bottom();
        state.input(self.p, &self.pal, key, r, enabled && !self.busy && visible);
    }
}

impl Queues {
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
        let pal = if dark {
            Palette {
                popup: [44; 3],
                popup_line: [68; 3],
                pane: [41; 3],
                line: [56; 3],
                field: [29; 3],
                selection: [51, 58, 72],
                accent: [74, 163, 240],
                on_accent: [0; 3],
                text: [230; 3],
                muted: [163; 3],
                ..DARK
            }
        } else {
            LIGHT
        };
        self.anchor = None;
        for e in &mut self.fields {
            e.bounds = Rect::default();
        }
        let (width, height, title) = if self.discard {
            (450., 180., "Discard changes?".into())
        } else {
            match self.page {
                Page::List => (
                    600.,
                    (131. + self.queues().len() as f32 * 100.).clamp(235., 690.),
                    "Queues".into(),
                ),
                Page::Edit => (
                    520.,
                    378.,
                    if self.editor["id"].is_null() {
                        "New queue"
                    } else {
                        "Edit queue"
                    }
                    .into(),
                ),
                Page::Files => (
                    640.,
                    (259. + self.files().len().max(1) as f32 * 31.).min(670.),
                    format!("Files in {}", text(&self.q()["name"])),
                ),
                Page::Delete => (520., 257., format!("Delete {}?", text(&self.q()["name"]))),
                Page::Scheduler => (980., 800., "Scheduler — Inbound Download Manager".into()),
                Page::Closed => return,
            }
        };
        let w = bounds.w.min(width);
        let h = bounds.h.min(height);
        let panel = Rect::new(bounds.cx() - w / 2., bounds.cy() - h / 2., w, h);
        let x = panel.x + 19.;
        let right = panel.right() - 19.;
        let mut ui = Ui {
            p,
            pal,
            hit,
            clip: panel,
            busy: self.pending.is_some(),
            focused: self
                .confirmation_id()
                .and_then(|id| id.strip_prefix("queue.")),
        };
        ui.p.shadow(panel, 10., dark);
        ui.p.frame(panel, 10., pal.popup, pal.popup_line);
        let panel_clip = ui.p.clip(panel);
        ui.p.text(
            Face::Semibold,
            16.,
            x,
            panel.y + 28.,
            &title,
            pal.text,
            w - 74.,
        );
        let close = Rect::new(right - 30., panel.y + 15., 30., 26.);
        ui.p.text_center(Face::Ui, 15., close, "×", pal.text);
        ui.register(close, "cancel");
        ui.p.fill(Rect::new(panel.x + 1., panel.y + 55., w - 2., 1.), pal.line);
        let bottom = panel.bottom() - 56.;
        let mut body = Rect::new(x, panel.y + 72., w - 38., (h - 128.).max(1.));
        let scheduler = self.page == Page::Scheduler && !self.discard;
        if scheduler {
            let side = (w * 0.25).clamp(186., 240.);
            self.sidebar(
                &mut ui,
                Rect::new(panel.x + 13., panel.y + 70., side - 25., (h - 158.).max(1.)),
            );
            ui.p.fill(
                Rect::new(panel.x + side, panel.y + 56., 1., (h - 144.).max(1.)),
                pal.line,
            );
            body.x = panel.x + side + 23.;
            body.w = right - body.x - 18.;
            body.y = panel.y + 109.;
            body.h = (h - 197.).max(1.);
            ui.p.fill(Rect::new(body.x, panel.y + 94., body.w + 14., 1.), pal.line);
            let mut tab_x = body.x;
            for (tab, id, label, width) in [
                (Tab::Schedule, "schedule", "Schedule", 50.),
                (Tab::Files, "files", "Files", 25.),
                (Tab::Limits, "limits", "Limits", 31.),
            ] {
                let r = Rect::new(
                    tab_x,
                    panel.y + 66.,
                    width + if tab == self.tab { 3. } else { 0. },
                    28.,
                );
                tab_x = r.right() + 14.;
                ui.p.text_center(
                    if tab == self.tab {
                        Face::Semibold
                    } else {
                        Face::Ui
                    },
                    12.,
                    r,
                    label,
                    if tab == self.tab { pal.text } else { pal.muted },
                );
                if tab == self.tab {
                    ui.p.rbox(Rect::new(r.x, r.bottom() - 1., r.w, 1.), 0., pal.accent);
                }
                ui.register(r, &format!("tab:{id}"));
            }
        }
        let clip = ui.p.clip(body);
        ui.clip = body;
        let area = Rect::new(body.x, body.y - self.scroll, body.w, body.h);
        let content = if self.discard {
            ui.label(
                area_row(area, 6.),
                "Discard unsaved changes? Cancel to keep editing.",
                false,
            );
            44.
        } else if scheduler && self.queues().is_empty() {
            ui.label(
                area_row(area, 8.),
                "Create a queue before adding a schedule.",
                false,
            );
            44.
        } else {
            match self.page {
                Page::List => self.queue_list(&mut ui, area),
                Page::Delete => {
                    let y=ui.paragraph(area,"Downloads and schedules will move to the selected queue. A stopped destination stops active downloads. Downloaded files stay in their current folders. The default queue cannot be deleted.",true)-area.y+11.;
                    ui.label(
                        area_row(area, y - 7.),
                        "Move downloads and schedules to",
                        false,
                    );
                    self.destination_button(&mut ui, area_row(area, y + 20.));
                    y + 50.
                }
                Page::Edit => self.limits(&mut ui, area, false),
                Page::Scheduler if self.tab == Tab::Limits => self.limits(&mut ui, area, true),
                Page::Scheduler if self.tab == Tab::Schedule => self.schedule_view(&mut ui, area),
                _ => self.file_list(&mut ui, area, scheduler),
            }
        };
        ui.p.restore(clip);
        ui.clip = panel;
        self.max_scroll = (content - body.h).max(0.);
        self.scroll = self.scroll.min(self.max_scroll);
        self.scroll_page = body.h;
        let lane = Rect::new(panel.right() - 16., body.y, 12., body.h);
        if let Some((track, mut thumb)) =
            mdshared_ui::scroll::scrollbar(lane, content, body.h, self.scroll)
        {
            thumb.x += 4.;
            thumb.w = 4.;
            self.scroll_bar.draw(ui.p, track, thumb, pal.muted);
        } else {
            self.scroll_bar.clear();
        }
        ui.p.rbox(
            Rect::new(panel.x + 1., bottom, w - 2., 55.),
            9.,
            if dark { [38; 3] } else { pal.pane },
        );
        ui.p.fill(Rect::new(panel.x + 1., bottom, w - 2., 1.), pal.line);
        let button = |left, width| Rect::new(left, bottom + 13., width, 30.);
        let (id, label, enabled) = if self.discard {
            ("discard", "Discard", true)
        } else if self.continuing {
            ("save", "Continue", self.writable())
        } else {
            match self.page {
                Page::List => ("new", "New queue", self.writable()),
                Page::Delete => (
                    "confirm",
                    "Delete queue",
                    self.writable()
                        && self
                            .destination
                            .and_then(|i| identity(&self.queues()[i]))
                            .is_some(),
                ),
                Page::Scheduler => (
                    "save",
                    "Apply",
                    self.writable()
                        && self.dirty()
                        && (self.saved == self.draft || self.can_schedule()),
                ),
                Page::Files => ("save", "Save", self.writable() && self.dirty()),
                _ => ("save", "Save", self.writable()),
            }
        };
        let close = !self.discard && matches!(self.page, Page::Scheduler | Page::List);
        let cancel_width = if close { 58. } else { 65. };
        let primary_width = match label {
            "New queue" => 92.,
            "Save" => 55.,
            "Apply" => 61.,
            "Delete queue" => 104.,
            _ => 83.,
        };
        let primary_x = right - cancel_width - 8. - primary_width;
        ui.button(
            button(primary_x, primary_width),
            id,
            label,
            !matches!(id, "confirm" | "discard"),
            enabled,
        );
        ui.button(
            button(right - cancel_width, cancel_width),
            "cancel",
            if close { "Close" } else { "Cancel" },
            false,
            true,
        );
        let mut left = x;
        if self.max_scroll > 0. {
            ui.button(button(left, 28.), "prev", "▲", false, self.scroll > 0.);
            ui.button(
                button(left + 32., 28.),
                "next",
                "▼",
                false,
                self.scroll < self.max_scroll,
            );
            left += 70.;
        }
        let status = if self.discard {
            ""
        } else if !self.notice.is_empty() {
            &self.notice
        } else if self.dirty() {
            "Unsaved changes"
        } else if scheduler {
            "Ready"
        } else {
            ""
        };
        ui.label(button(left, primary_x - 8. - left), status, false);
        ui.p.restore(panel_clip);
        self.menu(ui.p, &pal, bounds);
    }
    fn sidebar(&mut self, ui: &mut Ui<'_, '_>, a: Rect) {
        ui.p.text(
            Face::Semibold,
            20.,
            a.x,
            a.y + 13.5,
            "Queues",
            ui.pal.text,
            a.w,
        );
        let n = ((a.h - 120.) / 28.).max(1.) as usize;
        self.sidebar = self.sidebar.min(self.queues().len().saturating_sub(n));
        if n < self.queues().len() {
            ui.button(
                Rect::new(a.right() - 58., a.y, 26., 25.),
                "sideprev",
                "▲",
                false,
                self.sidebar > 0,
            );
            ui.button(
                Rect::new(a.right() - 28., a.y, 26., 25.),
                "sidenext",
                "▼",
                false,
                self.sidebar + n < self.queues().len(),
            );
        }
        let rows = n.min(self.queues().len());
        ui.p.frame(
            Rect::new(a.x, a.y + 39., a.w, 8. + rows as f32 * 28.),
            8.,
            ui.pal.pane,
            ui.pal.line,
        );
        let mut y = a.y + 44.;
        for (i, q) in self.queues().iter().enumerate().skip(self.sidebar).take(n) {
            let r = Rect::new(a.x + 5., y, a.w - 10., 26.);
            if i == self.selected {
                ui.p.rbox(r, 5., ui.pal.selection);
                ui.p.rbox(Rect::new(r.x + 2., r.y + 6., 3., 14.), 1.5, ui.pal.accent);
            }
            ui.p.text(
                if i == self.selected {
                    Face::Semibold
                } else {
                    Face::Ui
                },
                12.5,
                r.x + 9.,
                r.cy(),
                text(&q["name"]),
                ui.pal.text,
                r.w - 16.,
            );
            ui.register(r, &format!("select:{i}"));
            y += 28.;
        }
        let w = ((a.w - 37.) / 3.).min(56.);
        let can = self.writable() && !self.dirty() && identity(self.q()).is_some();
        let running = self.q()["isRunning"] == true;
        let waiting = self.jobs.iter().any(|j| member(j, self.q()) && waiting(j));
        for (i, (id, label, enabled)) in [
            ("new", "New…", self.writable() && !self.dirty()),
            ("edit", "Rename…", can),
            (
                "delete",
                "Delete",
                can && self.q()["id"] != self.saved["defaultQueueId"],
            ),
        ]
        .into_iter()
        .enumerate()
        {
            ui.button(
                Rect::new(
                    a.x + (w + 8.) * i as f32 + if i == 2 { 21. } else { 0. },
                    y + 13.,
                    w + if i == 1 { 21. } else { 0. },
                    26.,
                ),
                id,
                label,
                false,
                enabled,
            );
        }
        ui.button(
            Rect::new(a.x, y + 49., 71., 26.),
            "start",
            "Start now",
            false,
            can && (!running || waiting),
        );
        ui.button(
            Rect::new(a.x + 79., y + 49., 45., 26.),
            "stop",
            "Stop",
            false,
            can && running,
        );
    }
    fn queue_list(&self, ui: &mut Ui<'_, '_>, a: Rect) -> f32 {
        if self.queues().is_empty() {
            ui.label(area_row(a, 8.), "No queues.", false);
        }
        for (i, q) in self.queues().iter().enumerate() {
            let y = a.y + i as f32 * 100.;
            if y > ui.clip.bottom() || y + 99. < ui.clip.y {
                continue;
            }
            let jobs = self.jobs.iter().filter(|j| member(j, q));
            let count = jobs.clone().count();
            let held = jobs.filter(|j| waiting(j)).count();
            let running = q["isRunning"] == true;
            let state = if !running {
                "stopped".into()
            } else if held > 0 {
                format!("running, {held} waiting for Start")
            } else {
                "running".into()
            };
            let quota = if q["quotaEnabled"] == true {
                let digits = number(&q["quotaBytes"]).to_string();
                let mut grouped = String::new();
                for (i, c) in digits.chars().enumerate() {
                    if i > 0 && (digits.len() - i).is_multiple_of(3) {
                        grouped.push(',');
                    }
                    grouped.push(c);
                }
                format!("; quota {grouped} bytes")
            } else {
                String::new()
            };
            ui.p.text(
                Face::Semibold,
                13.,
                a.x,
                y + 16.5,
                &format!("{} — {state}", text(&q["name"])),
                ui.pal.text,
                a.w,
            );
            ui.label(
                Rect::new(a.x, y + 26., a.w, 24.),
                &format!(
                    "{count} downloads; max {} concurrent{quota}",
                    q["maxConcurrentDownloads"]
                ),
                false,
            );
            let mut x = a.x;
            for (id, label, w, enabled) in [
                ("edit", "Edit", 41., true),
                ("files", "Files", 45., self.has("jobs")),
                ("start", "Start", 45., !running || held > 0),
                ("stop", "Stop", 45., running),
                ("moveup", "Move up", 66., i > 0),
                ("movedown", "Move down", 81., i + 1 < self.queues().len()),
                (
                    "delete",
                    "Delete",
                    56.,
                    q["id"] != self.saved["defaultQueueId"],
                ),
            ] {
                if id == "moveup" {
                    x += 20.;
                }
                ui.button(
                    Rect::new(x, y + 53., w, 26.),
                    &format!("{id}:{i}"),
                    label,
                    false,
                    self.writable() && enabled && identity(q).is_some(),
                );
                x += 8. + w;
            }
            if i + 1 < self.queues().len() {
                ui.p.fill(Rect::new(a.x, y + 87., a.w, 1.), ui.pal.line);
            }
        }
        100. * self.queues().len() as f32
    }
    fn limits(&mut self, ui: &mut Ui<'_, '_>, a: Rect, scheduler: bool) -> f32 {
        let can = !scheduler || self.can_schedule();
        let on = if scheduler { self.q() } else { &self.editor }["quotaEnabled"] == true;
        let y = if scheduler {
            ui.label(area_row(a, 0.), "Queue limits", true);
            34.
        } else {
            ui.label(area_row(a, -7.), "Queue name", false);
            ui.input(self, area_row(a, 20.), "name", can);
            62.
        };
        ui.label(
            area_row(a, y - 7.),
            if scheduler {
                "Files at the same time"
            } else {
                "Download files at the same time (1–16)"
            },
            false,
        );
        ui.input(
            self,
            Rect::new(a.x, a.y + y + 20., if scheduler { 220. } else { a.w }, 30.),
            "maxConcurrentDownloads",
            can,
        );
        ui.check(
            area_row(a, y + 56.),
            "quota",
            "Enable download limit",
            on,
            can,
        );
        for (dx, dy, width, key, label) in if scheduler {
            [
                (28., 125., 220., "quotaBytes", "Download limit (MB)"),
                (28., 186., 220., "quotaWindowHours", "Per (hours)"),
            ]
        } else {
            [
                (28., 155., 220., "quotaBytes", "Download no more than (MB)"),
                (256., 155., 140., "quotaWindowHours", "Every (hours)"),
            ]
        } {
            ui.label(Rect::new(a.x + dx, a.y + dy, width, 16.), label, false);
            ui.input(
                self,
                Rect::new(a.x + dx, a.y + dy + 20., width, 30.),
                key,
                on && can,
            );
        }
        let (dy, hint) = if scheduler {
            (
                247.,
                "Apply changes the limits only. How much of the quota is used, and when it starts again, stay as they are.",
            )
        } else {
            (
                217.,
                "The quota must be a positive number of MB, up to 10,485,760.",
            )
        };
        ui.paragraph(area_row(a, dy), hint, false) - a.y
    }
    fn destination_button(&self, ui: &mut Ui<'_, '_>, r: Rect) {
        let dest = self.destination.and_then(|i| self.queues().get(i));
        let available = self.queues().len() > 1;
        let label = dest.map(|q| text(&q["name"])).unwrap_or(if available {
            "Choose a queue"
        } else {
            "No other queue"
        });
        ui.select_box(
            r,
            "destination",
            label,
            !self.offline && !self.uncertain && available,
        );
    }
    fn file_list(&self, ui: &mut Ui<'_, '_>, a: Rect, scheduler: bool) -> f32 {
        let files = self.files();
        let h = if scheduler { 44. } else { 31. };
        let top = if scheduler {
            ui.label(area_row(a, 0.), "Downloads in this queue", true);
            ui.paragraph(area_row(a,34.),"All downloads in this queue, also finished and failed ones. Set the order of waiting downloads with the same priority, or move a download to another queue. Running downloads go on. Apply saves the changes.",false)+11.
        } else {
            ui.paragraph(a,"Choose the order of waiting downloads within the same priority. Transfers already running continue. If downloads join or leave, reopen to reorder.",false)+12.
        };
        let header = if scheduler { 0. } else { 28. };
        let card = Rect::new(a.x, top, a.w, 3. + header + files.len().max(1) as f32 * h);
        ui.p.frame(card, 8., ui.pal.pane, ui.pal.line);
        let y = top + 1.5;
        let columns = [
            (10., a.w - 270., "File name", false),
            (a.w - 244., 64., "Size", true),
            (a.w - 164., 74., "Status", false),
            (a.w - 74., 64., "Time left", true),
        ];
        if !scheduler {
            ui.p.rbox(
                Rect::new(a.x + 1., top + 1., a.w - 2., header),
                7.,
                if ui.pal.text[0] > 128 {
                    [32; 3]
                } else {
                    ui.pal.field
                },
            );
            for (dx, w, label, right) in columns {
                let offset = if right {
                    w - ui.p.measure(Face::Ui, 12., label)
                } else {
                    0.
                };
                ui.label(Rect::new(a.x + dx + offset, y, w, 28.), label, false);
            }
        }
        let y = y + header;
        if files.is_empty() {
            ui.label(
                Rect::new(a.x, y, a.w, h),
                "No downloads in this queue.",
                false,
            );
        }
        for (i, j) in files.iter().enumerate() {
            let r = Rect::new(a.x + 1., y + i as f32 * h, a.w - 2., h);
            if r.bottom() < ui.clip.y || r.y > ui.clip.bottom() {
                continue;
            }
            if i == self.file {
                ui.p.fill(r, ui.pal.selection);
            }
            if i > 0 {
                ui.p.fill(Rect::new(r.x, r.y, r.w, 1.), ui.pal.line);
            }
            let icon = Rect::new(a.x + 13., r.cy() - 6., 9., 12.);
            ui.p.rbox(
                icon,
                1.,
                if ui.pal.text[0] > 128 {
                    [225, 219, 235]
                } else {
                    ui.pal.muted
                },
            );
            for dy in [5., 7., 9.] {
                ui.p.fill(Rect::new(icon.x + 2., icon.y + dy, 5., 1.), ui.pal.faint);
            }
            let size = file_size(&j["totalBytes"]);
            let mut status = text(&j["state"]).to_owned();
            if let Some(first) = status.get_mut(..1) {
                first.make_ascii_uppercase();
            }
            let name = text(&j["fileName"]);
            if scheduler {
                ui.p.text(
                    Face::Ui,
                    12.5,
                    a.x + 39.,
                    r.y + 14.,
                    name,
                    ui.pal.text,
                    a.w - 48.,
                );
                ui.label(
                    Rect::new(a.x + 39., r.y + 22., a.w - 48., 16.),
                    &format!("{size} · {status}"),
                    false,
                );
            } else {
                for (col, ((dx, w, _, right), v)) in columns
                    .into_iter()
                    .zip([
                        name,
                        &size,
                        &status,
                        j["estimatedRemaining"].as_str().unwrap_or("—"),
                    ])
                    .enumerate()
                {
                    let shift = if right {
                        (w - ui.p.measure(Face::Ui, 12.5, v)).max(0.)
                    } else if col == 0 {
                        20.
                    } else {
                        0.
                    };
                    ui.p.text(
                        Face::Ui,
                        12.5,
                        a.x + dx + shift,
                        r.cy(),
                        v,
                        if col < 2 { ui.pal.text } else { ui.pal.muted },
                        (w - shift + 1.).max(0.),
                    );
                }
            }
            ui.register(r, &format!("file:{}", text(&j["id"])));
        }
        let y = card.bottom() + if scheduler { 11. } else { 12. };
        let can = self.writable()
            && self.has("jobs")
            && identity(self.q()).is_some()
            && self.file < files.len();
        let same = |i: usize| {
            can && files
                .get(i)
                .is_some_and(|j| j["priority"] == files[self.file]["priority"])
        };
        ui.button(
            Rect::new(a.x, y, 66., 26.),
            "up",
            "Move up",
            false,
            self.file > 0 && same(self.file - 1),
        );
        ui.button(
            Rect::new(a.x + 74., y, 81., 26.),
            "down",
            "Move down",
            false,
            same(self.file.saturating_add(1)),
        );
        let compact = !scheduler && a.w >= 553.;
        let x = a.x + if compact { 185. } else { 0. };
        let y = y + if compact { 0. } else { 37. };
        let can = can && self.has("queueConditionalMove");
        ui.button(
            Rect::new(x, y, 129., 26.),
            "detach",
            "Remove from queue",
            false,
            can,
        );
        let dest_width = if scheduler { 106. } else { 123. };
        self.destination_button(ui, Rect::new(x + 137., y, dest_width, 26.));
        ui.button(
            Rect::new(
                x + 145. + dest_width,
                y,
                if scheduler { 49. } else { 99. },
                26.,
            ),
            "move",
            if scheduler { "Move" } else { "Move to queue" },
            false,
            can && self.destination.is_some(),
        );
        if scheduler {
            let end=ui.paragraph(Rect::new(x,y+37.,a.w,17.),&format!("{} downloads in this queue. The order counts among downloads with the same priority.",files.len()),false);
            return ui.paragraph(Rect::new(x,end+11.,a.w,35.),"Apply saves moves and removals first, then the order. If downloads joined or left the queue in the meantime, the order is not saved; set it again.",false)-a.y;
        }
        y - a.y + 26.
    }
}
fn file_size(bytes: &Value) -> String {
    let Some(mut n) = bytes.as_f64().filter(|n| *n >= 0.) else {
        return "—".into();
    };
    for unit in ["B", "KB", "MB", "GB", "TB", "PB", "EB"] {
        if n < 1024. || unit == "EB" {
            let places = if unit == "B" || n >= 100. {
                0
            } else if n >= 10. {
                1
            } else {
                2
            };
            return format!("{n:.places$} {unit}");
        }
        n /= 1024.;
    }
    unreachable!()
}
fn area_row(a: Rect, dy: f32) -> Rect {
    Rect::new(a.x, a.y + dy, a.w, 30.)
}

impl Queues {
    fn schedule_view(&mut self, ui: &mut Ui<'_, '_>, a: Rect) -> f32 {
        let can = self.can_schedule();
        ui.label(area_row(a, 0.), "Schedules", true);
        let Some(i) = self.schedule else {
            let calendar = Rect::new(a.cx() - 14., a.y + 101., 28., 26.);
            ui.p.frame(calendar, 4., ui.pal.pane, ui.pal.muted);
            ui.p.fill(
                Rect::new(calendar.x, calendar.y + 6., 28., 1.),
                ui.pal.muted,
            );
            for i in 0..6 {
                ui.p.fill(
                    Rect::new(
                        calendar.x + 5. + (i % 3) as f32 * 7.,
                        calendar.y + 10. + (i / 3) as f32 * 7.,
                        4.,
                        4.,
                    ),
                    ui.pal.muted,
                );
            }
            ui.p.text_center(
                Face::Ui,
                13.,
                area_row(a, 139.),
                "No schedules yet for this queue.",
                ui.pal.muted,
            );
            ui.button(
                Rect::new(a.cx() - 62.5, a.y + 175., 125., 30.),
                "newSchedule",
                "+ New schedule",
                true,
                can,
            );
            return 265.;
        };
        let s = self.schedules()[i].clone();
        let locked = self.trigger_locked(&s);
        let timing = can && !locked;
        let queue = text(&self.q()["name"]).to_owned();
        let r = |dx, dy, w| Rect::new(a.x + dx, a.y + dy, w, 30.);
        let row = |dy| area_row(a, dy);
        let start = form::minutes(&s["startTime"]);
        let stop = form::minutes(&s["stopTime"]);
        let days = text(&s["days"]);
        let interval = if !text(&s["startDate"]).trim().is_empty() {
            text(&s["startDate"])
        } else if days == DAYS.join(",") {
            "every day"
        } else {
            days
        };
        let range = if s["enabled"] == false {
            "disabled".to_owned()
        } else if s["timedStartEnabled"] == false {
            "on startup".to_owned()
        } else if text(&s["stopTime"]).trim().is_empty() {
            format!("starts {}", text(&s["startTime"]))
        } else {
            format!("{}–{}", text(&s["startTime"]), text(&s["stopTime"]))
        };
        ui.p.frame(
            Rect::new(a.x, a.y + 34., a.w, 88.),
            7.,
            ui.pal.pane,
            ui.pal.line,
        );
        ui.label(
            r(12., 39., a.w - 24.),
            &format!("{queue} · {range} {interval}"),
            false,
        );
        let step = (a.w - 24.) / 24.;
        for hour in 0..24 {
            let active = start.is_some_and(|from| {
                let lo = hour * 60;
                let hi = lo + 60;
                match stop {
                    Some(to) if to > from => hi > from && lo < to,
                    Some(to) => hi > from || lo < to,
                    None => lo <= from && from < hi,
                }
            }) && s["enabled"] == true
                && s["timedStartEnabled"] != false;
            ui.p.fill(
                Rect::new(a.x + 12. + step * hour as f32, a.y + 68., step - 1., 20.),
                if active { ui.pal.accent } else { ui.pal.line },
            );
        }
        for (i, t) in ["00", "06", "12", "18", "24"].iter().enumerate() {
            ui.label(r(12. + (a.w - 37.) * i as f32 / 4., 87., 24.), t, false);
        }
        let multiple = self
            .schedules()
            .iter()
            .filter(|s| s["queueId"] == self.q()["id"])
            .count()
            > 1;
        ui.select_box(
            r(0., 133., a.w - 227.),
            "cycle",
            &format!("{} — {queue}", text(&s["name"])),
            !self.offline && !self.uncertain && multiple,
        );
        ui.button(
            Rect::new(a.right() - 219., a.y + 135., 95., 26.),
            "newSchedule",
            "New schedule",
            false,
            can,
        );
        ui.button(
            Rect::new(a.right() - 116., a.y + 135., 116., 26.),
            "removeSchedule",
            "Remove schedule",
            false,
            can,
        );
        ui.label(
            row(167.),
            if locked {
                "Edit this schedule’s completion actions and timing on its PC."
            } else {
                "Edits are preserved when you switch schedules. Apply saves them; Close discards unsaved changes."
            },
            false,
        );
        let split = (a.w * 0.4).min(240.);
        ui.label(r(0., 195., split), "Queue", false);
        ui.label(
            r(split + 8., 195., a.w - split - 8.),
            "Schedule name",
            false,
        );
        ui.select_box(
            r(0., 222., split),
            "target",
            &queue,
            timing && self.queues().len() > 1,
        );
        ui.input(self, r(split + 8., 222., a.w - split - 8.), "name", can);
        let check = |ui: &mut Ui<'_, '_>, dy, key: &str, label: &str, enabled| {
            let inside = matches!(
                key,
                "openFileWhenDone" | "exitWhenDone" | "shutdownWhenDone"
            );
            ui.check(
                if inside {
                    Rect::new(a.x + 12., a.y + dy, a.w - 24., 19.)
                } else {
                    row(dy)
                },
                &format!("check:{key}"),
                label,
                s[key].as_bool().unwrap_or(key == "timedStartEnabled"),
                can && enabled,
            )
        };
        check(ui, 257.5, "enabled", "Enable schedule", timing);
        let time_width = ((a.w - 46.) / 2.).clamp(1., 140.);
        let stop_x = time_width + 8.;
        for (dx, key, label) in [
            (0., "startTime", "Start time"),
            (stop_x, "stopTime", "Stop time (optional)"),
        ] {
            ui.label(r(dx, 286., time_width), label, false);
            ui.input(self, r(dx, 313., time_width), key, timing);
        }
        ui.button(
            Rect::new(a.x + stop_x + time_width + 8., a.y + 317., 30., 26.),
            "clearStop",
            "×",
            false,
            timing,
        );
        ui.label(row(347.), "Days", false);
        let day_width = ((a.w - 70.) / 7.).min(54.4);
        let day_gap = (day_width - 28.).clamp(2., 8.);
        for (i, d) in DAYS.iter().enumerate() {
            ui.button(
                Rect::new(
                    a.x + day_width * i as f32,
                    a.y + 374.,
                    day_width - day_gap,
                    25.,
                ),
                &format!("day:{d}"),
                d,
                days.split(',').any(|v| v.trim() == *d),
                timing,
            );
        }
        let every = r(day_width * 7., 372., 64.);
        ui.p.text_center(
            Face::Ui,
            12.,
            every,
            "Every day",
            if timing { ui.pal.accent } else { ui.pal.muted },
        );
        if timing {
            ui.register(every, "every");
        }
        ui.label(row(403.), "One-time date (optional, YYYY-MM-DD)", false);
        ui.input(self, r(0., 430., 220.), "startDate", timing);
        check(
            ui,
            465.5,
            "siteTransfers",
            "Also pause remote transfers at the stop time, and resume them at the start time",
            self.has("sites"),
        );
        let system = self.completion_actions();
        let power = system && s["shutdownWhenDone"] == true;
        ui.p.frame(
            Rect::new(a.x, a.y + 501., a.w, 206.),
            8.,
            ui.pal.pane,
            ui.pal.line,
        );
        ui.p.text(
            Face::Semibold,
            12.,
            a.x + 12.,
            a.y + 521.,
            "When the queue finishes",
            ui.pal.text,
            a.w - 24.,
        );
        check(
            ui,
            537.,
            "openFileWhenDone",
            "Open the download that finishes the queue",
            system,
        );
        check(
            ui,
            564.,
            "exitWhenDone",
            "Exit Inbound when the queue finishes",
            system,
        );
        check(
            ui,
            591.,
            "shutdownWhenDone",
            "Turn off the computer when the queue finishes",
            system,
        );
        let mode = match text(&s["shutdownMode"]).to_ascii_lowercase().as_str() {
            "restart" => "Restart",
            "logoff" => "Log off",
            _ => "Shut down",
        };
        ui.label(r(12., 611., 200.), "Computer action", false);
        ui.select_box(r(12., 638., 200.), "mode", mode, can && power);
        ui.check(
            r(220., 628., a.w - 232.),
            "check:forceShutdown",
            if self.completion_host == CompletionHost::Linux {
                "Ignore shutdown inhibitors"
            } else {
                "Force the selected computer action"
            },
            self.completion_host.supports_force(&s) && s["forceShutdown"] == true,
            can && power && self.completion_host.supports_force(&s),
        );
        ui.check(
            r(12., 670., a.w - 24.),
            "allow",
            "Allow exit and computer actions (shut down, restart, log off) when downloads finish",
            self.draft["allowSystemCompletionActions"] == true,
            can && system && self.has("programSettings"),
        );
        ui.label(row(712.), "Queue run options", true);
        check(
            ui,
            740.,
            "startOnHostStartup",
            "Start this queue when Inbound starts",
            timing,
        );
        check(
            ui,
            770.,
            "timedStartEnabled",
            "Start this queue at the scheduled time",
            timing,
        );
        let repeat = !s["repeatEveryMinutes"].is_null();
        let can_repeat = timing && s["timedStartEnabled"] != false;
        ui.check(
            r(0., 809., (a.w - 160.).min(280.)),
            "repeat",
            "Periodically check completed files for changes",
            repeat,
            can_repeat || (timing && repeat),
        );
        ui.input(
            self,
            r((a.w - 150.).min(288.), 810., 80.),
            "repeatEveryMinutes",
            can_repeat && repeat,
        );
        ui.label(r((a.w - 62.).min(376.), 810., 62.), "minutes", false);
        ui.paragraph(
            row(851.),
            "Checks whether finished files have changed on the server and downloads them again if so. It checks between the schedule’s start and stop times.",
            false,
        );
        let retry = !self.q()["retryLimit"].is_null();
        ui.check(
            r(0., 900., 208.),
            "retry",
            "Limit retries after a file fails",
            retry,
            can,
        );
        ui.input(self, r(216., 901., 80.), "retryLimit", can && retry);
        ui.label(
            row(935.),
            "Unchecked: unlimited retries. Use 0 to disable retries or 1–100 to limit them.",
            false,
        );
        980.
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mdshared_ui::host::KeyPress;

    fn key(name: KeyName, shift: bool, repeat: bool) -> Event {
        let mut k = KeyPress {
            name: Some(name),
            mods: Default::default(),
            text: None,
            repeat,
        };
        k.mods.shift = shift;
        Event::Key(k)
    }

    #[test]
    fn discard_defaults_to_keep_and_reopening_resets_focus() {
        let mut q = Queues {
            page: Page::Scheduler,
            draft: json!({"queues":[]}),
            ..Default::default()
        };
        let enter = key(KeyName::Enter, false, false);
        q.action("queue.cancel");
        let cancel = q.confirmation_action(&enter).unwrap();
        assert_eq!(cancel, "queue.cancel");
        q.action(cancel);
        assert!(q.dirty() && !q.discard);
        q.action("queue.cancel");
        q.confirmation_action(&key(KeyName::Tab, false, false));
        assert_eq!(q.confirmation_id(), Some("queue.discard"));
        q.action("queue.cancel");
        q.action("queue.cancel");
        assert_eq!(q.confirmation_action(&enter), Some("queue.cancel"));
        q.confirmation_action(&key(KeyName::Tab, true, false));
        assert_eq!(q.confirmation_action(&enter), Some("queue.discard"));
    }

    #[test]
    fn delete_keyboard_cycles_destination_and_never_repeats_confirmation() {
        let mut q = Queues {
            page: Page::Delete,
            draft: json!({"queues":[{}, {}, {}]}),
            destination: Some(1),
            ..Default::default()
        };
        let space = key(KeyName::Space, false, false);
        let tab = key(KeyName::Tab, false, false);
        assert_eq!(q.confirmation_action(&space), Some("queue.cancel"));
        q.confirmation_action(&tab);
        let change = q.confirmation_action(&space).unwrap();
        assert_eq!(change, "queue.destination");
        q.action(change);
        assert_eq!(q.destination, Some(2));
        q.confirmation_action(&tab);
        assert_eq!(
            q.confirmation_action(&key(KeyName::Enter, false, true)),
            None
        );
        assert_eq!(q.confirmation_action(&space), Some("queue.confirm"));
        assert_eq!(q.confirmation_action(&space), Some("queue.cancel"));
        q.confirmation_action(&key(KeyName::Tab, true, false));
        assert_eq!(q.confirmation_id(), Some("queue.confirm"));
        assert_eq!(
            q.confirmation_action(&key(KeyName::Escape, false, false)),
            Some("queue.cancel")
        );
    }
}
