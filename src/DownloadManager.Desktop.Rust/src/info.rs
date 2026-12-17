//! Alternative B Help and Statistics dialogs. The shell owns IPC and wheel events.
use mdshared_ui::gfx::{
    Face,
    Face::{Semibold, Ui},
    Painter, Rect, Rgb, Wrap,
};
use serde_json::{Value, json};
mod news;
use news::News;

const NOTICES: &str = include_str!("../../../THIRD-PARTY-NOTICES.md");
const CHANGELOG: &str = include_str!("../../DownloadManager.Contracts/Changelog/changelog.json");
fn version() -> &'static str {
    include_str!("../../../Directory.Build.props")
        .split_once("<Version>")
        .and_then(|(_, s)| s.split_once("</Version>"))
        .map_or("unknown", |(v, _)| v.trim())
}

// BrowserBridge.cs. Neither an action argument nor a Host payload supplies a URL.
const STORES: [(&str, &str, &str, &str); 3] = [
    (
        "info.chrome",
        "Chrome",
        "Chrome Web Store",
        "https://chromewebstore.google.com/detail/olhbcdbjdnfoiinllnlpandggadfabfm",
    ),
    (
        "info.edge",
        "Edge",
        "Microsoft Edge Add-ons",
        "https://microsoftedge.microsoft.com/addons/detail/ifoagddcenmjpbklkhghbdmgplldcdci",
    ),
    (
        "info.firefox",
        "Firefox",
        "Firefox Add-ons",
        "https://addons.mozilla.org/firefox/addon/inbound-download-manager/",
    ),
];

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Page {
    #[default]
    Closed,
    Statistics,
    About,
    Notices,
    Extensions,
    News,
}
impl Page {
    fn link(self, id: &str) -> Option<&'static str> {
        match self {
            Self::Extensions => STORES.iter().find(|s| s.0 == id).map(|s| s.3),
            _ => None,
        }
    }
}

#[derive(Default)]
pub struct Info {
    page: Page,
    offset: f32,
    max_scroll: f32,
    bar: crate::scrollbar::Bar,
    page_height: f32,
    stats: Value,
    status: Value,
    news: News,
    expanded: bool,
    error: &'static str,
}

pub mod browser;
impl Info {
    pub fn visible(&self) -> bool {
        self.page != Page::Closed
    }
    pub fn close(&mut self) {
        self.page = Page::Closed;
        self.offset = 0.;
        self.max_scroll = 0.;
        self.bar.clear();
        self.stats = Value::Null;
        self.status = Value::Null;
        self.expanded = false;
        self.error = "";
        self.news.after = None;
        self.news.preview = None;
    }
    pub fn scroll(&mut self, dy: f32) {
        self.offset = (self.offset - dy).clamp(0., self.max_scroll);
    }
    pub(crate) fn scrollbar_event(&mut self, event: &mdshared_ui::host::Event) -> bool {
        self.bar
            .event(event, &mut self.offset, self.max_scroll, self.page_height)
    }

    pub fn open(&mut self, id: &str, hello: &Value, _jobs: &[Value]) -> Option<(String, Value)> {
        let page = match id {
            "statistics" => Page::Statistics,
            "about" => Page::About,
            "browser-ext" => Page::Extensions,
            "whats-new" => Page::News,
            _ => return None,
        };
        self.close();
        self.page = page;
        if hello["managed"] == true || hello["hostKind"] == "server" {
            self.set_managed(true);
        }
        self.action("info.refresh")
    }

    pub fn action(&mut self, id: &str) -> Option<(String, Value)> {
        match id {
            "info.close" => self.close(),
            "info.refresh" => {
                let request = match self.page {
                    Page::Statistics => "statistics.get",
                    Page::Extensions if !self.news.managed => "host.status",
                    _ => return None,
                };
                return Some((request.into(), json!({})));
            }
            "info.notices" if self.page == Page::About => {
                self.page = Page::Notices;
                self.offset = 0.;
            }
            "info.back" if self.page == Page::Notices => {
                self.page = Page::About;
                self.offset = 0.;
            }
            "info.elsewhere" if self.page == Page::News => self.expanded = !self.expanded,
            _ => {
                let link = if self.page == Page::News && id == "info.releases" {
                    Some(self.news.current().url())
                } else {
                    self.page.link(id).map(str::to_owned)
                };
                if let Some(url) = link {
                    self.error = if mdshared_ui::platform::open_url(&url) {
                        ""
                    } else {
                        "Could not open the browser."
                    };
                }
            }
        }
        None
    }

