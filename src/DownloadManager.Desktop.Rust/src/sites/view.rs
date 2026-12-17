use super::*;
#[path = "navigation.rs"]
pub(super) mod navigation;
#[path = "oauth.rs"]
pub(super) mod oauth;
#[path = "preview.rs"]
pub(super) mod preview;
use crate::list::timestamp;
use mdshared_ui::gfx::Rgb;
mod grid;
mod onboarding;
mod trust_review;

pub(super) fn kind_label(v: &Value) -> String {
    match text(v, "kind") {
        "drive" => "Drive".into(),
        "webdav" => "WebDAV".into(),
        "onedrive" => "OneDrive".into(),
        "dropbox" => "Dropbox".into(),
        kind => kind.to_uppercase(),
    }
}

#[derive(Default)]
pub(super) struct RowBar {
    bar: crate::scrollbar::Bar,
    track: Rect,
    max: usize,
    page: usize,
}

struct Ui<'a, 'p> {
    bars: [RowBar; 4],
    p: &'a mut Painter<'p>,
    pal: Palette,
    hit: &'a mut dyn FnMut(Rect, &str),
    active: bool,
    host: Option<String>,
    toolbar_bulk: &'static str,
    pointer: (f32, f32),
}
fn r(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::new(x, y, w.max(0.), h.max(0.))
}
fn date(v: &Value, k: &str) -> String {
    text(v, k)
        .chars()
        .take(16)
        .collect::<String>()
        .replace('T', " ")
}
fn delete_title(s: &Sites, request: &Value) -> String {
    let items = rows(request, "items");
    let target = match items {
        [item] => name(item).to_owned(),
        _ => format!("{} items", items.len()),
    };
    format!("Delete {target} on {}?", name(&s.site))
}
fn review_date(v: &Value) -> String {
    let stamp = text(v, "modified");
    let months = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    if let (Some(year), Some(month), Some(day), Some(time)) = (
        stamp.get(..4),
        stamp
            .get(5..7)
            .and_then(|s| s.parse::<usize>().ok())
            .and_then(|m| months.get(m.wrapping_sub(1))),
        stamp.get(8..10),
        stamp.get(11..16),
    ) {
        return format!("{} {month} {year} {time}", day.trim_start_matches('0'));
    }
    "Date unknown".into()
}
fn page_size(h: f32, line: f32) -> usize {
    (h / line).floor().max(1.) as usize
}
fn here(v: &Value) -> &str {
    match text(v, "here") {
        "same" => "Same",
        "olderHere" => "Older here",
        "someOfIt" => "Some of it",
        "notHere" => "Not here",
        "different" => "Different",
        "folderHere" => "Folder here",
        _ => "",
    }
}
struct PaneGrid {
    card: Rect,
    pc: bool,
    parent: bool,
}

struct PaneView<'a> {
    grid: PaneGrid,
    local: bool,
    second: bool,
    star: Option<bool>,
    linked: bool,
    title: &'a str,
    visible: &'a [(usize, &'a str)],
}

impl PaneGrid {
    fn header_extra(&self) -> f32 {
        if self.pc { 4. } else { 0. }
    }

    fn region(&self) -> Rect {
        let b = self.card;
        let offset = self.header_extra() + if self.parent { 31. } else { 0. };
        r(b.x, b.y + offset, b.w, b.h - offset)
    }
}

impl Sites {
    pub(super) fn row_scroll(&mut self, i: usize) -> &mut usize {
        match i {
            0 => &mut self.home_scroll,
            1 => &mut self.local.scroll,
            2 => &mut self.remote.scroll,
            _ => &mut self.transfer_scroll,
        }
    }

    pub(super) fn scroll_event(&mut self, event: &Event) -> bool {
        use mdshared_ui::host::Button::Left;
        if matches!(
            event,
            Event::Focus(false) | Event::Scale(_) | Event::PressLost { button: Left }
        ) {
            self.scrolling = None;
            for row in &mut self.bars {
                row.bar.offset(event, 0., 0., 0.);
            }
            return false;
        }
        if self.scrolling.is_none()
            && (self.modal()
                || self.pending.is_some()
                || self.home.menu_open()
                || self.filter_menu_open()
                || self.grid_pressed())
        {
            return false;
        }
        let i = match *event {
            Event::Press { x, y, button, .. } => {
                let Some(i) = self
                    .bars
                    .iter()
                    .position(|b| b.max > 0 && b.track.contains(x, y))
                else {
                    return false;
                };
                if button != Left {
                    return true;
                }
                self.scrolling = Some(i);
                i
            }
            Event::PointerMove { x, y } => {
                let Some(i) = self.scrolling else {
                    // Hover never takes a move away from a row drag or editor.
                    for row in &mut self.bars {
                        row.bar.offset(event, 0., 0., 0.);
                    }
                    return false;
                };
                self.pointer = (x, y);
                i
            }
            Event::Release { button: Left, x, y } => {
                let Some(i) = self.scrolling.take() else {
                    return false;
                };
                self.pointer = (x, y);
                i
            }
            _ => return false,
        };
        let current = *self.row_scroll(i);
        let row = &mut self.bars[i];
        if let Some(next) = row
            .bar
            .offset(event, current as f32, row.max as f32, row.page as f32)
        {
            *self.row_scroll(i) = next.round() as usize;
        }
        true
    }

    // Only listing rows participate in selection, drag and Explorer drops.
    // Keep the full card in regions for wheel routing, including its header.
    pub(super) fn grid_region(&self, left: bool) -> Rect {
        self.pane_grid(left).region()
    }

    fn pane_grid(&self, left: bool) -> PaneGrid {
        if left {
            return PaneGrid {
                card: self.regions[1],
                pc: false,
                parent: false,
            };
        }
        let b = self.regions[2];
        let pc = !self.has_second()
            && !self.managed()
            && crate::local_desktop(&self.hello)
            && b.w >= 480.;
        let parent = b.w >= 480.
            && b.h >= 212.
            && self.remote.ready
            && !self.remote.path.trim_matches('/').is_empty();
        PaneGrid {
            card: b,
            pc,
            parent,
        }
    }