    pub fn reply(&mut self, kind: &str, body: &Value) {
        self.news.reply(kind, body);
        match (self.page, kind) {
            (Page::Statistics, "statistics.result" | "statistics.get") => {
                if body["capturedAt"].is_string() {
                    self.stats = body.clone();
                    self.error = "";
                } else {
                    self.error = "Could not refresh statistics.";
                }
            }
            (Page::Extensions, _) if self.news.managed => {}
            (Page::Extensions, "host.statusResult" | "host.status") => {
                self.status = if body.is_object() {
                    body.clone()
                } else {
                    Value::Null
                };
            }
            (Page::Extensions, "extensions.seen") if body["seen"].is_object() => {
                self.status["extensionsSeen"] = body["seen"].clone();
            }
            (Page::Statistics, "error") => self.error = "Could not refresh statistics.",
            (Page::Extensions, "error") => self.status = Value::Null,
            _ => {}
        }
    }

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
        let c = Colors::new(dark);
        let stats = self.page == Page::Statistics;
        let help = matches!(self.page, Page::About | Page::News);
        let inset = if help || stats { 19. } else { 18. };
        let header = if help || stats { 56. } else { 52. };
        let w = (bounds.w * 0.94).min(if stats { 650. } else { 540. });
        let clip = p.clip(bounds);
        p.fill_a(bounds, [0; 3], if dark { 0.54 } else { 0.28 });
        hit(bounds, "info.close");
        if w < 100. || bounds.h * 0.92 <= header + 56. {
            self.bar.clear();
            p.restore(clip);
            return;
        }
        let mut layout = Layout {
            p,
            c: &c,
            w: w - 2. * inset,
            y: 16.,
            parts: vec![],
        };
        let title = match self.page {
            Page::Statistics => {
                layout.statistics(&self.stats, self.error);
                "Statistics — Inbound Download Manager".to_owned()
            }
            Page::Extensions => {
                layout.extensions(&self.status, self.news.managed);
                "Get the browser extension".into()
            }
            Page::About => {
                layout.about();
                "About".into()
            }
            Page::Notices => {
                for line in NOTICES.lines().skip(1).filter(|s| !s.trim().is_empty()) {
                    if let Some(title) = line.strip_prefix("## ") {
                        layout.heading(title);
                    } else if !line.starts_with("| ---") {
                        layout.paragraph(line.trim_matches('|').trim(), c.text);
                    }
                }
                "Third-party notices".into()
            }
            Page::News => {
                layout.news(self);
                format!("What's new in Inbound {}", self.news.current())
            }
            Page::Closed => unreachable!(),
        };
        if !stats && !self.error.is_empty() {
            layout.paragraph(self.error, c.muted);
        }
        let height = layout.y + 4.;
        let parts = layout.parts;
        let h = (height + header + 56.).min(bounds.h * 0.92);
        let r = Rect::new(
            bounds.x + (bounds.w - w) * 0.5,
            bounds.y + (bounds.h - h) * 0.5,
            w,
            h,
        );
        hit(r, "info.body");
        crate::overlay::modal_shadow(p, r, dark);
        p.frame(r, 10., c.popup, c.edge);
        let mid = r.y + header / 2.;
        p.text(Semibold, 16., r.x + inset, mid, &title, c.text, w - 68.);
        let close_h = if help || stats { 26. } else { 30. };
        let close = Rect::new(r.right() - inset - 30., mid - close_h / 2., 30., close_h);
        let cross = if help || stats { "✕" } else { "×" };
        let cross_size = if help || stats { 12. } else { 16. };
        p.text_center(Ui, cross_size, close, cross, c.text);
        hit(close, "info.close");
        let view = Rect::new(r.x + inset, r.y + header, w - 2. * inset, h - header - 56.);
        p.fill(Rect::new(r.x + 1., view.y - 1., w - 2., 1.), c.line);
        self.max_scroll = (height - view.h).max(0.);
        self.offset = self.offset.min(self.max_scroll);
        let body = p.clip(view);
        for (mut area, part) in parts {
            area.x += view.x;
            area.y += view.y - self.offset;
            let top = area.y.max(view.y);
            let bottom = area.bottom().min(view.bottom());
            if bottom <= top {
                continue;
            }
            match part {
                Part::Paragraph(color, text) => {
                    p.paragraph_wrapped(
                        Ui,
                        12.,
                        area.x,
                        area.y,
                        area.w,
                        &text,
                        color,
                        Wrap::Anywhere,
                    );
                }
                Part::Text(face, size, color, text) => {
                    p.text(
                        face,
                        size,
                        area.x,
                        area.y + area.h / 2.,
                        &text,
                        color,
                        area.w,
                    );
                }
                Part::Box(radius, bg, line) => p.frame(area, radius, bg, line),
                Part::Hit(id) => hit(Rect::new(area.x, top, area.w, bottom - top), id),
            }
        }
        p.restore(body);
        self.page_height = view.h;
        if self.max_scroll > 0. {
            let thumb = (view.h * view.h / height).max(10.).min(view.h);
            self.bar.draw(
                p,
                Rect::new(r.right() - 14., view.y, 13., view.h),
                Rect::new(
                    r.right() - 8.,
                    view.y + (view.h - thumb) * self.offset / self.max_scroll,
                    3.,
                    thumb,
                ),
                c.muted,
            );
        } else {
            self.bar.clear();
        }
        let footer = Rect::new(r.x + 1., view.bottom(), w - 2., 55.);
        let old = p.clip(footer);
        p.frame(Rect::new(r.x, footer.y - 12., w, 68.), 10., c.bar, c.edge);
        p.fill(Rect::new(footer.x, footer.y, footer.w, 1.), c.line);
        p.restore(old);
        let back = self.page == Page::Notices;
        let label = if back {
            "Back"
        } else if stats || self.page == Page::Extensions {
            "Close"
        } else {
            "OK"
        };
        let button_w = if help { 45. } else { 92_f32.min(view.w) };
        let button = Rect::new(r.right() - inset - button_w, footer.y + 13., button_w, 30.);
        p.frame(
            button,
            if help || stats { 6. } else { 5. },
            if stats { c.card } else { c.accent },
            if stats { c.line } else { c.accent },
        );
        p.text_center(
            if stats { Ui } else { Semibold },
            if help || stats { 12.5 } else { 13. },
            button,
            label,
            if stats { c.text } else { c.on },
        );
        hit(button, if back { "info.back" } else { "info.close" });
        p.restore(clip);
    }
}

fn items(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

fn date(s: &str) -> String {
    let months = [
        "", "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    if let Some(d) = s.get(..10) {
        let mut parts = d.split('-');
        if let (Some(year), Some(month), Some(day)) = (parts.next(), parts.next(), parts.next())
            && let (Ok(m @ 1..=12), Ok(n @ 1..=31)) = (month.parse::<usize>(), day.parse::<u8>())
        {
            return format!("{n} {} {year}", months[m]);
        }
    }
    s.to_owned()
}

fn connection(status: &Value, name: &str) -> (String, bool) {
    let seen = &status["extensionsSeen"];
    if !seen.is_object() {
        return (String::new(), false);
    }
    let state = status["browserIntegration"].as_str().unwrap_or_default();
    if state == "disabled" {
        return ("Not connected · browser downloads are off".into(), false);
    }
    if ((cfg!(unix) || name != "Firefox") && state == "native host not registered")
        || state.contains(&format!("can't reach Inbound in {name}"))
    {
        return ("Can't reach Inbound".into(), false);
    }
    if let Some(day) = seen[name.to_ascii_lowercase()].as_str() {
        return (format!("Connected · last {}", date(day)), true);
    }
    if name != "Firefox"
        && let Some(day) = seen["chromium"].as_str()
    {
        return (format!("Used before · last {}", date(day)), false);
    }
    ("Not connected yet".into(), false)
}

// ChangelogFilter.Place: feature gates apply before deciding where to show a line.
fn place<'a>(item: &'a Value, info: &Info) -> Option<&'a str> {
    let mut here = false;
    let mut elsewhere = None;
    let mut has_place = false;
    for tag in items(&item["tags"]).iter().filter_map(Value::as_str) {
        match tag {
            "torrents" if info.news.managed || (info.news.offered && info.news.torrents) => {
                continue;
            }
            "torrents" => return None,
            "all" | "desktop" => here = true,
            "windows" if cfg!(windows) => here = true,
            "linux" if cfg!(target_os = "linux") => here = true,
            "macos" if cfg!(target_os = "macos") => here = true,
            "linux" | "macos" => {}
            "webui" | "server" | "docker" | "extension" | "windows" => {
                elsewhere.get_or_insert(tag);
            }
            provider if news::provider_id(provider) && !info.news.providers.contains(provider) => {
                return None;
            }
            _ => continue,
        }
        has_place = true;
    }
    if here || !has_place {
        Some("")
    } else {
        elsewhere
    }
}