    pub fn draw(
        &mut self,
        p: &mut Painter<'_>,
        bounds: Rect,
        dark: bool,
        hit: &mut dyn FnMut(Rect, &str),
    ) {
        self.draw_workspace(p, bounds, bounds, dark, hit);
    }
    pub fn draw_workspace(
        &mut self,
        p: &mut Painter<'_>,
        bounds: Rect,
        workspace: Rect,
        dark: bool,
        hit: &mut dyn FnMut(Rect, &str),
    ) {
        self.caret = None;
        self.regions = [Rect::default(); 4];
        if !self.visible {
            return;
        }
        self.poll_local();
        let pal = if dark { DARK } else { LIGHT };
        let clip = p.clip(bounds);
        p.fill(
            bounds,
            if dark && (self.id().is_empty() || self.home.reviewing) {
                [24; 3]
            } else {
                pal.page
            },
        );
        // Keep the grab across paints, but retire any lane omitted this frame.
        for row in &mut self.bars {
            row.max = 0;
        }
        let mut u = Ui {
            bars: std::mem::take(&mut self.bars),
            p,
            pal,
            hit,
            active: !self.modal() && self.pending.is_none(),
            toolbar_bulk: "",
            pointer: self.pointer,
            host: (self.managed() || !crate::local_desktop(&self.hello)).then(|| self.machine()),
        };
        let b = bounds;
        let message = if self.pending.is_some() {
            "Working…"
        } else if self.local_rx.is_some() {
            "Reading folder…"
        } else {
            &self.notice
        };
        let gap = if message.is_empty() { 0. } else { 26. };
        u.label(r(b.x, b.bottom() - gap, b.w, gap), message, pal.muted);
        let h = self.layout_transfers(b, gap);
        let area = r(b.x, b.y, b.w, b.h - h - gap);
        let c = u.p.clip(area);
        if self.id().is_empty() || self.home.reviewing {
            u.home(self, area.inset(14.))
        } else {
            u.browser(self, r(area.x + 10., area.y, area.w - 20., area.h - 10.))
        }
        u.p.restore(c);
        u.transfers(self, r(b.x, b.bottom() - h - gap, b.w, h));
        self.bars = std::mem::take(&mut u.bars);
        for row in &mut self.bars {
            if !u.active || row.max == 0 {
                // Even if a refresh removes the bar, consume its release.
                row.bar.clear();
                row.max = 0;
            }
        }
        u.p.restore(clip);
        if !self.modal() {
            self.navigation_menu(u.p, &pal, workspace);
            self.home_menu(u.p, &pal, workspace);
        }
        if self.modal() {
            u.active = self.pending.is_none();
            u.p.fill_a(workspace, [0; 3], if dark { 0.54 } else { 0.28 });
            u.dialog(self, workspace.inset(10.));
            if let Some(e) = self.fields.get_mut(self.focus)
                && e.bounds.w > 0.
            {
                e.input.draw_menu(u.p, &pal, workspace)
            }
        }
    }
}
impl Ui<'_, '_> {
    fn wrap(&mut self, lines: &[String], face: Face, width: f32) -> Vec<String> {
        let mut wrapped = vec![];
        for line in lines {
            let mut buf = String::new();
            for c in line.chars() {
                if c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}') {
                    buf.extend(c.escape_default())
                } else {
                    buf.push(c)
                }
                if buf.len() >= 512
                    || (buf.len() as f32 * 14. >= width && self.p.measure(face, 12., &buf) > width)
                {
                    let last = buf.pop().unwrap();
                    wrapped.push(std::mem::take(&mut buf));
                    buf.push(last)
                }
            }
            wrapped.push(buf)
        }
        wrapped
    }
    fn lines(&mut self, s: &mut Sites, b: Rect, lines: &[String]) {
        // Wrap, rather than ellipsize, exact paths, host keys and fingerprints.
        let wrapped = self.wrap(lines, Face::Mono, b.w - 20.);
        let n = page_size(b.h, 21.);
        s.last_page = wrapped.len().saturating_sub(1) / n;
        s.page = s.page.min(s.last_page);
        for (i, line) in wrapped.iter().skip(s.page * n).take(n).enumerate() {
            self.p.text(
                Face::Mono,
                12.,
                b.x,
                b.y + 10. + 21. * i as f32,
                line,
                self.pal.text,
                b.w,
            );
        }
    }
    fn dialog(&mut self, s: &mut Sites, b: Rect) {
        let pal = self.pal;
        for e in &mut s.fields {
            e.bounds = Rect::default()
        }
        s.last_page = 0;
        if let Some(request) = s.pending_count() {
            self.active = true; // Cancel remains available while counting.
            let w = b.w.min(520.);
            let title = delete_title(s, request);
            let panel = self.review_panel(b, w, b.h.min(192.), &title);
            self.p.text(
                Face::Ui,
                13.,
                panel.x + 19.,
                panel.y + 80.5,
                "Counting files and folders…",
                pal.text,
                w - 38.,
            );
            self.p.text(
                Face::Ui,
                12.,
                panel.x + 19.,
                panel.y + 110.,
                &endpoint(&s.site),
                pal.muted,
                w - 38.,
            );
            self.review_footer(s, panel, "disabled", "Delete on server");
            return;
        }
        if s.dialog == Dialog::SignIn {
            return self.oauth_dialog(s, b);
        }
        if s.preview.is_some() {
            return self.preview_dialog(s, b);
        }
        if s.dialog == Dialog::Conflict {
            if let Some(c) = s.conflict.take() {
                self.conflict_review(s, b, &c);
                s.conflict = Some(c);
            }
            return;
        }
        if let Some(mut c) = s.confirm.take() {
            if c.trust.is_some() {
                self.trust_review(s, b, &mut c);
                s.confirm = Some(c);
                return;
            }
            let deletion = matches!(c.cmd.0.as_str(), "sites.delete" | "sites.deleteFiles");
            if deletion {
                self.delete_review(s, b, &c)
            }
            s.confirm = Some(c);
            if deletion {
                return;
            }
        }
        let h = match s.dialog {
            Dialog::Form => {
                if s.advanced {
                    744_f32
                } else {
                    620.
                }
            }
            Dialog::Kinds => {
                if s.notice.is_empty() {
                    394.
                } else {
                    426.
                }
            }
            Dialog::Sync if s.linked_sync() => 350.,
            Dialog::Confirm
            | Dialog::Info
            | Dialog::Stars
            | Dialog::LocalStars
            | Dialog::Copy
            | Dialog::Second => 430.,
            _ => 264.,
        }
        .min(b.h);
        let w = b.w.min(match s.dialog {
            Dialog::Kinds => 660.,
            Dialog::Form => 640.,
            _ => 626.,
        });
        let mut submit = "";
        let mut label = "";
        let title = match s.dialog {
            Dialog::Form => format!(
                "{} {} remote",
                if s.editing {
                    "Edit"
                } else if matches!(text(&s.kind, "kind"), "sftp" | "ftp" | "s3") {
                    "Add an"
                } else {
                    "Add a"
                },
                text(&s.kind, "title")
            ),
            Dialog::Kinds => "Add a remote".into(),
            Dialog::Stars => "Starred folders".into(),
            Dialog::LocalStars => "Starred folders on this PC".into(),
            Dialog::Copy => "Copy to a remote".into(),
            Dialog::Second => "Choose the left pane".into(),
            Dialog::SecondPath => "Go to folder on the left".into(),
            Dialog::Sync => "One-way sync".into(),
            Dialog::Confirm | Dialog::Info => s
                .confirm
                .as_ref()
                .map(|c| c.title.clone())
                .unwrap_or_default(),
            Dialog::Address => "Open an address once".into(),
            Dialog::Keep => "Remember remote".into(),
            Dialog::Password | Dialog::SignIn => format!("Sign in · {}", name(&s.site)),
            Dialog::Path => "Go to folder".into(),
            Dialog::Rename => "Rename on the remote".into(),
            Dialog::Mkdir => "New folder".into(),
            Dialog::None | Dialog::Conflict => return,
        };
        let title = if let Some(host) = &self.host {
            format!("{title}  ·  {host}")
        } else {
            title
        };
        let onboarding = matches!(s.dialog, Dialog::Kinds | Dialog::Form);
        let panel = if onboarding {
            self.review_panel(b, w, h, &title)
        } else {
            let panel = r(b.x + (b.w - w) / 2., b.y + (b.h - h) / 2., w, h);
            crate::overlay::modal_shadow(self.p, panel, pal.dark);
            self.p.frame(panel, 10., pal.popup, pal.popup_line);
            self.title(r(panel.x + 19., panel.y + 19., panel.w - 38., 27.), &title);
            panel
        };
        let inner = panel.inset(19.);
        let body = if onboarding {
            r(inner.x, panel.y + 70., inner.w, panel.h - 140.)
        } else {
            r(inner.x, inner.y + 40., inner.w, inner.h - 111.)
        };
        let footer = if onboarding {
            panel.bottom() - 44.
        } else {
            inner.bottom() - 31.
        };
        match s.dialog {
            Dialog::Confirm | Dialog::Info => {
                if let Some(c) = s.confirm.take() {
                    self.lines(s, body, &c.lines);
                    if s.dialog == Dialog::Confirm && s.page == s.last_page {
                        self.btn(
                            r(inner.right() - 122., footer, 122., 31.),
                            "confirm",
                            &c.label,
                            !matches!(
                                c.cmd.0.as_str(),
                                "sites.deleteFiles" | "sites.delete" | "sites.remove"
                            ),
                        )
                    }
                    s.confirm = Some(c)
                }
            }
            Dialog::Kinds => {
                self.kind_cards(s, body);
                return self.onboarding_footer(s, inner, footer);
            }
            Dialog::Stars | Dialog::LocalStars | Dialog::Copy | Dialog::Second => {
                let copy = s.dialog == Dialog::Copy;
                let second = s.dialog == Dialog::Second;
                let local_stars;
                let items = if copy || second {
                    &s.sites[..]
                } else if s.dialog == Dialog::LocalStars {
                    local_stars = s.local_stars().to_vec();
                    &local_stars[..]
                } else {
                    rows(&s.site, "stars")
                };
                let offset = if copy {
                    self.label(
                        r(body.x, body.y, body.w, 22.),
                        &format!(
                            "From {} · {}  →  folder on the selected remote",
                            name(&s.site),
                            s.remote.path
                        ),
                        pal.muted,
                    );
                    s.caret =
                        self.editor(&mut s.fields[0], r(body.x, body.y + 23., body.w, 30.), true);
                    62.
                } else if second && (s.local_allowed() || has(&s.hello, "folders")) {
                    self.btn(
                        r(body.x, body.y, body.w, 30.),
                        "leftHost",
                        &s.machine(),
                        !s.has_second(),
                    );
                    35.
                } else {
                    0.
                };
                let n = page_size(body.h - offset, 35.);
                s.last_page = items.len().saturating_sub(1) / n;
                s.page = s.page.min(s.last_page);
                if items.is_empty() {
                    self.label(body, "Star a folder to find it here.", pal.muted)
                }
                for (i, v) in items.iter().skip(s.page * n).take(n).enumerate() {
                    let id = if second {
                        format!("left:{}", text(v, "id"))
                    } else if copy {
                        format!("to:{}", text(v, "id"))
                    } else {
                        format!("star:{}", i + s.page * n)
                    };
                    let label = if second {
                        endpoint(v)
                    } else {
                        v.as_str().unwrap_or_else(|| name(v)).to_owned()
                    };
                    self.btn(
                        r(body.x, body.y + offset + i as f32 * 35., body.w, 30.),
                        &id,
                        &label,
                        second && v["id"] == s.second.site["id"],
                    )
                }
            }
            Dialog::Form => {
                let shown = self.form_slots(s, body);
                if !shown.iter().any(|(i, _)| *i == s.focus) {
                    s.focus = shown.first().map_or(0, |(i, _)| *i)
                }
                let local = !s.managed() && s.local_allowed();
                let host = s.machine();
                let linked = format!("Linked folder on {host}");
                let key_available = local || s.editing && s.site["authMethod"] == "key";
                let removable = s.can_remove_passphrase();
                for (index, slot) in &shown {
                    let e = &mut s.fields[*index];
                    let label = match e.key.as_str() {
                        "localFolder" if !local => &linked,
                        "localFolder" => "Folder on this PC that goes with it (optional)",
                        "keyPassphrase" => "Key passphrase (if it has one)",
                        "remoteFolder" => "Starting folder on the server (optional)",
                        "key" if local => "Key file (OpenSSH or PuTTY .ppk)",
                        "key" if !local => "Private key",
                        _ => &e.label,
                    };
                    self.p.text(
                        Face::Ui,
                        12.,
                        slot.x,
                        slot.y + 10.,
                        label,
                        pal.muted,
                        slot.w,
                    );
                    let mut input = r(slot.x, slot.y + 21., slot.w, 30.);
                    if !local && e.key == "key" {
                        self.label(
                            input,
                            if key_available {
                                "Use the saved key on the Host"
                            } else {
                                "Local key files unavailable"
                            },
                            pal.muted,
                        );
                        continue;
                    }
                    if !e.choices.is_empty() {
                        let value = e
                            .choices
                            .iter()
                            .find(|v| v["value"] == e.field.text())
                            .map(|v| text(v, "title"))
                            .unwrap_or("");
                        if e.key == "authMethod" {
                            for (i, option) in e.choices.iter().enumerate() {
                                let selected = option["value"] == e.field.text();
                                let rect = r(input.x + i as f32 * 78., input.y, 78., 27.);
                                self.p.frame(
                                    rect,
                                    4.,
                                    if selected { pal.on } else { pal.popup },
                                    pal.line,
                                );
                                self.p.text_center(
                                    Face::Ui,
                                    12.,
                                    rect,
                                    text(option, "title"),
                                    if selected { pal.text } else { pal.muted },
                                );
                                if key_available && !selected {
                                    self.hit(rect, &format!("choice:{index}"))
                                }
                            }
                            continue;
                        }
                        self.btn(
                            input,
                            &format!("choice:{index}"),
                            &format!("{value}  ›"),
                            false,
                        );
                    } else {
                        if local && matches!(e.key.as_str(), "localFolder" | "key") {
                            input.w -= 79.;
                            self.btn(
                                r(input.right() + 7., input.y, 72., 30.),
                                if e.key == "key" { "keyFile" } else { "browse" },
                                "Browse…",
                                false,
                            )
                        } else if removable && e.key == "keyPassphrase" {
                            input.w -= 149.;
                            self.btn(
                                r(input.right() + 7., input.y, 142., 30.),
                                "removePassphrase",
                                if s.setup.remove_passphrase {
                                    "✓ Remove saved"
                                } else {
                                    "Remove saved"
                                },
                                s.setup.remove_passphrase,
                            )
                        }
                        let focus = *index == s.focus;
                        if let Some(c) = self.editor(e, input, focus) {
                            s.caret = Some(c)
                        }
                    }
                }
                let clear = s.value("tls") == "none"
                    || ["url", "endpoint"]
                        .iter()
                        .any(|k| s.value(k).to_ascii_lowercase().starts_with("http://"));
                let note = text(&s.kind, "note")
                    .replace("this PC", &host)
                    .replace("This PC", &host);
                self.label(
                    r(body.x, body.bottom() - 57., body.w, 23.),
                    if clear {
                        "Not encrypted. Your credentials and files may be exposed."
                    } else if s.editing {
                        "Leave secret fields blank to keep saved credentials for the same account."
                    } else {
                        &note
                    },
                    if clear { pal.warn } else { pal.muted },
                );
                return self.onboarding_footer(s, inner, footer);
            }
            Dialog::Sync if s.linked_sync() => {
                for (i, line) in s.sync_summary().iter().enumerate() {
                    self.label(
                        r(body.x, body.y + i as f32 * 24., body.w, 24.),
                        line,
                        pal.muted,
                    );
                }
                for (i, row) in s.sync_buttons().iter().enumerate() {
                    if !row.is_empty() {
                        self.toolbar(r(body.x, body.y + 59. + i as f32 * 43., body.w, 32.), row);
                    }
                }
            }
            Dialog::Sync => {
                let host = s.machine();
                let remote = format!("Remote: {}", name(&s.site));
                let download = format!("{remote} → {host}");
                let upload = format!("{host} → {remote}");
                self.label(
                    r(body.x, body.y, body.w, 25.),
                    &format!("{host} · {}", s.local.path),
                    pal.muted,
                );
                self.label(
                    r(body.x, body.y + 23., body.w, 25.),
                    &format!("{remote} · {}", s.remote.path),
                    pal.muted,
                );
                self.toolbar(
                    r(body.x, body.y + 54., body.w, 32.),
                    &[("download", &download, false), ("upload", &upload, false)],
                );
                self.label(
                    r(body.x, body.y + 90., body.w, 22.),
                    "Preview changed files before replacing them. Nothing will be deleted.",
                    pal.muted,
                );
            }
            _ => {
                let e = &mut s.fields[0];
                self.label(r(body.x, body.y, body.w, 24.), &e.label, pal.muted);
                s.caret = self.editor(e, r(body.x, body.y + 25., body.w, 32.), true);
                if matches!(s.dialog, Dialog::Password | Dialog::SignIn) {
                    self.label(
                        r(body.x, body.y + 60., body.w, 24.),
                        &endpoint(&s.site),
                        pal.muted,
                    );
                    if s.site["encrypted"] == false {
                        self.label(
                            r(body.x, body.y + 84., body.w, 24.),
                            "Not encrypted. The password will be sent in clear text.",
                            pal.warn,
                        );
                    }
                }
                submit = "submit";
                label = match s.dialog {
                    Dialog::Address | Dialog::Path | Dialog::SecondPath => "Open",
                    Dialog::SignIn | Dialog::Password => "Sign in",
                    _ => "Continue",
                }
            }
        }
        let notice = if s.pending.is_some() {
            "Working…"
        } else {
            s.mutation_problem().unwrap_or(&s.notice)
        };
        self.label(r(inner.x, footer - 31., inner.w, 25.), notice, pal.muted);
        if s.last_page > 0 {
            let x = inner.x;
            self.btn(
                r(x, footer, 31., 30.),
                if s.page > 0 { "prev" } else { "" },
                "‹",
                false,
            );
            self.label(
                r(x + 34., footer, 55., 30.),
                &format!("{}/{}", s.page + 1, s.last_page + 1),
                pal.muted,
            );
            self.btn(
                r(x + 90., footer, 31., 30.),
                if s.page < s.last_page { "forward" } else { "" },
                "›",
                false,
            )
        }
        if !submit.is_empty() {
            self.btn(
                r(inner.right() - 122., footer, 122., 31.),
                if s.mutation_problem().is_none() {
                    submit
                } else {
                    ""
                },
                label,
                true,
            )
        }
        self.active = true;
        self.btn(
            r(inner.right() - 222., footer, 93., 31.),
            "cancel",
            if s.device.is_some() {
                "Cancel"
            } else if s.dialog == Dialog::Info {
                "Close"
            } else {
                "Cancel"
            },
            false,
        )
    }
}
// These reviews share the mockup's 55 px header and footer. Body height grows
// for long paths, then pages; confirmation remains confined to the last page.
impl Ui<'_, '_> {
    fn review_panel(&mut self, b: Rect, w: f32, h: f32, title: &str) -> Rect {
        let panel = r(b.x + (b.w - w) * 0.5, b.y + (b.h - h) * 0.5, w, h);
        let pal = self.pal;
        crate::overlay::modal_shadow(self.p, panel, pal.dark);
        self.p.frame(panel, 10., pal.popup, pal.popup_line);
        let footer = r(panel.x + 1., panel.bottom() - 56., w - 2., 55.);
        let clip = self.p.clip(footer);
        self.p.rbox(
            panel.inset(1.),
            9.,
            if pal.dark { [38; 3] } else { [245; 3] },
        );
        self.p.restore(clip);
        for y in [panel.y + 55., footer.y] {
            self.p.fill(r(panel.x + 1., y, w - 2., 1.), pal.line)
        }
        self.p.text(
            Face::Semibold,
            16.,
            panel.x + 19.,
            panel.y + 28.,
            title,
            pal.text,
            w - 78.,
        );
        let close = r(panel.right() - 49., panel.y + 15., 30., 26.);
        self.p.text_center(Face::Ui, 15., close, "×", pal.text);
        self.hit(close, "cancel");
        panel
    }
    fn review_footer(&mut self, s: &Sites, panel: Rect, action: &str, label: &str) {
        let pal = self.pal;
        let y = panel.bottom() - 43.;
        let cancel = r(panel.right() - 84., y, 65., 30.);
        let destructive = label == "Delete on server";
        let w = if destructive {
            123.
        } else if label == "Trust" {
            57.
        } else if label == "Replace key" {
            98.
        } else {
            80.
        };
        if s.last_page > 0 {
            let x = panel.x + 19.;
            let space = cancel.x - x - w - 16.;
            self.btn(
                r(x, y, 30., 30.),
                if s.page > 0 { "prev" } else { "" },
                "‹",
                false,
            );
            let gap = if space >= 121. { 60. } else { 1. };
            if gap > 1. {
                self.p.text_center(
                    Face::Ui,
                    12.,
                    r(x + 30., y, gap, 30.),
                    &format!("{}/{}", s.page + 1, s.last_page + 1),
                    pal.muted,
                )
            }
            self.btn(
                r(x + 30. + gap, y, 30., 30.),
                if s.page < s.last_page { "forward" } else { "" },
                "›",
                false,
            );
        }
        if !action.is_empty() && s.page == s.last_page && self.active {
            let a = r(cancel.x - w - 8., y, w, 30.);
            let (fill, ink) = if action == "disabled" {
                (pal.field, pal.faint)
            } else if destructive {
                ([196, 43, 28], [255; 3])
            } else if pal.dark {
                ([74, 163, 240], [11, 26, 36])
            } else {
                ([31, 111, 197], [255; 3])
            };
            self.p.rbox(a, 6., fill);
            self.p.text_center(Face::Semibold, 12.5, a, label, ink);
            if action != "disabled" {
                self.hit(a, action);
            }
        }
        self.p.frame(
            cancel,
            6.,
            if pal.dark { [41; 3] } else { [255; 3] },
            pal.line,
        );
        self.p.text_center(
            Face::Ui,
            12.5,
            cancel,
            if action.is_empty() { "Close" } else { "Cancel" },
            pal.text,
        );
        self.hit(cancel, "cancel")
    }
    fn review_rows(&mut self, s: &mut Sites, b: Rect, lines: &[String], face: Face, ink: Rgb) {
        let n = page_size(b.h, 18.);
        s.last_page = lines.len().saturating_sub(1) / n;
        s.page = s.page.min(s.last_page);
        for (i, line) in lines.iter().skip(s.page * n).take(n).enumerate() {
            self.p
                .text(face, 12., b.x, b.y + 9. + 18. * i as f32, line, ink, b.w);
        }
    }
    fn delete_review(&mut self, s: &mut Sites, b: Rect, c: &Confirmation) {
        let title = delete_title(s, &c.cmd.1);
        let w = b.w.min(520.);
        let summary = c
            .lines
            .get(1)
            .map(String::as_str)
            .unwrap_or("Permanent deletion");
        // Use the frozen count and endpoint, never the current row selection.
        let mut details = vec![];
        if let [server, _, path] = &c.lines[..] {
            details.push(format!("{server}  ·  {path}"));
        } else {
            details.extend(
                c.lines
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| *i != 1)
                    .map(|(_, line)| line.clone()),
            )
        }
        if c.cmd.0 == "sites.delete" {
            details.insert(
                0,
                "Selected folders and all their contents will be deleted.".into(),
            );
        }
        let count = summary.strip_suffix(". No undo.").unwrap_or(summary);
        let count = if let Some((files, bytes)) = count.split_once(" · 0 folders · ") {
            let files = if files == "1 files" { "1 file" } else { files };
            format!("{files} ({bytes})")
        } else {
            count.to_owned()
        };
        let prefix = "This deletes ";
        let suffix = format!(" from {}. It can’t be undone from here.", name(&s.site));
        let left = self.p.measure(Face::Ui, 13., prefix);
        let bold = self.p.measure(Face::Semibold, 13., &count);
        let compact = left + bold + self.p.measure(Face::Ui, 13., &suffix) <= w - 42.;
        if !compact {
            details.insert(0, summary.to_owned())
        }
        let lines = self.wrap(&details, Face::Ui, w - 46.);
        let recursive = c.cmd.0 == "sites.delete";
        let extra = if recursive { 30. } else { 0. };
        let h = (174. + extra + 18. * lines.len() as f32).min(462.).min(b.h);
        let panel = self.review_panel(b, w, h, &title);
        let x = panel.x + 19.;
        let y = panel.y + 80.5;
        if compact {
            self.p
                .text(Face::Ui, 13., x, y, prefix, self.pal.text, w - 38.);
            self.p.text(
                Face::Semibold,
                13.,
                x + left,
                y,
                &count,
                self.pal.text,
                w - 38. - left,
            );
            self.p.text(
                Face::Ui,
                13.,
                x + left + bold,
                y,
                &suffix,
                self.pal.text,
                w - 38. - left - bold,
            );
        } else {
            self.p.text(
                Face::Ui,
                13.,
                x,
                y,
                "Permanent deletion. No undo.",
                self.pal.text,
                w - 38.,
            );
        }
        self.review_rows(
            s,
            r(x, panel.y + 101., w - 38., h - 174. - extra),
            &lines,
            Face::Ui,
            self.pal.muted,
        );
        if recursive && s.page == s.last_page {
            self.choice(
                r(x, panel.bottom() - 86., w - 38., 24.),
                "contents",
                "I understand that everything inside will be deleted",
                c.contents_checked,
                false,
            );
        }
        self.review_footer(
            s,
            panel,
            if recursive && !c.contents_checked {
                "disabled"
            } else {
                "confirm"
            },
            "Delete on server",
        );
    }
    fn choice(&mut self, b: Rect, id: &str, label: &str, selected: bool, radio: bool) {
        let mark = if radio {
            r(b.x + 5., b.cy() - 5., 13., 13.)
        } else {
            r(b.x + 4., b.cy() - 6.5, 13., 13.)
        };
        let radius = if radio { 6.5 } else { 2. };
        if selected {
            self.p.rbox(mark, radius, [0, 120, 212]);
            if radio {
                self.p.rbox(mark.inset(3.), 4., [255; 3])
            } else {
                self.p.text_center(Face::Semibold, 11., mark, "✓", [255; 3])
            }
        } else {
            self.p.frame(mark, radius, [255; 3], [142; 3])
        }
        self.p.text(
            Face::Ui,
            12.5,
            b.x + if radio { 28. } else { 27. },
            b.cy(),
            label,
            if radio { self.pal.muted } else { self.pal.text },
            b.w - 28.,
        );
        self.hit(b, id)
    }
    fn conflict_review(&mut self, s: &mut Sites, b: Rect, c: &transfer::Conflict) {
        let req = &c.request;
        let upload = req["direction"] == "upload";
        let pair = c.pairs.get(c.index);
        let mut context = s.review_route(req, &c.destination);
        let w = b.w.min(600.);
        // A short route fits under the title. Keep wrapped or managed endpoints
        // together in the paged review so no part of a path is lost.
        let route = self.wrap(&context, Face::Ui, w - 46.);
        let machine = self.host.clone();
        let host = machine.as_deref().unwrap_or("this PC");
        let remote = format!("remote {}", name(&s.site));
        let remote = if self.host.is_some() {
            remote.as_str()
        } else {
            "the server"
        };
        let (src, dst) = if req["direction"] == "between" {
            ("source remote", "target remote")
        } else if upload {
            (host, remote)
        } else {
            (remote, host)
        };
        let delta = pair
            .and_then(|(a, b)| {
                if folder(a) || folder(b) {
                    return None;
                }
                let (a, b) = (text(a, "modified"), text(b, "modified"));
                if [a, b].iter().any(|t| t.starts_with("0001-")) {
                    return None;
                }
                Some(timestamp(a)? - timestamp(b)?)
            })
            .unwrap_or(0.);
        let newer = if delta > 2. {
            Some(src)
        } else if delta < -2. {
            Some(dst)
        } else {
            None
        };
        let title = if let Some((a, t)) = pair {
            let title = match newer {
                Some(side) => format!("{} is newer on {side}", name(a)),
                None => format!("{} is already on {dst}", name(a)),
            };
            if self.p.measure(Face::Semibold, 16., &title) > w - 78.
                || name(a) != name(t)
                || name(a).chars().any(char::is_control)
            {
                context.push(format!("Source: {}  ·  Destination: {}", name(a), name(t)));
            }
            title
        } else {
            context.extend(rows(req, "names").iter().map(|v| name(v).to_owned()));
            "If a file already exists".into()
        };
        if rows(req, "names").iter().any(folder) {
            context.push("Files inside selected folders follow the same choice.".into())
        }
        if c.incomplete && (req["direction"] != "between" || pair.is_some()) {
            context.push(format!(
                "Only part of {dst} is listed, so others may be there too."
            ));
            let unlisted = c.unlisted();
            if unlisted > 0 {
                context.push(format!(
                    "Selected items missing from the destination listing: {unlisted}. \
                     For these items, conflicts are skipped unless you apply this choice to the rest."
                ));
            }
        }
        let subtitle = route.len() == 1 && context.len() > 1;
        let lines = self.wrap(&context[usize::from(subtitle)..], Face::Ui, w - 46.);
        let compare = pair.is_some();
        let reserved = if compare { 308. } else { 251. };
        let h = (reserved + 18. * lines.len() as f32 + 0.4)
            .min(530.)
            .min(b.h);
        let panel = self.review_panel(b, w, h, &title);
        let x = panel.x + 19.;
        if subtitle {
            self.p.text(
                Face::Ui,
                12.,
                x,
                panel.y + 46.,
                &route[0],
                self.pal.muted,
                w - 38.,
            );
        }
        self.review_rows(
            s,
            r(x, panel.y + 72., w - 38., h - reserved),
            &lines,
            Face::Ui,
            self.pal.muted,
        );
        let y = panel.bottom() - 157.;
        if let Some((a, t)) = pair {
            for (i, (label, v)) in [(src, a), (dst, t)].into_iter().enumerate() {
                let cy = y - 58. + i as f32 * 27.;
                let value = if folder(v) {
                    "Folder".into()
                } else {
                    let bytes = v["size"]
                        .as_i64()
                        .filter(|n| *n >= 0)
                        .map(size)
                        .unwrap_or_else(|| "Size unknown".into());
                    format!("{bytes} · {}", review_date(v))
                };
                self.p.text(
                    Face::Ui,
                    12.,
                    x,
                    if newer == Some(label) { cy - 2. } else { cy },
                    &format!("On {label}"),
                    self.pal.muted,
                    120.,
                );
                let width = (w - 231.).max(0.);
                self.p
                    .text(Face::Ui, 12., x + 130., cy, &value, self.pal.text, width);
                if newer == Some(label) {
                    let chip = r(
                        x + 130. + self.p.measure(Face::Ui, 12., &value).min(width),
                        cy - 10.,
                        48.5,
                        21.,
                    );
                    self.p.rbox(
                        chip,
                        10.5,
                        if self.pal.dark {
                            [74, 163, 240]
                        } else {
                            [31, 111, 197]
                        },
                    );
                    self.p.text_center(
                        Face::Semibold,
                        11.,
                        chip,
                        "newer",
                        if self.pal.dark {
                            [11, 26, 36]
                        } else {
                            [255; 3]
                        },
                    );
                }
            }
        }
        let file = pair.is_some_and(|(a, t)| !folder(a) && !folder(t));
        let recommend_replace = file
            && req["direction"] != "between"
            && delta > 86400.
            && !matches!(text(&s.site, "kind"), "" | "ftp");
        let copy = format!("the copy on {dst}");
        let mut skip = if file {
            format!("Skip, keep {copy}")
        } else {
            "Skip files that are already there".into()
        };
        let mut replace = if file {
            let suffix = if delta > 2. {
                " with the newer file"
            } else if delta < -2. {
                " with the older file"
            } else {
                ""
            };
            format!("Replace {copy}{suffix}")
        } else if req["direction"] == "between" {
            "Replace existing files on the destination remote".into()
        } else if self.host.is_some() {
            format!("Replace existing files on {dst}")
        } else {
            "Replace files that are already there".into()
        };
        if recommend_replace {
            replace.push_str("  (recommended)")
        } else {
            skip.push_str("  (recommended)")
        }
        // SiteTransferPaths.Numbered inserts the number before the last
        // extension. The Host checks availability at transfer time.
        let example = pair
            .filter(|_| file && req["direction"] == "download")
            .and_then(|(a, _)| {
                let n = name(a);
                let dot = n.rfind('.').filter(|&i| i > 0).unwrap_or(n.len());
                let (stem, ext) = n.split_at(dot);
                let label = format!("Keep both, download a copy (e.g. {stem} (2){ext})");
                (!n.chars().any(|c| {
                    c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
                }) && self.p.measure(Face::Ui, 12.5, &label) <= w - 66.)
                    .then_some(label)
            });
        for (i, (id, label)) in [
            ("skip", skip.as_str()),
            ("replace", replace.as_str()),
            (
                "keepBoth",
                example
                    .as_deref()
                    .unwrap_or("Keep both, give the incoming copy a numbered name"),
            ),
        ]
        .into_iter()
        .enumerate()
        {
            self.choice(
                r(x, y - 11. + i as f32 * 23., w - 38., 22.),
                id,
                label,
                c.choice == id,
                true,
            );
        }
        let others = c.remaining();
        let wait_w = if others > 0 {
            (w - 38.) * 0.44
        } else {
            w - 38.
        };
        if others > 0 {
            self.choice(
                r(x, y + 64., w - 38. - wait_w, 22.),
                "all",
                &format!(
                    "Do this for the other {others} {}",
                    if others == 1 { "item" } else { "items" }
                ),
                c.all,
                false,
            );
        }
        self.choice(
            r(panel.right() - 19. - wait_w, y + 64., wait_w, 22.),
            "wait",
            "Wait for a schedule",
            s.wait,
            false,
        );
        self.review_footer(s, panel, "continue", "Continue")
    }
}
impl Ui<'_, '_> {
    fn label(&mut self, b: Rect, s: &str, color: Rgb) {
        if b.w > 4. {
            self.p
                .text(Face::Ui, 12., b.x + 3., b.cy(), s, color, b.w - 5.);
        }
    }
    fn title(&mut self, b: Rect, s: &str) {
        self.p
            .text(Face::Semibold, 15., b.x, b.cy(), s, self.pal.text, b.w);
    }
    fn hit(&mut self, b: Rect, id: &str) {
        if self.active && !id.is_empty() {
            (self.hit)(b, &format!("sites.{id}"))
        }
    }
    fn btn(&mut self, b: Rect, id: &str, s: &str, primary: bool) {
        let enabled = !id.is_empty() && self.active;
        let pal = self.pal;
        let ink = if enabled && primary {
            self.p.rbox(b, 5., pal.accent);
            pal.on_accent
        } else {
            self.p.frame(b, 5., pal.field, pal.line);
            if enabled { pal.text } else { pal.muted }
        };
        let clip = self.p.clip(b.inset(2.));
        self.p.text_center(Face::Ui, 12., b, s, ink);
        self.p.restore(clip);
        self.hit(b, id)
    }
    fn toolbar(&mut self, b: Rect, buttons: &[(&str, &str, bool)]) {
        let w = (b.w + 5.) / buttons.len() as f32;
        for (i, (id, label, on)) in buttons.iter().enumerate() {
            self.btn(r(b.x + i as f32 * w, b.y, w - 5., b.h), id, label, *on)
        }
    }
    fn scroll(&mut self, i: usize, b: Rect, count: usize, start: usize, n: usize) {
        if count <= n || b.h <= 1. || b.w < 14. {
            return;
        }
        let row = &mut self.bars[i];
        row.max = count - n;
        row.page = n;
        row.track = r(b.right() - 14., b.y, 14., b.h);
        let h = (b.h * n as f32 / count as f32).max(12.).min(b.h - 1.);
        let y = b.y + (b.h - h) * start as f32 / (count - n) as f32;
        row.bar.draw(
            self.p,
            row.track,
            r(b.right() - 5., y, 3., h),
            self.pal.thumb,
        );
    }
    fn editor(&mut self, e: &mut Editor, b: Rect, focused: bool) -> Option<Rect> {
        e.bounds = b;
        let pal = self.pal;
        field::draw_frame(
            self.p,
            &pal,
            b,
            field::FrameStyle::Toolkit,
            field::FrameState {
                focused,
                disabled: !self.active,
                ..Default::default()
            },
        );
        if let Some(clear) = e.field.clear_rect(b) {
            self.p.text_center(Face::Ui, 14., clear, "×", pal.muted)
        }
        let rect = e.field.text_rect(b);
        let face = e.field.face();
        let c = e.field.field_mut().draw_with_caret(
            self.p,
            rect,
            face,
            field::TEXT,
            &FieldColors {
                text: pal.text,
                placeholder: pal.muted,
                selection: pal.selection,
                caret: pal.text,
            },
            "",
            focused,
            true,
        );
        focused.then_some(c)
    }
    fn home(&mut self, s: &mut Sites, b: Rect) {
        let pal = self.pal;
        s.home.rows.clear();
        let ready = has(&s.hello, "sites") && s.enabled() && s.status["rclone"] != "missing";
        if !ready {
            let title = self
                .host
                .as_ref()
                .map(|host| format!("All remotes  ·  {host}"));
            self.title(
                r(b.x, b.y, b.w - 200., 30.),
                title.as_deref().unwrap_or("All remotes"),
            );
            self.btn(
                r(b.right() - 88., b.y, 88., 28.),
                "refresh",
                "Refresh",
                false,
            );
            if !has(&s.hello, "sites") {
                return;
            }
            if !s.enabled() {
                self.btn(
                    r(b.x, b.y + 50., 190., 32.),
                    "enable",
                    "Turn on Remote files",
                    true,
                );
                return;
            }
            if s.status["rclone"] == "missing" {
                self.btn(
                    r(b.x, b.y + 50., 190., 32.),
                    "install",
                    "Download rclone",
                    true,
                );
                return;
            }
        }
        let y = b.y;
        let address = r(b.x, y, b.w - 178., 30.);
        let focused = self.active && s.home.focused;
        let editor = s
            .home
            .address
            .get_or_insert_with(|| Editor::new("address", "Address", ""));
        if !focused && editor.field.text().is_empty() {
            editor.bounds = address;
            self.p.frame(address, 6., pal.field, pal.line);
            self.p.text(
                Face::Ui,
                12.5,
                address.x + 10.,
                address.cy(),
                "Open an address once…  sftp://user@host/path or https://…",
                pal.faint,
                (address.w - 20.).max(0.),
            );
        } else {
            s.caret = self.editor(editor, address, focused);
        }
        let open = if editor.field.text().trim().is_empty() {
            ""
        } else {
            "homeOpen"
        };
        let card = if pal.dark { [41; 3] } else { pal.pane };
        let open_button = r(b.right() - 170., y, 56., 30.);
        self.p.frame(open_button, 6., card, pal.line);
        self.p.text_center(
            Face::Ui,
            12.5,
            open_button,
            "Open",
            if open.is_empty() || !self.active {
                pal.muted
            } else {
                pal.text
            },
        );
        self.hit(open_button, open);
        let add = r(b.right() - 106., y, 106., 30.);
        if self.active {
            let accent = if pal.dark { [74, 163, 240] } else { pal.accent };
            self.p.rbox(add, 6., accent);
            self.p
                .text_center(Face::Semibold, 12.5, add, "Add a remote", pal.on_accent);
            self.hit(add, "add");
        } else {
            self.btn(add, "add", "Add a remote", true);
        }
        let n = page_size(b.h - 104., 34.);
        let list = r(
            b.x,
            y + 42.,
            b.w,
            62. + 34. * s.sites.len().clamp(1, n) as f32,
        );
        self.p.frame(list, 7., card, pal.line);
        let header = if pal.dark { [32; 3] } else { pal.page };
        let clip = self.p.clip(r(list.x, list.y, list.w, 29.));
        self.p
            .rbox(r(list.x + 1., list.y + 1., list.w - 2., 34.), 6., header);
        self.p.restore(clip);
        self.p
            .fill(r(list.x + 1., list.y + 29., list.w - 2., 1.), pal.line);
        s.regions[0] = list;
        let scale = (list.w / 900.).min(1.);
        let widths = [
            0.,
            list.w - 592. * scale,
            list.w - 492. * scale,
            list.w - 262. * scale,
            list.w - 152. * scale,
            list.w,
        ];
        let cell = |i: usize, y: f32| {
            r(
                list.x + 6. + widths[i],
                y,
                widths[i + 1] - widths[i] - 12.,
                if y == list.y { 30. } else { 34. },
            )
        };
        let folder_label = self.host.as_ref().map(|host| format!("Folder on {host}"));
        for (i, key) in [
            "Remote",
            "Kind",
            folder_label.as_deref().unwrap_or("Folder on this PC"),
            "Last used",
            "Activity",
        ]
        .iter()
        .enumerate()
        {
            let b = cell(i, list.y);
            self.p.text(
                Face::Semibold,
                12.,
                b.x + 3.,
                b.cy(),
                key,
                pal.muted,
                (b.w - 5.).max(0.),
            );
        }
        s.home_scroll = s.home_scroll.min(s.sites.len().saturating_sub(n));
        if self.active
            && let Some(site) = s.sites.get(s.home_scroll)
        {
            s.home.initial_selection(site);
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs_f64();
        for (i, v) in s.sites.iter().skip(s.home_scroll).take(n).enumerate() {
            let y = list.y + 29. + i as f32 * 34.;
            let row = r(list.x + 1., y, list.w - 2., 34.);
            let body = r(row.x, y + 1., row.w, 33.);
            let selected = s.home.selected(v);
            let hovered = self.active && row.contains(self.pointer.0, self.pointer.1);
            let mut fill = card;
            if selected {
                fill = if pal.dark {
                    [51, 58, 72]
                } else {
                    pal.selection
                };
                self.p.fill(body, fill);
            } else if hovered {
                fill = if pal.dark { [50; 3] } else { pal.selection };
                self.p.fill(body, fill);
            }
            let rule = if pal.dark { [47; 3] } else { pal.line };
            self.p.fill(r(row.x, row.bottom(), row.w, 1.), rule);
            let ink = match text(v, "reach") {
                "ok" if pal.dark => [93, 200, 121],
                "ok" => [44, 168, 109],
                "trouble" => pal.warn,
                _ => pal.faint,
            };
            self.p.rbox(r(list.x + 10., y + 14., 7., 7.), 3.5, ink);
            self.p.text(
                Face::Semibold,
                12.5,
                list.x + 25.,
                y + 17.,
                name(v),
                pal.text,
                widths[1] - 30.,
            );
            let kind = kind_label(v);
            let kind_cell = cell(1, y);
            let chip = r(
                kind_cell.x + 3.,
                body.cy() - 10.5,
                (self.p.measure(Face::Ui, 11., &kind) + 18.).min(kind_cell.w),
                21.,
            );
            self.p.frame(chip, 10., fill, pal.line);
            let clip = self.p.clip(chip);
            self.p.text_center(Face::Ui, 11., chip, &kind, pal.muted);
            self.p.restore(clip);
            let folder = cell(2, y);
            self.p.text(
                Face::Mono,
                12.,
                folder.x + 3.,
                folder.cy(),
                text(v, "localFolder"),
                pal.muted,
                folder.w,
            );
            let used = home::last_used(v, now).unwrap_or_else(|| date(v, "lastUsedAt"));
            self.label(cell(3, y), &used, pal.muted);
            let count = s
                .transfers
                .iter()
                .filter(|t| t["siteId"] == v["id"] && t["state"] == "running")
                .count();
            let activity = if v["encrypted"] == false {
                "Not encrypted".into()
            } else if count > 0 {
                format!(
                    "{count} transfer{} running",
                    if count == 1 { "" } else { "s" }
                )
            } else {
                let waiting = s
                    .transfers
                    .iter()
                    .filter(|t| {
                        t["siteId"] == v["id"]
                            && t["state"] == "paused"
                            && t["waitsForSchedule"] == true
                    })
                    .count();
                if waiting > 0 {
                    format!("{waiting} waiting")
                } else if v["unsaved"] == true {
                    "Unsaved".into()
                } else {
                    String::new()
                }
            };
            self.label(
                cell(4, y),
                &activity,
                if v["encrypted"] == false {
                    pal.warn
                } else {
                    pal.muted
                },
            );
            s.home.rows.push((row, v.clone()));
        }
        if s.sites.is_empty() {
            self.label(
                r(list.x + 10., list.y + 30., list.w - 20., 32.),
                "Add a remote or open an address once.",
                pal.muted,
            )
        }
        let footer = list.bottom() - 32.;
        self.p
            .fill(r(list.x + 1., footer, list.w - 2., 1.), pal.line);
        let mut summary = format!("{} remotes", s.sites.len());
        if let Some(site) = s
            .sites
            .iter()
            .find(|v| has(v, "signIn") && v["signedIn"] == false && v["signingIn"] != true)
        {
            summary.push_str(&format!(" · {} is not signed in yet", name(site)));
        }
        if let Some(host) = &self.host {
            summary.push_str(&format!(" · {host}"));
        }
        self.label(
            r(list.x + 7., footer, list.w - 102., 32.),
            &summary,
            pal.muted,
        );
        self.btn(
            r(list.right() - 82., footer + 4., 74., 24.),
            "refresh",
            "Refresh",
            false,
        );
        let body = r(list.x, list.y + 29., list.w, list.h - 61.);
        self.scroll(0, body, s.sites.len(), s.home_scroll, n)
    }
    fn browser(&mut self, s: &mut Sites, b: Rect) {
        let comparison = s.navigation_rows();
        let second = s.has_second();
        let pal = self.pal;
        let ready = s.remote.ready;
        let n = s.remote.picked.len();
        let unsaved = s.site["unsaved"] == true;
        let wide = b.w >= 1190.
            && self
                .host
                .as_ref()
                .is_none_or(|host| self.p.measure(Face::Ui, 12., host) < b.w - 1120.);
        if !wide {
            self.btn(r(b.x, b.y, 104., 28.), "home", "‹ All remotes", false);
            let title = self
                .host
                .as_ref()
                .map(|host| format!("{}  ·  {host}", name(&s.site)));
            self.title(
                r(b.x + 117., b.y, b.w - 325., 28.),
                title.as_deref().unwrap_or_else(|| name(&s.site)),
            );
            self.btn(
                r(b.right() - 194., b.y, 92., 28.),
                if unsaved { "keep" } else { "edit" },
                if unsaved { "Remember" } else { "Edit remote" },
                false,
            );
            self.btn(
                r(b.right() - 96., b.y, 96., 28.),
                "remove",
                if unsaved { "Close" } else { "Forget…" },
                false,
            );
        }
        let mut buttons = vec![];
        let remote_copy = has(&s.hello, "sitesRemoteCopy");
        let picker = wide && s.two && remote_copy;
        let mut tools = vec![("path", "Go to…", false), ("stars", "Starred", false)];
        let clipboard = [
            ("copyAddress", "Copy address"),
            ("copyPath", "Copy path"),
            ("pasteAddress", "Paste address…"),
        ];
        if !wide {
            for (id, label) in clipboard
                .into_iter()
                .chain([("localCopyPath", "Copy PC path")])
            {
                // A drag must not reflow the toolbar above the pressed row.
                if id != "localCopyPath" || (s.two && s.local_allowed() && !second) {
                    tools.push((if s.can_address_action(id) { id } else { "" }, label, false));
                }
            }
        }
        if s.can_preview() {
            tools.push(("preview", "Preview", false));
        }
        if !unsaved {
            tools.push(("test", "Test", false));
            if s.can_forget_certificate() {
                tools.push(("forgetCertificate", "Forget certificate…", false));
            }
        }
        if remote_copy && ready && n > 0 {
            tools.push(("copy", "Copy to…", false));
        }
        if !wide {
            buttons.push(("refresh", "Refresh", false));
            buttons.append(&mut tools);
        }
        if has(&s.site, "newFolder") {
            buttons.push((if ready { "mkdir" } else { "" }, "New folder", false))
        }
        buttons.push((if ready && n == 1 { "rename" } else { "" }, "Rename", false));
        buttons.push((
            if ready && n > 0 { "delete" } else { "" },
            if wide {
                "Delete on server"
            } else {
                "Delete…"
            },
            false,
        ));
        if wide {
            buttons.push(("refresh", "↻ Refresh", false));
        }
        if wide || !s.expanded {
            let bulk = s.bulk_actions();
            if bulk.iter().any(|(op, _)| *op == "pause") {
                buttons.push(("bulk:pause", "Pause transfers", false));
                self.toolbar_bulk = "pause";
            } else if s.expanded && bulk.iter().any(|(op, _)| *op == "resume") {
                buttons.push(("bulk:resume", "Resume transfers", false));
                self.toolbar_bulk = "resume";
            }
        }
        if remote_copy && !picker {
            buttons.push(("second", "Left pane…", second));
        }
        if has(&s.site, "signIn") {
            buttons.push(if s.site["signingIn"] == true {
                ("", "Signing in…", false)
            } else {
                ("signIn", "Sign in", false)
            })
        }
        let gutter_sync = wide && s.two && !second && s.local.ready && ready;
        if !gutter_sync && !second && s.local.ready && ready {
            buttons.push(("sync", "Sync…", false))
        }
        if s.local_allowed() {
            buttons.push((
                "linkedSync",
                if wide {
                    "Sync linked…"
                } else {
                    "Sync linked folder…"
                },
                false,
            ));
        }
        if s.can_receive_device() {
            buttons.push(("deviceRead", "Save to this PC…", false));
        }
        if s.device_limit() > 0 {
            buttons.push(("deviceWrite", "Upload from this PC…", false));
        }
        let two = if (!s.managed() && s.local_allowed()) || has(&s.hello, "folders") {
            "two"
        } else {
            ""
        };
        let link = if s.site["encrypted"] == false {
            "Not encrypted".into()
        } else if !text(&s.site, "localFolder").is_empty() {
            format!(
                "{}: {} · {}  ↔  {} · {}",
                if s.local_linked() {
                    "Linked"
                } else {
                    "Saved folders"
                },
                s.machine(),
                text(&s.site, "localFolder"),
                name(&s.site),
                text(&s.site, "remoteFolder")
            )
        } else {
            endpoint(&s.site)
        };
        let download = if second {
            Some("← Copy to left".into())
        } else {
            self.host.as_ref().map(|host| format!("Download to {host}"))
        };
        let download_w = download.as_ref().map_or(99., |label| {
            (self.p.measure(Face::Ui, 12., label) + 24.).min(b.w * 0.45)
        });
        let get = if second {
            if s.can_between(false) { "toLeft" } else { "" }
        } else if ready && n > 0 && (!s.managed() || has(&s.hello, "folders")) {
            "download"
        } else {
            ""
        };
        let pane_y;
        if wide {
            let right = b.right() - 462.;
            buttons.insert(0, (get, download.as_deref().unwrap_or("↓ Download"), true));
            if s.two && !second {
                let upload = ready && s.local.ready && !s.local.picked.is_empty();
                buttons.insert(1, (if upload { "upload" } else { "" }, "↑ Upload", false));
            }
            buttons.push(("home", "‹ All remotes", false));
            let y = self.action_rows(b, &buttons, b.right() - right);
            pane_y = y + 41.;
            self.chips(r(right, y, 295., 25.), comparison.buttons());
            for (i, (id, label, on)) in [(two, "Two panes", s.two), ("one", "Remote only", !s.two)]
                .into_iter()
                .enumerate()
            {
                let rect = if i == 0 {
                    r(b.right() - 161., y + 1., 75., 24.)
                } else {
                    r(b.right() - 86., y + 1., 86., 24.)
                };
                self.p
                    .frame(rect, 5., if on { pal.on } else { pal.pane }, pal.line);
                self.p.text_center(
                    Face::Ui,
                    11.5,
                    rect,
                    label,
                    if on { pal.text } else { pal.muted },
                );
                self.hit(rect, id);
            }
        } else {
            let y = self.action_rows(r(b.x, b.y + 31., b.w, b.h), &buttons, 0.) + 36.;
            self.btn(r(b.x, y, 86., 28.), two, "Two panes", s.two);
            self.btn(r(b.x + 90., y, 91., 28.), "one", "Remote only", !s.two);
            self.label(
                r(b.x + 189., y, b.w - 195. - download_w, 28.),
                &link,
                if s.site["encrypted"] == false {
                    pal.warn
                } else {
                    pal.muted
                },
            );
            self.btn(
                r(b.right() - download_w, y, download_w, 28.),
                get,
                download.as_deref().unwrap_or("Download"),
                n > 0,
            );
            let y = y + 37.;
            pane_y = y + 34.;
            let mut x = b.x;
            for ((id, label, selected), desired) in
                comparison.buttons().into_iter().zip([91_f32, 130., 185.])
            {
                let w = desired.min(b.w / 3.);
                self.btn(r(x, y, w - 5., 28.), id, label, selected);
                x += w;
            }
        }
        let y = pane_y;
        let h = b.bottom() - y;
        let mut x = b.x;
        if s.two {
            let w = (b.w - 68.) * 0.5;
            let l = r(x, y, w, h);
            s.regions[1] = l;
            let heading = if second {
                format!("{} · {}", name(&s.second.site), kind_label(&s.second.site))
            } else {
                s.machine()
            };
            let local_star = (!second && s.local_allowed()).then(|| s.local_starred());
            let grid = s.pane_grid(true);
            self.pane(
                &mut s.local,
                PaneView {
                    grid,
                    local: true,
                    second,
                    star: local_star,
                    linked: false,
                    title: if picker { "" } else { &heading },
                    visible: &comparison.local,
                },
            );
            if picker {
                let select = r(
                    l.x + 11.,
                    y + 9.,
                    (self.p.measure(Face::Ui, 12., &heading) + 36.).clamp(114., l.w - 300.),
                    26.,
                );
                self.p.frame(select, 5., pal.field, pal.line);
                self.label(
                    r(select.x + 7., select.y, select.w - 30., select.h),
                    &heading,
                    pal.text,
                );
                self.p.icon(
                    mdshared_ui::glyph::DOWN,
                    14.,
                    select.right() - 9.,
                    select.cy(),
                    pal.text,
                );
                self.hit(select, "second");
            }
            if wide
                && s.can_address_action("localCopyPath")
                && l.contains(self.pointer.0, self.pointer.1)
            {
                self.btn(
                    r(l.x + 162., l.bottom() - 30., 86., 24.),
                    "localCopyPath",
                    "Copy path",
                    false,
                );
            }
            if second && s.can_copy_left_path() {
                let x = l.x + 6.;
                self.btn(
                    r(x, l.bottom() - 30., 80., 24.),
                    "leftCopyPath",
                    "Copy path",
                    false,
                );
                if s.can_preview_side(true) {
                    self.btn(
                        r(x + 84., l.bottom() - 30., 69., 24.),
                        "leftPreview",
                        "Preview",
                        false,
                    );
                }
            }
            if local_star.is_some() && s.can_delete_local() {
                let y = l.bottom() - 30.;
                let width = (l.w - 88.).min(194.);
                let x = l.right() - 81. - width;
                #[cfg(unix)]
                self.btn(r(x, y, width, 24.), "localDelete", "Move to Trash", false);
                #[cfg(windows)]
                self.btn(r(x, y, width * 0.36, 24.), "localDelete", "Recycle", false);
                #[cfg(windows)]
                self.btn(
                    r(x + width * 0.36 + 4., y, width * 0.64 - 4., 24.),
                    "localPermanent",
                    if width >= 186. {
                        "Delete permanently"
                    } else {
                        "Delete forever"
                    },
                    false,
                );
            }
            x += w + 15.;
            let pull = comparison.pull_indices().count();
            let slots = 2
                + usize::from(local_star.is_some())
                + usize::from(gutter_sync)
                + usize::from(pull > 0);
            let step = ((h - 26.) / (slots - 1) as f32).clamp(27., 34.);
            let mut top = y + (h - 26. - step * (slots - 1) as f32) / 2.;
            self.btn(
                r(x + 3., top, 32., 26.),
                if second {
                    if s.can_between(true) { "toRight" } else { "" }
                } else if ready && s.local.ready && !s.local.picked.is_empty() {
                    "upload"
                } else {
                    ""
                },
                "→",
                false,
            );
            top += step;
            self.btn(r(x + 3., top, 32., 26.), get, "←", n > 0 && pull == 0);
            if pull > 0 {
                top += step;
                let label = format!("←{pull}");
                let width = (self.p.measure(Face::Ui, 12., &label) + 12.).clamp(32., 62.);
                let button = r(x + 19. - width / 2., top, width, 26.);
                self.btn(button, "pullNewer", &label, true);
                if self.active && button.contains(self.pointer.0, self.pointer.1) {
                    let plural = if pull == 1 { "" } else { "s" };
                    let title = format!("Pull {pull} newer file{plural}");
                    let width = self.p.measure(Face::Ui, 12., &title) + 18.;
                    let tip = r(button.x - width - 5., top, width, 26.);
                    self.p.frame(tip, 5., pal.field, pal.line);
                    self.p.text_center(Face::Ui, 12., tip, &title, pal.text);
                }
            }
            if local_star.is_some() {
                top += step;
                let link_button = r(x + 1., top, 36., 26.);
                let linked = s.local_linked();
                let enabled = s.can_link_local();
                self.p.frame(
                    link_button,
                    6.,
                    if linked { pal.on } else { pal.field },
                    if linked { pal.accent } else { pal.line },
                );
                let ink = if !enabled {
                    pal.faint
                } else if linked {
                    pal.text
                } else {
                    pal.muted
                };
                self.p.icon(
                    "M6 6L9 3C12 0 16 4 13 7L10 10M10 10L7 13C4 16 0 12 3 9L6 6M5.5 10.5L10.5 5.5",
                    14.,
                    link_button.cx(),
                    link_button.cy(),
                    ink,
                );
                if enabled {
                    self.hit(link_button, "localLink");
                }
            }
            if gutter_sync {
                self.btn(r(x - 4., top + step, 46., 26.), "sync", "Sync…", false);
            }
            x += 53.;
        }
        let rr = r(x, y, b.right() - x, h);
        s.regions[2] = rr;
        let grid = s.pane_grid(false);
        let star = rows(&s.site, "stars").iter().any(|v| v == &s.remote.path);
        let mut title = name(&s.site).to_owned();
        if wide
            && !s.two
            && let Some(host) = &self.host
        {
            title.push_str(&format!(" · {host}"));
        }
        let linked = s.linked_column();
        self.pane(
            &mut s.remote,
            PaneView {
                grid,
                local: false,
                second,
                star: Some(star),
                linked,
                title: if wide { "" } else { &title },
                visible: &comparison.remote,
            },
        );
        s.draw_drop_rows(&comparison.remote);
        s.draw_gesture_rows(&comparison);
        self.navigation(s, rr);
        if wide {
            tools.push(("remove", if unsaved { "Close" } else { "Forget…" }, false));
            tools.push(if unsaved {
                ("keep", "Remember", false)
            } else {
                ("edit", "Edit remote", false)
            });
            // Show secondary actions in the header on pointer entry. Keep Edit
            // anchored at the right edge and reserve room for the remote name.
            let show_tools = r(rr.x, y, rr.w, 43.).contains(self.pointer.0, self.pointer.1);
            if !show_tools {
                tools.retain(|(id, _, _)| matches!(*id, "edit" | "keep" | "preview" | "copy"));
            }
            let widths: Vec<_> = tools
                .iter()
                .map(|(_, label, _)| self.p.measure(Face::Ui, 12., label).ceil() + 20.)
                .collect();
            let scale =
                ((rr.w - 106. - 5. * tools.len() as f32) / widths.iter().sum::<f32>()).min(1.);
            let mut edge = rr.right() - 11.;
            for ((id, label, _), width) in tools.into_iter().zip(widths).rev() {
                let w = width * scale;
                edge -= w;
                self.btn(r(edge, y + 9., w, 26.), id, label, false);
                edge -= 5.;
            }
            let kind = kind_label(&s.site);
            let available = (edge - rr.x - 16.).max(0.);
            let kind_w = self.p.measure(Face::Ui, 11., &kind) + 22.;
            let show_kind = available >= kind_w + 55.;
            let width = if show_kind {
                available - kind_w
            } else {
                available
            };
            self.p.text(
                Face::Semibold,
                13.,
                rr.x + 11.,
                y + 22.,
                &title,
                pal.text,
                width,
            );
            if show_kind {
                let x = rr.x + 16. + self.p.measure(Face::Semibold, 13., &title).min(width);
                self.badge(r(x, y + 5., kind_w, 34.), &kind);
            }
            if r(rr.x, rr.bottom() - 35., rr.w, 35.).contains(self.pointer.0, self.pointer.1)
                && clipboard.iter().any(|(id, _)| s.can_address_action(id))
            {
                let mut x = rr.x + 161.;
                if s.site["encrypted"] == false {
                    self.p
                        .fill(r(rr.x + 5., rr.bottom() - 31., 155., 26.), pal.pane);
                    self.label(r(rr.x + 6., rr.bottom() - 30., 150., 25.), &link, pal.warn);
                }
                for (id, label) in clipboard {
                    if s.can_address_action(id) {
                        let w = self.p.measure(Face::Ui, 12., label).ceil() + 21.;
                        self.btn(r(x, rr.bottom() - 30., w, 24.), id, label, false);
                        x += w + 5.;
                    }
                }
            } else if s.site["encrypted"] == false
                || self.host.is_some()
                || !s.two
                || rr.contains(self.pointer.0, self.pointer.1)
            {
                self.label(
                    r(rr.x + 161., rr.bottom() - 30., rr.w - 244., 25.),
                    &link,
                    if s.site["encrypted"] == false {
                        pal.warn
                    } else {
                        pal.muted
                    },
                );
            }
        }
    }
    // Keep natural label widths. The wide layout's filter group stays together
    // at the end of the last row, moving down if it would cover an action.
    fn action_rows(&mut self, b: Rect, buttons: &[(&str, &str, bool)], trailing: f32) -> f32 {
        let mut x = b.x;
        let mut y = b.y + 5.;
        let mut slots = Vec::with_capacity(buttons.len());
        for &(id, label, primary) in buttons {
            let face = if primary || label == "Delete on server" || id == "delete" {
                Face::Semibold
            } else {
                Face::Ui
            };
            let padding = if trailing > 0. { 20. } else { 16. };
            let minimum = match label {
                "↓ Download" => 87.,
                "↑ Upload" => 80.,
                "Delete on server" => 113.,
                "Pause transfers" => 104.,
                _ => 0.,
            };
            let w = (self.p.measure(face, 12., label).ceil() + padding)
                .max(minimum)
                .min(b.w);
            if x > b.x && x + w > b.right() {
                x = b.x;
                y += 32.;
            }
            slots.push(r(x, y, w, 26.));
            x += w + 6.;
        }
        if trailing > 0. {
            if x + trailing > b.right() {
                y += 32.;
            }
            self.p.fill(
                r(b.x - 10., b.y, b.w + 20., y + 31. - b.y),
                if self.pal.dark {
                    [38; 3]
                } else {
                    self.pal.pane
                },
            );
            self.p
                .fill(r(b.x - 10., y + 30., b.w + 20., 1.), self.pal.line);
        }
        for (&(id, label, primary), rect) in buttons.iter().zip(slots) {
            if id == "delete" || label == "Delete on server" {
                let enabled = self.active && !id.is_empty();
                self.p.rbox(
                    rect,
                    6.,
                    if enabled {
                        [196, 43, 28]
                    } else if self.pal.dark {
                        [103, 46, 40]
                    } else {
                        [251, 218, 214]
                    },
                );
                self.p.text_center(
                    Face::Semibold,
                    12.,
                    rect,
                    label,
                    if enabled { [255; 3] } else { self.pal.muted },
                );
                self.hit(rect, id);
            } else if trailing > 0. && self.pal.dark {
                let enabled = self.active && !id.is_empty();
                let (face, ink) = if primary {
                    self.p.rbox(
                        rect,
                        6.,
                        if enabled {
                            [74, 163, 240]
                        } else {
                            [40, 75, 106]
                        },
                    );
                    (
                        Face::Semibold,
                        if enabled {
                            [11, 26, 36]
                        } else {
                            self.pal.muted
                        },
                    )
                } else {
                    self.p.frame(rect, 6., [41; 3], [56; 3]);
                    (
                        Face::Ui,
                        if enabled {
                            self.pal.text
                        } else {
                            self.pal.muted
                        },
                    )
                };
                self.p.text_center(face, 12., rect, label, ink);
                self.hit(rect, id);
            } else {
                self.btn(rect, id, label, primary);
            }
        }
        y
    }
    fn folder_icon(&mut self, x: f32, cy: f32) {
        self.p.rbox(r(x, cy - 5., 6., 4.), 1., self.pal.folder);
        self.p.rbox(r(x, cy - 3., 12., 9.), 1., self.pal.folder);
        self.p.rbox(r(x, cy - 2., 12., 7.), 1., [255, 201, 91]);
    }
    fn pane(&mut self, pane: &mut Pane, view: PaneView<'_>) {
        let PaneView {
            grid,
            local,
            second,
            star,
            linked,
            title,
            visible,
        } = view;
        let pal = self.pal;
        let b = grid.card;
        let region = grid.region();
        let hot = b.contains(self.pointer.0, self.pointer.1);
        let header_hot = hot && self.pointer.1 < b.y + 43.;
        let parent = grid.parent;
        let header_extra = grid.header_extra();
        let pc = grid.pc;
        let paper = if pal.dark { [24; 3] } else { pal.pane };
        self.p.frame(b, 8., paper, pal.line);
        self.p.fill(
            r(b.x + 1., b.y + 1., b.w - 2., 83.),
            if pal.dark { [41; 3] } else { pal.pane },
        );
        for offset in [43., 84., 113. + header_extra] {
            self.p
                .fill(r(b.x + 1., b.y + offset, b.w - 2., 1.), pal.line);
        }
        let prefix = if local { "l" } else { "" };
        let desktop = local && star.is_some();
        let starred = star.unwrap_or_default();
        self.p.text(
            Face::Semibold,
            13.,
            b.x + 11.,
            b.y + 22.,
            title,
            pal.text,
            if !local && b.w >= 560. {
                b.w - 286.
            } else if desktop {
                (b.w - 132.).max(0.)
            } else {
                b.w - 22.
            },
        );
        let y = b.y + 50.;
        let up = r(b.x + 7., y, 32., 27.);
        self.p.text_center(Face::Ui, 14., up, "↑", pal.text);
        self.hit(
            up,
            if local && second {
                "leftUp"
            } else if local {
                "localUp"
            } else {
                "up"
            },
        );
        if star.is_some() {
            let mark = r(b.right() - 42., y, 32., 27.);
            self.p.text_center(
                Face::Ui,
                13.,
                mark,
                if starred { "★" } else { "☆" },
                if starred { pal.warn } else { pal.text },
            );
            if pane.ready && (!local || !pane.path.is_empty()) {
                self.hit(mark, if local { "localStar" } else { "star" });
            }
        }
        if local {
            if desktop {
                if let Some((free, total)) = pane.space
                    && b.w >= 480.
                    && !header_hot
                    && total > 0
                {
                    let gauge = r(b.right() - 75., b.y + 20., 64., 5.);
                    self.p.rbox(gauge, 2.5, pal.line);
                    self.p.fill(
                        r(
                            gauge.x,
                            gauge.y,
                            gauge.w * (1. - free.min(total) as f32 / total as f32),
                            gauge.h,
                        ),
                        if pal.dark { [74, 163, 240] } else { pal.accent },
                    );
                    let info = format!("{} free", size(free.min(i64::MAX as u64) as i64));
                    let width = self.p.measure(Face::Ui, 12., &info);
                    self.p.text(
                        Face::Ui,
                        12.,
                        gauge.x - width - 8.,
                        b.y + 22.,
                        &info,
                        pal.muted,
                        width + 1.,
                    );
                }
                if header_hot || pane.space.is_none() || b.w < 480. {
                    self.btn(
                        r(b.right() - 117., b.y + 8., 73., 27.),
                        "localStars",
                        "Starred…",
                        false,
                    );
                    self.btn(
                        r(b.right() - 39., b.y + 8., 32., 27.),
                        if pane.ready { "localRefresh" } else { "" },
                        "↻",
                        false,
                    );
                }
            }
            let path = if second && pane.path.is_empty() {
                "/"
            } else if pane.path.is_empty() {
                if desktop {
                    "Enter a folder…"
                } else {
                    "Choose a folder…"
                }
            } else {
                &pane.path
            };
            let path_box = r(b.x + 45., y, b.w - 94., 28.);
            self.p.frame(path_box, 5., pal.field, pal.line);
            let crumbs = path.replace(['\\', '/'], " › ");
            if desktop
                && !pane.path.is_empty()
                && !path.starts_with('\\')
                && self.p.measure(Face::Semibold, 12., &crumbs) <= path_box.w - 18.
            {
                let (prefix, leaf) = crumbs
                    .rsplit_once(" › ")
                    .map_or((String::new(), crumbs.as_str()), |(start, last)| {
                        (format!("{start} › "), last)
                    });
                let x = path_box.x + 9.;
                let width = self.p.measure(Face::Ui, 12., &prefix);
                self.p.text(
                    Face::Ui,
                    12.,
                    x,
                    path_box.cy(),
                    &prefix,
                    pal.text,
                    width + 1.,
                );
                self.p.text(
                    Face::Semibold,
                    12.,
                    x + width,
                    path_box.cy(),
                    leaf,
                    pal.text,
                    path_box.w - width - 16.,
                );
            } else {
                self.label(path_box.inset(5.), path, pal.text);
            }
            self.hit(
                path_box,
                if second {
                    "leftPath"
                } else if desktop {
                    "localPath"
                } else {
                    "local"
                },
            );
            if !desktop {
                self.btn(
                    r(b.right() - 39., y, 32., 27.),
                    if second {
                        "leftRefresh"
                    } else if pane.ready {
                        "localRefresh"
                    } else {
                        ""
                    },
                    "↻",
                    false,
                )
            }
        }
        let y = y + 35.;
        self.p
            .fill(r(b.x + 1., y, b.w - 2., 28. + header_extra), pal.page);
        let here_w = if b.w < 295. { 0. } else { 99. };
        let date_w = if b.w > 420. && (hot || b.w > 800.) {
            117.
        } else {
            0.
        };
        let size_w = if b.w > 200. { 80. } else { 0. };
        let name_w = b.w - here_w - date_w - size_w - 14.;
        // Keep Size beside Diff in both panes. The date still has a sortable
        // column, between the flexible filename and right-aligned size.
        let cell = |i: usize, y: f32| {
            let w = [name_w, date_w, size_w, here_w];
            r(b.x + 7. + w[..i].iter().sum::<f32>(), y, w[i], 27.)
        };
        for (i, (key, label)) in [
            ("name", "Name"),
            ("modified", "Modified"),
            ("size", "Size"),
            (
                if linked { "here" } else { "" },
                if local || second {
                    "Diff"
                } else if self.host.is_some() {
                    "On Host"
                } else {
                    "On this PC"
                },
            ),
        ]
        .iter()
        .enumerate()
        {
            let mut c = cell(i, y);
            c.h += header_extra;
            if c.w < 1. {
                continue;
            }
            let arrow = if !key.is_empty() && pane.sort == *key {
                if pane.desc { " ↓" } else { " ↑" }
            } else {
                ""
            };
            if i == 3 && pc {
                self.p.text(
                    Face::Semibold,
                    12.,
                    c.x + 3.,
                    c.cy() - 8.,
                    "Already on this",
                    pal.muted,
                    c.w - 3.,
                );
                self.p.text(
                    Face::Semibold,
                    12.,
                    c.x + 3.,
                    c.cy() + 8.,
                    &format!("PC{arrow}"),
                    pal.muted,
                    c.w - 3.,
                );
            } else {
                let caption = format!("{label}{arrow}");
                let x = if *key == "size" {
                    c.right() - 13. - self.p.measure(Face::Semibold, 12., &caption)
                } else {
                    c.x + 2.
                };
                self.p.text(
                    Face::Semibold,
                    12.,
                    x,
                    c.cy() + 1.,
                    &caption,
                    pal.muted,
                    c.w - 2.,
                );
            }
            if !key.is_empty() {
                self.hit(c, &format!("{prefix}sort:{key}"))
            }
        }
        let top = y + 28. + header_extra;
        if parent {
            self.folder_icon(b.x + 11., top + 16.);
            self.label(r(b.x + 25., top, b.w - 30., 31.), "..", pal.text);
            self.hit(r(b.x + 3., top, b.w - 6., 31.), "up");
            self.p.fill(
                r(b.x + 1., top + 30., b.w - 2., 1.),
                if pal.dark { [31; 3] } else { pal.page },
            );
        }
        let list = r(b.x, region.y + 113., b.w, region.h - 145.);
        let n = page_size(list.h, 31.);
        pane.scroll = pane.scroll.min(visible.len().saturating_sub(n));
        for (i, &(index, status)) in visible.iter().skip(pane.scroll).take(n).enumerate() {
            let v = &pane.items[index];
            let y = list.y + i as f32 * 31.;
            self.p.fill(
                r(list.x + 1., y + 30., list.w - 2., 1.),
                if pal.dark { [31; 3] } else { pal.page },
            );
            let picked = pane.picked.contains(&index);
            let row = r(b.x + 3., y, b.w - 6., 28.);
            if picked {
                self.p.rbox(row, 4., pal.on);
                self.p.rbox(r(row.x, row.y + 4., 3., 20.), 1.5, pal.accent);
            }
            let c = cell(0, y);
            let check = r(c.x + 2., y + 7., 15., 15.);
            if picked {
                self.p.rbox(check, 3., pal.accent);
                self.p.icon(
                    mdshared_ui::glyph::CHECK,
                    12.,
                    check.cx(),
                    check.cy(),
                    pal.on_accent,
                )
            } else if pane.ready && row.contains(self.pointer.0, self.pointer.1) {
                self.p.frame(check, 3., pal.field, pal.faint);
            } else if crate::file_icons::draw(self.p, name(v), folder(v), c.x + 10., y + 15.) {
                // The same slot becomes the selection checkbox on hover.
            } else if folder(v) {
                self.folder_icon(c.x + 4., y + 16.);
            } else {
                let icon = r(c.x + 6., y + 10., 9., 12.);
                self.p
                    .rbox(icon, 1., if pal.dark { [225, 219, 235] } else { pal.muted });
                for dy in [5., 8.] {
                    self.p.fill(r(icon.x + 2., icon.y + dy, 5., 1.), paper);
                }
            }
            self.label(r(c.x + 19., y, c.w - 19., 32.), name(v), pal.text);
            if !folder(v) && size_w > 0. {
                self.right_text(
                    cell(2, y + 2.5).inset(13.),
                    &grid::compact_size(num(v, "size")),
                    pal.text,
                )
            }
            if date_w > 0. {
                self.label(cell(1, y + 2.5), &date(v, "modified"), pal.muted);
            }
            let status = if second {
                match status {
                    "Local only" => "Left only",
                    "Not on PC" => "Right only",
                    _ => status,
                }
            } else if linked && status.is_empty() {
                here(v)
            } else if self.host.is_some() && status == "Not on PC" {
                "Not on Host"
            } else {
                status
            };
            if here_w > 0. {
                if matches!(status, "Same" | "Folder" | "") {
                    self.label(cell(3, y + 2.5), status, pal.muted);
                } else {
                    self.badge(cell(3, y + 2.5), status);
                }
            }
            if pane.ready {
                if folder(v) {
                    self.hit(r(row.x, row.y, 25., 28.), &format!("{prefix}pick:{index}"));
                    let dir = if local && second {
                        "leftDir"
                    } else if local {
                        "ldir"
                    } else {
                        "dir"
                    };
                    self.hit(
                        r(row.x + 25., row.y, row.w - 25., 28.),
                        &format!("{dir}:{index}"),
                    )
                } else {
                    self.hit(row, &format!("{prefix}pick:{index}"))
                }
            }
        }
        if pane.ready && visible.is_empty() {
            self.label(
                r(list.x + 7., list.y + 6., list.w - 14., 28.),
                if pane.items.is_empty() {
                    "This folder is empty."
                } else {
                    "No matching items."
                },
                pal.muted,
            )
        }
        self.scroll(
            if local { 1 } else { 2 },
            list,
            visible.len(),
            pane.scroll,
            n,
        );
        let y = b.bottom() - 30.;
        let count_width = if desktop { b.w - 286. } else { b.w - 80. };
        if count_width > 0.
            && (hot || pane.total > pane.items.len() || !pane.picked.is_empty())
            && !(local && second && !pane.picked.is_empty())
        {
            let count = if desktop && count_width < 135. {
                format!("{} selected", pane.picked.len())
            } else {
                format!("{} items · {} selected", pane.total, pane.picked.len())
            };
            self.label(
                r(b.x + 6., y, count_width.min(152.), 25.),
                &count,
                pal.muted,
            );
        }
        if !local && pane.total > pane.items.len() {
            self.btn(r(b.right() - 76., y, 69., 24.), "more", "More…", false)
        }
        if local && second && pane.ready && pane.total > pane.items.len() {
            self.btn(r(b.right() - 76., y, 69., 24.), "leftMore", "More…", false)
        } else if local && !second && (desktop || pane.ready) {
            self.btn(r(b.right() - 76., y, 69., 24.), "local", "Browse…", false)
        }
    }
    fn transfers(&mut self, s: &mut Sites, b: Rect) {
        let pal = self.pal;
        let top = b.y + if s.expanded { 5. } else { 0. };
        self.p.fill(b, if pal.dark { [24; 3] } else { pal.pane });
        self.p.fill(r(b.x, b.y, b.w, top - b.y), pal.pane);
        if self.active && s.transfer_grip_hot() {
            self.p.fill(r(b.x, b.y + 2., b.w, 2.), pal.accent);
        }
        self.p.fill(r(b.x, top, b.w, 28.), pal.page);
        for y in [top, top + 27.] {
            self.p.fill(r(b.x, y, b.w, 1.), pal.line);
        }
        let running: Vec<_> = s
            .transfers
            .iter()
            .filter(|t| t["state"] == "running")
            .collect();
        let speed = |down: bool| {
            size(
                running
                    .iter()
                    .filter(|t| (t["direction"] == "download") == down)
                    .map(|t| num(t, "speed"))
                    .sum(),
            )
        };
        self.p.text(
            Face::Semibold,
            12.5,
            b.x + 20.,
            top + 14.,
            "Transfers",
            pal.text,
            74.,
        );
        let mut x = b.x + 96.;
        for (label, ink) in [
            (format!("↓ {}/s", speed(true)), pal.accent),
            (
                format!("↑ {}/s", speed(false)),
                if pal.dark {
                    [255, 151, 66]
                } else {
                    [167, 77, 0]
                },
            ),
        ] {
            let w = self.p.measure(Face::Ui, 12., &label);
            self.p
                .text(Face::Ui, 12., x, top + 14., &label, ink, w + 2.);
            x += w + 12.;
        }
        let mut summary = format!("{} running", running.len());
        for state in ["waiting", "paused", "failed"] {
            let count = s
                .transfers
                .iter()
                .filter(|t| {
                    let scheduled = t["state"] == "paused" && t["waitsForSchedule"] == true;
                    if scheduled {
                        state == "waiting"
                    } else {
                        t["state"] == state
                    }
                })
                .count();
            if count > 0 {
                summary.push_str(&format!(" · {count} {state}"));
            }
        }
        if let Some(host) = &self.host {
            summary.push_str(&format!(" · {host}"));
        }
        self.label(r(x, top, b.right() - x - 30., 28.), &summary, pal.muted);
        self.label(
            r(b.right() - 23., top, 22., 28.),
            if s.expanded { "⌄" } else { "⌃" },
            pal.text,
        );
        self.hit(r(b.x, top, b.w, 28.), "transfers");
        if !s.expanded {
            return;
        }
        let batches = s.filters.batches(&s.transfers);
        let tabs = batches.buttons();
        let mut bulk = s.bulk_actions();
        bulk.retain(|(op, _)| *op != self.toolbar_bulk);
        let strip = r(b.x + 10., b.y + 37., b.w - 20., 26.);
        let stacked = b.w < transfer::COMPACT_WIDTH;
        let stacked_bulk = stacked && !bulk.is_empty();
        let available = if stacked_bulk {
            self.activity_buttons(
                r(strip.x, strip.y + 30., strip.w, strip.h),
                "bulk",
                "",
                &bulk,
            );
            strip
        } else {
            self.activity_buttons(strip, "bulk", "", &bulk)
        };
        self.chips(r(available.x, available.y + 1., available.w, 25.), tabs);
        let wide = b.w >= 1100.;
        let step = if wide {
            31.
        } else if stacked {
            67.
        } else {
            39.
        };
        let start = if wide {
            96.
        } else if stacked_bulk {
            98.
        } else {
            68.
        };
        if wide {
            self.transfer_header(r(b.x, b.y + 68., b.w, 28.));
        }
        let list = r(b.x, b.y + start, b.w, b.h - start);
        s.regions[3] = list;
        let n = page_size(list.h, step);
        let shown = s.shown_files().len();
        let hidden = s.files.len() - shown;
        let count = batches.items.len()
            + if batches.items.iter().any(|t| text(t, "id") == s.detail) {
                shown + usize::from(hidden > 0)
            } else {
                0
            };
        s.transfer_scroll = s.transfer_scroll.min(count.saturating_sub(n));
        let mut i = 0;
        for t in batches.items {
            let id = text(t, "id");
            let detail = !id.is_empty() && s.detail == id;
            if (s.transfer_scroll..s.transfer_scroll + n).contains(&i) {
                let y = list.y + (i - s.transfer_scroll) as f32 * step;
                if wide {
                    self.transfer_row(s, t, r(b.x, y, b.w, step), detail);
                } else {
                    let mut actions = transfer::actions(t);
                    actions.extend(s.activity_actions(t, None));
                    let buttons = r(b.x + 8., y + if stacked { 39. } else { 5. }, b.w - 19., 25.);
                    let space = self.activity_buttons(buttons, "batch", id, &actions);
                    let w = if stacked { buttons.w } else { space.w };
                    let arrow = match text(t, "direction") {
                        "download" => "↓",
                        "upload" => "↑",
                        _ => "→",
                    };
                    let label = format!(
                        "{} {arrow}  {}  ·  {}  ·  {} / {}  ·  {}/s",
                        if detail { "⌄" } else { "›" },
                        s.batch_route(t, false),
                        text(t, "state"),
                        size(num(t, "bytesDone")),
                        size(num(t, "bytes")),
                        size(num(t, "speed"))
                    );
                    let row = r(b.x + 8., y, w, 37.);
                    self.hit(row, &format!("batch:get:{id}"));
                    self.label(r(row.x, y, w, 18.), &label, pal.text);
                    let paths = s.batch_route(t, true);
                    let note = t["firstFailedError"]
                        .as_str()
                        .or(t["message"].as_str())
                        .unwrap_or(&paths);
                    self.label(r(row.x, y + 17., w, 17.), note, pal.muted);
                    let progress =
                        (num(t, "bytesDone") as f32 / num(t, "bytes").max(1) as f32).clamp(0., 1.);
                    self.p.fill(r(row.x, y + 35., w * progress, 2.), pal.accent);
                }
            }
            i += 1;
            if detail {
                for (j, f) in s.shown_files().iter().enumerate() {
                    if (s.transfer_scroll..s.transfer_scroll + n).contains(&i) {
                        let y = list.y + (i - s.transfer_scroll) as f32 * step;
                        let mut actions = s.activity_actions(t, Some(f));
                        if let Some(action) = transfer::file_action(t, f) {
                            actions.insert(0, action);
                        }
                        if wide {
                            self.transfer_file_row(t, f, r(b.x, y, b.w, step), j, &actions);
                        } else {
                            let buttons = r(
                                b.x + 30.,
                                y + if stacked { 39. } else { 3. },
                                b.w - 41.,
                                25.,
                            );
                            let space =
                                self.activity_buttons(buttons, "file", &j.to_string(), &actions);
                            let w = if stacked { buttons.w } else { space.w };
                            self.label(
                                r(b.x + 30., y, w, if stacked { 37. } else { step }),
                                &format!(
                                    "{} · {} · {}  {}",
                                    text(f, "path"),
                                    size(num(f, "size")),
                                    text(f, "state"),
                                    text(f, "error")
                                ),
                                pal.muted,
                            );
                        }
                    }
                    i += 1
                }
                if hidden > 0 {
                    if (s.transfer_scroll..s.transfer_scroll + n).contains(&i) {
                        let y = list.y + (i - s.transfer_scroll) as f32 * step;
                        let noun = if hidden == 1 { "file" } else { "files" };
                        self.btn(
                            r(b.x + 30., y + 3., (b.w - 41.).min(240.), 25.),
                            &format!("batch:more:{id}"),
                            &format!("Show more ({hidden} more {noun})"),
                            false,
                        );
                    }
                    i += 1;
                }
            }
        }
        self.scroll(3, list, count, s.transfer_scroll, n)
    }
}