fn quantity(v: &Value) -> (String, &'static str) {
    let Some(mut n) = v.as_f64() else {
        return ("—".into(), "");
    };
    let units = ["B", "KB", "MB", "GB", "TB", "PB", "EB"];
    let mut i = 0;
    while n >= 1024. && i + 1 < units.len() {
        n /= 1024.;
        i += 1;
    }
    let s = format!("{n:.2}");
    (
        s.trim_end_matches('0').trim_end_matches('.').into(),
        units[i],
    )
}

struct Colors {
    popup: Rgb,
    edge: Rgb,
    bar: Rgb,
    card: Rgb,
    line: Rgb,
    text: Rgb,
    muted: Rgb,
    accent: Rgb,
    on: Rgb,
    ok: Rgb,
}
impl Colors {
    fn new(dark: bool) -> Self {
        let color = |d: u32, l: u32| {
            let [_, r, g, b] = if dark { d } else { l }.to_be_bytes();
            [r, g, b]
        };
        Self {
            popup: color(0x2c2c2c, 0xfcfcfc),
            edge: color(0x444444, 0xd5d5d5),
            bar: color(0x262626, 0xf5f5f5),
            card: color(0x292929, 0xffffff),
            line: color(0x383838, 0xdcdcdc),
            text: color(0xe6e6e6, 0x1b1b1b),
            muted: color(0xa3a3a3, 0x5c5c5c),
            accent: color(0x4aa3f0, 0x1f6fc5),
            on: color(0x0b1a24, 0xffffff),
            ok: color(0x5dc879, 0x1b7130),
        }
    }
}

// Measure before centering the modal. Hit areas and paint share the same scroll transform.
enum Part {
    Paragraph(Rgb, String),
    Text(Face, f32, Rgb, String),
    Box(f32, Rgb, Rgb),
    Hit(&'static str),
}
struct Layout<'a, 'b> {
    p: &'a mut Painter<'b>,
    c: &'a Colors,
    w: f32,
    y: f32,
    parts: Vec<(Rect, Part)>,
}
impl Layout<'_, '_> {
    fn text(&mut self, r: Rect, face: Face, size: f32, color: Rgb, s: &str) {
        self.parts
            .push((r, Part::Text(face, size, color, s.into())));
    }
    fn card(&mut self, r: Rect) {
        self.parts
            .push((r, Part::Box(8., self.c.card, self.c.line)));
    }
    fn heading(&mut self, s: &str) {
        self.text(
            Rect::new(0., self.y + 4., self.w, 19.),
            Semibold,
            14.,
            self.c.text,
            s,
        );
        self.y += 35.;
    }
    fn paragraph(&mut self, s: &str, color: Rgb) {
        let height = self
            .p
            .paragraph_height_wrapped(Ui, 12., self.w, s, Wrap::Anywhere);
        self.parts.push((
            Rect::new(0., self.y, self.w, height),
            Part::Paragraph(color, s.into()),
        ));
        self.y += height + 12.;
    }
    // Keep the mockup's line boxes while letting the toolkit choose word breaks.
    fn small(&mut self, s: &str, color: Rgb, line_height: f32, gap: f32) {
        for line in self
            .p
            .paragraph_lines_wrapped(Ui, 12., self.w, s, color, Wrap::Anywhere)
        {
            self.text(
                Rect::new(0., self.y, self.w, line_height),
                Ui,
                12.,
                color,
                s[line.range].trim_end(),
            );
            self.y += line_height;
        }
        self.y += gap;
    }
    fn link(&mut self, label: &str, id: &'static str) {
        let r = Rect::new(
            0.,
            self.y,
            self.w.min(self.p.measure(Ui, 12., label) + 6.),
            16.,
        );
        self.text(r, Ui, 12., self.c.accent, label);
        self.parts.push((r, Part::Hit(id)));
        self.y += 28.;
    }
    fn about(&mut self) {
        self.parts.push((
            Rect::new(0., self.y, 64., 64.),
            Part::Box(14., self.c.accent, self.c.accent),
        ));
        let arrow_x = (64. - self.p.measure(Ui, 30., "⬇")) / 2.;
        self.text(
            Rect::new(arrow_x, self.y, 64., 64.),
            Ui,
            30.,
            self.c.on,
            "⬇",
        );
        self.y += 80.;
        self.text(
            Rect::new(0., self.y, self.w, 17.),
            Semibold,
            13.,
            self.c.text,
            "Inbound Download Manager",
        );
        self.y += 25.;
        self.small(&format!("Version {}", version()), self.c.text, 16., 8.);
        self.small(
            "Downloads files for you, in parts at once where the server allows, and picks up where it left off after a lost connection or a restart. Downloads keep going in the background while this window is closed, and the browser extension hands the browser's downloads to it.",
            self.c.muted,
            18.,
            8.,
        );
        self.small(
            "If something goes wrong, Help › Open Diagnostics Folder has the logs.",
            self.c.muted,
            16.,
            8.,
        );
        self.link("Third-party notices", "info.notices");
    }
    fn extensions(&mut self, status: &Value, managed: bool) {
        self.paragraph("The extension sends downloads you start in your browser to Inbound. Get it for each browser you use.",self.c.muted);
        if managed {
            self.paragraph("To send downloads to this server, pair the extension with it from the extension's Options.", self.c.muted);
        } else if !status["extensionsSeen"].is_object() {
            self.paragraph("Browser connection status is unavailable.", self.c.muted);
            self.link("Try again", "info.refresh");
        }
        if cfg!(unix) && !managed {
            self.paragraph("Installed a new browser? Open it once, fully quit Inbound including its background process, then start Inbound again to register the extension.", self.c.muted);
        }
        for (id, name, store, _) in STORES {
            let (label, connected) = connection(status, name);
            let chip = self.p.measure(Ui, 11., &label) + 18.;
            let stacked = !label.is_empty() && chip + 230. > self.w;
            let h = if stacked { 84. } else { 54. };
            self.card(Rect::new(0., self.y, self.w, h));
            self.text(
                Rect::new(12., self.y + 8., self.w - 74., 18.),
                Semibold,
                13.,
                self.c.text,
                name,
            );
            self.text(
                Rect::new(12., self.y + 27., self.w - 74., 17.),
                Ui,
                12.,
                self.c.muted,
                store,
            );
            if !label.is_empty() {
                let (x, y) = if stacked {
                    (12., self.y + 52.)
                } else {
                    (self.w - chip - 66., self.y + 16.)
                };
                let r = Rect::new(x, y, chip.min(self.w - 24.), 22.);
                self.parts
                    .push((r, Part::Box(10., self.c.card, self.c.line)));
                self.text(
                    Rect::new(x + 9., y, r.w - 18., 22.),
                    Ui,
                    11.,
                    if connected { self.c.ok } else { self.c.muted },
                    &label,
                );
            }
            let get = Rect::new(self.w - 50., self.y + 10., 44., 34.);
            self.text(get, Ui, 13., self.c.accent, "Get it");
            self.parts.push((get, Part::Hit(id)));
            self.y += h + 12.;
        }
        if status["extensionsSeen"].is_object() {
            if cfg!(windows)
                && ["Chrome", "Edge"]
                    .iter()
                    .any(|name| connection(status, name).0 == "Can't reach Inbound")
            {
                self.paragraph(
                    "Choose Repair browser integration… in the menu to reconnect the extension.",
                    self.c.muted,
                );
            }
            self.paragraph(
                "The Chrome Web Store copy works in Edge too; Edge then shows here as connected.",
                self.c.muted,
            );
        }
    }
    fn statistics(&mut self, v: &Value, error: &str) {
        self.text(
            Rect::new(0., self.y, self.w, 27.),
            Semibold,
            20.,
            self.c.text,
            "Download statistics",
        );
        self.y += 41.;
        if !error.is_empty() {
            self.paragraph(error, self.c.muted);
            self.link("Try again", "info.refresh");
        } else if v.is_null() {
            self.paragraph("Waiting for statistics…", self.c.muted);
        }
        if v.is_null() {
            return;
        }
        self.heading("Transfer totals");
        let cols = if self.w >= 590. {
            4
        } else if self.w >= 300. {
            2
        } else {
            1
        };
        let width = (self.w + 8.) / cols as f32 - 8.;
        let tiles = [
            ("Recorded progress", "recordedBytes"),
            ("Completed download data", "completedBytes"),
            ("Completed today", "completedTodayBytes"),
            ("Current transfer rate", "bytesPerSecond"),
        ];
        let inner = width - 22.;
        for row in tiles.chunks(cols) {
            // Stretch the row to its tallest tile; each value follows its own label.
            let labels: Vec<_> = row
                .iter()
                .map(|&(label, _)| {
                    self.p.paragraph_lines_wrapped(
                        Ui,
                        11.,
                        inner,
                        label,
                        self.c.muted,
                        Wrap::Anywhere,
                    )
                })
                .collect();
            let height =
                40. + 15. * labels.iter().map(|lines| lines.len()).max().unwrap_or(1) as f32;
            for (i, (&(label, key), lines)) in row.iter().zip(labels).enumerate() {
                let x = i as f32 * (width + 8.);
                self.parts.push((
                    Rect::new(x, self.y, width, height),
                    Part::Box(7., self.c.card, self.c.line),
                ));
                let mut y = self.y + 9.;
                for line in lines {
                    self.text(
                        Rect::new(x + 11., y, inner, 15.),
                        Ui,
                        11.,
                        self.c.muted,
                        label[line.range].trim_end(),
                    );
                    y += 15.;
                }
                let (n, unit) = quantity(&v[key]);
                let dx = self.p.measure(Semibold, 15., &n) + 4.;
                self.text(
                    Rect::new(x + 11., y + 2., inner, 20.),
                    Semibold,
                    15.,
                    self.c.text,
                    &n,
                );
                let suffix = if key == "bytesPerSecond" && !unit.is_empty() {
                    format!("{unit}/s")
                } else {
                    unit.into()
                };
                self.text(
                    Rect::new(x + 11. + dx, y + 3., (inner - dx).max(0.), 20.),
                    Ui,
                    11.5,
                    self.c.muted,
                    &suffix,
                );
            }
            self.y += height + 8.;
        }
        self.y += 4.;
        self.counts(
            v,
            "Download counts",
            &[
                ("Completed", "completedCount"),
                ("Completed today", "completedTodayCount"),
                ("Failed", "failedCount"),
                ("Cancelled", "cancelledCount"),
                ("Retained in list", "retainedCount"),
                ("Archived history entries", "archivedCount"),
            ],
        );
        self.counts(
            v,
            "Current activity",
            &[
                ("Active", "activeCount"),
                ("Queued", "queuedCount"),
                ("Stopped", "pausedCount"),
            ],
        );
        self.small("Recorded data measures saved download progress, not network-interface traffic. Removed entries stay in the statistics.", self.c.muted, 17.4, 12.);
        if let Some(t) = v["capturedAt"].as_str() {
            let mut updated = format!("Updated {}", t.get(11..19).unwrap_or(t));
            if let Some(d) = v["firstRecordedAt"].as_str() {
                updated.push_str(&format!(" · Tracking since {}", date(d)));
            }
            self.small(&updated, self.c.muted, 17.4, 12.);
        }
    }
    fn counts(&mut self, v: &Value, title: &str, rows: &[(&str, &str)]) {
        self.heading(title);
        self.card(Rect::new(0., self.y, self.w, 10. + rows.len() as f32 * 28.));
        self.y += 5.;
        for &(label, key) in rows {
            let mut n = v[key]
                .as_u64()
                .map_or_else(|| "—".to_owned(), |n| n.to_string());
            for at in (1..n.len()).rev().skip(2).step_by(3) {
                n.insert(at, ',');
            }
            let width = self.p.measure(Ui, 13., &n) + 1.;
            self.text(
                Rect::new(11., self.y, (self.w - width - 24.).max(0.), 27.),
                Ui,
                13.,
                self.c.text,
                label,
            );
            self.text(
                Rect::new(self.w - width - 10., self.y, width, 27.),
                Ui,
                13.,
                self.c.text,
                &n,
            );
            self.y += 28.;
            self.parts.push((
                Rect::new(11., self.y - 1., self.w - 22., 1.),
                Part::Box(0., self.c.line, self.c.line),
            ));
        }
        self.y += 17.;
    }
    fn news(&mut self, info: &Info) {
        let current = info.news.current();
        let entries: Vec<_> = info.news.entries().collect();
        let count = entries
            .iter()
            .filter(|(_, entry)| info.has_desktop(entry))
            .count();
        if count == 0 {
            self.small(
                &format!("There are no notes about this app for version {current}."),
                self.c.muted,
                16.,
                12.,
            );
            self.link("Full release notes", "info.releases");
            return;
        }
        let day = entries
            .iter()
            .find(|(v, _)| *v == current)
            .and_then(|(_, entry)| entry["date"].as_str())
            .map(date);
        if let Some((after, known)) = info.news.after {
            let guess = if known { "" } else { " or earlier" };
            let suffix = day.map_or_else(String::new, |d| format!(" · {d}"));
            self.small(
                &format!("Updated from {after}{guess}{suffix}"),
                self.c.muted,
                16.,
                12.,
            );
        } else if let Some(day) = day {
            self.small(&format!("Released {day}"), self.c.muted, 16., 12.);
        }
        let mut other = vec![];
        for (v, entry) in entries {
            if count > 1 && info.has_desktop(entry) {
                let suffix = entry["date"]
                    .as_str()
                    .map_or_else(String::new, |d| format!(" · {}", date(d)));
                self.heading(&format!("{v}{suffix}"));
            }
            for section in items(&entry["sections"]) {
                let mut first = true;
                for item in items(&section["items"]) {
                    let Some(text) = item["text"].as_str() else {
                        continue;
                    };
                    match place(item, info) {
                        Some("") => {
                            if first {
                                self.text(
                                    Rect::new(0., self.y, self.w, 17.),
                                    Semibold,
                                    13.,
                                    self.c.text,
                                    section["title"].as_str().unwrap_or("Changes"),
                                );
                                self.y += 29.;
                                first = false;
                            }
                            self.small(&format!("• {text}"), self.c.text, 16., 12.);
                        }
                        Some(tag) => other.push((tag, text)),
                        None => {}
                    }
                }
            }
        }
        if !other.is_empty() {
            let r = Rect::new(0., self.y, self.w, 32.);
            self.card(r);
            let mut places = Vec::new();
            for &(tag, _) in &other {
                let name = match tag {
                    "extension" => "the browser extension",
                    "webui" => "the web UI",
                    "docker" | "server" => "the server",
                    _ => "the Windows app",
                };
                if !places.contains(&name) {
                    places.push(name);
                }
            }
            let names = match places.split_last() {
                Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
                _ => places.join(""),
            };
            let label = format!(
                "{} Also {} change{} in {}",
                if info.expanded { "⌄" } else { "›" },
                other.len(),
                if other.len() == 1 { "" } else { "s" },
                names
            );
            self.text(
                Rect::new(11., self.y, self.w - 22., 32.),
                Ui,
                12.,
                self.c.text,
                &label,
            );
            self.parts.push((r, Part::Hit("info.elsewhere")));
            self.y += 44.;
            if info.expanded {
                for (tag, text) in other {
                    let name = match tag {
                        "extension" => "Extension",
                        "webui" => "Web UI",
                        "windows" => "Windows",
                        _ => "Server",
                    };
                    self.small(&format!("{name} · {text}"), self.c.text, 16., 12.);
                }
            }
        }
        self.link("Full release notes", "info.releases");
    }
}

#[cfg(all(test, windows))]
#[path = "../tests/render/info.rs"]
mod render_tests;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn whats_new_track_pages_and_thumb_captures_outside_the_dialog() {
        use mdshared_ui::host::{Button, Event};
        let mut ui = Info::default();
        ui.ready(false, &json!({"capabilities":["torrents"]}), &Value::Null);
        ui.open("whats-new", &Value::Null, &[]);
        let items = (1..=35)
            .map(|n| json!({"text":format!("Release change {n}"),"tags":["desktop"]}))
            .collect::<Vec<_>>();
        assert!(ui.preview_release(
            "0.9.3",
            json!({"versions":[{"version":"0.9.3","sections":[{"title":"New","items":items}]}]})
        ));
        let mut bitmap = mdshared_text::Bitmap::new(800, 420);
        let mut gfx = mdshared_ui::gfx::Gfx::new();
        let mut paint = |ui: &mut Info| {
            ui.draw(
                &mut Painter::new(&mut bitmap, &mut gfx, 1.),
                Rect::new(0., 0., 800., 420.),
                true,
                &mut |_, _| {},
            );
        };
        paint(&mut ui);
        let press = |y| Event::Press {
            x: 663.,
            y,
            button: Button::Left,
            clicks: 1,
        };
        let release = |y| Event::Release {
            x: 663.,
            y,
            button: Button::Left,
        };
        assert!(ui.max_scroll > 0.);
        assert!(ui.scrollbar_event(&press(332.)));
        assert_eq!(ui.offset, ui.page_height.min(ui.max_scroll));
        assert!(ui.scrollbar_event(&release(332.)));
        ui.scroll(f32::MAX);
        paint(&mut ui);
        assert!(ui.scrollbar_event(&press(77.)));
        assert!(ui.scrollbar_event(&Event::PointerMove { x: 45., y: 500. }));
        assert_eq!(ui.offset, ui.max_scroll);
        assert!(ui.scrollbar_event(&release(500.)));
        ui.scrollbar_event(&Event::PointerMove { x: 663., y: 78. });
        assert_eq!(ui.offset, ui.max_scroll);
        paint(&mut ui);
        assert!(ui.scrollbar_event(&press(330.)));
        ui.scrollbar_event(&Event::PressLost {
            button: Button::Left,
        });
        ui.scrollbar_event(&Event::PointerMove { x: 663., y: 80. });
        assert_eq!(ui.offset, ui.max_scroll);
    }
    #[test]
    fn store_actions_are_page_scoped_and_notices_have_an_embedded_fallback() {
        for (id, _, _, url) in STORES {
            assert!(url.starts_with("https://"));
            assert_eq!(Page::Extensions.link(id), Some(url));
            assert_eq!(Page::News.link(id), None);
        }
        let mut ui = Info::default();
        ui.open("about", &Value::Null, &[]);
        ui.action("info.notices");
        assert!(ui.page == Page::Notices);
        assert!(!NOTICES.trim().is_empty());
        ui.action("info.back");
        assert!(ui.page == Page::About);
    }

    #[test]
    fn empty_local_changelog_still_offers_full_release_notes() {
        let mut ui = Info::default();
        ui.open("whats-new", &Value::Null, &[]);
        assert!(ui.preview_release(
            "0.9.3",
            json!({"versions":[{"version":"0.9.3","sections":[]}]})
        ));
        let mut bitmap = mdshared_text::Bitmap::new(800, 420);
        let mut gfx = mdshared_ui::gfx::Gfx::new();
        let mut link = false;
        ui.draw(
            &mut Painter::new(&mut bitmap, &mut gfx, 1.),
            Rect::new(0., 0., 800., 420.),
            true,
            &mut |_, id| link |= id == "info.releases",
        );
        assert!(link);
    }

    #[test]
    fn refresh_only_requests_statistics_while_open() {
        let mut ui = Info::default();
        let request = Some(("statistics.get".to_owned(), json!({})));
        assert_eq!(ui.open("statistics", &Value::Null, &[]), request);
        ui.reply(
            "statistics.result",
            &json!({"capturedAt":"2026-12-01T02:03:04Z","recordedBytes":1536}),
        );
        assert_eq!(quantity(&ui.stats["recordedBytes"]), ("1.5".into(), "KB"));
        assert_eq!(ui.action("info.refresh"), request);
        ui.close();
        ui.reply("statistics.result", &json!({"capturedAt":"late"}));
        assert!(ui.stats.is_null());
        assert_eq!(ui.action("info.refresh"), None);
    }
    #[test]
    fn browser_history_is_not_proof_of_a_working_registration() {
        let mut ui = Info::default();
        assert_eq!(
            ui.open("browser-ext", &Value::Null, &[]).unwrap().0,
            "host.status"
        );
        assert_eq!(connection(&ui.status, "Chrome").0, "");
        ui.reply(
            "host.statusResult",
            &json!({"extensionsSeen":{"chromium":"2026-12-01"}}),
        );
        assert_eq!(
            connection(&ui.status, "Edge"),
            ("Used before · last 1 Dec 2026".into(), false)
        );
        assert_eq!(connection(&ui.status, "Firefox").0, "Not connected yet");
        ui.reply("extensions.seen", &json!({"seen":{"chrome":"2026-12-02"}}));
        assert!(connection(&ui.status, "Chrome").1);
        ui.status["extensionsSeen"]["firefox"] = json!("2026-12-01");
        ui.status["browserIntegration"] = json!("native host not registered");
        assert!(!connection(&ui.status, "Chrome").1);
        assert_eq!(connection(&ui.status, "Firefox").1, cfg!(windows));
        ui.status["browserIntegration"] = json!("on; the extension can't reach Inbound in Firefox");
        assert_eq!(connection(&ui.status, "Firefox").0, "Can't reach Inbound");
        ui.status["browserIntegration"] = json!("disabled");
        assert!(!connection(&ui.status, "Chrome").1);
        assert!(ui.page.link("info.chrome:other").is_none());
        assert!(Page::About.link("info.chrome").is_none());
    }
    #[test]
    fn installed_notes_ignore_other_releases_and_gate_provider_and_torrent_lines() {
        let mut ui = Info::default();
        ui.ready(false, &json!({"capabilities":["torrents"]}), &Value::Null);
        assert_eq!(ui.open("whats-new", &Value::Null, &[]), None);
        ui.reply(
            "changelog.result",
            &json!({"versions":[{"version":"99.99.99","sections":[]}]}),
        );
        assert!(ui.news.entries().all(|(v, _)| *v == ui.news.current()));
        let gated = json!({"tags":["extension","torbox","torrents"]});
        assert_eq!(place(&gated, &ui), None);
        ui.reply("settings.changed", &json!({"torrentsEnabled":true}));
        assert_eq!(place(&gated, &ui), None);
        ui.reply(
            "remote.account.result",
            &json!({"accounts":[{"provider":"TorBox","hasKey":true}]}),
        );
        assert_eq!(place(&gated, &ui), Some("extension"));
        assert_eq!(place(&json!({"tags":["webui","desktop"]}), &ui), Some(""));
    }
}
